use super::*;

#[test]
fn acp_usage_adds_cached_read_into_total_input_and_tracks_physical() {
    let result = json!({
        "stopReason": "end_turn",
        "usage": {
            "inputTokens": 2049,
            "cachedReadTokens": 15938,
            "cachedWriteTokens": 0,
            "outputTokens": 84,
            "thoughtTokens": 42,
            "totalTokens": 2133
        }
    });
    let (usage, physical) = parse_acp_usage(&result);
    assert_eq!(usage.input_tokens, 17_987);
    assert_eq!(usage.cached_input_tokens, 15_938);
    assert_eq!(usage.cache_write_input_tokens, 0);
    assert_eq!(usage.output_tokens, 84);
    assert_eq!(usage.visible_output_tokens, 42);
    assert_eq!(usage.reasoning_tokens, 42);
    assert_eq!(usage.total_tokens, 18_071);
    assert_eq!(physical, Some(17_987));
}

#[test]
fn capability_check_requires_fork_and_system_prompt_append() {
    let valid = json!({
        "agentCapabilities": {
            "sessionCapabilities": { "fork": {} },
            "_meta": { "antigravity": { "systemPrompt": { "append": true } } }
        }
    });
    assert!(check_acp_capabilities(&valid).is_ok());

    let no_fork = json!({
        "agentCapabilities": {
            "sessionCapabilities": { "resume": {} },
            "_meta": { "antigravity": { "systemPrompt": { "append": true } } }
        }
    });
    assert!(check_acp_capabilities(&no_fork).is_err());

    let no_append = json!({
        "agentCapabilities": {
            "sessionCapabilities": { "fork": {} },
            "_meta": { "antigravity": { "systemPrompt": { "append": false } } }
        }
    });
    assert!(check_acp_capabilities(&no_append).is_err());
}

#[test]
fn strip_protocol_metadata_only_removes_undeclared_fields() {
    let schema = json!({
        "type": "object",
        "properties": { "narrative": { "type": "string" } },
        "required": ["narrative"],
        "additionalProperties": false
    });
    let stripped = strip_protocol_metadata(
        json!({ "narrative": "hello", "toolSummary": "emit" }),
        &schema,
    );
    assert_eq!(stripped, json!({ "narrative": "hello" }));

    let schema_with_summary = json!({
        "type": "object",
        "properties": { "toolSummary": { "type": "string" } },
        "required": ["toolSummary"]
    });
    let kept = strip_protocol_metadata(json!({ "toolSummary": "kept" }), &schema_with_summary);
    assert_eq!(kept, json!({ "toolSummary": "kept" }));
}

#[test]
fn missing_session_classification_only_applies_to_resume_and_fork() {
    let err = classify_acp_error(
        "session/resume",
        Some("sess-1"),
        &json!({"code": -32000, "message": "session not found"}),
    );
    assert!(matches!(err, Error::AntigravityConversationMissing(_)));

    let prompt_err = classify_acp_error(
        "session/prompt",
        Some("sess-1"),
        &json!({"code": -32000, "message": "session not found"}),
    );
    assert!(!matches!(
        prompt_err,
        Error::AntigravityConversationMissing(_)
    ));
}

#[tokio::test]
async fn pool_acquire_matches_active_slots_by_schema_equality_before_hashing() {
    use crate::backends::environment::CliEnvironment;

    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("fake-agy.exe");
    std::fs::write(&bin, "stub").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&bin).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&bin, perms).unwrap();
    }
    let prepared = CliEnvironment::new(
        dir.path().join("profile"),
        dir.path().join("work"),
        Vec::new(),
    )
    .resolve(dir.path(), BACKEND)
    .unwrap()
    .prepare(&bin.to_string_lossy(), BACKEND)
    .unwrap();
    let cfg = AntigravityPoolConfig::new(DEFAULT_IDLE_EVICT, DEFAULT_INIT_TIMEOUT)
        .check()
        .unwrap();
    let pool = AntigravityTransport::pool_with_helper(prepared, cfg, None);

    let (manager_tx, _manager_rx) = mpsc::unbounded_channel();
    let _ = pool.0.manager.set(manager_tx);
    // Cancel shutdown so any spawned connect exits immediately without spawning a subprocess.
    pool.0.shutdown.cancel();

    let schema_a = json!({"type": "object", "properties": {"ok": {"type": "boolean"}}});
    let schema_b = json!({"type": "object", "properties": {"msg": {"type": "string"}}});

    let (stdin_tx, _stdin_rx) = mpsc::channel(1);
    let (reg_tx, _reg_rx) = mpsc::unbounded_channel();
    let stop = tokio_util::sync::CancellationToken::new();
    let process = Arc::new(AcpProcess {
        cli_version: None,
        workspace: SchemaWorkspace {
            path: dir.path().to_path_buf(),
            tool_name: "mcp_p_test_out_emit_result".into(),
            mcp_servers: json!([]),
        },
        stdin: stdin_tx,
        registrations: reg_tx,
        stop: stop.clone(),
    });

    let sentinel_fp = "sentinel-precomputed-slot-fp".to_owned();
    let mut slots = HashMap::new();
    slots.insert(
        sentinel_fp.clone(),
        PoolSlot {
            schema: schema_a.clone(),
            state: SlotState::Ready {
                generation: 1,
                process,
                in_flight: 0,
                last_used: Instant::now(),
                open_sessions: HashSet::new(),
            },
        },
    );
    let mut next_gen = 2u64;

    // Warm hit: matches `schema_a` via PartialEq and returns the existing slot key directly.
    let (reply, rx) = oneshot::channel();
    handle_acquire(
        &pool.0,
        &mut slots,
        &mut next_gen,
        AcquireRequest {
            schema: schema_a.clone(),
            reply,
        },
    );
    let lease = rx.await.unwrap().unwrap();
    assert_eq!(lease.schema_fp, sentinel_fp);
    drop(lease);

    // Dead slot replacement reuses the existing slot's fingerprint without rehashing,
    // and a concurrent acquire coalesces onto the Starting slot by schema equality.
    stop.cancel();
    let (reply_1, _rx_1) = oneshot::channel();
    handle_acquire(
        &pool.0,
        &mut slots,
        &mut next_gen,
        AcquireRequest {
            schema: schema_a.clone(),
            reply: reply_1,
        },
    );
    assert!(matches!(
        slots.get(&sentinel_fp).map(|s| &s.state),
        Some(SlotState::Starting { waiters, .. }) if waiters.len() == 1
    ));
    let (reply_2, _rx_2) = oneshot::channel();
    handle_acquire(
        &pool.0,
        &mut slots,
        &mut next_gen,
        AcquireRequest {
            schema: schema_a,
            reply: reply_2,
        },
    );
    assert!(matches!(
        slots.get(&sentinel_fp).map(|s| &s.state),
        Some(SlotState::Starting { waiters, .. }) if waiters.len() == 2
    ));

    // Cold miss for an unseen schema computes configuration_fingerprint(&schema_b) once.
    let expected_b_fp = configuration_fingerprint(&schema_b);
    let (reply_b, _rx_b) = oneshot::channel();
    handle_acquire(
        &pool.0,
        &mut slots,
        &mut next_gen,
        AcquireRequest {
            schema: schema_b,
            reply: reply_b,
        },
    );
    assert!(slots.contains_key(&expected_b_fp));

    pool.0.connections.close();
    pool.0.connections.wait().await;
}

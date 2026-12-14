use super::*;

#[tokio::test]
async fn stored_attempt_rejects_inconsistent_status_error_and_records_linked_turns() {
    let storage = Storage::open(":memory:").await.unwrap();
    let session = storage
        .create_session_with_documents("time", "player", vec![])
        .await
        .unwrap();
    storage
        .start_attempt(CheckedGenerationAttempt::running(
            "attempt".into(),
            session.id.clone(),
            "request".into(),
            None,
            AttemptKind::Turn,
        ))
        .await
        .unwrap();
    assert_eq!(
        storage.attempts(&session.id).await.unwrap()[0].linked_turn_id,
        None
    );
    storage
        .connection
        .call(|db| {
            db.execute("UPDATE generation_attempts SET error='unexpected'", [])?;
            Ok::<(), rusqlite::Error>(())
        })
        .await
        .unwrap();
    assert!(storage.attempts(&session.id).await.is_err());

    storage
        .connection
        .call(|db| {
            db.execute("UPDATE generation_attempts SET error=NULL", [])?;
            Ok::<(), rusqlite::Error>(())
        })
        .await
        .unwrap();
    storage
        .commit_batch(nekos_contracts::persistence::CommitBatch {
            expected: session.boundary(),
            turn_id: "turn-1".into(),
            request_id: "request".into(),
            turn_sequence: 1,
            user_input: "hello".into(),
            end_time: "time".into(),
            usage: vec![],
            attempt_id: "attempt".into(),
            documents: vec![],
        })
        .await
        .unwrap();
    let attempts = storage.attempts(&session.id).await.unwrap();
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].kind, AttemptKind::Turn);
    assert_eq!(attempts[0].status, AttemptStatus::Completed);
    assert_eq!(attempts[0].linked_turn_id.as_deref(), Some("turn-1"));

    // Failing after commit must never overwrite an already-linked attempt into an invalid
    // (status = 'failed', linked_turn_id = Some) row.
    storage
        .fail_attempt("attempt", "post-commit readback error")
        .await
        .unwrap();
    let after_fail = storage.attempts(&session.id).await.unwrap();
    assert_eq!(after_fail[0].status, AttemptStatus::Completed);
    assert_eq!(after_fail[0].linked_turn_id.as_deref(), Some("turn-1"));

    // Cancelling after commit must also never overwrite an already-linked attempt.
    storage.cancel_attempt("attempt").await.unwrap();
    let after_cancel = storage.attempts(&session.id).await.unwrap();
    assert_eq!(after_cancel[0].status, AttemptStatus::Completed);

    assert!(
        GenerationAttempt::new(GenerationAttemptData {
            id: "unlinked-completed".into(),
            session_id: session.id.clone(),
            request_id: "request-2".into(),
            parent_turn_id: None,
            kind: AttemptKind::Turn,
            status: AttemptStatus::Completed,
            linked_turn_id: None,
            created_at: 0,
            finished_at: None,
        })
        .check()
        .is_err()
    );

    storage
        .connection
        .call(|db| {
            db.execute("UPDATE generation_attempts SET linked_turn_id=NULL", [])?;
            Ok::<(), rusqlite::Error>(())
        })
        .await
        .unwrap();
    assert!(storage.attempts(&session.id).await.is_err());

    storage
        .connection
        .call(|db| {
            db.execute(
                "UPDATE generation_attempts SET status='running', linked_turn_id='turn-1'",
                [],
            )?;
            Ok::<(), rusqlite::Error>(())
        })
        .await
        .unwrap();
    assert!(storage.attempts(&session.id).await.is_err());
}

#[tokio::test]
async fn options_attempts_complete_without_turn_and_filter_orthogonally() {
    let storage = Storage::open(":memory:").await.unwrap();
    let session = storage
        .create_session_with_documents("time", "player", vec![])
        .await
        .unwrap();
    storage
        .start_attempt(CheckedGenerationAttempt::running(
            "turn-attempt".into(),
            session.id.clone(),
            "req-turn".into(),
            None,
            AttemptKind::Turn,
        ))
        .await
        .unwrap();
    storage
        .commit_batch(nekos_contracts::persistence::CommitBatch {
            expected: session.boundary(),
            turn_id: "turn-1".into(),
            request_id: "req-turn".into(),
            turn_sequence: 1,
            user_input: "hello".into(),
            end_time: "time".into(),
            usage: vec![],
            attempt_id: "turn-attempt".into(),
            documents: vec![],
        })
        .await
        .unwrap();

    storage
        .start_attempt(CheckedGenerationAttempt::running(
            "opt-1".into(),
            session.id.clone(),
            "req-opt-1".into(),
            Some("turn-1".into()),
            AttemptKind::Options,
        ))
        .await
        .unwrap();
    storage.complete_read_only_attempt("opt-1").await.unwrap();
    let opt = storage.get_attempt("opt-1").await.unwrap().unwrap();
    assert_eq!(opt.kind, AttemptKind::Options);
    assert_eq!(opt.status, AttemptStatus::Completed);
    assert_eq!(opt.linked_turn_id, None);
    assert!(opt.finished_at.is_some());

    // complete_read_only_attempt must not affect turn attempts.
    storage
        .start_attempt(CheckedGenerationAttempt::running(
            "turn-running".into(),
            session.id.clone(),
            "req-turn-2".into(),
            Some("turn-1".into()),
            AttemptKind::Turn,
        ))
        .await
        .unwrap();
    storage
        .complete_read_only_attempt("turn-running")
        .await
        .unwrap();
    assert_eq!(
        storage
            .get_attempt("turn-running")
            .await
            .unwrap()
            .unwrap()
            .status,
        AttemptStatus::Running
    );

    let all = storage
        .attempts_filtered(&session.id, None, None, None)
        .await
        .unwrap();
    assert_eq!(all.len(), 3);
    let options_completed = storage
        .attempts_filtered(
            &session.id,
            Some(AttemptKind::Options),
            Some("completed"),
            None,
        )
        .await
        .unwrap();
    assert_eq!(options_completed.len(), 1);
    assert_eq!(options_completed[0].id, "opt-1");
    let turn_completed = storage
        .attempts_filtered(
            &session.id,
            Some(AttemptKind::Turn),
            Some("completed"),
            None,
        )
        .await
        .unwrap();
    assert_eq!(turn_completed.len(), 1);
    assert_eq!(turn_completed[0].id, "turn-attempt");
    assert_eq!(
        storage
            .completed_attempt_for_turn("turn-1")
            .await
            .unwrap()
            .unwrap()
            .id,
        "turn-attempt"
    );
}

#[tokio::test]
async fn generation_stage_cli_audit_metadata_round_trips_and_encodes_bool_as_zero_one() {
    let storage = Storage::open(":memory:").await.unwrap();
    let session = storage
        .create_session_with_documents("time", "player", vec![])
        .await
        .unwrap();
    storage
        .start_attempt(CheckedGenerationAttempt::running(
            "attempt".into(),
            session.id,
            "req".into(),
            None,
            AttemptKind::Turn,
        ))
        .await
        .unwrap();

    let stages = vec![
        GenerationStage {
            attempt_id: "attempt".into(),
            stage_index: 0,
            stage: "writer".into(),
            backend: "openai-compatible".into(),
            model: "gpt-test".into(),
            input: Some("in-0".into()),
            output: "out-0".into(),
            usage: nekos_contracts::Usage::ZERO,
            duration_ms: 10,
            request_attempts: 1,
            retry_wait_ms: 0,
            cli_version: None,
            instructions_bytes: None,
            session_reused: None,
            cache_strategy: None,
            prefix_cache_key: None,
            compacted: None,
            physical_input_tokens: None,
            context_window: None,
        },
        GenerationStage {
            attempt_id: "attempt".into(),
            stage_index: 1,
            stage: "writer".into(),
            backend: "claude-cli".into(),
            model: "sonnet".into(),
            input: Some("in-1".into()),
            output: "out-1".into(),
            usage: nekos_contracts::Usage::ZERO,
            duration_ms: 20,
            request_attempts: 1,
            retry_wait_ms: 0,
            cli_version: Some("claude-code 1.2.3".into()),
            instructions_bytes: Some(4096),
            session_reused: Some(false),
            cache_strategy: Some(CacheStrategyKind::SingleSessionOnly),
            prefix_cache_key: Some("prefix-1".into()),
            compacted: Some(false),
            physical_input_tokens: Some(120_000),
            context_window: Some(200_000),
        },
        GenerationStage {
            attempt_id: "attempt".into(),
            stage_index: 2,
            stage: "writer".into(),
            backend: "claude-cli".into(),
            model: "sonnet".into(),
            input: Some("in-2".into()),
            output: "out-2".into(),
            usage: nekos_contracts::Usage::ZERO,
            duration_ms: 30,
            request_attempts: 1,
            retry_wait_ms: 0,
            cli_version: Some("claude-code 1.2.3".into()),
            instructions_bytes: Some(0),
            session_reused: Some(true),
            cache_strategy: Some(CacheStrategyKind::ExplicitCrossSession),
            prefix_cache_key: Some("prefix-2".into()),
            compacted: Some(true),
            physical_input_tokens: Some(0),
            context_window: Some(200_000),
        },
        GenerationStage {
            attempt_id: "attempt".into(),
            stage_index: 3,
            stage: "writer".into(),
            backend: "codex-app-server".into(),
            model: "gpt-test".into(),
            input: Some("in-3".into()),
            output: "out-3".into(),
            usage: nekos_contracts::Usage::ZERO,
            duration_ms: 40,
            request_attempts: 1,
            retry_wait_ms: 0,
            cli_version: None,
            instructions_bytes: None,
            session_reused: Some(true),
            cache_strategy: Some(CacheStrategyKind::SingleSessionOnly),
            prefix_cache_key: None,
            compacted: Some(false),
            physical_input_tokens: None,
            context_window: None,
        },
    ];

    for stage in &stages {
        storage.record_stage(stage.clone()).await.unwrap();
    }

    assert_eq!(storage.stages("attempt").await.unwrap(), stages);

    let raw_flags: Vec<(Option<i64>, Option<String>, Option<i64>)> = storage
        .connection
        .call(|db| {
            let mut stmt = db.prepare(
                "SELECT session_reused, cache_strategy, compacted FROM generation_stages
                     WHERE attempt_id = 'attempt' ORDER BY stage_index",
            )?;
            stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                .collect()
        })
        .await
        .unwrap();
    assert_eq!(
        raw_flags,
        vec![
            (None, None, None),
            (Some(0), Some("single_session_only".into()), Some(0)),
            (Some(1), Some("explicit_cross_session".into()), Some(1)),
            (Some(1), Some("single_session_only".into()), Some(0)),
        ]
    );

    // Legacy `implicit_cross_session` was retired in v15 and must fail on readback.
    storage
        .connection
        .call(|db| {
            db.execute(
                "UPDATE generation_stages SET cache_strategy = 'implicit_cross_session'
                     WHERE attempt_id = 'attempt' AND stage_index = 1",
                [],
            )?;
            Ok::<(), rusqlite::Error>(())
        })
        .await
        .unwrap();
    let err = storage.stages("attempt").await.unwrap_err();
    assert!(matches!(err, crate::Error::Database(_)), "{err}");
    assert!(err.to_string().contains("implicit_cross_session"), "{err}");
}

#[tokio::test]
async fn cancel_and_fail_do_not_overwrite_completed_read_only_attempts() {
    let storage = Storage::open_in_memory().await.unwrap();
    let session = storage
        .create_session_with_documents("time", "player", vec![])
        .await
        .unwrap();

    for (id, kind) in [
        ("opt-completed", AttemptKind::Options),
        ("prewarm-completed", AttemptKind::Prewarm),
    ] {
        storage
            .start_attempt(CheckedGenerationAttempt::running(
                id.into(),
                session.id.clone(),
                format!("req-{id}"),
                None,
                kind,
            ))
            .await
            .unwrap();
        storage.complete_read_only_attempt(id).await.unwrap();

        storage.cancel_attempt(id).await.unwrap();
        let after_cancel = storage.get_attempt(id).await.unwrap().unwrap();
        assert_eq!(after_cancel.status, AttemptStatus::Completed);
        assert_eq!(after_cancel.linked_turn_id, None);

        storage.fail_attempt(id, "late failure").await.unwrap();
        let after_fail = storage.get_attempt(id).await.unwrap().unwrap();
        assert_eq!(after_fail.status, AttemptStatus::Completed);
        assert_eq!(after_fail.linked_turn_id, None);
    }

    storage
        .record_prewarm(
            session.id.clone(),
            None,
            "req-standalone-prewarm".into(),
            GenerationStage {
                attempt_id: "prewarm-standalone".into(),
                stage_index: 0,
                stage: "prewarm".into(),
                backend: "fake".into(),
                model: "fake-model".into(),
                input: None,
                output: "{}".into(),
                usage: nekos_contracts::Usage::ZERO,
                duration_ms: 5,
                request_attempts: 1,
                retry_wait_ms: 0,
                cli_version: None,
                instructions_bytes: None,
                session_reused: None,
                cache_strategy: None,
                prefix_cache_key: None,
                compacted: None,
                physical_input_tokens: None,
                context_window: None,
            },
            None,
            None,
        )
        .await
        .unwrap();
    storage.cancel_attempt("prewarm-standalone").await.unwrap();
    storage
        .fail_attempt("prewarm-standalone", "late failure")
        .await
        .unwrap();
    assert_eq!(
        storage
            .get_attempt("prewarm-standalone")
            .await
            .unwrap()
            .unwrap()
            .status,
        AttemptStatus::Completed
    );

    // Running attempts still transition cleanly and remain immutable once terminal.
    for (id, kind) in [
        ("opt-cancel", AttemptKind::Options),
        ("prewarm-cancel", AttemptKind::Prewarm),
        ("turn-cancel", AttemptKind::Turn),
    ] {
        storage
            .start_attempt(CheckedGenerationAttempt::running(
                id.into(),
                session.id.clone(),
                format!("req-{id}"),
                None,
                kind,
            ))
            .await
            .unwrap();
        storage.cancel_attempt(id).await.unwrap();
        assert_eq!(
            storage.get_attempt(id).await.unwrap().unwrap().status,
            AttemptStatus::Cancelled
        );
        storage.fail_attempt(id, "should not overwrite").await.unwrap();
        assert_eq!(
            storage.get_attempt(id).await.unwrap().unwrap().status,
            AttemptStatus::Cancelled
        );
    }

    for (id, kind) in [
        ("opt-fail", AttemptKind::Options),
        ("prewarm-fail", AttemptKind::Prewarm),
        ("turn-fail", AttemptKind::Turn),
    ] {
        storage
            .start_attempt(CheckedGenerationAttempt::running(
                id.into(),
                session.id.clone(),
                format!("req-{id}"),
                None,
                kind,
            ))
            .await
            .unwrap();
        storage.fail_attempt(id, "expected failure").await.unwrap();
        assert_eq!(
            storage.get_attempt(id).await.unwrap().unwrap().status,
            AttemptStatus::Failed {
                error: "expected failure".into()
            }
        );
        storage.cancel_attempt(id).await.unwrap();
        assert_eq!(
            storage.get_attempt(id).await.unwrap().unwrap().status,
            AttemptStatus::Failed {
                error: "expected failure".into()
            }
        );
    }
}

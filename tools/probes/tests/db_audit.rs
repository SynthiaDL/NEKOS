use nekos_contracts::Usage;
use nekos_tools::db_audit::{
    AnomalyKind, AuditReport, CliVersionRecordStatus, DetectorCategory, parse_since_timestamp,
};
use rusqlite::{Connection, params};
use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::TempDir;

fn create_current_db(path: &Path) -> Connection {
    let conn = Connection::open(path).expect("open temp sqlite db");
    conn.execute_batch(nekos_storage_schema::SQL)
        .expect("apply current schema");
    conn.pragma_update(None, "user_version", nekos_storage_schema::VERSION)
        .expect("set user_version");
    conn
}

fn insert_session(conn: &Connection, session_id: &str) {
    conn.execute(
        "INSERT OR IGNORE INTO sessions (id, player_character, context_revision, initial_time) \
         VALUES (?1, 'tester', 0, '2026-11-19T00:00:00Z')",
        [session_id],
    )
    .expect("insert session");
}

fn insert_attempt(conn: &Connection, attempt_id: &str, session_id: &str, created_at: i64) {
    insert_session(conn, session_id);
    conn.execute(
        "INSERT OR IGNORE INTO generation_attempts \
         (id, session_id, request_id, kind, status, created_at) \
         VALUES (?1, ?2, ?3, 'turn', 'completed', ?4)",
        params![
            attempt_id,
            session_id,
            format!("req-{attempt_id}"),
            created_at
        ],
    )
    .expect("insert attempt");
}

struct StageSeed<'a> {
    attempt_id: &'a str,
    stage_index: i64,
    session_id: &'a str,
    stage: &'a str,
    backend: &'a str,
    model: &'a str,
    input: Option<&'a str>,
    output: &'a str,
    usage: Usage,
    created_at: i64,
    cli_version: Option<&'a str>,
    instructions_bytes: Option<i64>,
    session_reused: Option<bool>,
}

fn insert_stage(conn: &Connection, seed: &StageSeed<'_>) {
    insert_attempt(conn, seed.attempt_id, seed.session_id, seed.created_at);
    let usage_json = serde_json::to_string(&seed.usage).expect("serialize usage");
    conn.execute(
        "INSERT INTO generation_stages \
         (attempt_id, stage_index, stage, backend, model, input, output, usage_json, \
          duration_ms, request_attempts, retry_wait_ms, cli_version, instructions_bytes, \
          session_reused, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 100, 1, 0, ?9, ?10, ?11, ?12)",
        params![
            seed.attempt_id,
            seed.stage_index,
            seed.stage,
            seed.backend,
            seed.model,
            seed.input,
            seed.output,
            usage_json,
            seed.cli_version,
            seed.instructions_bytes,
            seed.session_reused.map(i64::from),
            seed.created_at,
        ],
    )
    .expect("insert stage");
}

struct ConversationSeed<'a> {
    scope_key: &'a str,
    backend: &'a str,
    model: &'a str,
    session_id: &'a str,
    lane: &'a str,
    state: &'a str,
    attempt_id: Option<&'a str>,
    updated_at: i64,
}

fn insert_conversation(conn: &Connection, seed: &ConversationSeed<'_>) {
    conn.execute(
        "INSERT INTO backend_conversations \
         (scope_key, backend, model, session_id, lane, state, attempt_id, record_json, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, '{}', ?8)",
        params![
            seed.scope_key,
            seed.backend,
            seed.model,
            seed.session_id,
            seed.lane,
            seed.state,
            seed.attempt_id,
            seed.updated_at,
        ],
    )
    .expect("insert conversation");
}

fn usage(input: u64, cached: u64, output: u64) -> Usage {
    Usage {
        input_tokens: input,
        cached_input_tokens: cached,
        cache_write_input_tokens: 0,
        output_tokens: output,
        visible_output_tokens: output,
        reasoning_tokens: 0,
        total_tokens: input + output,
    }
}

fn run_db_audit(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_db_audit"))
        .args(args)
        .output()
        .expect("run db_audit binary")
}

fn parse_json_stdout(output: &Output) -> AuditReport {
    let stdout = String::from_utf8(output.stdout.clone()).expect("utf8 stdout");
    serde_json::from_str(&stdout).unwrap_or_else(|err| {
        panic!("failed to parse JSON stdout: {err}\nstdout:\n{stdout}");
    })
}

#[test]
fn clean_current_database_exits_zero_and_renders_reports() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("clean.sqlite");
    let conn = create_current_db(&db_path);

    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-1",
            stage_index: 0,
            session_id: "sess-1",
            stage: "writer",
            backend: "claude-code",
            model: "claude-sonnet",
            input: Some("hello world"),
            output: "narrative output",
            usage: usage(1_200, 0, 200),
            created_at: 1_700_000_000,
            cli_version: Some("2.1.303"),
            instructions_bytes: Some(2_000),
            session_reused: Some(false),
        },
    );
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-2",
            stage_index: 0,
            session_id: "sess-1",
            stage: "writer",
            backend: "claude-code",
            model: "claude-sonnet",
            input: Some("next turn"),
            output: "narrative output 2",
            usage: usage(1_400, 1_100, 180),
            created_at: 1_700_000_100,
            cli_version: Some("2.1.303"),
            instructions_bytes: Some(2_000),
            session_reused: Some(true),
        },
    );
    // Local backend with zero usage and non-empty output is allowed.
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-2",
            stage_index: 1,
            session_id: "sess-1",
            stage: "local-check",
            backend: "local",
            model: "rules",
            input: Some("check"),
            output: "ok",
            usage: Usage::ZERO,
            created_at: 1_700_000_105,
            cli_version: None,
            instructions_bytes: None,
            session_reused: None,
        },
    );
    // HTTP backend without cli_version is allowed.
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-2",
            stage_index: 2,
            session_id: "sess-1",
            stage: "planner",
            backend: "gemini",
            model: "gemini-2.5-pro",
            input: Some("plan"),
            output: "plan json",
            usage: usage(900, 400, 120),
            created_at: 1_700_000_110,
            cli_version: None,
            instructions_bytes: Some(1_000),
            session_reused: Some(false),
        },
    );
    insert_conversation(
        &conn,
        &ConversationSeed {
            scope_key: "scope-ready",
            backend: "claude-code",
            model: "claude-sonnet",
            session_id: "sess-1",
            lane: "writer",
            state: "ready",
            attempt_id: Some("att-2"),
            updated_at: 1_700_000_100,
        },
    );
    drop(conn);

    let db_arg = db_path.to_str().unwrap();

    let text_out = run_db_audit(&["--db", db_arg]);
    assert_eq!(text_out.status.code(), Some(0));
    assert!(text_out.stderr.is_empty());
    let text = String::from_utf8(text_out.stdout).expect("utf8");
    assert!(text.contains(&format!("Schema 版本: v{}", nekos_storage_schema::VERSION)));
    assert!(text.contains("未发现异常"));
    assert!(text.contains("claude-code"));
    assert!(text.contains("已记录"));

    let json_out = run_db_audit(&["--db", db_arg, "--json"]);
    assert_eq!(json_out.status.code(), Some(0));
    let report = parse_json_stdout(&json_out);
    assert_eq!(report.schema_version, nekos_storage_schema::VERSION);
    assert!(report.audit_columns_present);
    assert!(report.missing_audit_columns.is_empty());
    assert_eq!(report.scanned_stages, 4);
    assert_eq!(report.scanned_conversations, 1);
    assert!(report.anomalies.is_empty());
    assert_eq!(report.cli_version_summary.len(), 3);
}

#[test]
fn cold_base_rebuilds_are_attributed_to_the_runtime_key_even_across_since() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("bases.sqlite");
    let conn = create_current_db(&path);
    let version = "0.171.0".to_owned();
    let sync = |id, time, key: Option<&str>, reused, compacted: Option<bool>, cached| {
        insert_stage(
            &conn,
            &StageSeed {
                attempt_id: id,
                stage_index: 0,
                session_id: "story",
                stage: "ephemeral_base_sync",
                backend: "codex-app-server",
                model: "fixture",
                input: Some("history"),
                output: "ok",
                usage: usage(1000, cached, 1),
                created_at: time,
                cli_version: Some(&version),
                instructions_bytes: Some(100),
                session_reused: Some(reused),
            },
        );
        conn.execute(
            "UPDATE generation_stages SET cache_strategy='explicit_cross_session', prefix_cache_key=?1, compacted=?2 WHERE attempt_id=?3",
            params![key, compacted.map(i64::from), id],
        )
        .unwrap();
    };
    // Distinct schemas, interleaved warm updates, intentional compaction rebuild, and a legacy record without identity.
    sync("a1", 1, Some("base-a"), false, Some(false), 0);
    sync("b1", 1, Some("base-b"), false, Some(false), 0);
    sync("c1", 1, Some("base-c"), false, Some(false), 0);
    sync("legacy", 2, None, false, Some(false), 0);
    sync("a2", 3, Some("base-a"), true, Some(false), 900);
    sync("b2", 3, Some("base-b"), true, Some(false), 100);
    sync("b3", 3, Some("base-b"), false, Some(true), 0);
    let db = path.to_str().unwrap();
    let clean = run_db_audit(&["--db", db, "--json"]);
    assert_eq!(
        clean.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&clean.stdout)
    );
    let clean_report = parse_json_stdout(&clean);
    assert_eq!(clean_report.unattributed_base_syncs, 1);
    assert_eq!(clean_report.cache_strategy_summary.len(), 1);
    assert_eq!(
        clean_report.cache_strategy_summary[0]
            .cache_strategy
            .as_deref(),
        Some("explicit_cross_session")
    );
    assert_eq!(clean_report.cache_strategy_summary[0].compacted_count, 1);
    // A warm update does not erase evidence. Even high cached usage on a newly
    // created thread does not turn the cold start into logical base reuse.
    sync("a3", 4, Some("base-a"), false, Some(false), 950);
    sync("a4", 4, Some("base-a"), false, Some(false), 0);
    let result = run_db_audit(&[
        "--db",
        db,
        "--json",
        "--since",
        "4",
        "--session",
        "story",
        "--backend",
        "codex-app-server",
    ]);
    assert_eq!(result.status.code(), Some(1));
    let report = parse_json_stdout(&result);
    assert_eq!(report.scanned_stages, 2);
    assert_eq!(report.anomalies.len(), 2);
    for (a, (current, previous)) in report.anomalies.iter().zip([("a3", "a2"), ("a4", "a3")]) {
        assert_eq!(a.kind, AnomalyKind::EphemeralBaseColdRebuild);
        assert_eq!(a.scope_key.as_deref(), Some("base-a"));
        assert_eq!(a.cache_strategy.as_deref(), Some("explicit_cross_session"));
        assert_eq!(a.compacted, Some(false));
        assert_eq!(a.attempt_id.as_deref(), Some(current));
        assert_eq!(a.details["previous_attempt_id"], previous);
    }
}

#[test]
fn detects_cache_usage_anomalies_and_respects_proportional_growth() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("cache.sqlite");
    let conn = create_current_db(&db_path);

    // 1. Reused session with 80% cache hit ratio (baseline).
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-1",
            stage_index: 0,
            session_id: "sess-cache",
            stage: "writer",
            backend: "claude-code",
            model: "claude-sonnet",
            input: Some("turn 1"),
            output: "out 1",
            usage: usage(2_000, 1_600, 200),
            created_at: 1_700_000_000,
            cli_version: Some("2.1.303"),
            instructions_bytes: Some(1_000),
            session_reused: Some(true),
        },
    );
    // 2. Cache ratio drop: 80% -> 20% (< 50% of 80%).
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-2",
            stage_index: 0,
            session_id: "sess-cache",
            stage: "writer",
            backend: "claude-code",
            model: "claude-sonnet",
            input: Some("turn 2"),
            output: "out 2",
            usage: usage(2_000, 400, 200),
            created_at: 1_700_000_010,
            cli_version: Some("2.1.303"),
            instructions_bytes: Some(1_000),
            session_reused: Some(true),
        },
    );
    // 3. Cache miss on reuse: cached_input_tokens == 0.
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-3",
            stage_index: 0,
            session_id: "sess-cache",
            stage: "writer",
            backend: "claude-code",
            model: "claude-sonnet",
            input: Some("turn 3"),
            output: "out 3",
            usage: usage(2_000, 0, 200),
            created_at: 1_700_000_020,
            cli_version: Some("2.1.303"),
            instructions_bytes: Some(1_000),
            session_reused: Some(true),
        },
    );
    // 4. Cumulative billing spike: 2_000 -> 30_000 (>3x and +28_000 > 20_000) without input growth.
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-4",
            stage_index: 0,
            session_id: "sess-cache",
            stage: "writer",
            backend: "claude-code",
            model: "claude-sonnet",
            input: Some("turn 4"),
            output: "out 4",
            usage: usage(30_000, 15_000, 200),
            created_at: 1_700_000_030,
            cli_version: Some("2.1.303"),
            instructions_bytes: Some(1_000),
            session_reused: Some(true),
        },
    );
    // 5. Usage invariant violations on HTTP backend:
    //    - non-empty output with zero usage
    //    - cached_input_tokens > input_tokens
    //    - visible_output_tokens + reasoning_tokens > output_tokens
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-5",
            stage_index: 0,
            session_id: "sess-inv",
            stage: "review",
            backend: "gemini",
            model: "gemini-2.5-pro",
            input: Some("review"),
            output: "non-empty",
            usage: Usage::ZERO,
            created_at: 1_700_000_040,
            cli_version: None,
            instructions_bytes: None,
            session_reused: None,
        },
    );
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-5",
            stage_index: 1,
            session_id: "sess-inv",
            stage: "review",
            backend: "gemini",
            model: "gemini-2.5-pro",
            input: Some("review 2"),
            output: "non-empty",
            usage: Usage {
                input_tokens: 100,
                cached_input_tokens: 150,
                cache_write_input_tokens: 0,
                output_tokens: 50,
                visible_output_tokens: 40,
                reasoning_tokens: 30,
                total_tokens: 150,
            },
            created_at: 1_700_000_050,
            cli_version: None,
            instructions_bytes: None,
            session_reused: None,
        },
    );
    // 6. Legitimate large input growth should NOT trigger cumulative_billing_spike.
    let huge_input = "x".repeat(120_000);
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-6",
            stage_index: 0,
            session_id: "sess-growth",
            stage: "planner",
            backend: "gemini",
            model: "gemini-2.5-pro",
            input: Some("small"),
            output: "ok",
            usage: usage(5_000, 0, 100),
            created_at: 1_700_000_060,
            cli_version: None,
            instructions_bytes: Some(1_000),
            session_reused: None,
        },
    );
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-7",
            stage_index: 0,
            session_id: "sess-growth",
            stage: "planner",
            backend: "gemini",
            model: "gemini-2.5-pro",
            input: Some(&huge_input),
            output: "ok",
            usage: usage(40_000, 0, 100),
            created_at: 1_700_000_070,
            cli_version: None,
            instructions_bytes: Some(1_000),
            session_reused: None,
        },
    );
    drop(conn);

    let db_arg = db_path.to_str().unwrap();
    let json_out = run_db_audit(&["--db", db_arg, "--json"]);
    assert_eq!(json_out.status.code(), Some(1));
    let report = parse_json_stdout(&json_out);

    let kinds: Vec<AnomalyKind> = report.anomalies.iter().map(|a| a.kind).collect();
    assert!(kinds.contains(&AnomalyKind::CacheRatioDrop));
    assert!(kinds.contains(&AnomalyKind::CacheMissOnReuse));
    assert!(kinds.contains(&AnomalyKind::CumulativeBillingSpike));
    assert_eq!(
        kinds
            .iter()
            .filter(|k| **k == AnomalyKind::UsageInvariantViolation)
            .count(),
        3
    );
    assert!(
        !report
            .anomalies
            .iter()
            .any(|a| a.session_id.as_deref() == Some("sess-growth"))
    );

    let text_out = run_db_audit(&["--db", db_arg]);
    assert_eq!(text_out.status.code(), Some(1));
    let text = String::from_utf8(text_out.stdout).expect("utf8");
    assert!(text.contains("缓存使用异常"));
    assert!(text.contains("[cache_miss_on_reuse]"));
    assert!(text.contains("[cache_ratio_drop]"));
    assert!(text.contains("[cumulative_billing_spike]"));
    assert!(text.contains("[usage_invariant_violation]"));
}

#[test]
fn detects_prompt_bloat_and_version_baseline_drift() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("prompt.sqlite");
    let conn = create_current_db(&db_path);

    // Baseline version 2.1.303: sent_bytes = 2000 + 200 = 2200, input_tokens = 1200 (ratio ~0.545).
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-base-1",
            stage_index: 0,
            session_id: "sess-1",
            stage: "writer",
            backend: "claude-code",
            model: "claude-sonnet",
            input: Some(&"a".repeat(200)),
            output: "ok",
            usage: usage(1_200, 0, 100),
            created_at: 1_700_000_000,
            cli_version: Some("2.1.303"),
            instructions_bytes: Some(2_000),
            session_reused: Some(false),
        },
    );
    // Higher version 2.1.310: sent_bytes = 2200, input_tokens = 6000
    // Triggers both prompt_bloat (> 2200*1.2 + 2000 = 4640) and version_baseline_drift (>1.5x ratio and +4800 > 1000 tokens).
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-new-1",
            stage_index: 0,
            session_id: "sess-2",
            stage: "writer",
            backend: "claude-code",
            model: "claude-sonnet",
            input: Some(&"a".repeat(200)),
            output: "ok",
            usage: usage(6_000, 0, 100),
            created_at: 1_700_000_100,
            cli_version: Some("2.1.310"),
            instructions_bytes: Some(2_000),
            session_reused: Some(false),
        },
    );
    drop(conn);

    let db_arg = db_path.to_str().unwrap();
    let json_out = run_db_audit(&["--db", db_arg, "--json"]);
    assert_eq!(json_out.status.code(), Some(1));
    let report = parse_json_stdout(&json_out);

    let kinds: Vec<AnomalyKind> = report.anomalies.iter().map(|a| a.kind).collect();
    assert!(kinds.contains(&AnomalyKind::PromptBloat));
    assert!(kinds.contains(&AnomalyKind::VersionBaselineDrift));

    let text_out = run_db_audit(&["--db", db_arg]);
    assert_eq!(text_out.status.code(), Some(1));
    let text = String::from_utf8(text_out.stdout).expect("utf8");
    assert!(text.contains("系统提示词覆盖 / 隐式注入检测"));
    assert!(text.contains("[prompt_bloat]"));
    assert!(text.contains("[version_baseline_drift]"));
}

#[test]
fn detects_cli_version_anomalies_and_builds_summary() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("versions.sqlite");
    let conn = create_current_db(&db_path);

    // Any parseable semver on claude-code is recorded without upper/lower range anomalies
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-1",
            stage_index: 0,
            session_id: "sess-1",
            stage: "writer",
            backend: "claude-code",
            model: "claude-sonnet",
            input: Some("hi"),
            output: "ok",
            usage: usage(500, 0, 100),
            created_at: 1_700_000_000,
            cli_version: Some("2.0.1"),
            instructions_bytes: Some(500),
            session_reused: Some(false),
        },
    );
    // Missing cli_version on codex-app-server
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-2",
            stage_index: 0,
            session_id: "sess-1",
            stage: "planner",
            backend: "codex-app-server",
            model: "gpt-5",
            input: Some("hi"),
            output: "ok",
            usage: usage(500, 0, 100),
            created_at: 1_700_000_010,
            cli_version: None,
            instructions_bytes: Some(500),
            session_reused: Some(false),
        },
    );
    // "unknown" cli_version on antigravity -> missing_cli_version
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-3",
            stage_index: 0,
            session_id: "sess-1",
            stage: "review",
            backend: "antigravity",
            model: "gemini-pro",
            input: Some("hi"),
            output: "ok",
            usage: usage(500, 0, 100),
            created_at: 1_700_000_020,
            cli_version: Some("unknown"),
            instructions_bytes: Some(500),
            session_reused: Some(false),
        },
    );
    // Unparseable non-semver cli_version on antigravity -> missing_cli_version
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-4",
            stage_index: 0,
            session_id: "sess-1",
            stage: "review",
            backend: "antigravity",
            model: "gemini-pro",
            input: Some("hi"),
            output: "ok",
            usage: usage(500, 0, 100),
            created_at: 1_700_000_030,
            cli_version: Some("dev-build"),
            instructions_bytes: Some(500),
            session_reused: Some(false),
        },
    );
    drop(conn);

    let db_arg = db_path.to_str().unwrap();
    let json_out = run_db_audit(&["--db", db_arg, "--json"]);
    assert_eq!(json_out.status.code(), Some(1));
    let report = parse_json_stdout(&json_out);

    assert_eq!(
        report
            .anomalies
            .iter()
            .filter(|a| a.kind == AnomalyKind::MissingCliVersion)
            .count(),
        3
    );
    let claude_summary = report
        .cli_version_summary
        .iter()
        .find(|s| s.backend == "claude-code")
        .expect("claude summary");
    assert_eq!(claude_summary.status, CliVersionRecordStatus::Recorded);
    assert_eq!(claude_summary.stage_count, 1);
    assert_eq!(claude_summary.anomaly_count, 0);

    let unparseable_summary = report
        .cli_version_summary
        .iter()
        .find(|s| s.cli_version.as_deref() == Some("dev-build"))
        .expect("unparseable summary");
    assert_eq!(
        unparseable_summary.status,
        CliVersionRecordStatus::Unparseable
    );
    assert_eq!(unparseable_summary.anomaly_count, 1);

    let text_out = run_db_audit(&["--db", db_arg]);
    assert_eq!(text_out.status.code(), Some(1));
    let text = String::from_utf8(text_out.stdout).expect("utf8");
    assert!(text.contains("CLI 版本审计"));
    assert!(text.contains("[missing_cli_version]"));
}

#[test]
fn detects_session_stability_anomalies() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("stability.sqlite");
    let conn = create_current_db(&db_path);

    // 3 consecutive cold starts on CLI backend -> session_cold_start_churn
    for stage in ["writer", "adv_image", "adv_selection", "adv_direction"] {
        for i in 0..3 {
            insert_stage(
                &conn,
                &StageSeed {
                    attempt_id: &format!("att-churn-{stage}-{i}"),
                    stage_index: 0,
                    session_id: "sess-churn",
                    stage,
                    backend: "antigravity",
                    model: "gemini-pro",
                    input: Some("turn"),
                    output: "ok",
                    usage: usage(600, 0, 100),
                    created_at: 1_700_000_000 + i * 10,
                    cli_version: Some("1.5.12"),
                    instructions_bytes: Some(500),
                    session_reused: Some(false),
                },
            );
        }
    }
    insert_attempt(&conn, "active", "sess-churn", 1_700_000_100);
    conn.execute(
        "UPDATE generation_attempts SET status='running' WHERE id='active'",
        [],
    )
    .unwrap();
    insert_conversation(
        &conn,
        &ConversationSeed {
            scope_key: "active-pending",
            backend: "antigravity",
            model: "gemini-pro",
            session_id: "sess-churn",
            lane: "writer",
            state: "pending",
            attempt_id: Some("active"),
            updated_at: 1_700_000_101,
        },
    );
    // Stale is a settled invalidation, while pending and in-flight need settlement.
    for (idx, state) in ["stale", "in_flight", "pending", "ready"]
        .iter()
        .enumerate()
    {
        let scope_key = format!("scope-{state}");
        insert_conversation(
            &conn,
            &ConversationSeed {
                scope_key: &scope_key,
                backend: "antigravity",
                model: "gemini-pro",
                session_id: "sess-churn",
                lane: "writer",
                state,
                attempt_id: Some("att-churn-writer-2"),
                updated_at: 1_700_000_100 + i64::try_from(idx).unwrap(),
            },
        );
    }
    drop(conn);

    let db_arg = db_path.to_str().unwrap();
    let json_out = run_db_audit(&["--db", db_arg, "--json"]);
    assert_eq!(json_out.status.code(), Some(1));
    let report = parse_json_stdout(&json_out);

    assert_eq!(
        report
            .anomalies
            .iter()
            .filter(|a| a.kind == AnomalyKind::SessionColdStartChurn)
            .count(),
        1
    );
    assert_eq!(
        report
            .anomalies
            .iter()
            .filter(|a| a.kind == AnomalyKind::ConversationStuckState)
            .count(),
        2
    );

    let text_out = run_db_audit(&["--db", db_arg]);
    assert_eq!(text_out.status.code(), Some(1));
    let text = String::from_utf8(text_out.stdout).expect("utf8");
    assert!(text.contains("会话稳定性异常"));
    assert!(text.contains("[session_cold_start_churn]"));
    assert!(text.contains("[conversation_stuck_state]"));
}

#[test]
fn filters_by_backend_session_and_since() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("filters.sqlite");
    let conn = create_current_db(&db_path);

    // Anomaly on sess-a / claude-code at 2026-11-01T00:00:00Z
    let ts_old = parse_since_timestamp("2026-11-01T00:00:00Z").unwrap();
    let ts_new = parse_since_timestamp("2026-11-15T00:00:00Z").unwrap();

    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-old",
            stage_index: 0,
            session_id: "sess-a",
            stage: "writer",
            backend: "claude-code",
            model: "claude-sonnet",
            input: Some("old"),
            output: "ok",
            usage: usage(500, 0, 100),
            created_at: ts_old,
            cli_version: None, // missing cli_version anomaly
            instructions_bytes: Some(500),
            session_reused: Some(false),
        },
    );
    // Clean stage on sess-b / antigravity at 2026-11-15T00:00:00Z
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-new",
            stage_index: 0,
            session_id: "sess-b",
            stage: "writer",
            backend: "antigravity",
            model: "gemini-pro",
            input: Some("new"),
            output: "ok",
            usage: usage(500, 0, 100),
            created_at: ts_new,
            cli_version: Some("1.5.12"),
            instructions_bytes: Some(500),
            session_reused: Some(false),
        },
    );
    drop(conn);

    let db_arg = db_path.to_str().unwrap();

    // Unfiltered: finds missing cli_version on claude-code.
    let all = run_db_audit(&["--db", db_arg, "--json"]);
    assert_eq!(all.status.code(), Some(1));
    assert_eq!(parse_json_stdout(&all).anomalies.len(), 1);

    // Filter by --backend antigravity -> clean (exit 0).
    let by_backend = run_db_audit(&["--db", db_arg, "--backend", "antigravity", "--json"]);
    assert_eq!(by_backend.status.code(), Some(0));
    let report = parse_json_stdout(&by_backend);
    assert_eq!(report.scanned_stages, 1);
    assert!(report.anomalies.is_empty());

    // Filter by --session sess-b -> clean (exit 0).
    let by_session = run_db_audit(&["--db", db_arg, "--session", "sess-b", "--json"]);
    assert_eq!(by_session.status.code(), Some(0));
    assert_eq!(parse_json_stdout(&by_session).scanned_stages, 1);

    // Filter by --since YYYY-MM-DD -> excludes ts_old, clean (exit 0).
    let by_date = run_db_audit(&["--db", db_arg, "--since", "2026-11-10", "--json"]);
    assert_eq!(by_date.status.code(), Some(0));
    assert_eq!(parse_json_stdout(&by_date).scanned_stages, 1);

    // Filter by --since RFC3339 -> excludes ts_old, clean (exit 0).
    let by_rfc3339 = run_db_audit(&["--db", db_arg, "--since", "2026-11-15T00:00:00Z", "--json"]);
    assert_eq!(by_rfc3339.status.code(), Some(0));
    assert_eq!(parse_json_stdout(&by_rfc3339).scanned_stages, 1);

    // Filter by --since Unix seconds -> includes both, exit 1.
    let ts_old_str = ts_old.to_string();
    let by_unix = run_db_audit(&["--db", db_arg, "--since", &ts_old_str, "--json"]);
    assert_eq!(by_unix.status.code(), Some(1));
    assert_eq!(parse_json_stdout(&by_unix).scanned_stages, 2);
}

#[test]
fn handles_pre_v8_schema_gracefully() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("legacy_v7.sqlite");
    let conn = Connection::open(&db_path).expect("open legacy db");
    conn.execute_batch(
        "CREATE TABLE sessions (id TEXT PRIMARY KEY, initial_time TEXT NOT NULL);
         CREATE TABLE generation_attempts (
             id TEXT PRIMARY KEY,
             session_id TEXT NOT NULL,
             request_id TEXT NOT NULL,
             kind TEXT NOT NULL,
             status TEXT NOT NULL,
             created_at INTEGER NOT NULL
         );
         CREATE TABLE generation_stages (
             attempt_id TEXT NOT NULL,
             stage_index INTEGER NOT NULL,
             stage TEXT NOT NULL,
             backend TEXT NOT NULL,
             model TEXT NOT NULL,
             input TEXT,
             output TEXT NOT NULL,
             usage_json TEXT NOT NULL,
             duration_ms INTEGER NOT NULL DEFAULT 0,
             request_attempts INTEGER NOT NULL DEFAULT 0,
             retry_wait_ms INTEGER NOT NULL DEFAULT 0,
             created_at INTEGER NOT NULL DEFAULT 0,
             PRIMARY KEY(attempt_id, stage_index)
         );
         CREATE TABLE backend_conversations (
             scope_key TEXT PRIMARY KEY,
             backend TEXT NOT NULL,
             model TEXT NOT NULL,
             session_id TEXT NOT NULL,
             lane TEXT NOT NULL,
             state TEXT NOT NULL,
             attempt_id TEXT,
             record_json TEXT NOT NULL,
             updated_at INTEGER NOT NULL DEFAULT 0
         );",
    )
    .expect("create v7 tables");
    conn.pragma_update(None, "user_version", 7).expect("set v7");
    conn.execute(
        "INSERT INTO sessions (id, initial_time) VALUES ('sess-v7', '2026-10-01T00:00:00Z')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO generation_attempts (id, session_id, request_id, kind, status, created_at) \
         VALUES ('att-v7', 'sess-v7', 'req-v7', 'turn', 'completed', 1700000000)",
        [],
    )
    .unwrap();
    let usage_json = serde_json::to_string(&usage(800, 200, 100)).unwrap();
    conn.execute(
        "INSERT INTO generation_stages \
         (attempt_id, stage_index, stage, backend, model, input, output, usage_json, created_at) \
         VALUES ('att-v7', 0, 'writer', 'gemini', 'gemini-2.5-pro', 'hi', 'ok', ?1, 1700000000)",
        [usage_json],
    )
    .unwrap();
    drop(conn);

    let db_arg = db_path.to_str().unwrap();
    let json_out = run_db_audit(&["--db", db_arg, "--json"]);
    assert_eq!(json_out.status.code(), Some(0));
    let report = parse_json_stdout(&json_out);
    assert_eq!(report.schema_version, 7);
    assert!(!report.audit_columns_present);
    assert_eq!(
        report.missing_audit_columns,
        vec![
            "cli_version",
            "instructions_bytes",
            "session_reused",
            "physical_input_tokens",
            "context_window",
            "cache_strategy",
            "prefix_cache_key",
            "compacted",
        ]
    );
    assert_eq!(report.scanned_stages, 1);

    let text_out = run_db_audit(&["--db", db_arg]);
    assert_eq!(text_out.status.code(), Some(0));
    let text = String::from_utf8(text_out.stdout).expect("utf8");
    assert!(text.contains("Schema 版本: v7"));
    assert!(text.contains("缺少审计列"));
}

#[test]
fn guarantees_strict_read_only_access_and_never_creates_missing_db() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("readonly.sqlite");
    let conn = create_current_db(&db_path);
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-ro",
            stage_index: 0,
            session_id: "sess-ro",
            stage: "writer",
            backend: "claude-code",
            model: "claude-sonnet",
            input: Some("hi"),
            output: "ok",
            usage: usage(800, 0, 100),
            created_at: 1_700_000_000,
            cli_version: Some("2.1.303"),
            instructions_bytes: Some(1_000),
            session_reused: Some(false),
        },
    );
    drop(conn);

    let bytes_before = fs::read(&db_path).expect("read db bytes before");
    let mut perms = fs::metadata(&db_path).expect("metadata").permissions();
    perms.set_readonly(true);
    fs::set_permissions(&db_path, perms).expect("set read-only");

    let db_arg = db_path.to_str().unwrap();
    let out = run_db_audit(&["--db", db_arg, "--json"]);
    assert_eq!(out.status.code(), Some(0));

    let bytes_after = fs::read(&db_path).expect("read db bytes after");
    assert_eq!(bytes_before, bytes_after);
    assert!(!dir.path().join("readonly.sqlite-wal").exists());
    assert!(!dir.path().join("readonly.sqlite-shm").exists());

    // Non-existent DB fails cleanly with non-zero exit and does not create the file.
    let missing_path = dir.path().join("does_not_exist.sqlite");
    let missing_out = run_db_audit(&["--db", missing_path.to_str().unwrap()]);
    assert!(!missing_out.status.success());
    assert_ne!(missing_out.status.code(), Some(0));
    assert!(!missing_path.exists());
    assert!(missing_out.stdout.is_empty());
    assert!(!missing_out.stderr.is_empty());
}

#[test]
fn turn_inputs_profile_flags_bloat_and_visible_changes_asymmetry() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("turn_inputs.sqlite");
    let conn = create_current_db(&db_path);
    insert_attempt(&conn, "zzz-earlier", "sess-vis", 1_700_000_000);
    conn.execute_batch(
        "INSERT INTO turns (id, session_id, request_id, turn_sequence, user_input, end_time, usage_json, created_at)
         VALUES ('t-9', 'sess-vis', 'req-9', 9, 'hi', '2026-09-04T19:59:00+09:00', '{}', 1700000000);
         UPDATE generation_attempts SET linked_turn_id='t-9' WHERE id='zzz-earlier';"
    ).unwrap();
    insert_attempt(&conn, "att-vis", "sess-vis", 1_700_000_000);
    conn.execute(
        "INSERT INTO turns (id, session_id, request_id, turn_sequence, user_input, end_time, usage_json, created_at)
         VALUES ('t-10', 'sess-vis', 'req-10', 10, 'hi', '2026-09-04T20:00:00+09:00', '{}', 1700000000)",
        [],
    )
    .expect("insert turn");
    conn.execute(
        "UPDATE generation_attempts SET linked_turn_id = 't-10' WHERE id = 'att-vis'",
        [],
    )
    .expect("link turn");

    let writer_input = "## 后台已发生的可感知变化与本轮创作取向\n{\"foreground\":[\"红豆\"],\"visible_changes\":[{\"actor\":\"巧克力\",\"observation\":\"离开起居空间\"}]}\n";
    let huge_events = "x".repeat(30_000);
    let review_input = format!(
        "## 世界状态\n{{\"background\":{{\"actors\":{{}},\"foreground\":[\"红豆\"]}},\"drama\":{{\"creative\":{{\"events\":\"{huge_events}\"}}}}}}\n\n## 创作提案审查引用与否决反馈\n{{\"proposal_catalog\":[]}}\n"
    );

    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-vis",
            stage_index: 0,
            session_id: "sess-vis",
            stage: "writer_draft",
            backend: "antigravity",
            model: "gemini-4-argon-low",
            input: Some(writer_input),
            output: "ok",
            usage: usage(5_000, 0, 200),
            created_at: 1_700_000_001,
            cli_version: Some("1.0.0"),
            instructions_bytes: Some(1_000),
            session_reused: Some(false),
        },
    );
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-vis",
            stage_index: 1,
            session_id: "sess-vis",
            stage: "audit_continuity_reality",
            backend: "codex-app-server",
            model: "gpt-6.1-sol",
            input: Some(&review_input),
            output: "ok",
            usage: usage(60_000, 0, 200),
            created_at: 1_700_000_002,
            cli_version: Some("0.1.0"),
            instructions_bytes: Some(1_000),
            session_reused: Some(false),
        },
    );
    drop(conn);

    let db_arg = db_path.to_str().unwrap();
    let json_out = run_db_audit(&["--db", db_arg, "--turn-inputs", "--turn", "10", "--json"]);
    assert_eq!(json_out.status.code(), Some(1));
    let profile: nekos_tools::db_audit::TurnInputProfile =
        serde_json::from_slice(&json_out.stdout).expect("parse turn profile json");
    assert_eq!(profile.turn_sequence, Some(10));
    assert_eq!(profile.stages.len(), 2);
    assert!(
        profile
            .warnings
            .iter()
            .any(|w| w.kind == "world_field_bloat")
    );
    assert!(
        profile
            .warnings
            .iter()
            .any(|w| w.kind == "visible_changes_asymmetry")
    );

    let text_out = run_db_audit(&["--db", db_arg, "--turn-inputs", "--session", "sess-vis"]);
    assert_eq!(text_out.status.code(), Some(1));
    let text = String::from_utf8(text_out.stdout).unwrap();
    assert!(text.contains("NEKOS 单轮组件视野与输入体积剖面"));
    assert!(text.contains("visible_changes_asymmetry"));
}

#[test]
fn detects_context_window_near_limit_and_exceeded_and_profiles_turn_context() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("context_window.sqlite");
    let conn = create_current_db(&db_path);
    insert_attempt(&conn, "att-ctx", "sess-ctx", 1_700_000_000);
    conn.execute(
        "INSERT INTO turns (id, session_id, request_id, turn_sequence, user_input, end_time, usage_json, created_at)
         VALUES ('t-1', 'sess-ctx', 'req-1', 1, 'hi', '2026-09-04T20:00:00+09:00', '{}', 1700000000)",
        [],
    )
    .expect("insert turn");
    conn.execute(
        "UPDATE generation_attempts SET linked_turn_id = 't-1' WHERE id = 'att-ctx'",
        [],
    )
    .expect("link turn");

    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-ctx",
            stage_index: 0,
            session_id: "sess-ctx",
            stage: "writer_draft",
            backend: "antigravity",
            model: "gemini-4-argon-low",
            input: Some("## 当前输入\nhello\n"),
            output: "ok",
            usage: usage(382_500, 350_000, 200),
            created_at: 1_700_000_001,
            cli_version: Some("1.5.12"),
            instructions_bytes: Some(1_000),
            session_reused: Some(true),
        },
    );
    conn.execute(
        "UPDATE generation_stages SET physical_input_tokens = 382500, context_window = 450000, \
         cache_strategy = 'single_session_only', prefix_cache_key = 'writer-k1', compacted = 0 \
         WHERE attempt_id = 'att-ctx' AND stage_index = 0",
        [],
    )
    .expect("set warn context columns");

    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-ctx",
            stage_index: 1,
            session_id: "sess-ctx",
            stage: "audit_continuity_reality",
            backend: "codex-app-server",
            model: "gpt-6.1-sol",
            input: Some("## 世界状态\n{}\n"),
            output: "ok",
            usage: usage(432_000, 380_000, 200),
            created_at: 1_700_000_002,
            cli_version: Some("0.171.0"),
            instructions_bytes: Some(1_000),
            session_reused: Some(true),
        },
    );
    conn.execute(
        "UPDATE generation_stages SET physical_input_tokens = 432000, context_window = 450000, \
         cache_strategy = 'explicit_cross_session', prefix_cache_key = 'review-k1', compacted = 1 \
         WHERE attempt_id = 'att-ctx' AND stage_index = 1",
        [],
    )
    .expect("set exceeded context columns");
    for (index, name, payload) in [
        (
            2,
            "context_warning",
            serde_json::json!({"stage":"writer_draft","backend":"antigravity","model":"gemini-4-argon-low","physical_input_tokens":382_500,"context_window":450_000,"warn_tokens":360_000}),
        ),
        (
            3,
            "context_limit_exceeded",
            serde_json::json!({"stage":"audit_continuity_reality","backend":"codex-app-server","model":"gpt-6.1-sol","source":"provider_reported","detail":"provider rejected context"}),
        ),
        (
            4,
            "context_warning",
            serde_json::json!({"stage":"replay","backend":"antigravity","model":"gemini-4-argon-low","replayed":true}),
        ),
    ] {
        conn.execute("INSERT INTO generation_stages(attempt_id,stage_index,stage,backend,model,output,usage_json)
            VALUES ('att-ctx',?1,?2,'local','context_guard',?3,?4)", params![index,name,payload.to_string(),serde_json::to_string(&Usage::ZERO).unwrap()]).unwrap();
    }
    // A database written before replay diagnostics carried an explicit adoption flag.
    conn.execute("INSERT INTO generation_stages(attempt_id,stage_index,stage,backend,model,output,usage_json)
        VALUES ('att-ctx',5,'adopted','local','prewarm','{}',?1),
               ('att-ctx',6,'context_warning','local','context_guard',?2,?1)",
        params![serde_json::to_string(&Usage::ZERO).unwrap(),r#"{"stage":"adopted","backend":"antigravity","model":"gemini-4-argon-low"}"#]).unwrap();
    drop(conn);

    let db_arg = db_path.to_str().unwrap();
    let json_out = run_db_audit(&["--db", db_arg, "--json"]);
    assert_eq!(json_out.status.code(), Some(1));
    let report = parse_json_stdout(&json_out);
    assert_eq!(
        report
            .anomalies
            .iter()
            .filter(|a| a.detector == DetectorCategory::ContextWindow)
            .count(),
        2
    );
    assert!(report.anomalies.iter().any(|a| {
        a.kind == AnomalyKind::ContextWindowNearLimit
            && a.detector == DetectorCategory::ContextWindow
            && a.stage.as_deref() == Some("writer_draft")
    }));
    assert!(report.anomalies.iter().any(|a| {
        a.kind == AnomalyKind::ContextWindowExceeded
            && a.detector == DetectorCategory::ContextWindow
            && a.stage.as_deref() == Some("audit_continuity_reality")
    }));

    let scoped = run_db_audit(&["--db", db_arg, "--backend", "antigravity", "--json"]);
    let scoped = parse_json_stdout(&scoped);
    let contexts: Vec<_> = scoped
        .anomalies
        .iter()
        .filter(|a| a.detector == DetectorCategory::ContextWindow)
        .collect();
    assert_eq!(contexts.len(), 1);
    assert_eq!(contexts[0].stage.as_deref(), Some("writer_draft"));
    let text_out = run_db_audit(&["--db", db_arg]);
    assert_eq!(text_out.status.code(), Some(1));
    let text = String::from_utf8(text_out.stdout).unwrap();
    assert!(text.contains("模型上下文窗口水位异常"), "{text}");

    let profile_json = run_db_audit(&["--db", db_arg, "--turn-inputs", "--turn", "1", "--json"]);
    let profile: nekos_tools::db_audit::TurnInputProfile =
        serde_json::from_slice(&profile_json.stdout).expect("parse turn profile json");
    assert_eq!(profile.stages.len(), 2);
    assert_eq!(profile.stages[0].physical_input_tokens, Some(382_500));
    assert_eq!(profile.stages[0].context_window, Some(450_000));
    assert_eq!(
        profile.stages[0].cache_strategy.as_deref(),
        Some("single_session_only")
    );
    assert_eq!(
        profile.stages[0].prefix_cache_key.as_deref(),
        Some("writer-k1")
    );
    assert_eq!(profile.stages[0].compacted, Some(false));
    assert_eq!(profile.stages[1].physical_input_tokens, Some(432_000));
    assert_eq!(profile.stages[1].context_window, Some(450_000));
    assert_eq!(
        profile.stages[1].cache_strategy.as_deref(),
        Some("explicit_cross_session")
    );
    assert_eq!(
        profile.stages[1].prefix_cache_key.as_deref(),
        Some("review-k1")
    );
    assert_eq!(profile.stages[1].compacted, Some(true));

    let profile_text_out =
        run_db_audit(&["--db", db_arg, "--turn-inputs", "--session", "sess-ctx"]);
    let profile_text = String::from_utf8(profile_text_out.stdout).unwrap();
    assert!(
        profile_text.contains("ctx=382500/450000(85.0%)"),
        "{profile_text}"
    );
    assert!(
        profile_text.contains("cache=single_session_only"),
        "{profile_text}"
    );
    assert!(
        profile_text.contains("ctx=432000/450000(96.0%)"),
        "{profile_text}"
    );
    assert!(
        profile_text.contains("cache=explicit_cross_session, compacted"),
        "{profile_text}"
    );
}

#[test]
fn audits_compaction_estimator_and_alerts_on_drift() {
    let payload_15k = "a".repeat(15_000);
    let payload_10k = "b".repeat(10_000);
    let payload_20k = "c".repeat(20_000);

    // 1. Within-tolerance backend (~0.30 tok/B vs expected 1/3 ≈ 0.333 tok/B) passes cleanly,
    //    while tiny prompts (<20kB), reused stages, history_prewarm, and ephemeral_base_sync are excluded.
    let ok_dir = TempDir::new().expect("tempdir");
    let ok_db = ok_dir.path().join("estimator_ok.sqlite");
    let conn = create_current_db(&ok_db);
    for (idx, tokens) in [(0_i64, 7_250_u64), (1, 7_500), (2, 7_750)] {
        let attempt_id = format!("att-ok-{idx}");
        insert_stage(
            &conn,
            &StageSeed {
                attempt_id: &attempt_id,
                stage_index: 0,
                session_id: "sess-est-ok",
                stage: "writer_draft",
                backend: "openai",
                model: "gpt-test",
                input: Some(&payload_15k),
                output: "ok",
                usage: usage(tokens, 0, 200),
                created_at: 1_700_000_000 + idx * 10,
                cli_version: None,
                instructions_bytes: Some(10_000),
                session_reused: Some(false),
            },
        );
        conn.execute(
            "UPDATE generation_stages SET physical_input_tokens = ?1 WHERE attempt_id = ?2 AND stage_index = 0",
            params![i64::try_from(tokens).unwrap(), attempt_id],
        )
        .expect("set physical_input_tokens");
    }
    // Excluded: tiny prompt (< 20,000 bytes) with extreme ratio 1.5 tok/B.
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-small",
            stage_index: 0,
            session_id: "sess-est-ok",
            stage: "options",
            backend: "openai",
            model: "gpt-test",
            input: Some("small input"),
            output: "ok",
            usage: usage(3_000, 0, 100),
            created_at: 1_700_000_040,
            cli_version: None,
            instructions_bytes: Some(1_989),
            session_reused: Some(false),
        },
    );
    conn.execute(
        "UPDATE generation_stages SET physical_input_tokens = 3000 WHERE attempt_id = 'att-small' AND stage_index = 0",
        [],
    )
    .expect("set small physical_input_tokens");
    // Excluded: reused stage with extreme ratio 0.90 tok/B.
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-reused",
            stage_index: 0,
            session_id: "sess-est-ok",
            stage: "writer_reused",
            backend: "openai",
            model: "gpt-test",
            input: Some(&payload_20k),
            output: "ok",
            usage: usage(27_000, 20_000, 100),
            created_at: 1_700_000_050,
            cli_version: None,
            instructions_bytes: Some(10_000),
            session_reused: Some(true),
        },
    );
    conn.execute(
        "UPDATE generation_stages SET physical_input_tokens = 27000 WHERE attempt_id = 'att-reused' AND stage_index = 0",
        [],
    )
    .expect("set reused physical_input_tokens");
    // Excluded: history_prewarm and ephemeral_base_sync cold starts.
    for (attempt_id, stage_name, ts) in [
        ("att-prewarm", "history_prewarm", 1_700_000_060_i64),
        ("att-sync", "ephemeral_base_sync", 1_700_000_070),
    ] {
        insert_stage(
            &conn,
            &StageSeed {
                attempt_id,
                stage_index: 0,
                session_id: "sess-est-ok",
                stage: stage_name,
                backend: "openai",
                model: "gpt-test",
                input: Some(&payload_20k),
                output: "ok",
                usage: usage(27_000, 0, 50),
                created_at: ts,
                cli_version: None,
                instructions_bytes: Some(10_000),
                session_reused: Some(false),
            },
        );
        conn.execute(
            "UPDATE generation_stages SET physical_input_tokens = 27000, prefix_cache_key = 'k-excl' \
             WHERE attempt_id = ?1 AND stage_index = 0",
            params![attempt_id],
        )
        .expect("set excluded stage physical_input_tokens");
    }
    drop(conn);

    let ok_arg = ok_db.to_str().unwrap();
    let ok_json = run_db_audit(&["--db", ok_arg, "--json"]);
    assert_eq!(ok_json.status.code(), Some(0));
    let ok_report = parse_json_stdout(&ok_json);
    assert!(ok_report.anomalies.is_empty(), "{:?}", ok_report.anomalies);
    assert_eq!(ok_report.compaction_estimator_audit.len(), 1);
    let ok_entry = &ok_report.compaction_estimator_audit[0];
    assert_eq!(ok_entry.backend, "openai");
    assert_eq!(ok_entry.samples, 3);
    assert!((ok_entry.median_tokens_per_byte - 0.30).abs() < 1e-6);
    assert!((ok_entry.expected_tokens_per_byte - (1.0 / 3.0)).abs() < 1e-6);
    assert!((ok_entry.relative_error_percent - 10.0).abs() < 0.01);
    assert!(!ok_entry.drifted);

    let ok_text = String::from_utf8(run_db_audit(&["--db", ok_arg]).stdout).unwrap();
    assert!(ok_text.contains("压缩估算系数审计"), "{ok_text}");
    assert!(ok_text.contains("0.300 tok/B"), "{ok_text}");
    assert!(ok_text.contains("状态=正常"), "{ok_text}");

    // 2. Drifted ratios (high: 0.60 tok/B on openai; low: 0.15 tok/B on gemini) trigger
    //    AnomalyKind::CompactionEstimatorDrift, while <3 samples on deepseek stays non-alerting.
    let drift_dir = TempDir::new().expect("tempdir");
    let drift_db = drift_dir.path().join("estimator_drift.sqlite");
    let conn = create_current_db(&drift_db);
    for idx in 0_i64..3 {
        let attempt_id = format!("att-high-{idx}");
        insert_stage(
            &conn,
            &StageSeed {
                attempt_id: &attempt_id,
                stage_index: 0,
                session_id: "sess-est-drift",
                stage: "writer_draft",
                backend: "openai",
                model: "gpt-test",
                input: Some(&payload_15k),
                output: "ok",
                usage: usage(15_000, 0, 200),
                created_at: 1_700_000_100 + idx * 10,
                cli_version: None,
                instructions_bytes: Some(10_000),
                session_reused: Some(false),
            },
        );
        conn.execute(
            "UPDATE generation_stages SET physical_input_tokens = 15000 WHERE attempt_id = ?1 AND stage_index = 0",
            params![attempt_id],
        )
        .expect("set high physical_input_tokens");
    }
    for idx in 0_i64..3 {
        let attempt_id = format!("att-low-{idx}");
        insert_stage(
            &conn,
            &StageSeed {
                attempt_id: &attempt_id,
                stage_index: 0,
                session_id: "sess-est-drift",
                stage: "planner",
                backend: "gemini",
                model: "gemini-test",
                input: Some(&payload_10k),
                output: "ok",
                usage: usage(3_000, 0, 100),
                created_at: 1_700_000_200 + idx * 10,
                cli_version: None,
                instructions_bytes: Some(10_000),
                session_reused: Some(false),
            },
        );
        conn.execute(
            "UPDATE generation_stages SET physical_input_tokens = 3000 WHERE attempt_id = ?1 AND stage_index = 0",
            params![attempt_id],
        )
        .expect("set low physical_input_tokens");
    }
    for idx in 0_i64..2 {
        let attempt_id = format!("att-few-{idx}");
        insert_stage(
            &conn,
            &StageSeed {
                attempt_id: &attempt_id,
                stage_index: 0,
                session_id: "sess-est-drift",
                stage: "audit",
                backend: "deepseek",
                model: "deepseek-test",
                input: Some(&payload_15k),
                output: "ok",
                usage: usage(20_000, 0, 100),
                created_at: 1_700_000_300 + idx * 10,
                cli_version: None,
                instructions_bytes: Some(10_000),
                session_reused: Some(false),
            },
        );
        conn.execute(
            "UPDATE generation_stages SET physical_input_tokens = 20000 WHERE attempt_id = ?1 AND stage_index = 0",
            params![attempt_id],
        )
        .expect("set deepseek physical_input_tokens");
    }
    drop(conn);

    let drift_arg = drift_db.to_str().unwrap();
    let drift_json = run_db_audit(&["--db", drift_arg, "--json"]);
    assert_eq!(drift_json.status.code(), Some(1));
    let drift_report = parse_json_stdout(&drift_json);
    assert_eq!(drift_report.compaction_estimator_audit.len(), 3);

    let deepseek_audit = drift_report
        .compaction_estimator_audit
        .iter()
        .find(|a| a.backend == "deepseek")
        .expect("deepseek audit");
    assert_eq!(deepseek_audit.samples, 2);
    assert!(!deepseek_audit.drifted);

    let gemini_audit = drift_report
        .compaction_estimator_audit
        .iter()
        .find(|a| a.backend == "gemini")
        .expect("gemini audit");
    assert_eq!(gemini_audit.samples, 3);
    assert!((gemini_audit.median_tokens_per_byte - 0.15).abs() < 1e-6);
    assert!((gemini_audit.relative_error_percent - 55.0).abs() < 0.01);
    assert!(gemini_audit.drifted);

    let openai_audit = drift_report
        .compaction_estimator_audit
        .iter()
        .find(|a| a.backend == "openai")
        .expect("openai audit");
    assert_eq!(openai_audit.samples, 3);
    assert!((openai_audit.median_tokens_per_byte - 0.60).abs() < 1e-6);
    assert!((openai_audit.relative_error_percent - 80.0).abs() < 0.01);
    assert!(openai_audit.drifted);

    let drift_anomalies: Vec<_> = drift_report
        .anomalies
        .iter()
        .filter(|a| a.kind == AnomalyKind::CompactionEstimatorDrift)
        .collect();
    assert_eq!(drift_anomalies.len(), 2, "{:?}", drift_report.anomalies);
    assert!(drift_anomalies.iter().any(|a| a.backend == "openai"));
    assert!(drift_anomalies.iter().any(|a| a.backend == "gemini"));
    assert!(
        drift_anomalies
            .iter()
            .all(|a| a.detector == DetectorCategory::ContextWindow)
    );

    let drift_text_out = run_db_audit(&["--db", drift_arg]);
    assert_eq!(drift_text_out.status.code(), Some(1));
    let drift_text = String::from_utf8(drift_text_out.stdout).unwrap();
    assert!(drift_text.contains("压缩估算系数审计"), "{drift_text}");
    assert!(drift_text.contains("状态=偏差过大"), "{drift_text}");
    assert!(drift_text.contains("状态=样本不足"), "{drift_text}");
    assert!(
        drift_text.contains("[compaction_estimator_drift]"),
        "{drift_text}"
    );
    assert!(drift_text.contains("0.600 tok/B"), "{drift_text}");
    assert!(drift_text.contains("0.150 tok/B"), "{drift_text}");
}

#[test]
fn exempts_error_diagnostic_stages_without_masking_real_zero_usage_models() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("error_stages.sqlite");
    let conn = create_current_db(&db_path);

    // Baseline healthy CLI stage.
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-ok",
            stage_index: 0,
            session_id: "sess-err",
            stage: "repetition",
            backend: "codex-app-server",
            model: "gpt-6.1-sol",
            input: Some("check repetition"),
            output: r#"{"repeat":false}"#,
            usage: usage(2_000, 0, 120),
            created_at: 1_700_000_000,
            cli_version: Some("0.171.0"),
            instructions_bytes: Some(1_000),
            session_reused: Some(false),
        },
    );
    conn.execute(
        "UPDATE generation_stages SET cache_strategy = 'explicit_cross_session' \
         WHERE attempt_id = 'att-ok' AND stage_index = 0",
        [],
    )
    .unwrap();

    // Error diagnostic stages emitted via AttemptTrace::record_stage with Usage::ZERO and default metrics.
    for (idx, stage_name) in [
        (1_i64, "repetition_error"),
        (2, "audit_stable_character_error"),
        (3, "expression_task:tease:error"),
    ] {
        insert_stage(
            &conn,
            &StageSeed {
                attempt_id: "att-err",
                stage_index: idx,
                session_id: "sess-err",
                stage: stage_name,
                backend: "codex-app-server",
                model: "gpt-6.1-sol",
                input: None,
                output: "request timed out: Codex turn (completed=false, usage=false)",
                usage: Usage::ZERO,
                created_at: 1_700_000_010 + idx,
                cli_version: None,
                instructions_bytes: None,
                session_reused: None,
            },
        );
        conn.execute(
            "UPDATE generation_stages SET duration_ms = 0, request_attempts = 0 \
             WHERE attempt_id = 'att-err' AND stage_index = ?1",
            [idx],
        )
        .unwrap();
    }
    drop(conn);

    let db_arg = db_path.to_str().unwrap();
    let clean_out = run_db_audit(&["--db", db_arg, "--json"]);
    assert_eq!(
        clean_out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&clean_out.stdout)
    );
    let clean_report = parse_json_stdout(&clean_out);
    assert!(
        clean_report.anomalies.is_empty(),
        "{:?}",
        clean_report.anomalies
    );
    assert_eq!(clean_report.cli_version_summary.len(), 1);
    assert_eq!(
        clean_report.cli_version_summary[0].status,
        CliVersionRecordStatus::Recorded
    );
    assert_eq!(clean_report.cache_strategy_summary.len(), 1);
    assert_eq!(
        clean_report.cache_strategy_summary[0]
            .cache_strategy
            .as_deref(),
        Some("explicit_cross_session")
    );

    // Real model stage with non-empty output and Usage::ZERO must STILL fail invariant checks,
    // and an error stage with corrupted usage (cached > input) must STILL be caught.
    let conn = Connection::open(&db_path).expect("reopen db");
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-real-zero",
            stage_index: 0,
            session_id: "sess-err",
            stage: "repetition",
            backend: "codex-app-server",
            model: "gpt-6.1-sol",
            input: Some("real model input"),
            output: r#"{"repeat":true}"#,
            usage: Usage::ZERO,
            created_at: 1_700_000_100,
            cli_version: Some("0.171.0"),
            instructions_bytes: Some(1_000),
            session_reused: Some(false),
        },
    );
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-bad-err-usage",
            stage_index: 0,
            session_id: "sess-err",
            stage: "repetition_error",
            backend: "codex-app-server",
            model: "gpt-6.1-sol",
            input: None,
            output: "error with corrupt usage",
            usage: usage(100, 200, 0),
            created_at: 1_700_000_110,
            cli_version: None,
            instructions_bytes: None,
            session_reused: None,
        },
    );
    drop(conn);

    let bad_out = run_db_audit(&["--db", db_arg, "--json"]);
    assert_eq!(bad_out.status.code(), Some(1));
    let bad_report = parse_json_stdout(&bad_out);
    assert_eq!(bad_report.anomalies.len(), 2, "{:?}", bad_report.anomalies);
    assert!(bad_report.anomalies.iter().any(|a| {
        a.kind == AnomalyKind::UsageInvariantViolation
            && a.stage.as_deref() == Some("repetition")
            && a.details["reason"] == "non_empty_output_zero_usage"
    }));
    assert!(bad_report.anomalies.iter().any(|a| {
        a.kind == AnomalyKind::UsageInvariantViolation
            && a.stage.as_deref() == Some("repetition_error")
            && a.details["reason"] == "cached_exceeds_input"
    }));
}

#[test]
fn separates_idle_ttl_cache_misses_from_hot_misses_including_parallel_forks_and_since() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("idle_ttl.sqlite");
    let conn = create_current_db(&db_path);

    let seed_keyed = |attempt_id: &str,
                      stage_index: i64,
                      stage: &str,
                      backend: &str,
                      model: &str,
                      strategy: &str,
                      key: &str,
                      reused: bool,
                      input_tokens: u64,
                      cached_tokens: u64,
                      created_at: i64,
                      duration_ms: i64| {
        insert_stage(
            &conn,
            &StageSeed {
                attempt_id,
                stage_index,
                session_id: "sess-idle",
                stage,
                backend,
                model,
                input: Some("prompt"),
                output: "ok",
                usage: usage(input_tokens, cached_tokens, 100),
                created_at,
                cli_version: Some("1.0.0"),
                instructions_bytes: Some(1_000),
                session_reused: Some(reused),
            },
        );
        conn.execute(
            "UPDATE generation_stages SET cache_strategy = ?1, prefix_cache_key = ?2, \
             compacted = 0, duration_ms = ?3 WHERE attempt_id = ?4 AND stage_index = ?5",
            params![strategy, key, duration_ms, attempt_id, stage_index],
        )
        .unwrap();
    };

    // Antigravity (TTL = 240s): initial warm call at t=1758, idle miss at t=2000 (gap 240s >= 240s).
    seed_keyed(
        "ag-1",
        0,
        "options_generation",
        "antigravity",
        "gemini-4-hydrogen-low",
        "single_session_only",
        "key-ag",
        false,
        20_000,
        0,
        1_758,
        2_000,
    );
    seed_keyed(
        "ag-2",
        0,
        "options_generation",
        "antigravity",
        "gemini-4-hydrogen-low",
        "single_session_only",
        "key-ag",
        true,
        21_000,
        0,
        2_000,
        2_000,
    );

    // Codex (TTL = 3600s): base sync at t=1000, then TWO concurrent parallel forks at t=5005 & t=5006
    // (duration 5s each -> both started ~5000, gap ~4000s >= 3600s). Both must be idle-TTL misses.
    seed_keyed(
        "cx-sync",
        0,
        "ephemeral_base_sync",
        "codex-app-server",
        "gpt-6.2-sol",
        "explicit_cross_session",
        "key-cx-base",
        false,
        40_000,
        0,
        1_000,
        2_000,
    );
    seed_keyed(
        "cx-idle",
        1,
        "audit_provenance_authority",
        "codex-app-server",
        "gpt-6.2-sol",
        "explicit_cross_session",
        "key-cx-base",
        true,
        42_000,
        0,
        5_005,
        5_000,
    );
    seed_keyed(
        "cx-idle",
        2,
        "audit_interaction_continuity",
        "codex-app-server",
        "gpt-6.2-sol",
        "explicit_cross_session",
        "key-cx-base",
        true,
        42_000,
        0,
        5_006,
        5_000,
    );

    // Hot miss on Codex at t=5040 (duration 2s -> started 5038, 32s after cx-idle#2 finished < 3600s).
    seed_keyed(
        "cx-hot",
        0,
        "audit_provenance_authority",
        "codex-app-server",
        "gpt-6.2-sol",
        "explicit_cross_session",
        "key-cx-base",
        true,
        42_500,
        0,
        5_040,
        2_000,
    );
    drop(conn);

    let db_arg = db_path.to_str().unwrap();

    // Test with `--since 2000` so the initial warm calls at t=1000 are before `--since`.
    let json_out = run_db_audit(&["--db", db_arg, "--since", "2000", "--json"]);
    assert_eq!(json_out.status.code(), Some(1));
    let report = parse_json_stdout(&json_out);

    // Only the single hot miss at t=5040 should be reported as CacheMissOnReuse.
    let misses: Vec<_> = report
        .anomalies
        .iter()
        .filter(|a| a.kind == AnomalyKind::CacheMissOnReuse)
        .collect();
    assert_eq!(misses.len(), 1, "{:?}", report.anomalies);
    assert_eq!(misses[0].attempt_id.as_deref(), Some("cx-hot"));
    assert_eq!(misses[0].details["idle_secs"], 32);
    assert_eq!(misses[0].details["idle_ttl_secs"], 3_600);
    assert_eq!(misses[0].details["previous_attempt_id"], "cx-idle");
    assert!(misses[0].message.contains("空闲间隔 32s < 后端 TTL 3600s"));

    // Expected idle-TTL misses are counted in cache_strategy_summary.
    let ag_summary = report
        .cache_strategy_summary
        .iter()
        .find(|s| s.backend == "antigravity")
        .expect("antigravity summary");
    assert_eq!(ag_summary.idle_ttl_miss_count, 1);

    let cx_summary = report
        .cache_strategy_summary
        .iter()
        .find(|s| s.backend == "codex-app-server")
        .expect("codex summary");
    assert_eq!(cx_summary.idle_ttl_miss_count, 2);

    // The first fork finished before the cutoff but after the second fork started.
    // The second fork's last eligible activity is still the sync at t=1000.
    let overlap = parse_json_stdout(&run_db_audit(&[
        "--db", db_arg, "--since", "5006", "--json",
    ]));
    let misses: Vec<_> = overlap
        .anomalies
        .iter()
        .filter(|a| a.kind == AnomalyKind::CacheMissOnReuse)
        .collect();
    assert_eq!(misses.len(), 1);
    assert_eq!(misses[0].attempt_id.as_deref(), Some("cx-hot"));
    assert_eq!(overlap.cache_strategy_summary[0].idle_ttl_miss_count, 1);

    let text_out = run_db_audit(&["--db", db_arg, "--since", "2000"]);
    let text = String::from_utf8(text_out.stdout).expect("utf8");
    assert!(text.contains("空闲超时未命中=1"), "{text}");
    assert!(text.contains("空闲超时未命中=2"), "{text}");
    assert!(text.contains("空闲间隔 32s < 后端 TTL 3600s"), "{text}");
}

#[test]
fn detects_shared_base_cache_lag_and_partial_cache_collapse_without_small_prompt_noise() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("partial_collapse.sqlite");
    let conn = create_current_db(&db_path);

    let seed = |attempt_id: &str,
                stage_index: i64,
                stage: &str,
                backend: &str,
                strategy: &str,
                key: &str,
                reused: bool,
                compacted: bool,
                input_tokens: u64,
                cached_tokens: u64,
                created_at: i64| {
        insert_stage(
            &conn,
            &StageSeed {
                attempt_id,
                stage_index,
                session_id: "sess-lag",
                stage,
                backend,
                model: "gpt-6.2-sol",
                input: Some("payload"),
                output: "ok",
                usage: usage(input_tokens, cached_tokens, 100),
                created_at,
                cli_version: Some("0.171.0"),
                instructions_bytes: Some(1_000),
                session_reused: Some(reused),
            },
        );
        conn.execute(
            "UPDATE generation_stages SET cache_strategy = ?1, prefix_cache_key = ?2, \
             compacted = ?3, duration_ms = 1000 WHERE attempt_id = ?4 AND stage_index = ?5",
            params![
                strategy,
                key,
                i64::from(compacted),
                attempt_id,
                stage_index
            ],
        )
        .unwrap();
    };

    // 1. Healthy shared base (normal ~320 token rounding) -> NO anomaly.
    seed(
        "ok-sync",
        0,
        "ephemeral_base_sync",
        "codex-app-server",
        "explicit_cross_session",
        "base-ok",
        false,
        false,
        40_000,
        0,
        1_000,
    );
    seed(
        "ok-fork",
        1,
        "audit_provenance_authority",
        "codex-app-server",
        "explicit_cross_session",
        "base-ok",
        true,
        false,
        42_000,
        39_680,
        1_020,
    );

    // 2. Frozen shared base across 3 advancing syncs (50k -> 55k -> 60k) while the last two forks freeze at 27,520.
    //    Should emit ONE aggregated SharedBaseCacheLag (frozen=true), and NOT duplicate CacheRatioDrop.
    seed(
        "frz-sync-1",
        0,
        "ephemeral_base_sync",
        "codex-app-server",
        "explicit_cross_session",
        "base-frozen",
        false,
        false,
        50_000,
        0,
        2_000,
    );
    seed(
        "frz-fork-1",
        1,
        "audit_provenance_authority",
        "codex-app-server",
        "explicit_cross_session",
        "base-frozen",
        true,
        false,
        52_000,
        20_000,
        2_030,
    );
    seed(
        "frz-sync-2",
        0,
        "ephemeral_base_sync",
        "codex-app-server",
        "explicit_cross_session",
        "base-frozen",
        true,
        false,
        55_000,
        49_920,
        2_060,
    );
    seed(
        "frz-fork-2",
        1,
        "audit_interaction_continuity",
        "codex-app-server",
        "explicit_cross_session",
        "base-frozen",
        true,
        false,
        57_000,
        27_520,
        2_090,
    );
    seed(
        "frz-sync-3",
        0,
        "ephemeral_base_sync",
        "codex-app-server",
        "explicit_cross_session",
        "base-frozen",
        true,
        false,
        60_000,
        54_912,
        2_120,
    );
    seed(
        "frz-fork-3",
        1,
        "audit_provenance_authority",
        "codex-app-server",
        "explicit_cross_session",
        "base-frozen",
        true,
        false,
        62_000,
        27_520,
        2_150,
    );
    // After an idle TTL gap (>=3600s), partial cache on a fork is NOT flagged as lag.
    seed(
        "frz-after-ttl",
        1,
        "audit_provenance_authority",
        "codex-app-server",
        "explicit_cross_session",
        "base-frozen",
        true,
        false,
        62_500,
        27_520,
        6_000,
    );

    // 3. Linear Codex lane WS partial drop: 96.5% (35072/36354) -> 78.8% (29312/37221).
    seed(
        "lin-1",
        0,
        "drama_interaction",
        "codex-app-server",
        "explicit_cross_session",
        "key-linear",
        true,
        false,
        36_354,
        35_072,
        3_000,
    );
    // The same stage is absent for more than the TTL, but the prefix stays hot.
    seed(
        "lin-prewarm",
        0,
        "prewarm",
        "codex-app-server",
        "explicit_cross_session",
        "key-linear",
        true,
        false,
        36_400,
        35_072,
        6_590,
    );
    seed(
        "lin-2",
        0,
        "drama_interaction",
        "codex-app-server",
        "explicit_cross_session",
        "key-linear",
        true,
        false,
        37_221,
        29_312,
        6_661,
    );

    // 4. Small prompt normal growth (small_snapshot_task: cached increases 4500 -> 4864 while
    //    a large new turn shifts ratio from 90% to 69.5%) -> MUST NOT alert.
    seed(
        "small-1",
        0,
        "small_snapshot_task",
        "codex-app-server",
        "explicit_cross_session",
        "key-small",
        true,
        false,
        5_000,
        4_500,
        4_000,
    );
    seed(
        "small-2",
        0,
        "small_snapshot_task",
        "codex-app-server",
        "explicit_cross_session",
        "key-small",
        true,
        false,
        7_000,
        4_864,
        4_050,
    );

    // 5. Intervening cold prewarm on same key resets baseline -> MUST NOT alert.
    seed(
        "wr-1",
        0,
        "writer_draft",
        "antigravity",
        "single_session_only",
        "key-writer",
        true,
        false,
        59_000,
        56_000,
        5_000,
    );
    seed(
        "wr-prewarm",
        0,
        "history_prewarm",
        "antigravity",
        "single_session_only",
        "key-writer",
        false,
        false,
        58_500,
        25_000,
        5_020,
    );
    seed(
        "wr-2",
        0,
        "writer_draft",
        "antigravity",
        "single_session_only",
        "key-writer",
        true,
        false,
        59_200,
        46_000,
        5_060,
    );
    drop(conn);

    let db_arg = db_path.to_str().unwrap();
    let json_out = run_db_audit(&["--db", db_arg, "--json"]);
    assert_eq!(json_out.status.code(), Some(1));
    let report = parse_json_stdout(&json_out);

    let lags: Vec<_> = report
        .anomalies
        .iter()
        .filter(|a| a.kind == AnomalyKind::SharedBaseCacheLag)
        .collect();
    assert_eq!(lags.len(), 1, "{:?}", report.anomalies);
    assert_eq!(lags[0].scope_key.as_deref(), Some("base-frozen"));
    assert_eq!(lags[0].details["lagging_stage_count"], 3);
    assert_eq!(lags[0].details["frozen"], true);
    assert_eq!(lags[0].details["frozen_cached_tokens"], 27_520);
    assert_eq!(lags[0].details["max_deficit_tokens"], 32_480);
    assert_eq!(lags[0].details["max_deficit_ratio"], 0.6);

    let drops: Vec<_> = report
        .anomalies
        .iter()
        .filter(|a| a.kind == AnomalyKind::CacheRatioDrop)
        .collect();
    assert_eq!(drops.len(), 1, "{:?}", report.anomalies);
    assert_eq!(drops[0].attempt_id.as_deref(), Some("lin-2"));
    assert_eq!(drops[0].details["reason"], "partial_prefix_eviction");
    assert_eq!(drops[0].details["cached_token_drop"], 5_760);
    assert_eq!(drops[0].details["idle_secs"], 70);

    // Ensure `--since` still sees the preceding `ephemeral_base_sync` (frz-sync-3 at t=2120) for a
    // lagging fork right after `--since` (frz-fork-3 at t=2150).
    let since_out = run_db_audit(&["--db", db_arg, "--since", "2140", "--json"]);
    assert_eq!(since_out.status.code(), Some(1));
    let since_report = parse_json_stdout(&since_out);
    let since_lags: Vec<_> = since_report
        .anomalies
        .iter()
        .filter(|a| a.kind == AnomalyKind::SharedBaseCacheLag)
        .collect();
    assert_eq!(since_lags.len(), 1, "{:?}", since_report.anomalies);
    assert_eq!(since_lags[0].attempt_id.as_deref(), Some("frz-fork-3"));
    assert_eq!(since_lags[0].details["latest_sync_input_tokens"], 60_000);
    assert_eq!(since_lags[0].details["max_deficit_tokens"], 32_480);

    let text_out = run_db_audit(&["--db", db_arg]);
    let text = String::from_utf8(text_out.stdout).expect("utf8");
    assert!(text.contains("[shared_base_cache_lag]"), "{text}");
    assert!(text.contains("滞后/冻结"), "{text}");
    assert!(text.contains("复用会话缓存部分坍塌"), "{text}");
}

#[test]
fn exempts_history_prewarm_incomplete_attempts_idle_gaps_physical_bloat_and_post_ttl_base_cascade() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("false_positives.sqlite");
    let conn = create_current_db(&db_path);

    // 1. Consecutive `history_prewarm` cold starts on Antigravity are intentional cold-seeds.
    for i in 0..4 {
        insert_stage(
            &conn,
            &StageSeed {
                attempt_id: &format!("hp-{i}"),
                stage_index: 0,
                session_id: "sess-fp",
                stage: "history_prewarm",
                backend: "antigravity",
                model: "gemini-4-neon-low",
                input: Some("ack"),
                output: "ok",
                usage: usage(65_000, 0, 50),
                created_at: 1_000 + i * 30,
                cli_version: Some("1.5.16"),
                instructions_bytes: Some(220_000),
                session_reused: Some(false),
            },
        );
    }

    // 2. Non-completed (`running` / `cancelled`) cold starts and cross-TTL cold starts do not form
    //    `session_cold_start_churn`, whereas 3 completed in-TTL cold starts still do.
    for (attempt_id, status, ts) in [
        ("drama-run", "running", 1_000),
        ("drama-cancel", "cancelled", 1_010),
        ("drama-ok", "completed", 1_020),
    ] {
        insert_stage(
            &conn,
            &StageSeed {
                attempt_id,
                stage_index: 0,
                session_id: "sess-fp",
                stage: "drama_events",
                backend: "codex-app-server",
                model: "gpt-6.2-sol",
                input: Some("payload"),
                output: "ok",
                usage: usage(30_000, 0, 100),
                created_at: ts,
                cli_version: Some("0.171.0"),
                instructions_bytes: Some(80_000),
                session_reused: Some(false),
            },
        );
        conn.execute(
            "UPDATE generation_attempts SET status = ?1 WHERE id = ?2",
            params![status, attempt_id],
        )
        .unwrap();
    }
    for (idx, ts) in [1_000, 5_000, 9_000].into_iter().enumerate() {
        insert_stage(
            &conn,
            &StageSeed {
                attempt_id: &format!("ttl-gap-{idx}"),
                stage_index: 0,
                session_id: "sess-fp",
                stage: "drama_persona",
                backend: "codex-app-server",
                model: "gpt-6.2-sol",
                input: Some("payload"),
                output: "ok",
                usage: usage(30_000, 0, 100),
                created_at: ts,
                cli_version: Some("0.171.0"),
                instructions_bytes: Some(80_000),
                session_reused: Some(false),
            },
        );
    }

    // 3. Multi-chunk cold bootstrap: cumulative `usage.input_tokens` (193,769) exceeds threshold
    //    122,240, but single-step `physical_input_tokens` (68,116) is normal -> NOT PromptBloat.
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "chunked-ok",
            stage_index: 0,
            session_id: "sess-fp",
            stage: "history_prewarm",
            backend: "antigravity",
            model: "gemini-4-neon-low",
            input: Some(&"x".repeat(200)),
            output: "ok",
            usage: usage(193_769, 123_605, 100),
            created_at: 2_000,
            cli_version: Some("1.5.16"),
            instructions_bytes: Some(100_000),
            session_reused: Some(false),
        },
    );
    conn.execute(
        "UPDATE generation_stages SET physical_input_tokens = 68116 WHERE attempt_id = 'chunked-ok'",
        [],
    )
    .unwrap();

    // Real physical bloat (150,000 > 122,240) must still trigger PromptBloat.
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "phys-bloat",
            stage_index: 0,
            session_id: "sess-fp",
            stage: "writer_draft",
            backend: "antigravity",
            model: "gemini-4-neon-low",
            input: Some(&"x".repeat(200)),
            output: "ok",
            usage: usage(150_000, 0, 100),
            created_at: 2_050,
            cli_version: Some("1.5.16"),
            instructions_bytes: Some(100_000),
            session_reused: Some(false),
        },
    );
    conn.execute(
        "UPDATE generation_stages SET physical_input_tokens = 150000 WHERE attempt_id = 'phys-bloat'",
        [],
    )
    .unwrap();

    // 4. Shared-base post-TTL cascade: after a >3600s pause since the last `ephemeral_base_sync`,
    //    fork 1 misses (idle-TTL), fork 2 and the turn-end `ephemeral_base_sync` hit instructions-only
    //    (27,520) — none of those may emit SharedBaseCacheLag or CacheRatioDrop. Once the new sync
    //    completes, a subsequent hot lagging fork MUST still be detected.
    let seed_base = |attempt_id: &str,
                     stage_index: i64,
                     stage: &str,
                     reused: bool,
                     input_tokens: u64,
                     cached_tokens: u64,
                     created_at: i64| {
        insert_stage(
            &conn,
            &StageSeed {
                attempt_id,
                stage_index,
                session_id: "sess-fp",
                stage,
                backend: "codex-app-server",
                model: "gpt-6.2-sol",
                input: Some("payload"),
                output: "ok",
                usage: usage(input_tokens, cached_tokens, 100),
                created_at,
                cli_version: Some("0.171.0"),
                instructions_bytes: Some(86_000),
                session_reused: Some(reused),
            },
        );
        conn.execute(
            "UPDATE generation_stages SET cache_strategy = 'explicit_cross_session', \
             prefix_cache_key = 'base-post-ttl', compacted = 0, duration_ms = 1000 \
             WHERE attempt_id = ?1 AND stage_index = ?2",
            params![attempt_id, stage_index],
        )
        .unwrap();
    };
    seed_base("sb-sync-1", 0, "ephemeral_base_sync", false, 70_000, 0, 1_000);
    seed_base("sb-sync-2", 0, "ephemeral_base_sync", true, 71_000, 69_760, 1_060);
    seed_base("sb-ver-1", 1, "verification", true, 72_000, 69_760, 1_080);
    // 17h idle pause -> first fork misses, second fork + base sync hit instructions only (27,520).
    seed_base("sb-after-1", 1, "audit_provenance_authority", true, 73_000, 0, 63_600);
    seed_base("sb-after-2", 2, "verification", true, 73_000, 27_520, 63_615);
    seed_base("sb-sync-3", 0, "ephemeral_base_sync", true, 71_500, 27_520, 63_620);
    // Hot fork 30s after `sb-sync-3` still stuck at 27,520 -> MUST emit SharedBaseCacheLag.
    seed_base("sb-hot-lag", 1, "verification", true, 73_500, 27_520, 63_650);
    drop(conn);

    let db_arg = db_path.to_str().unwrap();
    let full_out = run_db_audit(&["--db", db_arg, "--json"]);
    assert_eq!(full_out.status.code(), Some(1));
    let full = parse_json_stdout(&full_out);

    assert!(
        !full
            .anomalies
            .iter()
            .any(|a| a.kind == AnomalyKind::SessionColdStartChurn),
        "unexpected cold-start churn: {:?}",
        full.anomalies
    );
    let bloats: Vec<_> = full
        .anomalies
        .iter()
        .filter(|a| a.kind == AnomalyKind::PromptBloat)
        .collect();
    assert_eq!(bloats.len(), 1, "{:?}", full.anomalies);
    assert_eq!(bloats[0].attempt_id.as_deref(), Some("phys-bloat"));

    assert!(
        !full
            .anomalies
            .iter()
            .any(|a| a.kind == AnomalyKind::CacheRatioDrop),
        "unexpected post-TTL cache ratio drop: {:?}",
        full.anomalies
    );
    let lags: Vec<_> = full
        .anomalies
        .iter()
        .filter(|a| a.kind == AnomalyKind::SharedBaseCacheLag)
        .collect();
    assert_eq!(lags.len(), 1, "{:?}", full.anomalies);
    assert_eq!(lags[0].attempt_id.as_deref(), Some("sb-hot-lag"));
    assert_eq!(lags[0].details["idle_secs"], 29);

    // Same post-TTL exemption must hold when `--since` starts after `sb-sync-2` (at 63_600).
    let since_out = run_db_audit(&["--db", db_arg, "--since", "63600", "--json"]);
    assert_eq!(since_out.status.code(), Some(1));
    let since_report = parse_json_stdout(&since_out);
    assert!(
        !since_report
            .anomalies
            .iter()
            .any(|a| a.kind == AnomalyKind::CacheRatioDrop),
        "{:?}",
        since_report.anomalies
    );
    let since_lags: Vec<_> = since_report
        .anomalies
        .iter()
        .filter(|a| a.kind == AnomalyKind::SharedBaseCacheLag)
        .collect();
    assert_eq!(since_lags.len(), 1, "{:?}", since_report.anomalies);
    assert_eq!(since_lags[0].attempt_id.as_deref(), Some("sb-hot-lag"));
}

#[test]
fn empty_setup_resets_do_not_trigger_cold_start_churn_while_non_empty_churn_still_alerts() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("empty_setup_churn.sqlite3");
    let conn = create_current_db(&db_path);

    let empty_out = r#"{"candidates":[]}"#;
    let non_empty_out =
        r#"{"candidates":[{"detail":"枫约回店后拿茶叶给草莓闻香","earliest_time":null,"evidence":{"turn":1}}]}"#;
    let cold_usage = Usage {
        input_tokens: 26_000,
        cached_input_tokens: 0,
        cache_write_input_tokens: 0,
        output_tokens: 900,
        visible_output_tokens: 120,
        reasoning_tokens: 780,
        total_tokens: 26_900,
    };

    // Session 1: 4 consecutive cold starts on `drama_setups` after empty outputs -> intentional reset, no churn.
    for (idx, (attempt, out)) in [
        ("ok-1", empty_out),
        ("ok-2", empty_out),
        ("ok-3", empty_out),
        ("ok-4", non_empty_out),
    ]
    .into_iter()
    .enumerate()
    {
        let created_at = 1_000 + i64::try_from(idx).unwrap() * 30;
        insert_stage(
            &conn,
            &StageSeed {
                attempt_id: attempt,
                stage_index: 0,
                session_id: "s-empty-ok",
                stage: "drama_setups",
                backend: "antigravity",
                model: "gemini-4-hydrogen-low",
                input: Some("{}"),
                output: out,
                usage: cold_usage.clone(),
                created_at,
                cli_version: Some("1.5.0"),
                instructions_bytes: Some(90_000),
                session_reused: Some(false),
            },
        );
    }

    // Session 2: 3 consecutive cold starts on `drama_setups` after non-empty outputs -> unexplained churn, MUST alert.
    for (idx, attempt) in ["bad-1", "bad-2", "bad-3"].into_iter().enumerate() {
        let created_at = 2_000 + i64::try_from(idx).unwrap() * 30;
        insert_stage(
            &conn,
            &StageSeed {
                attempt_id: attempt,
                stage_index: 0,
                session_id: "s-nonempty-churn",
                stage: "drama_setups",
                backend: "antigravity",
                model: "gemini-4-hydrogen-low",
                input: Some("{}"),
                output: non_empty_out,
                usage: cold_usage.clone(),
                created_at,
                cli_version: Some("1.5.0"),
                instructions_bytes: Some(90_000),
                session_reused: Some(false),
            },
        );
    }
    drop(conn);

    let out = run_db_audit(&["--db", db_path.to_str().unwrap(), "--json"]);
    assert_eq!(out.status.code(), Some(1));
    let report = parse_json_stdout(&out);
    let churns: Vec<_> = report
        .anomalies
        .iter()
        .filter(|a| a.kind == AnomalyKind::SessionColdStartChurn)
        .collect();
    assert_eq!(churns.len(), 1, "{:?}", report.anomalies);
    assert_eq!(churns[0].session_id.as_deref(), Some("s-nonempty-churn"));
    assert_eq!(churns[0].attempt_id.as_deref(), Some("bad-3"));
}

#[test]
fn rejects_corrupt_negative_integers_invalid_booleans_and_unknown_cache_strategy() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("corrupt.sqlite3");
    let conn = create_current_db(&db_path);
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-corrupt",
            stage_index: 0,
            session_id: "s-corrupt",
            stage: "writer_draft",
            backend: "codex-app-server",
            model: "gpt-test",
            input: Some("dynamic input"),
            output: "ok",
            usage: usage(1_000, 0, 100),
            created_at: 1_700_000_000,
            cli_version: Some("1.0.0"),
            instructions_bytes: Some(500),
            session_reused: Some(false),
        },
    );
    conn.execute(
        "INSERT INTO turns (id, session_id, request_id, turn_sequence, user_input, end_time, usage_json)
         VALUES ('t-corrupt', 's-corrupt', 'req-att-corrupt', 1, 'hi', '2026-11-19T00:01:00Z', '[]')",
        [],
    )
    .unwrap();
    conn.execute(
        "UPDATE generation_attempts SET linked_turn_id = 't-corrupt' WHERE id = 'att-corrupt'",
        [],
    )
    .unwrap();
    conn.execute(
        "UPDATE generation_stages
         SET physical_input_tokens = 1000, context_window = 200000,
             cache_strategy = 'explicit_cross_session', compacted = 0
         WHERE attempt_id = 'att-corrupt' AND stage_index = 0",
        [],
    )
    .unwrap();

    let db_arg = db_path.to_str().unwrap();
    let clean = run_db_audit(&["--db", db_arg, "--json"]);
    assert_eq!(
        clean.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&clean.stderr)
    );

    // 1. Corrupt integers and invalid booleans must fail explicitly in both audit and --turn-inputs.
    for (column, bad_sql, check_turn_inputs) in [
        ("instructions_bytes", "-1", false),
        ("physical_input_tokens", "-5", true),
        ("context_window", "-10", true),
        ("duration_ms", "-1", true),
        ("session_reused", "2", false),
        ("session_reused", "-1", false),
        ("compacted", "2", true),
        ("compacted", "-1", true),
        ("cache_strategy", "'unknown_strategy'", true),
        ("cache_strategy", "'implicit_cross_session'", true),
    ] {
        conn.execute(
            &format!(
                "UPDATE generation_stages SET {column} = {bad_sql}
                 WHERE attempt_id = 'att-corrupt' AND stage_index = 0"
            ),
            [],
        )
        .unwrap();

        let out = run_db_audit(&["--db", db_arg, "--json"]);
        assert_eq!(
            out.status.code(),
            Some(2),
            "expected exit 2 for {column}={bad_sql}, stdout={}, stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains(column) && stderr.contains("att-corrupt#0"),
            "missing context for {column}={bad_sql}: {stderr}"
        );

        if check_turn_inputs {
            let turn_out = run_db_audit(&["--db", db_arg, "--turn-inputs", "--json"]);
            assert_eq!(
                turn_out.status.code(),
                Some(2),
                "expected --turn-inputs exit 2 for {column}={bad_sql}, stderr={}",
                String::from_utf8_lossy(&turn_out.stderr)
            );
            let turn_stderr = String::from_utf8_lossy(&turn_out.stderr);
            assert!(
                turn_stderr.contains(column) && turn_stderr.contains("att-corrupt#0"),
                "missing --turn-inputs context for {column}={bad_sql}: {turn_stderr}"
            );
        }

        // Restore valid row before next mutation.
        conn.execute(
            "UPDATE generation_stages
             SET instructions_bytes = 500, physical_input_tokens = 1000,
                 context_window = 200000, duration_ms = 100, session_reused = 0,
                 compacted = 0, cache_strategy = 'explicit_cross_session'
             WHERE attempt_id = 'att-corrupt' AND stage_index = 0",
            [],
        )
        .unwrap();
    }

    // 2. Pre-migration v14 databases still allow auditing legacy `implicit_cross_session` read-only,
    //    while unknown strategies remain rejected.
    conn.pragma_update(None, "user_version", 14).unwrap();
    conn.execute(
        "UPDATE generation_stages SET cache_strategy = 'implicit_cross_session'
         WHERE attempt_id = 'att-corrupt' AND stage_index = 0",
        [],
    )
    .unwrap();
    let legacy_ok = run_db_audit(&["--db", db_arg, "--json"]);
    assert_eq!(
        legacy_ok.status.code(),
        Some(0),
        "v14 implicit_cross_session should remain auditable read-only, stderr={}",
        String::from_utf8_lossy(&legacy_ok.stderr)
    );
    let legacy_turn_ok = run_db_audit(&["--db", db_arg, "--turn-inputs", "--json"]);
    assert_eq!(
        legacy_turn_ok.status.code(),
        Some(0),
        "v14 --turn-inputs implicit_cross_session should remain auditable, stderr={}",
        String::from_utf8_lossy(&legacy_turn_ok.stderr)
    );

    conn.execute(
        "UPDATE generation_stages SET cache_strategy = 'completely_invalid'
         WHERE attempt_id = 'att-corrupt' AND stage_index = 0",
        [],
    )
    .unwrap();
    let legacy_bad = run_db_audit(&["--db", db_arg, "--json"]);
    assert_eq!(legacy_bad.status.code(), Some(2));
}

#[test]
fn adv_image_with_reference_skips_text_byte_bloat_and_drift_while_text_only_remains_audited() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("adv-image-ref.sqlite");
    let conn = create_current_db(&db_path);

    // Baseline text-only adv_image on older CLI version.
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-img-base",
            stage_index: 0,
            session_id: "sess-img",
            stage: "adv_image",
            backend: "codex-app-server",
            model: "gpt-image",
            input: Some("paint prompt text"),
            output: r#"{"asset":"id-1","reference":null}"#,
            usage: usage(400, 0, 50),
            created_at: 1_700_000_000,
            cli_version: Some("0.171.0"),
            instructions_bytes: Some(0),
            session_reused: Some(false),
        },
    );
    // Reference-attached adv_image on newer CLI version: vision tokens exceed text-only threshold,
    // but must trigger neither PromptBloat nor VersionBaselineDrift.
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-img-ref",
            stage_index: 0,
            session_id: "sess-img",
            stage: "adv_image",
            backend: "codex-app-server",
            model: "gpt-image",
            input: Some("paint prompt text"),
            output: r#"{"asset":"id-2","reference":"living-morning"}"#,
            usage: usage(6_000, 0, 50),
            created_at: 1_700_000_010,
            cli_version: Some("0.172.0"),
            instructions_bytes: Some(0),
            session_reused: Some(false),
        },
    );
    // Text-only adv_image with bloated tokens must still be detected.
    insert_stage(
        &conn,
        &StageSeed {
            attempt_id: "att-img-bloat",
            stage_index: 0,
            session_id: "sess-img",
            stage: "adv_image",
            backend: "codex-app-server",
            model: "gpt-image",
            input: Some("paint prompt text"),
            output: r#"{"asset":"id-3","reference":null}"#,
            usage: usage(6_000, 0, 50),
            created_at: 1_700_000_020,
            cli_version: Some("0.171.0"),
            instructions_bytes: Some(0),
            session_reused: Some(false),
        },
    );
    drop(conn);

    let db_arg = db_path.to_str().unwrap();
    let json_out = run_db_audit(&["--db", db_arg, "--json"]);
    assert_eq!(json_out.status.code(), Some(1));
    let report = parse_json_stdout(&json_out);

    let bloat: Vec<_> = report
        .anomalies
        .iter()
        .filter(|a| a.kind == AnomalyKind::PromptBloat)
        .collect();
    assert_eq!(bloat.len(), 1, "anomalies={:?}", report.anomalies);
    assert_eq!(bloat[0].attempt_id.as_deref(), Some("att-img-bloat"));
    assert!(
        !report
            .anomalies
            .iter()
            .any(|a| a.kind == AnomalyKind::VersionBaselineDrift),
        "unexpected drift anomalies={:?}",
        report.anomalies
    );
}

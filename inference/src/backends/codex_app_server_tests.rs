use super::{CodexTransport, Registration, bounded, route_replies};
use tokio::sync::{mpsc, oneshot};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::sync::broadcast;

use super::{Command, PreparedEnvironment, Result, configure_app_server};

fn app_server_command(binary: &PreparedEnvironment) -> Result<Command> {
    let mut command = binary.command()?;
    configure_app_server(&mut command);
    Ok(command)
}

#[test]
fn only_pre_input_missing_thread_errors_allow_rebuild() {
    let error = json!({"code":-32600,"message":"no rollout found for thread id base"});
    for (method, id, missing) in [
        ("thread/fork", "base", true),
        ("thread/resume", "base", true),
        ("thread/fork", "other", false),
        ("turn/start", "base", false),
    ] {
        assert_eq!(
            matches!(
                super::rpc_error(method, Some(id), &error),
                crate::Error::CodexThreadMissing(_)
            ),
            missing
        );
    }
    assert!(matches!(
        super::rpc_error(
            "thread/fork",
            Some("base"),
            &json!({"code":-32600,"message":"unrelated file not found"})
        ),
        crate::Error::AppServer(_)
    ));
}

#[tokio::test]
async fn cancelling_a_partial_frame_preserves_the_next_rpc() {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt};
    let (pipe, mut peer) = tokio::io::duplex(8);
    let writer = super::frame_writer(pipe);
    tokio::time::timeout(Duration::from_secs(2), async {
        let first = json!({"id": 1, "payload": "a".repeat(128)});
        let mut byte = [0];
        tokio::select! {
            result = super::write_json(&writer, &first) => panic!("unexpected {result:?}"),
            result = peer.read_exact(&mut byte) => { result.unwrap(); }
        }
        let second = json!({"id": 2});
        let read = async {
            let mut lines = tokio::io::BufReader::new(peer).lines();
            let tail = lines.next_line().await.unwrap().unwrap();
            let line = format!("{}{tail}", char::from(byte[0]));
            assert_eq!(serde_json::from_str::<Value>(&line).unwrap(), first);
            assert_eq!(
                serde_json::from_str::<Value>(&lines.next_line().await.unwrap().unwrap())
                    .unwrap(),
                second
            );
        };
        let (sent, ()) = tokio::join!(super::write_json(&writer, &second), read);
        sent.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn connection_routes_reversed_replies_and_releases_waiters_at_eof() {
    use tokio::io::AsyncWriteExt;
    let (stdout, mut peer) = tokio::io::duplex(256);
    let (tx, commands) = mpsc::unbounded_channel();
    let (frames, _stdin) = mpsc::channel(1);
    let (events, _) = broadcast::channel(8);
    let reader = tokio::spawn(route_replies(
        stdout,
        commands,
        frames,
        events,
        tokio_util::task::TaskTracker::new(),
    ));
    #[allow(
        clippy::async_yields_async,
        reason = "register returns the oneshot receiver once registration is acknowledged"
    )]
    let register = |id| {
        let tx = tx.clone();
        async move {
            let (reply, receiver) = oneshot::channel();
            let (ack, ready) = oneshot::channel();
            tx.send(Registration::Register(id, reply, ack)).unwrap();
            ready.await.unwrap();
            receiver
        }
    };
    let mut first = register(1).await;
    let second = register(2).await;
    peer.write_all(b"{\"id\":2,\"result\":\"second\"}\n")
        .await
        .unwrap();
    assert_eq!(second.await.unwrap()["result"], "second");
    assert!(matches!(
        first.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));
    tx.send(Registration::Cancel(1)).unwrap();
    let third = register(3).await;
    assert!(first.await.is_err());
    peer.write_all(b"{\"id\":1,\"result\":\"late\"}\n")
        .await
        .unwrap();
    drop(peer);
    assert!(third.await.is_err());
    reader.await.unwrap();
}

#[tokio::test]
async fn pending_rpc_has_a_deadline() {
    let result: crate::Result<()> =
        bounded("test RPC", Duration::from_millis(5), std::future::pending()).await;
    assert!(matches!(result, Err(crate::Error::RequestTimeout(_))));
}

fn event_channel(
    completed: bool,
    usage: bool,
    message: bool,
) -> (
    broadcast::Sender<std::sync::Arc<Value>>,
    broadcast::Receiver<std::sync::Arc<Value>>,
) {
    let (tx, rx) = broadcast::channel(16);
    if message {
        tx.send(std::sync::Arc::new(json!({"method":"item/completed","params":{"turnId":"t","item":{"type":"agentMessage","text":"{\"ok\":true}"}}}))).unwrap();
    }
    if completed {
        tx.send(std::sync::Arc::new(json!({"method":"turn/completed","params":{"turn":{"id":"t","status":"completed"}}}))).unwrap();
    }
    if usage {
        tx.send(std::sync::Arc::new(json!({"method":"thread/tokenUsage/updated","params":{"turnId":"t","tokenUsage":{"last":{"inputTokens":10,"outputTokens":3}}}}))).unwrap();
    }
    (tx, rx)
}

#[tokio::test]
async fn notification_overflow_reports_loss_on_the_live_pipe() {
    let (tx, rx) = broadcast::channel(1);
    for _ in 0..2 {
        tx.send(std::sync::Arc::new(json!({"method":"test"})))
            .unwrap();
    }
    let error = CodexTransport::read_turn::<Value>(
        rx,
        "thread",
        "t",
        "gpt-test",
        None,
        Duration::from_secs(1),
        Duration::from_millis(5),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("missed 1 notifications"));
}

#[tokio::test]
async fn completed_message_does_not_require_usage_notification() {
    for usage in [false, true] {
        let (_tx, rx) = event_channel(true, usage, true);
        let (value, _, measured, id) = CodexTransport::read_turn::<Value>(
            rx,
            "thread",
            "t",
            "gpt-test",
            None,
            Duration::from_millis(100),
            Duration::from_millis(5),
        )
        .await
        .unwrap();
        assert_eq!(value["ok"], true);
        assert_eq!(id, "t");
        assert_eq!(measured.is_some(), usage);
    }
}

#[tokio::test]
async fn missing_completion_or_body_times_out_instead_of_succeeding() {
    for (completed, message) in [(false, true), (true, false), (false, false)] {
        let (_tx, rx) = event_channel(completed, false, message);
        let result = CodexTransport::read_turn::<Value>(
            rx,
            "thread",
            "t",
            "gpt-test",
            None,
            Duration::from_millis(15),
            Duration::from_millis(5),
        )
        .await;
        assert!(matches!(result, Err(crate::Error::RequestTimeout(_))));
    }
}

#[tokio::test]
async fn unrelated_events_do_not_reset_the_deadline() {
    let (tx, rx) = event_channel(false, false, false);
    for _ in 0..8 {
        tx.send(std::sync::Arc::new(json!({"method":"turn/completed","params":{"turn":{"id":"other","status":"completed"}}}))).unwrap();
    }
    assert!(matches!(
        CodexTransport::read_turn::<Value>(
            rx,
            "thread",
            "t",
            "gpt-test",
            None,
            Duration::from_millis(5),
            Duration::from_millis(2)
        )
        .await,
        Err(crate::Error::RequestTimeout(_))
    ));
}

#[tokio::test]
async fn explicit_failed_completion_is_not_accepted_as_missing_usage() {
    let (tx, rx) = event_channel(false, false, true);
    tx.send(std::sync::Arc::new(
        json!({"method":"turn/completed","params":{"turn":{"id":"t","status":"failed"}}}),
    ))
    .unwrap();
    assert!(matches!(
        CodexTransport::read_turn::<Value>(
            rx,
            "thread",
            "t",
            "gpt-test",
            None,
            Duration::from_millis(20),
            Duration::from_millis(5)
        )
        .await,
        Err(crate::Error::Incomplete(_))
    ));
}

#[tokio::test]
async fn non_retryable_error_notification_fails_fast() {
    let (tx, rx) = event_channel(false, false, false);
    tx.send(std::sync::Arc::new(json!({
        "method": "error",
        "params": {
            "threadId": "thread",
            "turnId": "t",
            "willRetry": false,
            "error": {
                "message": "bad request",
                "codexErrorInfo": "badRequest"
            }
        }
    })))
    .unwrap();
    let err = CodexTransport::read_turn::<Value>(
        rx,
        "thread",
        "t",
        "gpt-test",
        None,
        Duration::from_secs(5),
        Duration::from_millis(5),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, crate::Error::AppServer(_)));
    assert!(err.to_string().contains("badRequest"));
}

#[tokio::test]
async fn context_window_exceeded_notification_normalizes_to_context_limit_error() {
    let (tx, rx) = event_channel(false, false, false);
    tx.send(std::sync::Arc::new(json!({
        "method": "error",
        "params": {
            "threadId": "thread",
            "turnId": "t",
            "willRetry": false,
            "error": {
                "message": "context window exceeded",
                "codexErrorInfo": "contextWindowExceeded"
            }
        }
    })))
    .unwrap();
    let err = CodexTransport::read_turn::<Value>(
        rx,
        "thread",
        "t",
        "gpt-6.1-sol",
        Some(crate::ContextLimitPolicy::new(450_000, 0.8, 0.9).unwrap()),
        Duration::from_secs(5),
        Duration::from_millis(5),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err,
        crate::Error::ContextLimit(ref ctx)
            if ctx.source == crate::ContextLimitSource::ProviderReported
                && ctx.backend == "codex-app-server"
                && ctx.model == "gpt-6.1-sol"
                && ctx.context_window == Some(450_000)
    ));
}

#[tokio::test]
async fn capacity_overload_retry_notification_fails_fast() {
    let (tx, rx) = event_channel(false, false, false);
    tx.send(std::sync::Arc::new(json!({
        "method": "error",
        "params": {
            "threadId": "thread",
            "turnId": "t",
            "willRetry": true,
            "error": {
                "message": "Selected model is at capacity.",
                "codexErrorInfo": "serverOverloaded"
            }
        }
    })))
    .unwrap();
    let err = CodexTransport::read_turn::<Value>(
        rx,
        "thread",
        "t",
        "gpt-test",
        None,
        Duration::from_secs(5),
        Duration::from_millis(5),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, crate::Error::AppServer(_)));
    assert!(err.to_string().contains("serverOverloaded"));
}

#[tokio::test]
async fn transient_retryable_error_notification_allows_completion() {
    let (tx, rx) = broadcast::channel(16);
    tx.send(std::sync::Arc::new(json!({
        "method": "error",
        "params": {
            "threadId": "thread",
            "turnId": "t",
            "willRetry": true,
            "error": {
                "message": "temporary socket reset",
                "codexErrorInfo": {"httpConnectionFailed": {"httpStatusCode": null}}
            }
        }
    })))
    .unwrap();
    tx.send(std::sync::Arc::new(json!({"method":"item/completed","params":{"turnId":"t","item":{"type":"agentMessage","text":"{\"ok\":true}"}}}))).unwrap();
    tx.send(std::sync::Arc::new(
        json!({"method":"turn/completed","params":{"turn":{"id":"t","status":"completed"}}}),
    ))
    .unwrap();
    tx.send(std::sync::Arc::new(json!({"method":"thread/tokenUsage/updated","params":{"turnId":"t","tokenUsage":{"last":{"inputTokens":10,"outputTokens":3}}}}))).unwrap();
    let (value, _, _, id) = CodexTransport::read_turn::<Value>(
        rx,
        "thread",
        "t",
        "gpt-test",
        None,
        Duration::from_millis(200),
        Duration::from_millis(5),
    )
    .await
    .unwrap();
    assert_eq!(value["ok"], true);
    assert_eq!(id, "t");
}
use super::{turn_failure_detail, zero_tool_config};

#[test]
fn zero_tool_policy_disables_all_tool_sources() {
    let config = zero_tool_config();
    assert_eq!(
        config.pointer("/project_doc_max_bytes"),
        Some(&serde_json::json!(0))
    );
    assert_eq!(
        config.pointer("/project_root_markers"),
        Some(&serde_json::json!([]))
    );
    assert_eq!(
        config.pointer("/web_search"),
        Some(&serde_json::json!("disabled"))
    );
    assert_eq!(
        config.pointer("/agents/enabled"),
        Some(&serde_json::json!(false))
    );
    assert_eq!(
        config.pointer("/apps/_default/enabled"),
        Some(&serde_json::json!(false))
    );
    assert_eq!(
        config.pointer("/skills/bundled/enabled"),
        Some(&serde_json::json!(false))
    );
    assert_eq!(
        config.pointer("/skills/include_instructions"),
        Some(&serde_json::json!(false))
    );
    assert_eq!(config.pointer("/mcp_servers"), Some(&serde_json::json!({})));
    assert!(
        config["features"]
            .as_object()
            .is_some_and(|features| features.values().all(|enabled| enabled == false))
    );
}

#[test]
fn app_server_uses_codex_auth_instead_of_openai_backend_key() {
    let directory = tempfile::tempdir().unwrap();
    let binary = directory.path().join("dummy-codex.exe");
    std::fs::write(&binary, "dummy").unwrap();
    let environment = super::super::environment::CliEnvironment::new(
        directory.path().join("profile"),
        directory.path().join("work"),
        vec![],
    )
    .resolve(directory.path(), "codex-app-server")
    .unwrap()
    .prepare(binary.to_str().unwrap(), "codex-app-server")
    .unwrap();
    let command = app_server_command(&environment).unwrap();
    assert!(!command.as_std().get_envs().any(|(key, value)| {
        key == std::ffi::OsStr::new("OPENAI_API_KEY") && value.is_some()
    }));
    assert!(
        command
            .as_std()
            .get_args()
            .any(|arg| arg == "cli_auth_credentials_store=\"file\"")
    );
}

#[test]
fn app_server_disables_bundled_skills_before_initialize() {
    let directory = tempfile::tempdir().unwrap();
    let binary = directory.path().join("dummy-codex.exe");
    std::fs::write(&binary, "dummy").unwrap();
    let environment = super::super::environment::CliEnvironment::new(
        directory.path().join("profile"),
        directory.path().join("work"),
        vec![],
    )
    .resolve(directory.path(), "codex-app-server")
    .unwrap()
    .prepare(binary.to_str().unwrap(), "codex-app-server")
    .unwrap();
    let command = app_server_command(&environment).unwrap();
    let args: Vec<_> = command.as_std().get_args().collect();
    for expected in super::zero_tool_cli_overrides() {
        assert!(
            args.windows(2)
                .any(|pair| pair[0] == "-c" && pair[1] == expected.as_str()),
            "missing -c {expected} in app-server startup args"
        );
    }
    assert!(
        args.windows(2)
            .any(|pair| pair[0] == "-c" && pair[1] == "thread_unload_delay_secs=0"),
        "missing -c thread_unload_delay_secs=0 in app-server startup args"
    );
}

#[tokio::test]
async fn wait_for_thread_closed_ignores_other_threads_and_handles_lag_or_timeout() {
    let (tx, rx) = broadcast::channel(8);
    tx.send(std::sync::Arc::new(json!({
        "method": "thread/closed",
        "params": {"threadId": "other"}
    })))
    .unwrap();
    tx.send(std::sync::Arc::new(json!({
        "method": "thread/closed",
        "params": {"thread": {"id": "base-1"}}
    })))
    .unwrap();
    assert!(
        super::wait_for_thread_closed(rx, "base-1", Duration::from_secs(1))
            .await
            .unwrap()
    );

    let (_tx_timeout, rx_timeout) = broadcast::channel(4);
    assert!(
        !super::wait_for_thread_closed(rx_timeout, "base-1", Duration::from_millis(10))
            .await
            .unwrap()
    );

    let (tx_lag, rx_lag) = broadcast::channel(1);
    tx_lag
        .send(std::sync::Arc::new(json!({"method": "noop"})))
        .unwrap();
    tx_lag
        .send(std::sync::Arc::new(json!({"method": "noop"})))
        .unwrap();
    assert!(
        !super::wait_for_thread_closed(rx_lag, "base-1", Duration::from_secs(1))
            .await
            .unwrap()
    );

    let (tx_eof, rx_eof) = broadcast::channel(4);
    tx_eof
        .send(std::sync::Arc::new(json!({"method": "nekos/eof"})))
        .unwrap();
    assert!(matches!(
        super::wait_for_thread_closed(rx_eof, "base-1", Duration::from_secs(1)).await,
        Err(crate::Error::AppServer(_))
    ));
}

#[test]
fn thread_closing_error_matches_only_target_thread_closing_rejection() {
    let err = super::rpc_error(
        "thread/resume",
        Some("base-1"),
        &json!({
            "code": -32600,
            "message": "thread base-1 is closing; retry thread/resume after the thread is closed"
        }),
    );
    assert!(super::is_thread_closing_error(&err, "base-1"));
    assert!(!super::is_thread_closing_error(&err, "other"));
    let missing = super::rpc_error(
        "thread/resume",
        Some("base-1"),
        &json!({"code": -32600, "message": "no rollout found for thread id base-1"}),
    );
    assert!(!super::is_thread_closing_error(&missing, "base-1"));
}

#[test]
fn failed_turn_includes_app_server_error_message() {
    let params = serde_json::json!({
        "turn": {"error": {"message": "invalid_json_schema: missing known_by"}}
    });
    assert_eq!(
        turn_failure_detail(&params),
        ": invalid_json_schema: missing known_by"
    );
}

#[tokio::test]
async fn generate_ephemeral_fork_rejects_rotated_authentication_identity_before_send() {
    use crate::IncrementalForkTransport as _;
    let directory = tempfile::tempdir().unwrap();
    let binary = directory.path().join("dummy-codex.exe");
    std::fs::write(&binary, "dummy").unwrap();
    let env = super::super::environment::CliEnvironment::new(
        directory.path().join("profile"),
        directory.path().join("work"),
        vec![],
    )
    .resolve(directory.path(), "codex-app-server")
    .unwrap();
    let prepared = env
        .prepare(binary.to_str().unwrap(), "codex-app-server")
        .unwrap();
    let transport = super::CodexTransport::new(
        prepared.clone(),
        "gpt-6.2-sol".into(),
        "medium".into(),
        crate::ContextLimitPolicy::new(128_000, 0.8, 0.9).unwrap(),
    )
    .unwrap();
    let change = prepared.begin_authentication_change().unwrap();
    change.finish().unwrap();

    let invocation = crate::types::Invocation::new(crate::types::StructuredRequest {
        logical_context: None,
        name: "fork-auth-check".into(),
        instructions: "test".into(),
        input: "hello".into(),
        schema: json!({"type": "object", "properties": {}, "additionalProperties": false}),
        options: crate::types::CallOptions::default(),
    })
    .check()
    .unwrap();
    let error = transport
        .generate_ephemeral_fork(&invocation, "fork-thread-1", "tail")
        .await
        .unwrap_err();
    assert!(
        matches!(error, crate::Error::InvalidConfiguration(ref msg) if msg.contains("后端登录状态已变更")),
        "expected pre-send authentication identity failure, got {error:?}"
    );
}

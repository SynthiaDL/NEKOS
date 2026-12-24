use super::super::{
    command::Command,
    execute::Executor,
    result::{Event, Execution, Failure},
    terminal,
};

use nekos_contracts::{Usage, persistence::AttemptStatus};
use nekos_inference::types::{
    CacheFuture, ModelMetrics, ModelOutput, NativeOutput, StructuredClient, StructuredRequest,
};
use std::{
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

const DEADLINE: Duration = Duration::from_secs(5);
const FIRST_INPUT: &str = "嘉祥：先检查烤箱温度。";

enum OptionsStep {
    Reply(Result<serde_json::Value, String>),
    Block(tokio::sync::oneshot::Sender<()>),
}

#[derive(Clone)]
struct ScriptedOptionsClient(Arc<Mutex<VecDeque<OptionsStep>>>);
impl StructuredClient for ScriptedOptionsClient {
    fn model_name(&self) -> &'static str {
        "scripted-options"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn complete(
        &self,
        _request: StructuredRequest,
    ) -> CacheFuture<'_, ModelOutput<serde_json::Value>> {
        Box::pin(async move {
            let step = self
                .0
                .lock()
                .unwrap()
                .pop_front()
                .expect("scripted outcome available");
            let value = match step {
                OptionsStep::Reply(Ok(value)) => value,
                OptionsStep::Reply(Err(message)) => {
                    return Err(nekos_inference::Error::InvalidCallOptions(message));
                }
                OptionsStep::Block(ready) => {
                    ready
                        .send(())
                        .expect("cancellation test is waiting for the model call");
                    return std::future::pending().await;
                }
            };
            Ok(ModelOutput {
                value,
                usage: Usage {
                    input_tokens: 12,
                    output_tokens: 8,
                    total_tokens: 20,
                    ..Usage::ZERO
                },
                metrics: ModelMetrics {
                    duration_ms: 5,
                    request_attempts: 1,
                    retry_wait_ms: 0,
                    ..ModelMetrics::default()
                },
                input: None,
                context: (),
            })
        })
    }
    fn complete_native(
        &self,
        request: StructuredRequest,
    ) -> CacheFuture<'_, NativeOutput<serde_json::Value>> {
        Box::pin(async move { Ok(self.complete(request).await?.with_context(None)) })
    }
}

fn options_reply(input: &str) -> OptionsStep {
    OptionsStep::Reply(Ok(serde_json::json!({"options":[
        {"input":input,"note":"确认预热"},
        {"input":"[整理围裙]","note":null}
    ]})))
}

#[derive(Clone)]
struct ScriptedTurnClient;
impl StructuredClient for ScriptedTurnClient {
    fn model_name(&self) -> &'static str {
        "scripted-turn"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn complete(&self, req: StructuredRequest) -> CacheFuture<'_, ModelOutput<serde_json::Value>> {
        let props = &req.schema["properties"];
        let value = if props.get("requires_revision").is_some() {
            if props.get("elapsed_minutes").is_some() {
                serde_json::json!({
                    "requires_revision": false,
                    "elapsed_minutes": 1,
                    "review": "ok"
                })
            } else {
                serde_json::json!({
                    "requires_revision": false,
                    "review": "ok"
                })
            }
        } else if props.get("passed").is_some() {
            serde_json::json!({
                "passed": true,
                "review": "ok"
            })
        } else {
            serde_json::json!({
                "narrative": "香草：一切准备就绪。"
            })
        };
        Box::pin(async move {
            Ok(ModelOutput {
                value,
                usage: Usage::ZERO,
                metrics: ModelMetrics::default(),
                input: None,
                context: (),
            })
        })
    }
    fn complete_native(
        &self,
        request: StructuredRequest,
    ) -> CacheFuture<'_, NativeOutput<serde_json::Value>> {
        Box::pin(async move { Ok(self.complete(request).await?.with_context(None)) })
    }
}

type OptionsRuntime =
    nekos::orchestrator::Orchestrator<ScriptedTurnClient, ScriptedTurnClient, ScriptedTurnClient>;
struct Harness {
    runtime: OptionsRuntime,
    script: Arc<Mutex<VecDeque<OptionsStep>>>,
    _root: tempfile::TempDir,
}
impl Harness {
    async fn new(steps: Vec<OptionsStep>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let storage = nekos_storage::Storage::open(dir.path().join("repl-options.db"))
            .await
            .unwrap();
        let prompts = super::repl_component_config();
        let mut review = prompts.review.clone().into_unchecked();
        review.expression_tasks = std::mem::take(&mut review.expression_tasks)
            .into_iter()
            .map(|task| {
                let mut task = task.into_unchecked();
                task.enabled = false;
                task.writer_model = "scripted-turn".into();
                task.check().unwrap()
            })
            .collect();
        review.repetition.enabled = false;
        let mut options_cfg = prompts.options.clone().into_unchecked();
        options_cfg.enabled = true;
        options_cfg.option_count = 2;
        options_cfg.protocol_repair_attempts = 1;

        let script = Arc::new(Mutex::new(VecDeque::from(steps)));
        let options_client = ScriptedOptionsClient(Arc::clone(&script));
        let clients = nekos::orchestrator::Clients {
            catalog: crate::catalog_fixture::catalog(),
            adv: None,
            draft: ScriptedTurnClient,
            revision: ScriptedTurnClient,
            audits: review
                .audits
                .iter()
                .map(|a| (a.id.clone(), ScriptedTurnClient))
                .collect(),
            verification: ScriptedTurnClient,
            revision_continuity: ScriptedTurnClient,
            expression_tasks: BTreeMap::new(),
            repetition: None,
            options: Some(Box::new(options_client)),
            planning:
                BTreeMap::<nekos::components::planning::PlanningTask, ScriptedTurnClient>::new(),
        };
        let runtime = nekos::orchestrator::Orchestrator::new(
            storage,
            clients,
            prompts.workflow.clone(),
            None,
            prompts.writer.clone(),
            prompts.revision_writer.clone(),
            review.check().unwrap(),
            options_cfg.check().unwrap(),
        )
        .unwrap();

        Self {
            runtime,
            script,
            _root: dir,
        }
    }
    async fn executor(
        &self,
    ) -> Executor<'_, ScriptedTurnClient, ScriptedTurnClient, ScriptedTurnClient> {
        let mut executor = Executor::new(&self.runtime, "嘉祥", PathBuf::from(super::SCENE_FIXTURES))
            .await
            .unwrap()
            .with_interactive(true);
        assert!(
            executor
                .execute(Command::SessionNew(None))
                .await
                .failure
                .is_none()
        );
        executor
    }
    fn assert_consumed(&self) {
        assert!(self.script.lock().unwrap().is_empty());
    }
}

fn render(execution: &Execution) -> String {
    let mut out = Vec::new();
    let mut err = Vec::new();
    terminal::render(execution, &mut out, &mut err).unwrap();
    String::from_utf8(out).unwrap()
}

#[tokio::test]
async fn options_choose_debug_fork_and_player_follow_boundary() {
    let harness = Harness::new(vec![options_reply(FIRST_INPUT)]).await;
    let mut executor = harness.executor().await;
    let generated = executor.execute(Command::Options(None)).await;
    assert!(generated.failure.is_none());
    let output = render(&generated);
    assert!(output.contains("1. 嘉祥：先检查烤箱温度。"), "{output}");
    assert!(output.contains("注：确认预热"), "{output}");
    // :choose --edit emits OptionPrefill in interactive mode, and fails in non-interactive mode.
    let prefill_exec = executor
        .execute(Command::Choose {
            index: 1,
            edit: true,
        })
        .await;
    assert!(matches!(
        prefill_exec.events.as_slice(),
        [Event::OptionPrefill { index: 1, input }] if input == "嘉祥：先检查烤箱温度。"
    ));
    executor = executor.with_interactive(false);
    let non_tty_res = executor
        .execute(Command::Choose {
            index: 1,
            edit: true,
        })
        .await;
    assert!(matches!(
        non_tty_res.failure,
        Some(Failure::Command(e)) if e.to_string().contains("--edit 仅支持交互式终端")
    ));

    executor = executor.with_interactive(true);

    // Options remain visible in their own debug view and attempt kind.
    let dbg_opt = executor
        .execute(Command::DebugOptions { json: false })
        .await;
    let dbg_str = render(&dbg_opt);
    assert!(dbg_str.contains("嘉祥：先检查烤箱温度。"), "{dbg_str}");

    // The default attempt view still selects story turns.
    let no_turn_attempt = executor
        .execute(Command::DebugAttempt {
            selector: None,
            turn: None,
            kind: None,
            stage: None,
            input: false,
        })
        .await;
    assert!(matches!(
        no_turn_attempt.failure,
        Some(Failure::Command(e)) if e.to_string().contains("暂无正文生成尝试")
    ));
    let opt_attempt = executor
        .execute(Command::DebugAttempt {
            selector: None,
            turn: None,
            kind: Some("options".into()),
            stage: None,
            input: true,
        })
        .await;
    assert!(opt_attempt.failure.is_none());
    let opt_attempt_str = render(&opt_attempt);
    assert!(
        opt_attempt_str.contains("kind=options"),
        "{opt_attempt_str}"
    );
    assert!(
        opt_attempt_str.contains("options_generation"),
        "{opt_attempt_str}"
    );

    // :choose 1 advances turn and isolates old boundary options.
    let choose_exec = executor
        .execute(Command::Choose {
            index: 1,
            edit: false,
        })
        .await;
    if let Some(Failure::Turn(e) | Failure::Command(e)) = &choose_exec.failure {
        panic!("choose_exec failed: {e:#}");
    }
    let after_turn_dbg = executor
        .execute(Command::DebugOptions { json: false })
        .await;
    assert!(render(&after_turn_dbg).contains("暂无已生成的建议选项"));

    // :fork --before 1 inherits Turn-0 options into child session echo!
    let forked = executor
        .execute(Command::Fork {
            turn: None,
            before: Some("1".into()),
        })
        .await;
    assert!(forked.failure.is_none());
    let forked_str = render(&forked);
    assert!(
        forked_str.contains("嘉祥：先检查烤箱温度。"),
        "{forked_str}"
    );

    // :player switches character and isolates previous player's options.
    let switched = executor.execute(Command::PlayerSet("时雨".into())).await;
    assert!(switched.failure.is_none());
    let after_switch = executor
        .execute(Command::DebugOptions { json: false })
        .await;
    assert!(render(&after_switch).contains("暂无已生成的建议选项"));
    harness.assert_consumed();
}

#[tokio::test]
async fn options_failure_retry_preserves_multiword_hint() {
    let harness = Harness::new(vec![
        OptionsStep::Reply(Err("simulated options failure".into())),
        options_reply("嘉祥：蛋白霜要打到硬性发泡。"),
    ])
    .await;
    let mut executor = harness.executor().await;
    let failure = executor
        .execute(Command::Options(Some("问问 蛋白霜".into())))
        .await;
    assert!(matches!(failure.failure, Some(Failure::Turn(_))));
    let retried = executor.execute(Command::Retry).await;
    assert!(retried.failure.is_none());
    assert!(matches!(retried.events.as_slice(), [Event::Options(stored)]
        if stored.player_hint.as_deref() == Some("问问 蛋白霜")
        && stored.options[0].input == "嘉祥：蛋白霜要打到硬性发泡。"));
    let attempts = harness
        .runtime
        .storage()
        .attempts(executor.current_session_id().unwrap())
        .await
        .unwrap();
    assert_eq!(attempts.len(), 2);
    assert!(
        attempts
            .iter()
            .any(|attempt| matches!(attempt.status, AttemptStatus::Failed { .. }))
    );
    assert!(
        attempts
            .iter()
            .any(|attempt| attempt.status == AttemptStatus::Completed)
    );
    harness.assert_consumed();
}

#[tokio::test]
async fn options_inflight_cancellation_persists_attempt_and_allows_retry() {
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let harness = Harness::new(vec![
        OptionsStep::Block(ready_tx),
        options_reply(FIRST_INPUT),
    ])
    .await;
    let mut executor = harness.executor().await;
    let session_id = executor.current_session_id().unwrap().to_owned();
    let boundary = harness
        .runtime
        .storage()
        .boundary(&session_id)
        .await
        .unwrap();
    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
    let progress = |_| {};
    let mut pending =
        Box::pin(executor.execute_with(Command::Options(None), &progress, Some(cancel_rx)));
    tokio::select! {
        _ = &mut pending => panic!("options completed before the model call became ready"),
        ready = tokio::time::timeout(DEADLINE, ready_rx) => ready.unwrap().unwrap(),
    }
    cancel_tx.send(()).unwrap();
    let cancelled = tokio::time::timeout(DEADLINE, pending).await.unwrap();
    assert!(cancelled.failure.is_none());
    assert!(matches!(
        cancelled.events.as_slice(),
        [Event::TurnCancelled]
    ));
    let attempts = harness
        .runtime
        .storage()
        .attempts(&session_id)
        .await
        .unwrap();
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].status, AttemptStatus::Cancelled);
    assert_eq!(
        harness
            .runtime
            .storage()
            .boundary(&session_id)
            .await
            .unwrap(),
        boundary
    );
    assert!(
        harness
            .runtime
            .storage()
            .history(&session_id)
            .await
            .unwrap()
            .is_empty()
    );
    let retried = executor.execute(Command::Retry).await;
    assert!(retried.failure.is_none());
    assert!(
        matches!(retried.events.as_slice(), [Event::Options(stored)] if stored.options[0].input == FIRST_INPUT)
    );
    let attempts = harness
        .runtime
        .storage()
        .attempts(&session_id)
        .await
        .unwrap();
    assert_eq!(attempts.len(), 2);
    assert!(
        attempts
            .iter()
            .any(|attempt| attempt.status == AttemptStatus::Completed)
    );
    harness.assert_consumed();
}

#[tokio::test]
async fn long_session_hydrates_once_through_options_and_commit() {
    let harness = Harness::new(vec![options_reply(FIRST_INPUT)]).await;
    let runtime = Arc::new(harness.runtime);
    let storage = runtime.storage();
    let session =
        nekos::components::sessions::create_session(storage, "2026-10-01T09:00:00Z", "嘉祥")
            .await
            .unwrap();
    let db = tokio_rusqlite::rusqlite::Connection::open(storage.path()).unwrap();
    db.execute(
        "WITH RECURSIVE seq(n) AS (VALUES (1) UNION ALL SELECT n+1 FROM seq WHERE n<350)
         INSERT INTO turns(id,session_id,parent_turn_id,request_id,turn_sequence,user_input,end_time,usage_json)
         SELECT 't'||n,?1,CASE WHEN n>1 THEN 't'||(n-1) END,'r'||n,n,'早安','2026-10-01T09:00:00Z','[]' FROM seq",
        [&session.id],
    ).unwrap();
    db.execute("INSERT INTO commit_documents SELECT id,'nekos.narrative',2,json_object('elapsed_minutes',0,'narrative','早安') FROM turns", []).unwrap();
    db.execute(
        "UPDATE session_last_turns SET last_turn_id='t350' WHERE session_id=?1",
        [&session.id],
    )
    .unwrap();

    let mut executor = Executor::new(&runtime, "嘉祥", PathBuf::from(super::SCENE_FIXTURES))
        .await
        .unwrap();
    let original = runtime
        .read_foreground_snapshot(executor.foreground.as_ref().unwrap())
        .await
        .unwrap();
    assert_eq!(original.story.transcript.len(), 350);
    // Poison both historical codecs after eager loading. Any later full read
    // during prewarm, options, or the next turn will deterministically fail.
    db.execute(
        "UPDATE commit_documents SET version=999 WHERE turn_id='t1' AND kind='nekos.narrative'",
        [],
    )
    .unwrap();
    db.execute(
        "INSERT INTO commit_documents VALUES ('t1','nekos.response.writer',999,'{}')",
        [],
    )
    .unwrap();
    assert!(super::super::command::Command::parse(":help").is_err());
    let selected = executor.foreground.as_mut().unwrap();
    runtime.prewarm_world_recognition(selected).await.unwrap();
    runtime.prewarm_writer_draft(selected).await.unwrap();
    runtime
        .prewarm_wish_generation(selected, |_| {})
        .await
        .unwrap();
    if let Some(worker) = runtime.prewarm_review_bases(selected).await.unwrap() {
        worker.await.unwrap();
    }
    assert!(
        executor
            .execute(Command::Options(None))
            .await
            .failure
            .is_none()
    );
    let outcome = executor.execute(Command::Turn(FIRST_INPUT.into())).await;
    assert!(outcome.failure.is_none());
    let new = runtime
        .read_foreground_snapshot(executor.foreground.as_ref().unwrap())
        .await
        .unwrap();
    db.execute(
        "UPDATE commit_documents SET version=2 WHERE turn_id='t1' AND kind='nekos.narrative'",
        [],
    )
    .unwrap();
    db.execute(
        "DELETE FROM commit_documents WHERE turn_id='t1' AND kind='nekos.response.writer'",
        [],
    )
    .unwrap();
    assert_eq!(new.story.transcript.len(), 351);
    assert_eq!(original.story.transcript.len(), 350);
    assert!(new.options.is_none());
    let reopened = nekos_storage::Storage::open(storage.path()).await.unwrap();
    let disk = super::context_storage::load_context(&reopened, &session.id)
        .await
        .unwrap();
    assert_eq!(new.story.transcript, disk.transcript);
    assert_eq!(new.story.session, disk.session);
    assert_eq!(new.story.current_time, disk.current_time);
}

#[tokio::test]
async fn turn_drops_cancel_receiver_before_committing_progress() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let harness = Harness::new(vec![]).await;
    let mut executor = harness.executor().await;
    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
    let saw_committing = Arc::new(AtomicBool::new(false));
    let saw_closed_at_commit = Arc::new(AtomicBool::new(false));
    let saw_committing_cb = Arc::clone(&saw_committing);
    let saw_closed_cb = Arc::clone(&saw_closed_at_commit);
    let progress = move |stage: nekos::orchestrator::TurnProgress| {
        if matches!(stage, nekos::orchestrator::TurnProgress::Committing) {
            saw_committing_cb.store(true, Ordering::SeqCst);
            saw_closed_cb.store(cancel_tx.is_closed(), Ordering::SeqCst);
        }
    };
    let outcome = executor
        .execute_with(Command::Turn(FIRST_INPUT.into()), &progress, Some(cancel_rx))
        .await;
    assert!(outcome.failure.is_none());
    assert!(saw_committing.load(Ordering::SeqCst));
    assert!(
        saw_closed_at_commit.load(Ordering::SeqCst),
        "cancel_rx must be dropped before local commit begins"
    );
}

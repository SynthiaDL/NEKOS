use crate::common::StartupFixture;
mod common;
use nekos::repository::Repository;
use std::{env, net::IpAddr, path::Path};

use nekos::{
    components::review::client::{CorrectorClient, ReviewAdapter},
    components::writing::client::WriterAdapter,
    orchestrator::{Clients, Orchestrator},
    storage::Storage,
};

fn live_corrector(_prompts: &StartupFixture) -> ReviewAdapter {
    nekos::inference::backends::http::OpenAiClient::new(
        required("OPENAI_API_KEY"),
        &env::var("NEKOS_OPENAI_API_BASE").unwrap_or_else(|_| "https://api.openai.com/v1".into()),
        required("NEKOS_CORRECTOR_MODEL"),
        3,
        env::var("NEKOS_CORRECTOR_REASONING_EFFORT").unwrap_or_else(|_| "medium".into()),
    )
    .map(|backend| {
        nekos::components::review::client::ReviewAdapter::new(
            nekos::inference::InferenceClient::new(std::sync::Arc::new(backend), None),
            nekos::components::review::client::AuditFormat::Outcome,
        )
    })
    .unwrap()
}

fn required(name: &str) -> String {
    env::var(name).unwrap_or_else(|_| panic!("{name} must be set for the live eval"))
}

fn live_writer(model: &str) -> WriterAdapter {
    let bind_address = env::var("NEKOS_GEMINI_BIND_ADDRESS")
        .ok()
        .map(|value| value.parse::<IpAddr>())
        .transpose()
        .unwrap();
    nekos::inference::backends::http::GeminiClient::new_with_network(
        required("GEMINI_API_KEY"),
        &env::var("NEKOS_GEMINI_API_BASE")
            .unwrap_or_else(|_| "https://generativelanguage.googleapis.com/v1beta".into()),
        model,
        3,
        env::var("NEKOS_GEMINI_PROXY").ok().as_deref(),
        bind_address,
    )
    .map(|backend| {
        WriterAdapter::new(nekos::inference::InferenceClient::new(
            std::sync::Arc::new(backend),
            None,
        ))
    })
    .unwrap()
}

#[tokio::test]
#[ignore = "uses paid Gemini and OpenAI APIs"]
async fn live_corrector_writer_turn() {
    dotenvy::dotenv().ok();
    let mut prompts = crate::common::load_config(Path::new(
        &env::var("NEKOS_CONFIG").unwrap_or_else(|_| "runtime.toml".into()),
    ))
    .unwrap();
    // This existing eval is the director-free baseline.
    prompts.planner = None;
    let writer_model = required("NEKOS_WRITER_MODEL");
    let directory = tempfile::tempdir().unwrap();
    let storage = Storage::open(directory.path().join("live-eval.sqlite3"))
        .await
        .unwrap();
    let session = Repository::new(&storage)
        .create_session("2026-09-06T09:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    // The eval explicitly selects the same model settings for each function.
    let clients = Clients {
        draft: live_writer(&writer_model),
        revision: live_writer(&writer_model),
        audits: prompts
            .review
            .audits
            .iter()
            .map(|audit| (audit.id.clone(), live_corrector(&prompts)))
            .collect(),
        verification: live_corrector(&prompts),
        revision_continuity: live_corrector(&prompts),
        voice: None,
        balance: None,
        planning: std::collections::BTreeMap::<_, crate::common::TestPlanningClient>::new(),
    };
    let runtime = Orchestrator::new(
        storage.clone(),
        clients,
        prompts.workflow,
        prompts.planner,
        prompts.drama_designer,
        prompts.writer,
        prompts.revision_writer,
        prompts.review,
    )
    .unwrap();
    let input = env::var("NEKOS_EVAL_INPUT").unwrap_or_else(|_| {
        "[周日早晨，大家在 La Soleil 的餐桌旁吃早餐。]\n嘉祥：今天休息，吃完以后大家想去哪里？"
            .into()
    });

    let turn = runtime
        .run_turn(&session.id, &input, Some("live-eval-turn-1"))
        .await
        .unwrap();
    println!("{}\n\n[end_time={}]", turn.narrative, turn.end_time);
    let first_response = Repository::new(&storage)
        .writer_response(&turn.turn_id, writer_model.trim_start_matches("models/"))
        .await
        .unwrap()
        .unwrap();
    let returned_signature = first_response
        .parts
        .iter()
        .any(|part| part.get("thoughtSignature").is_some());
    let follow_up = runtime
        .run_turn(
            &session.id,
            "嘉祥：那就按大家刚才说的继续吧。",
            Some("live-eval-turn-2"),
        )
        .await
        .unwrap();
    println!(
        "{}\n\n[end_time={} replayed_signature={returned_signature}]",
        follow_up.narrative, follow_up.end_time
    );
    for attempt in storage.attempts(&session.id).await.unwrap() {
        println!("attempt={} status={}", attempt.id, attempt.status);
        for stage in storage.stages(&attempt.id).await.unwrap() {
            println!(
                "stage={} provider={} model={} usage={:?}\n{}",
                stage.stage, stage.backend, stage.model, stage.usage, stage.output
            );
        }
    }
}

#[tokio::test]
#[ignore = "uses paid OpenAI API"]
async fn live_corrector_reuses_cache_between_audit_and_verification() {
    dotenvy::dotenv().ok();
    let prompts = crate::common::load_config(Path::new(
        &env::var("NEKOS_CONFIG").unwrap_or_else(|_| "runtime.toml".into()),
    ))
    .unwrap();
    let corrector = live_corrector(&prompts);

    let audit = corrector
        .audit_task(
            nekos::components::review::client::AuditTask::Continuity,
            "audit",
            "",
            &nekos::inference::LogicalContext {
                kind: nekos::inference::ContextKind::Snapshot,
                fixed: vec![nekos::inference::types::ModelContent::user_text(
                    "共享且足够长的审查上下文。",
                )],
                history: vec![nekos::inference::types::ModelContent::user_text(
                    "已经提交的历史。",
                )],
                ..nekos::inference::LogicalContext::snapshot(
                    nekos::inference::types::CallInput::Parts(vec![
                        nekos::inference::types::InputPart::cached("本轮 Writer 候选。"),
                        nekos::inference::types::InputPart::text(
                            "专项审校：候选与既定事实冲突。请要求修复，并使用 revise。",
                        ),
                    ]),
                    Some(nekos::inference::Authority {
                        session_id: "live".into(),
                        attempt_id: Some("live".into()),
                        request_id: "live".into(),
                        lane: "audit:continuity_reality".into(),
                        parent_turn_id: None,
                        context_revision: 0,
                        committed_turn_ids: vec![],
                    }),
                )
            },
        )
        .await
        .unwrap();
    assert!(audit.value.requires_revision);

    let verification = corrector
        .verify_context(
            "verify",
            "",
            &nekos::inference::LogicalContext {
                kind: nekos::inference::ContextKind::Snapshot,
                fixed: vec![nekos::inference::types::ModelContent::user_text(
                    "共享且足够长的审查上下文。",
                )],
                history: vec![nekos::inference::types::ModelContent::user_text(
                    "已经提交的历史。",
                )],
                ..nekos::inference::LogicalContext::snapshot(
                    nekos::inference::types::CallInput::Parts(vec![
                        nekos::inference::types::InputPart::cached("本轮 Writer 候选。"),
                        nekos::inference::types::InputPart::text(
                            "终验任务：问题已经修复，请通过，并使用 pass。",
                        ),
                    ]),
                    Some(nekos::inference::Authority {
                        session_id: "live".into(),
                        attempt_id: Some("live".into()),
                        request_id: "live".into(),
                        lane: "verify".into(),
                        parent_turn_id: None,
                        context_revision: 0,
                        committed_turn_ids: vec![],
                    }),
                )
            },
        )
        .await
        .unwrap();
    assert!(verification.value.passed);

    println!(
        "audit={:?}\nverification={:?}",
        audit.usage, verification.usage
    );
    assert!(verification.usage.cached_input_tokens > 0);
}

use crate::common::StartupFixture;
use nekos::components::sessions::create_session;
use nekos::components::writing::persistence::writer_response;
mod common;
use std::{env, net::IpAddr, path::Path};

use nekos::{
    components::review::client::audit_task,
    orchestrator::{Clients, Orchestrator},
    storage::Storage,
};

fn live_corrector(_prompts: &StartupFixture) -> nekos::inference::InferenceClient {
    nekos::inference::backends::http::OpenAiClient::new(
        required("OPENAI_API_KEY"),
        &env::var("NEKOS_OPENAI_API_BASE").unwrap_or_else(|_| "https://api.openai.com/v1".into()),
        required("NEKOS_CORRECTOR_MODEL"),
        3,
        env::var("NEKOS_CORRECTOR_REASONING_EFFORT").unwrap_or_else(|_| "medium".into()),
        nekos::inference::backends::http::NetworkSettings::new(None, None).unwrap(),
    )
    .map(|backend| nekos::inference::InferenceClient::new(std::sync::Arc::new(backend), None))
    .unwrap()
}

fn required(name: &str) -> String {
    env::var(name).unwrap_or_else(|_| panic!("{name} must be set for the live eval"))
}

fn live_writer(model: &str) -> nekos::inference::InferenceClient {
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
        nekos::inference::backends::http::NetworkSettings::new(
            env::var("NEKOS_GEMINI_PROXY").ok().as_deref(),
            None,
        )
        .unwrap(),
        bind_address,
    )
    .map(|backend| nekos::inference::InferenceClient::new(std::sync::Arc::new(backend), None))
    .unwrap()
}

#[tokio::test]
#[ignore = "uses paid Gemini and OpenAI APIs"]
async fn live_corrector_writer_turn() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    dotenvy::dotenv().ok();
    let mut prompts = crate::common::load_config(
        Path::new(&env::var("NEKOS_CONFIG").unwrap_or_else(|_| "runtime.toml".into())),
        &runtime_fixture,
    )
    .unwrap();
    // This existing eval is the director-free baseline.
    prompts.planner = None;
    prompts.review.repetition.enabled = false;
    prompts.options.enabled = false;
    let writer_model = required("NEKOS_WRITER_MODEL");
    let directory = tempfile::tempdir().unwrap();
    let storage = Storage::open(directory.path().join("live-eval.sqlite3"))
        .await
        .unwrap();
    let session = create_session(&storage, "2026-09-06T09:00:00+09:00", "嘉祥")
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

        repetition: None,
        options: None,
        expression_tasks: std::collections::BTreeMap::new(),
        planning: std::collections::BTreeMap::<_, crate::common::TestPlanningClient>::new(),
    };
    let runtime = Orchestrator::new(
        storage.clone(),
        clients,
        prompts.workflow.check().unwrap(),
        None,
        prompts.writer.check().unwrap(),
        prompts.revision_writer.check().unwrap(),
        prompts.review.check().unwrap(),
        prompts.options.check().unwrap(),
    )
    .unwrap();
    let input = env::var("NEKOS_EVAL_INPUT").unwrap_or_else(|_| {
        "[周日早晨，大家在 La Soleil 的餐桌旁吃早餐。]\n嘉祥：今天休息，吃完以后大家想去哪里？"
            .into()
    });

    let turn = runtime
        .run_turn(&session.id, &input, "live-eval-turn-1")
        .await
        .unwrap();
    println!("{}\n\n[end_time={}]", turn.narrative, turn.end_time);
    let first_response = writer_response(
        &storage,
        &turn.turn_id,
        writer_model.trim_start_matches("models/"),
    )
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
            "live-eval-turn-2",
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
async fn live_corrector_reuses_cache_for_repeated_audit_prefix() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    dotenvy::dotenv().ok();
    let prompts = crate::common::load_config(
        Path::new(&env::var("NEKOS_CONFIG").unwrap_or_else(|_| "runtime.toml".into())),
        &runtime_fixture,
    )
    .unwrap();
    let corrector = live_corrector(&prompts);
    // A long shared prefix exceeds the provider's minimum cacheable input size.
    // Both paid calls deliberately use the same task, instructions, schema and lane.
    let prefix = "Established fact: the shop is open, and the characters are having breakfast.\n"
        .repeat(600);
    let instructions = "Return requires_revision=false, review=ok, and proposal_rejections=[].";
    let mut usages = Vec::new();
    for request_id in ["first", "second"] {
        let context = nekos::inference::LogicalContext {
            fixed: vec![nekos::inference::types::ModelContent::user_text(
                prefix.clone(),
            )],
            ..nekos::inference::LogicalContext::snapshot(
                nekos::inference::types::CallInput::Parts(vec![
                    nekos::inference::types::InputPart::cached(
                        "The characters continue breakfast.",
                    ),
                    nekos::inference::types::InputPart::text(format!(
                        "Audit request {request_id}."
                    )),
                ]),
                Some(nekos::inference::Authority {
                    session_id: "live-cache-audit".into(),
                    attempt_id: Some("live-cache-audit".into()),
                    request_id: request_id.into(),
                    lane: "audit:general".into(),
                    parent_turn_id: None,
                    context_revision: 0,
                    committed_turn_ids: vec![],
                }),
            )
        };
        let output = audit_task(
            &corrector,
            nekos::components::review::client::AuditTask::General,
            &format!("{instructions}\n\nReview the candidate using the required boolean fields."),
            &context,
        )
        .await
        .unwrap();
        assert!(!output.value.requires_revision);
        usages.push(output.usage);
    }
    println!("repeated audit usage={usages:?}");
    assert!(usages[1].cached_input_tokens > 0);
}

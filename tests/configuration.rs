use nekos::config::Error as ConfigError;
use nekos::{
    components::planning::{
        PlanningTask,
        designer::{DesignerPhase, designer_request},
    },
    config::{ConfigurationSource, RuntimeFile},
    prompt_config::PromptConfig,
};
use std::path::Path;

#[test]
fn complete_configuration_is_required_and_credentials_are_not_defaults() {
    let source = include_str!("../runtime.toml");
    assert!(
        RuntimeFile::parse(&source.replacen("model = \"gemini-4-argon-low\"\n", "", 1)).is_err()
    );
    assert!(RuntimeFile::parse(&format!("{source}\n[writer]\nmodel='old-role'\n")).is_err());
    let c = RuntimeFile::parse(source)
        .unwrap()
        .resolve(
            Path::new("runtime.toml"),
            PromptConfig::load(Path::new("prompts.toml")).unwrap(),
            |_| None,
        )
        .unwrap();
    assert!(matches!(
        c.sources["draft"],
        ConfigurationSource::File { .. }
    ));
    assert!(
        matches!(&c.sources["planning.metrics"],ConfigurationSource::File{field,..} if field=="planning.metrics")
    );
    let mut gemini: toml::Value = toml::from_str(source).unwrap();
    gemini["draft"]["backend"] = toml::Value::String("gemini".into());
    gemini["draft"]["reasoning_effort"] = toml::Value::String("none".into());
    let failure = RuntimeFile::parse(&toml::to_string(&gemini).unwrap())
        .unwrap()
        .resolve(
            Path::new("runtime.toml"),
            PromptConfig::load(Path::new("prompts.toml")).unwrap(),
            |_| None,
        );
    assert!(
        matches!(failure,Err(ConfigError::InvalidConfiguration(message)) if message.contains("GEMINI_API_KEY"))
    );
}
#[test]
fn function_models_are_independent_and_missing_bindings_never_inherit() {
    let source = include_str!("../runtime.toml").replace(
        "[planning.metrics]\nbackend = \"codex-app-server\"\nmodel = \"gpt-6.1-sol\"",
        "[planning.metrics]\nbackend = \"codex-app-server\"\nmodel = \"metrics-model\"",
    );
    let mut c = RuntimeFile::parse(&source)
        .unwrap()
        .resolve(
            Path::new("runtime.toml"),
            PromptConfig::load(Path::new("prompts.toml")).unwrap(),
            |_| None,
        )
        .unwrap();
    assert_eq!(c.planning[&PlanningTask::Metrics].model, "metrics-model");
    assert_eq!(c.planning[&PlanningTask::Persona].model, "gpt-6.1-sol");
    assert_eq!(c.planning[&PlanningTask::Events].model, "gpt-6.1-sol");
    c.planning.remove(&PlanningTask::Metrics);
    assert!(c.validate_prompts(&c.prompts).is_err());
}
#[test]
fn function_prompts_are_loaded_without_heading_conventions() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("persona.md");
    std::fs::write(
        &file,
        "arbitrary headings and entirely independent instructions",
    )
    .unwrap();
    let source = include_str!("../prompts.toml")
        .replace("prompts/planning/persona.md", file.to_str().unwrap());
    let p = PromptConfig::parse(&source, Path::new(".")).unwrap();
    let map = &p.planner.unwrap().instructions;
    assert!(map[&PlanningTask::Persona].contains("entirely independent"));
    assert!(!map[&PlanningTask::Metrics].contains("entirely independent"));
    assert!(
        PromptConfig::parse(
            &source.replacen("history_window = 8\n", "", 1),
            Path::new(".")
        )
        .is_err()
    );
}
#[test]
fn opening_count_does_not_change_setup_or_payoff_requests() {
    let mut config = PromptConfig::load(Path::new("prompts.toml"))
        .unwrap()
        .drama_designer
        .unwrap()
        .event_designer;
    config.opening.candidate_count = 1;
    let input = serde_json::json!({"player_character":"嘉祥"});
    for (phase, count) in [
        (DesignerPhase::Opening, 1),
        (DesignerPhase::Setups, 5),
        (DesignerPhase::Payoff, 5),
    ] {
        let request = designer_request(phase, &config, input.clone()).unwrap();
        let payload: serde_json::Value = serde_json::from_str(&request.input.text()).unwrap();
        assert_eq!(payload["candidate_count"], count);
    }
}
#[test]
fn prompt_config_rejects_old_shape_and_missing_explicit_fields() {
    let source = include_str!("../prompts.toml");
    assert!(
        PromptConfig::parse(
            &source.replacen("version = 17", "version = 16", 1),
            Path::new(".")
        )
        .is_err()
    );
    assert!(
        PromptConfig::parse(
            &source.replacen("sampling_seed = \"branch\"\n", "", 1),
            Path::new(".")
        )
        .is_err()
    );
}

#[test]
fn disabled_balance_does_not_require_its_provider_credentials() {
    let mut file: toml::Value = toml::from_str(include_str!("../runtime.toml")).unwrap();
    file["balance"]["backend"] = toml::Value::String("gemini".into());
    let mut prompts = PromptConfig::load(Path::new("prompts.toml")).unwrap();
    prompts.corrector.balance = None;
    let config = RuntimeFile::parse(&toml::to_string(&file).unwrap())
        .unwrap()
        .resolve(Path::new("runtime.toml"), prompts, |_| None)
        .unwrap();
    assert_eq!(config.balance.backend, nekos::config::BackendConfig::Gemini);
}

#[tokio::test]
async fn assembled_planning_client_keeps_its_explicit_store_and_native_session() {
    use nekos::{
        inference::{
            Authority, LogicalContext,
            types::{CallOptions, StructuredRequest},
        },
        storage::Storage,
    };
    use serde_json::json;
    let mut config = RuntimeFile::load(Path::new("runtime.toml")).unwrap();
    config.infrastructure.codex_bin = env!("CARGO_BIN_EXE_fake_codex").into();
    let temp = tempfile::tempdir().unwrap();
    let store = Storage::open(temp.path().join("test.sqlite"))
        .await
        .unwrap();
    let client = config.planning[&PlanningTask::Metrics]
        .build_structured(&config.infrastructure, Some(&store))
        .unwrap();
    let input = "current";
    let context = LogicalContext::snapshot(
        input.into(),
        Some(Authority {
            session_id: "factory-session".into(),
            lane: "metrics-function".into(),
            context_revision: 0,
            parent_turn_id: None,
            attempt_id: Some("factory-attempt".into()),
            request_id: "factory-request".into(),
            committed_turn_ids: vec![],
        }),
    );
    let request = StructuredRequest {
        logical_context: Some(context),
        name: "metrics-independent".into(),
        instructions: "Return the greeting.".into(),
        developer_instructions: String::new(),
        input: input.into(),
        schema: json!({"type":"object","properties":{"greeting":{"type":"string"}},"required":["greeting"],"additionalProperties":false}),
        options: CallOptions::default(),
    };
    assert_eq!(
        client.complete(&request).await.unwrap().value["greeting"],
        "hello"
    );
    let records = store
        .backend_conversations_for_session("factory-session")
        .await
        .unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].authority.lane, "metrics-function");
}

#[test]
fn voice_configuration_is_independent_of_character_audit_presence() {
    let mut p = PromptConfig::load(Path::new("prompts.toml")).unwrap();
    for audit in &mut p.corrector.audits {
        if audit.task == nekos::components::review::client::AuditTask::Character {
            audit.task = nekos::components::review::client::AuditTask::General;
        }
    }
    p.validate().unwrap();
    let mut config = RuntimeFile::parse(include_str!("../runtime.toml"))
        .unwrap()
        .resolve(Path::new("runtime.toml"), p, |_| None)
        .unwrap();
    config.voice.model = "independent-voice-model".into();
    assert_eq!(config.audits["stable_character"].model, "gpt-6.1-sol");
    assert_eq!(config.voice.model, "independent-voice-model");
}

use nekos::config::Error as ConfigError;
use nekos::{
    components::planning::{
        PlanningTask,
        designer::{DesignerPhase, designer_request},
    },
    config::{BackendKind, RuntimeConfigFile},
    prompt_config::BehaviorConfig,
};
use std::path::Path;
use strum::VariantArray;

fn enabled_gemini() -> toml::Value {
    toml::from_str(
        r#"
enabled = true
api_key_env = "GEMINI_API_KEY"
api_base = "https://generativelanguage.googleapis.com/v1beta"
proxy = "none"
bind_address = "none"
max_attempts = 3
"#,
    )
    .unwrap()
}

fn resolve_diagnostic(
    file: &toml::Value,
    environment: impl FnMut(&str) -> Option<String>,
) -> anyhow::Error {
    RuntimeConfigFile::parse(&toml::to_string(file).unwrap())
        .unwrap()
        .resolve(
            Path::new("chosen-runtime.toml"),
            BehaviorConfig::load(Path::new("prompts.toml")).unwrap(),
            environment,
        )
        .err()
        .unwrap()
        .into()
}

#[test]
fn missing_credentials_report_actual_environment_names_and_function_bindings() {
    for kind in BackendKind::VARIANTS.iter().copied().filter(|backend| {
        matches!(
            backend,
            BackendKind::Gemini
                | BackendKind::Openai
                | BackendKind::Openrouter
                | BackendKind::Deepseek
        )
    }) {
        let backend = kind.configuration_key();
        let mut file: toml::Value = toml::from_str(include_str!("../runtime.toml")).unwrap();
        let mut settings = enabled_gemini();
        if backend != "gemini" {
            settings.as_table_mut().unwrap().remove("proxy");
            settings.as_table_mut().unwrap().remove("bind_address");
        }
        settings["api_key_env"] = toml::Value::String("MY_CUSTOM_TOKEN".into());
        file["llm_backends"][backend] = settings;
        file["draft"]["backend"] = toml::Value::String(backend.into());
        file["draft"]["reasoning_effort"] = toml::Value::String("none".into());
        let error = resolve_diagnostic(&file, |name| {
            assert_eq!(name, "MY_CUSTOM_TOKEN");
            None
        });
        let rendered = format!("{error:#}");
        assert!(rendered.contains("chosen-runtime.toml"));
        assert!(rendered.contains(&format!("llm_backends.{backend}.api_key_env")));
        assert!(rendered.contains("MY_CUSTOM_TOKEN"));
        assert!(rendered.contains("configuration field draft"));
        assert!(error.chain().any(|cause| matches!(cause.downcast_ref::<ConfigError>(), Some(ConfigError::MissingCredential(missing)) if missing.backend == kind)), "{error:?}");
    }
}

#[test]
fn unused_backend_defers_credential_failure_with_its_actual_environment_name() {
    let mut file: toml::Value = toml::from_str(include_str!("../runtime.toml")).unwrap();
    let mut settings = enabled_gemini();
    settings["api_key_env"] = toml::Value::String("OPTIONAL_EXPERIMENT_TOKEN".into());
    file["llm_backends"]["gemini"] = settings;
    let config = RuntimeConfigFile::parse(&toml::to_string(&file).unwrap())
        .unwrap()
        .resolve(
            Path::new("chosen-runtime.toml"),
            BehaviorConfig::load(Path::new("prompts.toml")).unwrap(),
            |_| None,
        )
        .unwrap();
    // Experiments can select a backend that no active production function uses.
    let error = anyhow::Error::new(
        config
            .llm_backends
            .gemini
            .as_ref()
            .unwrap()
            .api_key
            .value()
            .err()
            .unwrap(),
    );
    let rendered = format!("{error:#}");
    assert!(rendered.contains("llm_backends.gemini.api_key_env"));
    assert!(rendered.contains("OPTIONAL_EXPERIMENT_TOKEN"));
}

#[test]
fn validation_errors_keep_fields_and_typed_causes_without_credential_values() {
    use nekos::inference::Error as InferenceError;
    let mut file: toml::Value = toml::from_str(include_str!("../runtime.toml")).unwrap();
    file["llm_backends"]["gemini"] = enabled_gemini();
    file["draft"]["max_output_tokens"] = toml::Value::Integer(100);
    let error = resolve_diagnostic(&file, |_| Some("private-credential-value".into()));
    let rendered = format!("{error:#}");
    assert!(rendered.contains("chosen-runtime.toml"));
    assert!(rendered.contains("configuration field draft"));
    assert!(error.chain().any(|cause| matches!(cause.downcast_ref::<InferenceError>(), Some(InferenceError::UnsupportedCallOption { option, .. }) if option == "max_output_tokens")));
    assert!(!rendered.contains("private-credential-value"));
    assert!(!format!("{error:?}").contains("private-credential-value"));

    file["draft"]["max_output_tokens"] = toml::Value::Integer(0);
    file["llm_backends"]["codex_app_server"]["enabled"] = toml::Value::Boolean(false);
    file["llm_backends"]["codex_app_server"]
        .as_table_mut()
        .unwrap()
        .remove("bin");
    file["llm_backends"]["codex_app_server"]
        .as_table_mut()
        .unwrap()
        .remove("cache_read_ratio");
    let error = resolve_diagnostic(&file, |_| None);
    let rendered = format!("{error:#}");
    assert!(rendered.contains("configuration field planning."));
    assert!(rendered.contains("codex-app-server is disabled"));
}

#[test]
fn invalid_logging_is_located_before_credentials_are_read() {
    let mut file: toml::Value = toml::from_str(include_str!("../runtime.toml")).unwrap();
    file["logging"]["filter"] = toml::Value::String("nekos=invalid-log-level".into());
    file["llm_backends"]["gemini"] = enabled_gemini();
    let error = resolve_diagnostic(&file, |_| {
        panic!("invalid logging must fail before credential reads")
    });
    let rendered = format!("{error:#}");
    assert!(rendered.contains("chosen-runtime.toml"));
    assert!(rendered.contains("logging.filter"));
    assert!(
        error
            .chain()
            .any(<dyn std::error::Error>::is::<tracing_subscriber::filter::ParseError>)
    );
}

#[test]
fn backend_sections_require_explicit_states_and_complete_scoped_settings() {
    let file: toml::Value = toml::from_str(include_str!("../runtime.toml")).unwrap();
    for &kind in BackendKind::VARIANTS {
        let backend = kind.configuration_key();
        let mut missing = file.clone();
        missing["llm_backends"]
            .as_table_mut()
            .unwrap()
            .remove(backend);
        assert!(
            RuntimeConfigFile::parse(&toml::to_string(&missing).unwrap()).is_err(),
            "{backend}"
        );
        let mut implicit = file.clone();
        implicit["llm_backends"][backend]
            .as_table_mut()
            .unwrap()
            .remove("enabled");
        assert!(
            RuntimeConfigFile::parse(&toml::to_string(&implicit).unwrap()).is_err(),
            "{backend}"
        );
        let mut incomplete = file.clone();
        incomplete["llm_backends"][backend] = toml::from_str("enabled = true").unwrap();
        assert!(
            RuntimeConfigFile::parse(&toml::to_string(&incomplete).unwrap()).is_err(),
            "{backend}"
        );
    }
    let mut enabled = file.clone();
    enabled["llm_backends"]["gemini"] = enabled_gemini();
    for field in [
        "api_key_env",
        "api_base",
        "proxy",
        "bind_address",
        "max_attempts",
    ] {
        let mut missing = enabled.clone();
        missing["llm_backends"]["gemini"]
            .as_table_mut()
            .unwrap()
            .remove(field);
        assert!(
            RuntimeConfigFile::parse(&toml::to_string(&missing).unwrap()).is_err(),
            "{field}"
        );
    }
    enabled["llm_backends"]["gemini"]["enabled"] = toml::Value::Boolean(false);
    assert!(RuntimeConfigFile::parse(&toml::to_string(&enabled).unwrap()).is_err());
    let mut crossed = file;
    crossed["llm_backends"]["antigravity"]
        .as_table_mut()
        .unwrap()
        .insert("max_attempts".into(), toml::Value::Integer(3));
    assert!(RuntimeConfigFile::parse(&toml::to_string(&crossed).unwrap()).is_err());
}

#[test]
fn disabled_backends_skip_credentials_and_fail_when_selected() {
    let prompts = BehaviorConfig::load(Path::new("prompts.toml")).unwrap();
    let mut config = RuntimeConfigFile::parse(include_str!("../runtime.toml"))
        .unwrap()
        .resolve(Path::new("runtime.toml"), prompts, |name| {
            panic!("unexpected credential read {name}")
        })
        .unwrap()
        .into_data();
    assert!(config.llm_backends.gemini.is_none());
    assert!(config.llm_backends.openai.is_none());
    config.llm_backends.antigravity = None;
    config.llm_backends.codex_app_server = None;
    for &backend in BackendKind::VARIANTS {
        let mut client = config.draft.clone();
        client.backend = backend;
        client.reasoning_effort = "none".into();
        client.openrouter_provider =
            (backend == BackendKind::Openrouter).then(|| "test-provider".into());
        assert!(
            matches!(client.check(&config.llm_backends), Err(ConfigError::InvalidConfiguration(message)) if message.contains(backend.name()) && message.contains("disabled"))
        );
    }
    assert!(nekos::config::StartupConfig::new(config).check().is_err());
}

#[test]
fn http_backends_resolve_independent_connections_retries_and_credential_sources() {
    let mut file: toml::Value = toml::from_str(include_str!("../runtime.toml")).unwrap();
    file["llm_backends"]["gemini"] = enabled_gemini();
    for (backend, attempts) in [("openai", 2), ("openrouter", 4), ("deepseek", 5)] {
        file["llm_backends"][backend] = toml::from_str(&format!(
            "enabled = true\napi_key_env = \"{backend}_KEY\"\napi_base = \"https://{backend}.example/v1\"\nmax_attempts = {attempts}\n"
        )).unwrap();
    }
    let mut read = Vec::new();
    let config = RuntimeConfigFile::parse(&toml::to_string(&file).unwrap())
        .unwrap()
        .resolve(
            Path::new("runtime.toml"),
            BehaviorConfig::load(Path::new("prompts.toml")).unwrap(),
            |name| {
                read.push(name.to_owned());
                Some(format!("secret-{name}"))
            },
        )
        .unwrap();
    assert_eq!(
        read,
        [
            "GEMINI_API_KEY",
            "openai_KEY",
            "openrouter_KEY",
            "deepseek_KEY"
        ]
    );
    let backends = &config.llm_backends;
    assert_eq!(backends.gemini.as_ref().unwrap().max_attempts, 3);
    assert_eq!(backends.openai.as_ref().unwrap().max_attempts, 2);
    assert_eq!(backends.openrouter.as_ref().unwrap().max_attempts, 4);
    assert_eq!(backends.deepseek.as_ref().unwrap().max_attempts, 5);
    assert_eq!(
        backends.deepseek.as_ref().unwrap().api_base,
        "https://deepseek.example/v1"
    );
    assert_eq!(
        backends.openai.as_ref().unwrap().api_key.value().unwrap(),
        "secret-openai_KEY"
    );
}

#[test]
fn logging_and_llm_backends_are_explicit_separate_configuration_sections() {
    let source = include_str!("../runtime.toml");
    let file: toml::Value = toml::from_str(source).unwrap();
    for section in ["logging", "llm_backends"] {
        let mut missing = file.clone();
        missing.as_table_mut().unwrap().remove(section);
        assert!(RuntimeConfigFile::parse(&toml::to_string(&missing).unwrap()).is_err());
    }
    let mut misplaced = file.clone();
    let filter = misplaced["logging"]
        .as_table_mut()
        .unwrap()
        .remove("filter")
        .unwrap();
    misplaced["llm_backends"]
        .as_table_mut()
        .unwrap()
        .insert("log_filter".into(), filter);
    assert!(RuntimeConfigFile::parse(&toml::to_string(&misplaced).unwrap()).is_err());

    let mut old = file.clone();
    let backends = old.as_table_mut().unwrap().remove("llm_backends").unwrap();
    old.as_table_mut()
        .unwrap()
        .insert("infrastructure".into(), backends);
    assert!(RuntimeConfigFile::parse(&toml::to_string(&old).unwrap()).is_err());

    let prompts = BehaviorConfig::load(Path::new("prompts.toml")).unwrap();
    assert!(
        RuntimeConfigFile::parse(&source.replacen("version = 3", "version = 2", 1))
            .unwrap()
            .resolve(Path::new("runtime.toml"), prompts.clone(), |_| None)
            .is_err()
    );
    let config = RuntimeConfigFile::parse(source)
        .unwrap()
        .resolve(Path::new("runtime.toml"), prompts, |_| None)
        .unwrap();
    assert_eq!(config.logging.filter.to_string(), "nekos=info");
    assert_eq!(
        config.llm_backends.codex_app_server.as_ref().unwrap().bin,
        "codex"
    );
}

#[test]
fn complete_configuration_is_required_and_credentials_are_not_defaults() {
    let source = include_str!("../runtime.toml");
    assert!(
        RuntimeConfigFile::parse(&source.replacen("model = \"gemini-4-argon-low\"\n", "", 1))
            .is_err()
    );
    assert!(RuntimeConfigFile::parse(&format!("{source}\n[writer]\nmodel='old-role'\n")).is_err());
    let c = RuntimeConfigFile::parse(source)
        .unwrap()
        .resolve(
            Path::new("runtime.toml"),
            BehaviorConfig::load(Path::new("prompts.toml")).unwrap(),
            |_| None,
        )
        .unwrap();
    assert_eq!(c.draft.backend, nekos::config::BackendKind::Antigravity);
    let mut gemini: toml::Value = toml::from_str(source).unwrap();
    gemini["llm_backends"]["gemini"] = enabled_gemini();
    gemini["draft"]["backend"] = toml::Value::String("gemini".into());
    gemini["draft"]["reasoning_effort"] = toml::Value::String("none".into());
    let failure = RuntimeConfigFile::parse(&toml::to_string(&gemini).unwrap())
        .unwrap()
        .resolve(
            Path::new("runtime.toml"),
            BehaviorConfig::load(Path::new("prompts.toml")).unwrap(),
            |_| None,
        );
    let diagnostic = anyhow::Error::new(failure.err().unwrap());
    assert!(format!("{diagnostic:#}").contains("GEMINI_API_KEY"));
}
#[test]
fn function_models_are_independent_and_missing_bindings_never_inherit() {
    let source = include_str!("../runtime.toml").replace(
        "[planning.metrics]\nbackend = \"codex-app-server\"\nmodel = \"gpt-6.1-sol\"",
        "[planning.metrics]\nbackend = \"codex-app-server\"\nmodel = \"metrics-model\"",
    );
    let mut c = RuntimeConfigFile::parse(&source)
        .unwrap()
        .resolve(
            Path::new("runtime.toml"),
            BehaviorConfig::load(Path::new("prompts.toml")).unwrap(),
            |_| None,
        )
        .unwrap()
        .into_data();
    assert_eq!(c.planning[&PlanningTask::Metrics].model, "metrics-model");
    assert_eq!(c.planning[&PlanningTask::Persona].model, "gpt-6.1-sol");
    assert_eq!(c.planning[&PlanningTask::Events].model, "gpt-6.1-sol");
    for &task in PlanningTask::VARIANTS {
        if c.prompts.planning_active(task) {
            let binding = c.planning.remove(&task).unwrap();
            let error = nekos::config::StartupConfig::new(c.clone())
                .check()
                .err()
                .unwrap();
            assert!(error.to_string().contains(task.configuration_key()));
            c.planning.insert(task, binding);
        }
    }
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
    let p = BehaviorConfig::load_from_str(&source, Path::new(".")).unwrap();
    let map = &p.planner.unwrap().instructions;
    assert!(map[&PlanningTask::Persona].contains("entirely independent"));
    assert!(!map[&PlanningTask::Metrics].contains("entirely independent"));
    assert!(
        BehaviorConfig::load_from_str(
            &source.replacen("history_window = 8\n", "", 1),
            Path::new(".")
        )
        .is_err()
    );
}
#[test]
fn opening_count_does_not_change_setup_or_payoff_requests() {
    let mut config = BehaviorConfig::load(Path::new("prompts.toml"))
        .unwrap()
        .drama_designer
        .unwrap()
        .into_data()
        .event_designer;
    config.opening.candidate_count = 1;
    let input = serde_json::json!({"player_character":"嘉祥"});
    for (phase, count) in [
        (DesignerPhase::Opening, 1),
        (DesignerPhase::Setups, 5),
        (DesignerPhase::Payoff, 5),
    ] {
        let request = designer_request(phase, &config, "嘉祥", &input).unwrap();
        let payload: serde_json::Value = serde_json::from_str(&request.input.text()).unwrap();
        assert_eq!(payload["candidate_count"], count);
    }
}
#[test]
fn prompt_config_rejects_old_shape_and_missing_explicit_fields() {
    let source = include_str!("../prompts.toml");
    assert!(
        BehaviorConfig::load_from_str(
            &source.replacen("version = 17", "version = 16", 1),
            Path::new(".")
        )
        .is_err()
    );
    assert!(
        BehaviorConfig::load_from_str(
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
    let mut prompts = BehaviorConfig::load(Path::new("prompts.toml")).unwrap();
    prompts.corrector.balance.policy = None;
    let config = RuntimeConfigFile::parse(&toml::to_string(&file).unwrap())
        .unwrap()
        .resolve(Path::new("runtime.toml"), prompts, |_| None)
        .unwrap();
    assert_eq!(config.balance.backend, nekos::config::BackendKind::Gemini);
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
    let mut config = RuntimeConfigFile::load(Path::new("runtime.toml"))
        .unwrap()
        .into_data();
    config.llm_backends.codex_app_server.as_mut().unwrap().bin =
        env!("CARGO_BIN_EXE_fake_codex").into();
    let temp = tempfile::tempdir().unwrap();
    let store = Storage::open(temp.path().join("test.sqlite"))
        .await
        .unwrap();
    let client = config.planning[&PlanningTask::Metrics]
        .clone()
        .check(&config.llm_backends)
        .unwrap()
        .prepare()
        .unwrap()
        .build_structured(Some(&store))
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
    let mut p = BehaviorConfig::load(Path::new("prompts.toml")).unwrap();
    for audit in &mut p.corrector.audits {
        if audit.task == nekos::components::review::client::AuditTask::Character {
            audit.task = nekos::components::review::client::AuditTask::General;
        }
    }
    p.validate().unwrap();
    let mut config = RuntimeConfigFile::parse(include_str!("../runtime.toml"))
        .unwrap()
        .resolve(Path::new("runtime.toml"), p, |_| None)
        .unwrap()
        .into_data();
    config.voice.model = "independent-voice-model".into();
    let config = nekos::config::StartupConfig::new(config).check().unwrap();
    assert_eq!(config.audits["stable_character"].model, "gpt-6.1-sol");
    assert_eq!(config.voice.model, "independent-voice-model");
}

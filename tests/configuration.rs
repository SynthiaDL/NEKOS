use nekos_inference::types::StructuredClient;
mod common;
use common::RuntimeFixture;
use nekos::config::Error as ConfigError;
use nekos::{
    components::planning::PlanningTask,
    components::review::{AuditId, client::AuditTask, config::file::ReviewConfigFile},
    config::{BackendKind, prepare_client},
};

use std::path::Path;
use strum::VariantArray;

fn resolve_diagnostic(file: &toml::Value) -> anyhow::Error {
    let runtime_fixture = RuntimeFixture::new();
    runtime_fixture
        .parse(&toml::to_string(file).unwrap())
        .unwrap()
        .resolve(Path::new("chosen-runtime.toml"))
        .err()
        .unwrap()
        .into()
}

fn valid_client_json(kind: BackendKind) -> serde_json::Value {
    match kind {
        BackendKind::ClaudeCode | BackendKind::Antigravity | BackendKind::CodexAppServer => {
            serde_json::json!({
                "backend": kind.wire_id(),
                "model": "test-model",
                "reasoning_effort": "low",
            })
        }
    }
}

#[test]
fn independent_factory_checks_programmatic_settings_and_disabled_backends() {
    use nekos::config::{BackendSettings, CliSettings, ClientConfig};
    let runtime_fixture = RuntimeFixture::new();
    let config = crate::common::load_config(Path::new("runtime.toml"), &runtime_fixture).unwrap();
    let backends = config.llm_backends.clone().resolve(Path::new(".")).unwrap();
    let mut client = config.draft.clone();
    client.model_mut().clear();
    assert!(matches!(
        prepare_client(client, &backends),
        Err(ConfigError::InvalidConfiguration(message)) if message == "model must be set"
    ));

    let client = ClientConfig::new(
        BackendSettings::Antigravity(CliSettings {
            reasoning_effort: " \t ".into(),
        }),
        "test-model".into(),
    );
    assert!(matches!(
        prepare_client(client, &backends),
        Err(ConfigError::InvalidConfiguration(message)) if message == "reasoning_effort must be set"
    ));

    let disabled_client = ClientConfig::new(
        BackendSettings::ClaudeCode(CliSettings {
            reasoning_effort: "low".into(),
        }),
        "test-model".into(),
    );
    assert!(matches!(
        prepare_client(disabled_client, &backends),
        Err(ConfigError::InvalidConfiguration(message))
            if message.contains("claude-code") && message.contains("disabled")
    ));
}

#[test]
fn audit_ids_are_checked_at_both_configuration_boundaries() {
    let runtime_fixture = RuntimeFixture::new();
    for invalid in ["", " \t "] {
        let mut review: toml::Value = toml::from_str(include_str!("../review.toml")).unwrap();
        review["audits"][0]["id"] = invalid.into();
        let error = ReviewConfigFile::parse(&toml::to_string(&review).unwrap())
            .err()
            .unwrap();
        assert!(error.to_string().contains("audit id must not be empty"));

        let mut runtime: toml::Value = toml::from_str(include_str!("../runtime.toml")).unwrap();
        let bindings = runtime["audits"].as_table_mut().unwrap();
        let client = bindings.remove("continuity_provenance").unwrap();
        bindings.insert(invalid.into(), client);
        let error = runtime_fixture
            .parse(&toml::to_string(&runtime).unwrap())
            .err()
            .unwrap();
        assert!(error.to_string().contains("audit id must not be empty"));
    }
}

#[test]
fn review_requires_v10_and_explicit_id_fields_while_rejecting_revision_continuity_metadata() {
    let source = include_str!("../review.toml");
    for stale in [3, 4, 5, 6, 7, 8, 9] {
        let error = ReviewConfigFile::parse(&source.replacen(
            "version = 10",
            &format!("version = {stale}"),
            1,
        ))
        .err()
        .unwrap();
        assert!(error.to_string().contains("only v10 is supported"));
    }
    // v4 split every function into instructions and a separate question file.
    for table in ["verification", "revision_continuity", "repetition"] {
        let mut legacy: toml::Value = toml::from_str(source).unwrap();
        legacy[table]
            .as_table_mut()
            .unwrap()
            .insert("question_file".into(), "question.md".into());
        assert!(ReviewConfigFile::parse(&toml::to_string(&legacy).unwrap()).is_err());
    }
    for (array, index) in [("audits", 0), ("expression_tasks", 0)] {
        let mut legacy: toml::Value = toml::from_str(source).unwrap();
        legacy[array][index]
            .as_table_mut()
            .unwrap()
            .insert("question_file".into(), "question.md".into());
        assert!(ReviewConfigFile::parse(&toml::to_string(&legacy).unwrap()).is_err());
    }
    assert!(ReviewConfigFile::parse(&source.replace("id = ", "name = ")).is_err());
    let mut review: toml::Value = toml::from_str(source).unwrap();
    review["audits"][0].as_table_mut().unwrap().remove("id");
    assert!(ReviewConfigFile::parse(&toml::to_string(&review).unwrap()).is_err());

    for (legacy_key, legacy_val) in [("id", "revision_continuity"), ("task", "continuity")] {
        let mut legacy: toml::Value = toml::from_str(source).unwrap();
        legacy["revision_continuity"]
            .as_table_mut()
            .unwrap()
            .insert(legacy_key.into(), legacy_val.into());
        assert!(ReviewConfigFile::parse(&toml::to_string(&legacy).unwrap()).is_err());
    }
}

#[test]
fn same_task_audits_keep_distinct_bindings_when_ids_and_order_change() {
    let runtime_fixture = RuntimeFixture::new();
    let mut config =
        crate::common::load_config(Path::new("runtime.toml"), &runtime_fixture).unwrap();
    let general: Vec<_> = config
        .review
        .audits
        .iter()
        .filter(|audit| audit.task == AuditTask::General)
        .take(2)
        .map(|audit| audit.id.clone())
        .collect();
    assert_eq!(general.len(), 2);
    *config.audits.get_mut(&general[0]).unwrap().model_mut() = "first-model".into();
    *config.audits.get_mut(&general[1]).unwrap().model_mut() = "second-model".into();
    let codex_windows = &mut config
        .llm_backends
        .codex_app_server
        .as_mut()
        .unwrap()
        .model_context_windows;
    codex_windows.insert("first-model".into(), 450_000);
    codex_windows.insert("second-model".into(), 450_000);
    let replacement = AuditId::new("arbitrary-instance-id").unwrap();
    config
        .review
        .audits
        .iter_mut()
        .find(|audit| audit.id == general[0])
        .unwrap()
        .id = replacement.clone();
    let client = config.audits.remove(&general[0]).unwrap();
    config.audits.insert(replacement.clone(), client);
    config.review.audits.reverse();

    let checked = config
        .into_unchecked()
        .and_then(nekos::config::StartupConfig::check)
        .unwrap();
    assert_eq!(checked.audits()[&replacement].model(), "first-model");
    assert_eq!(checked.audits()[&general[1]].model(), "second-model");
    assert!(!checked.audits().contains_key(&general[0]));
}

#[test]
fn audit_bindings_reject_duplicate_missing_and_unknown_ids() {
    let runtime_fixture = RuntimeFixture::new();
    let config = crate::common::load_config(Path::new("runtime.toml"), &runtime_fixture).unwrap();
    let id = config.review.audits[1].id.clone();
    let mut duplicate = config.clone();
    duplicate.review.audits[2].id = id.clone();
    let error = duplicate
        .into_unchecked()
        .and_then(nekos::config::StartupConfig::check)
        .err()
        .unwrap();
    assert!(
        error
            .to_string()
            .contains(&format!("duplicate audit id {id}"))
    );

    let mut missing = config.clone();
    missing.audits.remove(&id);
    let error = missing
        .into_unchecked()
        .and_then(nekos::config::StartupConfig::check)
        .err()
        .unwrap();
    assert!(
        error
            .to_string()
            .contains(&format!("missing client for audits.{id}"))
    );

    let mut unknown = config;
    unknown.audits.insert(
        AuditId::new("unconfigured").unwrap(),
        unknown.audits[&id].clone(),
    );
    let error = unknown
        .into_unchecked()
        .and_then(nekos::config::StartupConfig::check)
        .err()
        .unwrap();
    assert!(
        error
            .to_string()
            .contains("unknown audit client audits.unconfigured")
    );
}

#[test]
fn validation_errors_keep_fields_and_typed_causes() {
    let runtime_fixture = RuntimeFixture::new();
    let mut file: toml::Value = toml::from_str(include_str!("../runtime.toml")).unwrap();

    let mut invalid_schema = file.clone();
    invalid_schema["draft"]
        .as_table_mut()
        .unwrap()
        .insert("max_output_tokens".into(), toml::Value::Integer(100));
    let temp = tempfile::tempdir().unwrap();
    let bad_path = temp.path().join("chosen-runtime.toml");
    std::fs::write(&bad_path, toml::to_string(&invalid_schema).unwrap()).unwrap();
    let parse_error = anyhow::Error::new(runtime_fixture.load(&bad_path).err().unwrap());
    let parse_rendered = format!("{parse_error:#}");
    assert!(parse_rendered.contains("chosen-runtime.toml"));
    assert!(parse_rendered.contains("draft"));
    assert!(parse_rendered.contains("max_output_tokens"));

    file["draft"]["reasoning_effort"] = toml::Value::String(" \t ".into());
    let error = resolve_diagnostic(&file);
    let rendered = format!("{error:#}");
    assert!(rendered.contains("chosen-runtime.toml"));
    assert!(rendered.contains("configuration field draft"));
    assert!(error.chain().any(|cause| matches!(
        cause.downcast_ref::<ConfigError>(),
        Some(ConfigError::InvalidConfiguration(msg)) if msg == "reasoning_effort must be set"
    )));

    file["draft"]["reasoning_effort"] = toml::Value::String("low".into());
    let mut disabled = toml::map::Map::new();
    disabled.insert("enabled".into(), toml::Value::Boolean(false));
    file["llm_backends"]["codex_app_server"] = toml::Value::Table(disabled);
    let error = resolve_diagnostic(&file);
    let rendered = format!("{error:#}");
    assert!(rendered.contains("configuration field planning."));
    assert!(rendered.contains("codex-app-server is disabled"));
}

#[test]
fn invalid_logging_is_located_at_the_runtime_file_boundary() {
    let mut file: toml::Value = toml::from_str(include_str!("../runtime.toml")).unwrap();
    file["logging"]["filter"] = toml::Value::String("nekos=invalid-log-level".into());
    let error = resolve_diagnostic(&file);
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
    let runtime_fixture = RuntimeFixture::new();
    let file: toml::Value = toml::from_str(include_str!("../runtime.toml")).unwrap();
    for &kind in BackendKind::VARIANTS {
        let backend = kind.backends_table_key();
        let mut missing = file.clone();
        missing["llm_backends"]
            .as_table_mut()
            .unwrap()
            .remove(backend);
        assert!(
            runtime_fixture
                .parse(&toml::to_string(&missing).unwrap())
                .is_err(),
            "{backend}"
        );
        let mut implicit = file.clone();
        implicit["llm_backends"][backend]
            .as_table_mut()
            .unwrap()
            .remove("enabled");
        assert!(
            runtime_fixture
                .parse(&toml::to_string(&implicit).unwrap())
                .is_err(),
            "{backend}"
        );
        let mut incomplete = file.clone();
        incomplete["llm_backends"][backend] = toml::from_str("enabled = true").unwrap();
        assert!(
            runtime_fixture
                .parse(&toml::to_string(&incomplete).unwrap())
                .is_err(),
            "{backend}"
        );
    }
    let mut disabled_with_fields = file.clone();
    disabled_with_fields["llm_backends"]["antigravity"]["enabled"] = toml::Value::Boolean(false);
    assert!(
        runtime_fixture
            .parse(&toml::to_string(&disabled_with_fields).unwrap())
            .is_err()
    );
    let mut crossed = file.clone();
    crossed["llm_backends"]["antigravity"]
        .as_table_mut()
        .unwrap()
        .insert("max_attempts".into(), toml::Value::Integer(3));
    assert!(
        runtime_fixture
            .parse(&toml::to_string(&crossed).unwrap())
            .is_err()
    );
    for removed in ["gemini", "openai", "openrouter", "deepseek"] {
        let mut with_removed = file.clone();
        with_removed["llm_backends"]
            .as_table_mut()
            .unwrap()
            .insert(removed.into(), toml::from_str("enabled = false").unwrap());
        assert!(
            runtime_fixture
                .parse(&toml::to_string(&with_removed).unwrap())
                .is_err(),
            "removed backend {removed} must be rejected under [llm_backends]"
        );
    }
}

#[test]
fn disabled_backends_fail_when_selected() {
    let runtime_fixture = RuntimeFixture::new();
    let mut config: crate::common::StartupFixture = runtime_fixture
        .parse(include_str!("../runtime.toml"))
        .unwrap()
        .resolve(Path::new("runtime.toml"))
        .unwrap()
        .into();
    assert!(config.llm_backends.claude_code.is_none());
    config.llm_backends.antigravity = None;
    config.llm_backends.codex_app_server = None;
    let checked_backends = config.llm_backends.clone().resolve(Path::new(".")).unwrap();
    for &backend in BackendKind::VARIANTS {
        let mut json = valid_client_json(backend);
        json["model"] = config.draft.model().clone().into();
        let client: nekos::config::ClientConfig = serde_json::from_value(json).unwrap();
        assert!(
            matches!(prepare_client(client, &checked_backends), Err(ConfigError::InvalidConfiguration(message)) if message.contains(backend.wire_id()) && message.contains("disabled"))
        );
    }
    assert!(
        config
            .into_unchecked()
            .and_then(nekos::config::StartupConfig::check)
            .is_err()
    );
}

#[test]
fn logging_and_llm_backends_are_explicit_separate_configuration_sections() {
    let runtime_fixture = RuntimeFixture::new();
    let source = include_str!("../runtime.toml");
    let file: toml::Value = toml::from_str(source).unwrap();
    for section in ["logging", "llm_backends"] {
        let mut missing = file.clone();
        missing.as_table_mut().unwrap().remove(section);
        assert!(
            runtime_fixture
                .parse(&toml::to_string(&missing).unwrap())
                .is_err()
        );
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
    assert!(
        runtime_fixture
            .parse(&toml::to_string(&misplaced).unwrap())
            .is_err()
    );

    let mut old = file;
    let backends = old.as_table_mut().unwrap().remove("llm_backends").unwrap();
    old.as_table_mut()
        .unwrap()
        .insert("infrastructure".into(), backends);
    assert!(
        runtime_fixture
            .parse(&toml::to_string(&old).unwrap())
            .is_err()
    );

    for stale in [18, 19] {
        assert!(
            runtime_fixture
                .parse(&source.replacen("version = 20", &format!("version = {stale}"), 1))
                .unwrap()
                .resolve(Path::new("runtime.toml"))
                .is_err()
        );
    }
    let config = runtime_fixture
        .parse(source)
        .unwrap()
        .resolve(Path::new("runtime.toml"))
        .unwrap();
    assert_eq!(config.logging().filter.to_string(), "nekos=warn");
    assert_eq!(
        Path::new(
            config
                .llm_backends()
                .codex_app_server()
                .unwrap()
                .bin()
        )
        .file_name(),
        Some(std::ffi::OsStr::new("codex"))
    );
}

#[test]
fn complete_configuration_is_required_and_removed_http_backends_are_rejected() {
    let runtime_fixture = RuntimeFixture::new();
    let source = include_str!("../runtime.toml").replace("\r\n", "\n");
    let without_model = source.replacen("model = \"gemini-4-neon-low\"\n", "", 1);
    assert_ne!(without_model, source);
    assert!(runtime_fixture.parse(&without_model).is_err());
    assert!(
        runtime_fixture
            .parse(&format!("{source}\n[writer]\nmodel='old-role'\n"))
            .is_err()
    );
    let c = runtime_fixture
        .parse(&source)
        .unwrap()
        .resolve(Path::new("runtime.toml"))
        .unwrap();
    assert_eq!(
        c.draft().backend().kind(),
        nekos::config::BackendKind::Antigravity
    );
    for removed in ["gemini", "openai", "openrouter", "deepseek"] {
        let mut with_removed: toml::Value = toml::from_str(&source).unwrap();
        let draft = with_removed["draft"].as_table_mut().unwrap();
        draft.insert("backend".into(), toml::Value::String(removed.into()));
        assert!(
            runtime_fixture
                .parse(&toml::to_string(&with_removed).unwrap())
                .is_err(),
            "removed client backend {removed} must be rejected"
        );
    }
}
#[test]
fn function_models_are_independent_and_missing_bindings_never_inherit() {
    let runtime_fixture = RuntimeFixture::new();
    let source = include_str!("../runtime.toml")
        .replace(
            "[planning.interaction]\nbackend = \"codex-app-server\"\nmodel = \"gpt-6.2-sol\"",
            "[planning.interaction]\nbackend = \"codex-app-server\"\nmodel = \"interaction-model\"",
        )
        .replace(
            "\"gpt-6.2-sol\" = 450000",
            "\"gpt-6.2-sol\" = 450000, \"interaction-model\" = 450000",
        );
    let mut c: crate::common::StartupFixture = runtime_fixture
        .parse(&source)
        .unwrap()
        .resolve(Path::new("runtime.toml"))
        .unwrap()
        .into();
    assert_eq!(
        c.planning[&PlanningTask::Interaction].model(),
        "interaction-model"
    );
    assert_eq!(c.planning[&PlanningTask::Persona].model(), "gpt-6.2-sol");
    assert_eq!(c.planning[&PlanningTask::Events].model(), "gpt-6.2-sol");
    for &task in PlanningTask::VARIANTS {
        if c.planning_enabled(task) {
            let binding = c.planning.remove(&task).unwrap();
            let error = c
                .clone()
                .into_unchecked()
                .and_then(nekos::config::StartupConfig::check)
                .err()
                .unwrap();
            assert!(error.to_string().contains(task.configuration_key()));
            c.planning.insert(task, binding);
        }
    }
}
#[test]
fn function_prompts_are_loaded_without_heading_conventions() {
    let runtime_fixture = RuntimeFixture::new();
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("persona.md");
    std::fs::write(
        &file,
        "arbitrary headings and entirely independent instructions",
    )
    .unwrap();
    let base_source = include_str!("../planning.toml").replace("\r\n", "\n");
    let toml_file_path = toml::Value::String(file.to_str().unwrap().to_owned()).to_string();
    let source = base_source.replace("\"prompts/planning/persona.md\"", &toml_file_path);
    assert_ne!(source, base_source);
    let p = crate::common::config_with_source(
        "planning_config",
        &source,
        Path::new("."),
        &runtime_fixture,
    )
    .unwrap();
    let map = &p.planner.unwrap().instructions;
    assert!(map[&PlanningTask::Persona].contains("entirely independent"));
    assert!(!map[&PlanningTask::Interaction].contains("entirely independent"));
    let without_history = source.replacen(
        "history = { compaction_limit = 65000, retain_turns = 8 }\n",
        "",
        1,
    );
    assert_ne!(without_history, source);
    assert!(
        crate::common::config_with_source(
            "planning_config",
            &without_history,
            Path::new("."),
            &runtime_fixture
        )
        .is_err()
    );
}
#[test]
fn prompt_config_rejects_old_shape_and_missing_explicit_fields() {
    use nekos::components::planning::config::file::PlanningConfigFile;
    let runtime_fixture = RuntimeFixture::new();
    let source = include_str!("../planning.toml").replace("\r\n", "\n");
    let obsolete_version = source.replacen("version = 17", "version = 16", 1);
    assert_ne!(obsolete_version, source);
    assert!(
        crate::common::config_with_source(
            "planning_config",
            &obsolete_version,
            Path::new("."),
            &runtime_fixture
        )
        .is_err()
    );
    let without_seed = source.replacen("sampling_seed = \"branch\"\n", "", 1);
    assert_ne!(without_seed, source);
    assert!(
        crate::common::config_with_source(
            "planning_config",
            &without_seed,
            Path::new("."),
            &runtime_fixture
        )
        .is_err()
    );
    for blank_seed in ["\"\"", "\" \\t \""] {
        assert!(
            crate::common::config_with_source(
                "planning_config",
                &source.replacen(
                    "sampling_seed = \"branch\"",
                    &format!("sampling_seed = {blank_seed}"),
                    1,
                ),
                Path::new("."),
                &runtime_fixture
            )
            .is_err()
        );
    }
    for (current, legacy) in [
        ("facet_catalog_file =", "catalog_file ="),
        (
            "cast_size_weights = { single = 1, pair = 2, trio = 1 }",
            "cast_weights = [1, 2, 1]",
        ),
        ("strong_coupling_allowed_facets =", "verbal_facets ="),
        (
            "[drama_designer.event_designer.comedy_review]",
            "[drama_designer.event_designer.review]",
        ),
        (
            "[drama_designer.event_designer.comedy_revision]",
            "[drama_designer.event_designer.revision]",
        ),
    ] {
        assert!(PlanningConfigFile::parse(&source.replacen(current, legacy, 1)).is_err());
    }
    for step in ["comedy_review", "comedy_revision"] {
        let mut with_dead_count: toml::Value = toml::from_str(&source).unwrap();
        with_dead_count["drama_designer"]["event_designer"][step]
            .as_table_mut()
            .unwrap()
            .insert("candidate_count".into(), 1.into());
        assert!(PlanningConfigFile::parse(&toml::to_string(&with_dead_count).unwrap()).is_err());
    }
}

#[test]
fn disabled_expression_task_does_not_require_its_backend_to_be_enabled() {
    let runtime_fixture = RuntimeFixture::new();
    let mut data = crate::common::load_config(Path::new("runtime.toml"), &runtime_fixture).unwrap();
    *data
        .expression_tasks
        .get_mut("argon_expression")
        .unwrap()
        .backend_mut() = nekos::config::BackendSettings::ClaudeCode(nekos::config::CliSettings {
        reasoning_effort: "low".into(),
    });
    let mut task = data.review.expression_tasks.remove(0).into_unchecked();
    task.enabled = false;
    data.review
        .expression_tasks
        .insert(0, task.check().unwrap());
    let config = data
        .into_unchecked()
        .and_then(nekos::config::StartupConfig::check)
        .unwrap();
    assert_eq!(
        config.expression_tasks()["argon_expression"]
            .backend()
            .kind(),
        BackendKind::ClaudeCode
    );
}

#[test]
fn startup_skips_invalid_settings_for_disabled_functions_during_check_and_prepare() {
    use nekos_test_fakes::{ControlSpec, FakeBackend, FakeCliFixture};
    let agy_fixture = FakeCliFixture::new(FakeBackend::Antigravity, &ControlSpec::default());
    let codex_fixture = FakeCliFixture::new(FakeBackend::Codex, &ControlSpec::default());
    let runtime_fixture = RuntimeFixture::new();
    let mut config =
        crate::common::load_config(Path::new("runtime.toml"), &runtime_fixture).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let antigravity = config.llm_backends.antigravity.as_mut().unwrap();
    antigravity.bin = agy_fixture.binary_string();
    antigravity.environment = nekos_inference::backends::environment::CliEnvironment::new(
        directory.path().join("agy-profile"),
        directory.path().join("agy-work"),
        vec![],
    );
    let codex = config.llm_backends.codex_app_server.as_mut().unwrap();
    codex.bin = codex_fixture.binary_string();
    codex.environment = nekos_inference::backends::environment::CliEnvironment::new(
        directory.path().join("codex-profile"),
        directory.path().join("codex-work"),
        vec![],
    );

    config.drama_designer = None;
    config.planner.as_mut().unwrap().relationships.enabled = false;
    config.review.expression_tasks = std::mem::take(&mut config.review.expression_tasks)
        .into_iter()
        .map(|task| {
            let mut task = task.into_unchecked();
            task.enabled = false;
            task.check().unwrap()
        })
        .collect();
    for client in config.expression_tasks.values_mut() {
        client.model_mut().clear();
    }
    for (task, client) in &mut config.planning {
        if *task != PlanningTask::Background {
            client.model_mut().clear();
        }
    }
    let checked = config
        .into_unchecked()
        .and_then(nekos::config::StartupConfig::check)
        .unwrap();
    let ready = checked.prepare().unwrap();
    assert!(
        ready.expression_tasks()["argon_expression"]
            .model()
            .is_empty()
    );
    assert!(
        !ready.planning()[&PlanningTask::Background]
            .model()
            .is_empty()
    );
    for (task, client) in ready.planning() {
        if *task != PlanningTask::Background {
            assert!(client.model().is_empty());
        }
    }
    let clients = ready.bindings();
    assert!(clients.expression_tasks.is_empty());
    assert_eq!(
        clients.planning.keys().copied().collect::<Vec<_>>(),
        vec![PlanningTask::Background]
    );
}

#[tokio::test]
async fn assembled_planning_client_keeps_its_explicit_store_and_native_session() {
    use nekos_inference::{
        Authority, LogicalContext,
        types::{CallOptions, StructuredRequest},
    };
    use nekos_storage::Storage;
    use nekos_test_fakes::{ControlSpec, FakeBackend, FakeCliFixture, TurnControl};
    use serde_json::json;
    let runtime_fixture = RuntimeFixture::new();
    let codex_fixture = FakeCliFixture::new(
        FakeBackend::Codex,
        &ControlSpec {
            default_turn: TurnControl {
                response_override: Some(json!({"greeting": "hello"})),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let mut config: crate::common::StartupFixture = runtime_fixture
        .load(Path::new("runtime.toml"))
        .unwrap()
        .into();
    config.llm_backends.codex_app_server.as_mut().unwrap().bin = codex_fixture.binary_string();
    let temp = tempfile::tempdir().unwrap();
    let store = Storage::open(temp.path().join("test.sqlite"))
        .await
        .unwrap();
    let checked_backends = config.llm_backends.clone().resolve(Path::new(".")).unwrap();
    let prepared = prepare_client(
        config.planning[&PlanningTask::Interaction].clone(),
        &checked_backends,
    )
    .unwrap();
    let binding = config.planning[&PlanningTask::Interaction].clone();
    let source = include_str!("../runtime.toml")
        .replace("context_warn_ratio = 0.90", "context_warn_ratio = 0.85");
    let mut changed: crate::common::StartupFixture = runtime_fixture
        .parse(&source)
        .unwrap()
        .resolve(Path::new("runtime.toml"))
        .unwrap()
        .into();
    let codex = changed.llm_backends.codex_app_server.as_mut().unwrap();
    codex.bin = codex_fixture.binary_string();
    let checked_changed_backends = changed
        .llm_backends
        .clone()
        .resolve(Path::new("."))
        .unwrap();
    let changed_client = prepare_client(binding, &checked_changed_backends)
        .unwrap()
        .build_structured(&store)
        .unwrap();
    // Prepared clients own their transport independently of the input configuration.
    drop(config);
    let client = prepared.clone().build_structured(&store).unwrap();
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
        input: input.into(),
        schema: json!({"type":"object","properties":{"greeting":{"type":"string"}},"required":["greeting"],"additionalProperties":false}),
        options: CallOptions::default(),
    };
    assert_eq!(client.cache_identity(), changed_client.cache_identity());
    assert_eq!(
        request.preparation_key(&client).unwrap(),
        request.preparation_key(&changed_client).unwrap()
    );
    let first = client.complete(request.clone()).await.unwrap();
    assert_eq!(first.value["greeting"], "hello");
    assert_eq!(first.usage.cached_input_tokens, 0);
    // A second adapter must share the prepared app-server process. The fake peer
    // reports cached tokens only after its first turn, even across adapters.
    let second_client = prepared.build_structured(&store).unwrap();
    let second = second_client.complete(request.clone()).await.unwrap();
    assert_eq!(second.value["greeting"], "hello");
    assert_eq!(second.usage.cached_input_tokens, 80);
    let records = store
        .backend_conversations_for_session("factory-session")
        .await
        .unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].authority.lane, "metrics-function");
}

#[test]
fn expression_task_configuration_is_independent_of_character_audit_presence() {
    let runtime_fixture = RuntimeFixture::new();
    let mut p = crate::common::load_config(Path::new("runtime.toml"), &runtime_fixture).unwrap();
    for audit in &mut p.review.audits {
        if audit.task == nekos::components::review::client::AuditTask::Character {
            audit.task = nekos::components::review::client::AuditTask::General;
        }
    }
    let mut config = p;
    *config
        .expression_tasks
        .get_mut("argon_expression")
        .unwrap()
        .model_mut() = "independent-expression-task-model".into();
    config
        .llm_backends
        .codex_app_server
        .as_mut()
        .unwrap()
        .model_context_windows
        .insert("independent-expression-task-model".into(), 450_000);
    let config = config
        .into_unchecked()
        .and_then(nekos::config::StartupConfig::check)
        .unwrap();
    assert_eq!(
        config.audits()[&nekos::components::review::AuditId::new("stable_character").unwrap()]
            .model(),
        "gpt-6.2-sol"
    );
    assert_eq!(
        config.expression_tasks()["argon_expression"].model(),
        "independent-expression-task-model"
    );
}

#[test]
fn component_files_have_independent_schemas_and_external_sources() {
    use nekos::components::planning::config::file::PlanningConfigFile;
    use nekos::components::review::config::file::ReviewConfigFile;
    use nekos::components::writing::config::file::WritingConfigFile;
    let planning = include_str!("../planning.toml");
    let writing = include_str!("../writing.toml");
    let review = include_str!("../review.toml");
    assert!(PlanningConfigFile::parse(writing).is_err());
    assert!(WritingConfigFile::parse(review).is_err());
    assert!(ReviewConfigFile::parse(planning).is_err());
    let missing = writing.replace(
        "prompts/writing/writer.md",
        "missing-writer-file.md",
    );
    assert!(
        WritingConfigFile::parse(&missing)
            .unwrap()
            .draft(Path::new("."))
            .is_err()
    );
    assert!(
        PlanningConfigFile::parse(planning)
            .unwrap()
            .planner(Path::new("."))
            .unwrap()
            .is_some()
    );
    assert!(
        !ReviewConfigFile::parse(review)
            .unwrap()
            .resolve(Path::new("."))
            .unwrap()
            .audits
            .is_empty()
    );
}

#[test]
fn writing_resources_resolve_from_the_writing_file_and_workflow_stays_in_runtime() {
    use nekos::components::writing::config::file::WritingConfigFile;
    let runtime_fixture = RuntimeFixture::new();
    let writing_source = include_str!("../writing.toml");
    for stale in [1, 2, 3, 4, 5] {
        assert!(
            WritingConfigFile::parse(&writing_source.replacen(
                "version = 6",
                &format!("version = {stale}"),
                1,
            ))
            .is_err()
        );
    }
    assert!(WritingConfigFile::parse(&writing_source.replacen("[draft]", "[writer]", 1)).is_err());
    for section in ["[draft]", "[revision]"] {
        for legacy_line in [
            "thinking_enabled = true",
            "retain_attempt_thought_signatures = true",
            "revision_thought_signatures = true",
            "suggested_options_enabled = false",
        ] {
            let with_legacy =
                writing_source.replacen(section, &format!("{section}\n{legacy_line}"), 1);
            assert!(
                WritingConfigFile::parse(&with_legacy).is_err(),
                "expected rejection for {section} {legacy_line}"
            );
        }
    }
    for blank in ["", " \t "] {
        let mut bad_reminder: toml::Value = toml::from_str(writing_source).unwrap();
        bad_reminder["draft"]["turn_reminder_file"] = blank.into();
        assert!(
            WritingConfigFile::parse(&toml::to_string(&bad_reminder).unwrap())
                .unwrap()
                .draft(Path::new("."))
                .is_err()
        );
    }

    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("draft.txt"), "draft instructions").unwrap();
    std::fs::write(
        directory.path().join("revision.txt"),
        "revision instructions",
    )
    .unwrap();
    std::fs::write(directory.path().join("reminder.txt"), "draft reminder").unwrap();
    std::fs::write(
        directory.path().join("world-boundary.md"),
        include_str!("../prompts/writing/world-boundary.md"),
    )
    .unwrap();
    std::fs::write(
        directory.path().join("draft-task.md"),
        include_str!("../prompts/writing/draft-task.md"),
    )
    .unwrap();
    std::fs::write(
        directory.path().join("revision-prompts.json"),
        include_str!("../prompts/writing/revision-prompts.json"),
    )
    .unwrap();
    let mut writing: toml::Value = toml::from_str(writing_source).unwrap();
    writing["draft"]["instructions_files"] = toml::Value::Array(vec!["draft.txt".into()]);
    writing["revision"]["instructions_files"] = toml::Value::Array(vec!["revision.txt".into()]);
    writing["draft"]["turn_reminder_file"] = "reminder.txt".into();
    writing["revision"]["turn_reminder_file"] = "none".into();
    writing["draft"]["world_boundary_file"] = "world-boundary.md".into();
    writing["draft"]["draft_task_file"] = "draft-task.md".into();
    writing["revision"]["world_boundary_file"] = "world-boundary.md".into();
    writing["revision"]["revision_prompts_file"] = "revision-prompts.json".into();
    let path = directory.path().join("writing.toml");
    std::fs::write(&path, toml::to_string(&writing).unwrap()).unwrap();
    let mut runtime: toml::Value = toml::from_str(include_str!("../runtime.toml")).unwrap();
    runtime["writing_config"] = path.display().to_string().into();
    runtime["workflow"]["max_revision_rounds"] = 5.into();
    let config = runtime_fixture
        .parse(&toml::to_string(&runtime).unwrap())
        .unwrap()
        .resolve(Path::new("runtime.toml"))
        .unwrap();
    assert_eq!(config.writer().instructions, "draft instructions");
    assert_eq!(
        config.revision_writer().instructions,
        "revision instructions"
    );
    assert_eq!(
        config.writer().turn_reminder.as_deref(),
        Some("draft reminder")
    );
    assert!(config.revision_writer().turn_reminder.is_none());
    assert_eq!(config.workflow().max_revision_rounds, 5);
}

#[test]
fn planning_windows_are_explicit_and_owned_by_planning() {
    use nekos::components::context::{HistoryPolicy, PrefixScope};
    use nekos::components::planning::config::file::PlanningConfigFile;
    let source = include_str!("../planning.toml");
    let planning = PlanningConfigFile::parse(source)
        .unwrap()
        .resolve(Path::new("."))
        .unwrap()
        .unwrap();
    assert_eq!(planning.background.history, HistoryPolicy::full());
    assert_eq!(
        planning.background.prefix_scope,
        PrefixScope::Shared("background_full".into())
    );
    assert_eq!(planning.persona_metric_window, 8);
    assert_eq!(planning.relationships_opportunity_window, 8);
    assert_eq!(planning.characterizations_metric_window, 8);
    assert_eq!(
        planning.histories.events,
        HistoryPolicy::compact(70_000, 4).unwrap()
    );
    assert_eq!(
        planning.histories.persona,
        HistoryPolicy::compact(55_000, 8).unwrap()
    );
    let drama = planning.drama().unwrap();
    let setups = &drama.event_designer().setups;
    assert_eq!(setups.max_active_hooks, 30);
    assert_eq!(setups.max_scheduled_hooks, 40);

    // Missing required per-task tables are rejected.
    for section in ["background", "persona", "events", "input_constraints"] {
        let mut missing: toml::Value = toml::from_str(source).unwrap();
        missing["planner"].as_table_mut().unwrap().remove(section);
        assert!(
            PlanningConfigFile::parse(&toml::to_string(&missing).unwrap()).is_err(),
            "missing [planner.{section}] must be rejected"
        );
    }

    // Legacy [planner.input_windows] and [drama_designer.input_windows] are rejected.
    for owner in ["planner", "drama_designer"] {
        let mut legacy: toml::Value = toml::from_str(source).unwrap();
        legacy[owner]
            .as_table_mut()
            .unwrap()
            .insert(
                "input_windows".into(),
                toml::Value::Table(toml::Table::from_iter([("events".into(), 0.into())])),
            );
        assert!(
            PlanningConfigFile::parse(&toml::to_string(&legacy).unwrap()).is_err(),
            "legacy [{owner}.input_windows] must be rejected"
        );
    }

    // Invalid setups and payoff scheduling bounds are rejected.
    for (from, to) in [
        ("max_active_hooks = 30", "max_active_hooks = 0"),
        ("max_scheduled_hooks = 40", "max_scheduled_hooks = 0"),
        ("backoff_schedule_turns = [3, 6, 12]", "backoff_schedule_turns = []"),
        ("backoff_schedule_turns = [3, 6, 12]", "backoff_schedule_turns = [0, 6]"),
        ("player_reject_backoff_turns = [6, 12]", "player_reject_backoff_turns = []"),
        ("player_reject_backoff_turns = [6, 12]", "player_reject_backoff_turns = [6, 0]"),
    ] {
        let invalid = source.replacen(from, to, 1);
        assert_ne!(invalid, source, "{from}");
        assert!(
            PlanningConfigFile::parse(&invalid)
                .and_then(|f| f.resolve_checked(Path::new(".")))
                .is_err(),
            "{from} -> {to}"
        );
    }
}

#[test]
fn startup_rejects_invalid_planning_and_drama_relationships() {
    let runtime_fixture = RuntimeFixture::new();
    let base = crate::common::load_config(Path::new("runtime.toml"), &runtime_fixture).unwrap();
    for (case, expected) in [
        (
            "disabled",
            "disabled drama must be represented by no drama configuration",
        ),
        (
            "missing_planner",
            "drama configuration requires planner characters",
        ),
        ("wrong_roster", "different planner character roster"),
    ] {
        let mut data = base.clone();
        match case {
            "disabled" => {
                let mut drama = data.drama_designer.take().unwrap().into_unchecked();
                *drama.enabled_mut() = false;
                data.drama_designer = Some(
                    drama
                        .check(&data.planner.as_ref().unwrap().characters)
                        .unwrap(),
                );
            }
            "missing_planner" => data.planner = None,
            "wrong_roster" => {
                data.planner.as_mut().unwrap().characters.pop();
            }
            _ => unreachable!(),
        }
        let error = data
            .into_unchecked()
            .and_then(nekos::config::StartupConfig::check)
            .err()
            .expect("invalid component relationship must fail before runtime assembly");
        assert!(matches!(error, ConfigError::InvalidConfiguration(_)));
        assert!(error.to_string().contains(expected), "{case}: {error}");
    }
}

#[test]
fn expression_controls_require_exact_explicit_writer_bindings_only_when_enabled() {
    let runtime_fixture = RuntimeFixture::new();
    // Disabled expression task skips writer_model, roster, and client binding checks.
    {
        let mut config =
            crate::common::load_config(Path::new("runtime.toml"), &runtime_fixture).unwrap();
        let mut task = config.review.expression_tasks.remove(0).into_unchecked();
        task.writer_model = "different-writer".into();
        task.enabled = false;
        config
            .review
            .expression_tasks
            .insert(0, task.check().unwrap());
        config.expression_tasks.remove("argon_expression");
        assert!(config.into_unchecked().unwrap().check().is_ok());
    }
    // Enabled expression task enforces exact writer_model and explicit client binding.
    {
        let enabled_review_source =
            include_str!("../review.toml").replace("enabled = false", "enabled = true");
        let enabled_review = ReviewConfigFile::parse(&enabled_review_source)
            .unwrap()
            .resolve(Path::new("."))
            .unwrap();
        let mut config =
            crate::common::load_config(Path::new("runtime.toml"), &runtime_fixture).unwrap();
        config.review = enabled_review.into_unchecked();
        let mut task = config.review.expression_tasks.remove(0).into_unchecked();
        task.writer_model = "different-writer".into();
        config
            .review
            .expression_tasks
            .insert(0, task.check().unwrap());
        let error = config.into_unchecked().unwrap().check().err().unwrap();
        assert!(error.to_string().contains("does not match draft model"));
    }
}

#[test]
fn expression_ruleset_selection_is_explicit_and_disabled_tasks_skip_external_resources() {
    let source = include_str!("../review.toml");
    let disabled = source.replace("enabled = true", "enabled = false");
    let config = ReviewConfigFile::parse(&disabled)
        .unwrap()
        .resolve(Path::new("."))
        .unwrap();
    assert!(config.expression_tasks.iter().all(|t| !t.enabled));
    {
        let file = "argon-expression-rules.json";
        let missing_when_disabled = disabled.replace(file, "missing-ruleset.toml");
        assert!(
            ReviewConfigFile::parse(&missing_when_disabled)
                .unwrap()
                .resolve(Path::new("."))
                .is_ok()
        );
        let enabled = source.replace("enabled = false", "enabled = true");
        let missing_when_enabled = enabled.replace(file, "missing-ruleset.toml");
        let error = ReviewConfigFile::parse(&missing_when_enabled)
            .unwrap()
            .resolve(Path::new("."))
            .unwrap_err();
        assert!(error.to_string().contains("missing-ruleset.toml"));
    }
    let no_binding = source.replacen("writer_model = \"gemini-4-neon-low\"", "", 1);
    assert!(ReviewConfigFile::parse(&no_binding).is_err());
}

#[test]
fn repetition_configuration_and_binding_are_explicit_and_independent() {
    let runtime_fixture = RuntimeFixture::new();
    let source = include_str!("../review.toml");
    let config = ReviewConfigFile::parse(source)
        .unwrap()
        .resolve(Path::new("."))
        .unwrap();
    assert!(config.repetition.enabled);
    assert_eq!(
        (
            config.repetition.recent_window,
            config.repetition.focus_window,
            config.repetition.replay_window
        ),
        (8, 4, 16)
    );
    assert!(
        ReviewConfigFile::parse(&source.replacen("replay_window = 16", "episode_window = 16", 1))
            .is_err()
    );
    for field in [
        "enabled",
        "actors",
        "history",
        "instructions_files",
        "revision_guidance_file",
        "recent_window",
        "focus_window",
        "replay_window",
    ] {
        let mut edited: toml::Value = toml::from_str(source).unwrap();
        edited["repetition"]["enabled"] = false.into();
        edited["repetition"].as_table_mut().unwrap().remove(field);
        assert!(
            ReviewConfigFile::parse(&toml::to_string(&edited).unwrap()).is_err(),
            "{field} must stay explicit even when disabled"
        );
    }
    for (field, value) in [
        ("focus_window", 0),
        ("focus_window", 9),
        ("recent_window", 17),
        ("replay_window", 1001),
    ] {
        let mut edited: toml::Value = toml::from_str(source).unwrap();
        edited["repetition"][field] = value.into();
        assert!(
            ReviewConfigFile::parse(&toml::to_string(&edited).unwrap())
                .unwrap()
                .resolve(Path::new("."))
                .is_err()
        );
    }
    let mut runtime: toml::Value = toml::from_str(include_str!("../runtime.toml")).unwrap();
    runtime.as_table_mut().unwrap().remove("repetition");
    assert!(
        runtime_fixture
            .parse(&toml::to_string(&runtime).unwrap())
            .is_err()
    );
    let mut startup =
        crate::common::load_config(Path::new("runtime.toml"), &runtime_fixture).unwrap();
    *startup.repetition.model_mut() = "independent-repetition-model".into();
    startup
        .llm_backends
        .codex_app_server
        .as_mut()
        .unwrap()
        .model_context_windows
        .insert("independent-repetition-model".into(), 450_000);
    let checked = startup.into_unchecked().unwrap().check().unwrap();
    assert_eq!(checked.repetition().model(), "independent-repetition-model");
    assert_ne!(checked.repetition().model(), checked.verification().model());
    assert_ne!(
        checked.repetition().model(),
        checked.expression_tasks()["argon_expression"].model()
    );
}

#[test]
fn disabled_repetition_still_validates_policy_but_does_not_validate_its_client() {
    let runtime_fixture = RuntimeFixture::new();
    let mut config =
        crate::common::load_config(Path::new("runtime.toml"), &runtime_fixture).unwrap();
    config.review.repetition.enabled = false;
    config.repetition.model_mut().clear();
    let checked = config.clone().into_unchecked().unwrap().check().unwrap();
    assert!(
        checked
            .prepare_selected_client(nekos::config::StartupClient::Repetition)
            .is_err()
    );
    config.review.repetition.focus_window = 0;
    assert!(config.into_unchecked().is_err());
}

#[test]
fn retired_planner_metrics_configuration_is_rejected() {
    use nekos::components::planning::config::file::PlanningConfigFile;
    let runtime_fixture = RuntimeFixture::new();
    let planning = include_str!("../planning.toml");
    for field in [
        "window = 8",
        "minimum_samples = 3",
        "persona_pressure = 2.0",
    ] {
        let legacy = planning.replace(
            "[drama_designer.intervention]",
            &format!("[drama_designer.intervention]\n{field}"),
        );
        assert!(PlanningConfigFile::parse(&legacy).is_err(), "{field}");
    }
    let legacy =
        include_str!("../runtime.toml").replace("[planning.persona]", "[planning.metrics]");
    assert!(runtime_fixture.parse(&legacy).is_err());
    assert!(serde_json::from_value::<PlanningTask>(serde_json::json!("metrics")).is_err());
}

#[test]
fn facet_comedy_configuration_is_explicit_and_validated_even_when_disabled() {
    let runtime_fixture = RuntimeFixture::new();
    let source = include_str!("../planning.toml");
    let config = crate::common::config_with_source(
        "planning_config",
        source,
        Path::new("."),
        &runtime_fixture,
    )
    .unwrap();
    let policy = &config
        .drama_designer
        .as_ref()
        .unwrap()
        .event_designer()
        .facet_comedy;
    assert!(policy.enabled);
    assert!((policy.probability - 0.25).abs() < f64::EPSILON);
    for enabled in [true, false] {
        let source = source.replace(
            "[drama_designer.event_designer.facet_comedy]\nenabled = true",
            &format!("[drama_designer.event_designer.facet_comedy]\nenabled = {enabled}"),
        );
        for probability in ["-0.1", "1.1", "nan", "inf", "-inf"] {
            let bad = source.replace(
                "probability = 0.25",
                &format!("probability = {probability}"),
            );
            assert!(
                crate::common::config_with_source(
                    "planning_config",
                    &bad,
                    Path::new("."),
                    &runtime_fixture
                )
                .is_err()
            );
        }
        for probability in ["0.0", "1.0"] {
            let valid = source.replace(
                "probability = 0.25",
                &format!("probability = {probability}"),
            );
            assert!(
                crate::common::config_with_source(
                    "planning_config",
                    &valid,
                    Path::new("."),
                    &runtime_fixture
                )
                .is_ok()
            );
        }
    }
    for missing in [
        source.replace(
            "[drama_designer.event_designer.facet_comedy]\nenabled = true\nprobability = 0.25\n",
            "",
        ),
        source.replace("probability = 0.25\n", ""),
        source.replace(
            "[drama_designer.event_designer.facet_comedy]\nenabled = true\n",
            "[drama_designer.event_designer.facet_comedy]\n",
        ),
    ] {
        assert!(
            crate::common::config_with_source(
                "planning_config",
                &missing,
                Path::new("."),
                &runtime_fixture
            )
            .is_err()
        );
    }
}

#[test]
fn characterization_preference_probability_and_relationship_defaults_are_explicit_and_validated() {
    let runtime_fixture = RuntimeFixture::new();
    let source = include_str!("../planning.toml");
    let config = crate::common::config_with_source(
        "planning_config",
        source,
        Path::new("."),
        &runtime_fixture,
    )
    .unwrap();
    let drama = config.drama_designer.as_ref().unwrap();
    assert!((drama.characterization_preference_probability() - 0.65).abs() < f64::EPSILON);
    assert!(
        (config
            .planner
            .as_ref()
            .unwrap()
            .relationships
            .base_probability
            - 0.0)
            .abs()
            < f64::EPSILON
    );
    assert!(
        (config
            .planner
            .as_ref()
            .unwrap()
            .relationships
            .missed_probability_step
            - 0.02)
            .abs()
            < f64::EPSILON
    );

    for drama_enabled in [true, false] {
        for char_enabled in [true, false] {
            let scoped = source
                .replace(
                    "[drama_designer]\nenabled = true",
                    &format!("[drama_designer]\nenabled = {drama_enabled}"),
                )
                .replace(
                    "characterizations_enabled = true",
                    &format!("characterizations_enabled = {char_enabled}"),
                );
            for bad_value in ["-0.1", "1.1", "nan", "inf", "-inf"] {
                let bad = scoped.replace(
                    "characterization_preference_probability = 0.65",
                    &format!("characterization_preference_probability = {bad_value}"),
                );
                assert!(
                    crate::common::config_with_source(
                        "planning_config",
                        &bad,
                        Path::new("."),
                        &runtime_fixture
                    )
                    .is_err(),
                    "drama_enabled={drama_enabled} char_enabled={char_enabled} val={bad_value}"
                );
            }
            let missing = scoped.replace("characterization_preference_probability = 0.65\n", "");
            assert!(
                crate::common::config_with_source(
                    "planning_config",
                    &missing,
                    Path::new("."),
                    &runtime_fixture
                )
                .is_err()
            );
            for boundary in ["0.0", "1.0"] {
                let ok = scoped.replace(
                    "characterization_preference_probability = 0.65",
                    &format!("characterization_preference_probability = {boundary}"),
                );
                assert!(
                    crate::common::config_with_source(
                        "planning_config",
                        &ok,
                        Path::new("."),
                        &runtime_fixture
                    )
                    .is_ok()
                );
            }
        }
    }
}

#[test]
fn repetition_actors_must_belong_to_planning_roster_when_planning_is_enabled() {
    let runtime_fixture = RuntimeFixture::new();
    let mut config =
        crate::common::load_config(Path::new("runtime.toml"), &runtime_fixture).unwrap();
    config.review.repetition.enabled = true;
    config.review.repetition.actors.push("未知路人".into());
    let err = config
        .into_unchecked()
        .and_then(nekos::config::StartupConfig::check)
        .err()
        .expect("unknown repetition actor must be rejected");
    assert!(
        err.to_string().contains("未知路人"),
        "unexpected error: {err}"
    );
}

#[test]
fn runtime_v6_client_schema_enforces_exact_per_backend_fields() {
    use nekos::config::ClientConfig;
    let runtime_fixture = RuntimeFixture::new();

    for &kind in BackendKind::VARIANTS {
        let valid = valid_client_json(kind);
        let decoded: ClientConfig = serde_json::from_value(valid.clone()).unwrap();
        assert_eq!(decoded.backend().kind(), kind);

        let keys: Vec<String> = valid.as_object().unwrap().keys().cloned().collect();
        for key in keys {
            let mut missing = valid.clone();
            missing.as_object_mut().unwrap().remove(&key);
            assert!(
                serde_json::from_value::<ClientConfig>(missing).is_err(),
                "{kind:?} must reject missing field {key}"
            );
        }

        let mut extra = valid.clone();
        extra["unexpected_field"] = true.into();
        assert!(serde_json::from_value::<ClientConfig>(extra).is_err());

        match kind {
            BackendKind::ClaudeCode | BackendKind::Antigravity | BackendKind::CodexAppServer => {
                for removed_thinking in ["backend", "enabled", "disabled"] {
                    let mut with_thinking = valid.clone();
                    with_thinking["thinking"] = removed_thinking.into();
                    assert!(
                        serde_json::from_value::<ClientConfig>(with_thinking).is_err(),
                        "{kind:?} must reject removed thinking={removed_thinking}"
                    );
                }

                let mut with_provider = valid.clone();
                with_provider["provider"] = "route".into();
                assert!(serde_json::from_value::<ClientConfig>(with_provider).is_err());

                for tokens in [serde_json::json!(128), serde_json::json!("unlimited")] {
                    let mut with_tokens = valid.clone();
                    with_tokens["max_output_tokens"] = tokens;
                    assert!(serde_json::from_value::<ClientConfig>(with_tokens).is_err());
                }
            }
        }
    }

    let mut legacy_thinking: toml::Value = toml::from_str(include_str!("../runtime.toml")).unwrap();
    legacy_thinking["draft"]
        .as_table_mut()
        .unwrap()
        .insert("thinking".into(), toml::Value::String("backend".into()));
    assert!(
        runtime_fixture
            .parse(&toml::to_string(&legacy_thinking).unwrap())
            .is_err()
    );

    let mut legacy_v5: toml::Value = toml::from_str(include_str!("../runtime.toml")).unwrap();
    let draft = legacy_v5["draft"].as_table_mut().unwrap();
    draft.insert("provider".into(), toml::Value::String(String::new()));
    draft.insert("max_output_tokens".into(), toml::Value::Integer(0));
    assert!(
        runtime_fixture
            .parse(&toml::to_string(&legacy_v5).unwrap())
            .is_err()
    );
}

#[test]
fn backend_settings_reject_blank_binaries_and_zero_timeouts() {
    let runtime_fixture = RuntimeFixture::new();
    let base: toml::Value = toml::from_str(include_str!("../runtime.toml")).unwrap();

    for cli in ["claude_code", "antigravity", "codex_app_server"] {
        for blank in ["", " \t "] {
            let claude_work = tempfile::tempdir().unwrap();
            let mut file = base.clone();
            let table = file["llm_backends"][cli].as_table_mut().unwrap();
            table.insert("enabled".into(), true.into());
            table.insert("bin".into(), blank.into());
            if cli == "claude_code" {
                table.insert("turn_timeout_seconds".into(), 120.into());
                table.insert("context_warn_ratio".into(), 0.80.into());
                table.insert("context_error_ratio".into(), 0.90.into());
                table.insert(
                    "model_context_windows".into(),
                    toml::Value::Table(toml::Table::from_iter([("sonnet".into(), 200_000.into())])),
                );
                let mut environment = base["llm_backends"]["antigravity"]["environment"].clone();
                environment["profile_dir"] = ".nekos/backends/claude_code".into();
                environment["work_dir"] = claude_work
                    .path()
                    .join("claude-work")
                    .to_str()
                    .unwrap()
                    .into();
                table.insert("environment".into(), environment);
            }
            let failure = runtime_fixture
                .parse(&toml::to_string(&file).unwrap())
                .unwrap()
                .resolve(Path::new("runtime.toml"))
                .err()
                .expect("blank CLI binary must be rejected");
            let diagnostic = format!("{:#}", anyhow::Error::new(failure));
            assert!(
                diagnostic.contains(&format!("llm_backends.{cli}.bin")),
                "{diagnostic}"
            );
            assert!(
                diagnostic.contains("value must not be blank"),
                "{diagnostic}"
            );
        }
    }

    // Unknown codex_app_server fields are rejected at parse time.
    {
        let mut file = base.clone();
        file["llm_backends"]["codex_app_server"]
            .as_table_mut()
            .unwrap()
            .insert("unexpected_setting".into(), 0.1.into());
        assert!(
            runtime_fixture
                .parse(&toml::to_string(&file).unwrap())
                .is_err(),
            "codex_app_server must reject unknown fields"
        );
    }

    for (backend, field) in [
        ("antigravity", "idle_evict_seconds"),
        ("antigravity", "init_timeout_seconds"),
        ("antigravity", "turn_timeout_seconds"),
        ("codex_app_server", "turn_timeout_seconds"),
    ] {
        let mut zero = base.clone();
        zero["llm_backends"][backend][field] = 0.into();
        let failure = runtime_fixture
            .parse(&toml::to_string(&zero).unwrap())
            .unwrap()
            .resolve(Path::new("runtime.toml"))
            .err()
            .expect("zero CLI timeout must be rejected");
        let diagnostic = format!("{:#}", anyhow::Error::new(failure));
        assert!(
            diagnostic.contains(&format!("llm_backends.{backend}.{field}")),
            "{diagnostic}"
        );
        let mut missing = base.clone();
        missing["llm_backends"][backend]
            .as_table_mut()
            .unwrap()
            .remove(field);
        assert!(
            runtime_fixture
                .parse(&toml::to_string(&missing).unwrap())
                .is_err(),
            "{backend}.{field} must be required"
        );
    }
}

#[test]
fn expression_ruleset_v2_rejects_v1_legacy_fields_and_legacy_context_keys() {
    use nekos::components::expression_tasks::config::RuleSet;

    let review_source = include_str!("../review.toml");
    assert!(
        ReviewConfigFile::parse(&review_source.replacen(
            "include_target_narrative = true",
            "candidate = true",
            1,
        ))
        .is_err()
    );

    let rules_source = include_str!("../prompts/review/argon-expression-rules.json");
    let ruleset: RuleSet = serde_json::from_str(rules_source).unwrap();
    let wrap_ruleset = |ruleset| {
        nekos::components::expression_tasks::config::TaskConfig::new(
            nekos::components::expression_tasks::config::TaskConfigData {
                id: "test-ruleset".into(),
                enabled: true,
                writer_model: "writer".into(),
                history: nekos::components::context::HistoryPolicy::full(),
                instructions: "classify".into(),
                preservation_note: include_str!("../prompts/review/expression-preservation-note.md")
                    .trim()
                    .into(),
                context: nekos::components::expression_tasks::config::ContextConfig {
                    scene: false,
                    recent_turns: 1,
                    include_target_narrative: true,
                    world: nekos::components::expression_tasks::config::WorldMode::None,
                },
                ruleset,
            },
        )
    };
    let checked_task = wrap_ruleset(ruleset).check().unwrap();
    assert!(
        checked_task
            .ruleset
            .speakers
            .contains(&"水无月时雨".to_owned())
    );
    assert_eq!(checked_task.ruleset.canonical("时雨"), Some("水无月时雨"));
    assert_eq!(
        checked_task.ruleset.canonical("水无月时雨"),
        Some("水无月时雨")
    );

    let mut v1: serde_json::Value = serde_json::from_str(rules_source).unwrap();
    v1["version"] = serde_json::json!(1);
    let parsed_v1: RuleSet = serde_json::from_value(v1).unwrap();
    assert!(wrap_ruleset(parsed_v1).check().is_err());

    for (current, legacy) in [
        ("\"speaking_turn_window\"", "\"window\""),
        ("\"allowed_hits\"", "\"allowance\""),
        ("\"probability_step\"", "\"step\""),
    ] {
        assert!(
            serde_json::from_str::<RuleSet>(&rules_source.replacen(current, legacy, 1)).is_err(),
            "legacy field {legacy} must be rejected"
        );
    }
}

#[test]
fn reactive_comedy_and_comedy_escalation_configs_are_explicit_validated_and_version_gated() {
    let runtime_fixture = RuntimeFixture::new();
    let runtime_source = include_str!("../runtime.toml");
    let planning_source = include_str!("../planning.toml");

    // Current versions (runtime v9, planning v7) load cleanly; obsolete versions are rejected.
    let runtime = runtime_fixture
        .parse(runtime_source)
        .unwrap()
        .resolve(Path::new("runtime.toml"))
        .unwrap();
    assert!(
        runtime
            .planning()
            .contains_key(&nekos::components::planning::PlanningTask::TurnTone)
    );
    assert!(
        runtime
            .planning()
            .contains_key(&nekos::components::planning::PlanningTask::ReactiveComedy)
    );
    assert!(
        runtime
            .planning()
            .contains_key(&nekos::components::planning::PlanningTask::ComedyEscalation)
    );

    let obsolete_runtime = runtime_source.replacen("version = 20", "version = 19", 1);
    assert!(
        runtime_fixture
            .parse(&obsolete_runtime)
            .and_then(|file| file.resolve(Path::new("runtime.toml")))
            .is_err()
    );
    let obsolete_planning = planning_source.replacen("version = 17", "version = 16", 1);
    assert!(
        crate::common::config_with_source(
            "planning_config",
            &obsolete_planning,
            Path::new("."),
            &runtime_fixture
        )
        .is_err()
    );

    let planning = crate::common::config_with_source(
        "planning_config",
        planning_source,
        Path::new("."),
        &runtime_fixture,
    )
    .unwrap();
    let designer = planning.drama_designer.as_ref().unwrap().event_designer();
    assert!(designer.reactive_comedy.enabled);
    assert_eq!(designer.reactive_comedy.candidate_count, 1);
    assert!((designer.reactive_comedy.probability - 1.0).abs() < f64::EPSILON);
    assert!(designer.comedy_escalation.enabled);
    assert_eq!(designer.comedy_escalation.soft_beats, 3);
    assert_eq!(designer.comedy_escalation.hard_max_beats, 5);

    // Invalid bounds, missing fields, and unknown fields are rejected even when disabled.
    for bad in [
        planning_source.replace("probability = 1.0", "probability = -0.1"),
        planning_source.replace("probability = 1.0", "probability = 1.1"),
        planning_source.replace("probability = 1.0", "probability = nan"),
        planning_source.replace("soft_beats = 3", "soft_beats = 1"),
        planning_source.replace("hard_max_beats = 5", "hard_max_beats = 2"),
        planning_source.replace("cooldown_turns = 2\n", ""),
        planning_source.replace(
            "[drama_designer.event_designer.comedy_escalation]\n",
            "[drama_designer.event_designer.comedy_escalation]\nextra_key = true\n",
        ),
        planning_source
            .replace(
                "[drama_designer.event_designer.reactive_comedy]\nenabled = true",
                "[drama_designer.event_designer.reactive_comedy]\nenabled = false",
            )
            .replace("soft_beats = 3", "soft_beats = 1"),
    ] {
        assert!(
            crate::common::config_with_source(
                "planning_config",
                &bad,
                Path::new("."),
                &runtime_fixture
            )
            .is_err()
        );
    }

    // Disabling reactive_comedy alone still requires turn_tone while environment or wish is enabled.
    let disabled_reactive_without_tone = planning_source
        .replace(
            "[drama_designer.event_designer.reactive_comedy]\nenabled = true",
            "[drama_designer.event_designer.reactive_comedy]\nenabled = false",
        )
        .replace(
            "turn_tone = [\"prompts/nekopara-shared-sequence-guide.md\", \"prompts/planning/turn-tone.md\"]\n",
            "",
        );
    assert!(
        crate::common::config_with_source(
            "planning_config",
            &disabled_reactive_without_tone,
            Path::new("."),
            &runtime_fixture
        )
        .is_err()
    );
    // Disabling reactive_comedy, environment, and wish still requires turn_tone while facet_comedy is enabled.
    let disabled_three_tone_consumers = disabled_reactive_without_tone
        .replace(
            "[drama_designer.event_designer.environment]\nenabled = true",
            "[drama_designer.event_designer.environment]\nenabled = false",
        )
        .replace(
            "[drama_designer.event_designer.wish]\nenabled = true",
            "[drama_designer.event_designer.wish]\nenabled = false",
        );
    assert!(
        crate::common::config_with_source(
            "planning_config",
            &disabled_three_tone_consumers,
            Path::new("."),
            &runtime_fixture
        )
        .is_err()
    );
    // Disabling all four turn_tone consumers (facet_comedy, reactive_comedy, environment, wish) skips requiring turn_tone.
    let disabled_all_tone_consumers = disabled_three_tone_consumers.replace(
        "[drama_designer.event_designer.facet_comedy]\nenabled = true",
        "[drama_designer.event_designer.facet_comedy]\nenabled = false",
    );
    assert!(
        crate::common::config_with_source(
            "planning_config",
            &disabled_all_tone_consumers,
            Path::new("."),
            &runtime_fixture
        )
        .is_ok()
    );
    let disabled_reactive_runtime = runtime_source
        .replace("[planning.turn_tone]", "[planning.unused_tt_disabled]")
        .replace(
            "[planning.reactive_comedy]",
            "[planning.unused_rc_disabled]",
        );
    assert!(
        runtime_fixture
            .parse(&disabled_reactive_runtime)
            .and_then(|file| file.resolve(Path::new("runtime.toml")))
            .is_err()
    );
}

#[test]
fn environment_configs_are_explicit_validated_and_version_gated() {
    let runtime_fixture = RuntimeFixture::new();
    let runtime_source = include_str!("../runtime.toml");
    let planning_source = include_str!("../planning.toml");

    let runtime = runtime_fixture
        .parse(runtime_source)
        .unwrap()
        .resolve(Path::new("runtime.toml"))
        .unwrap();
    assert!(
        runtime
            .planning()
            .contains_key(&PlanningTask::EnvironmentGate)
    );
    assert!(
        runtime
            .planning()
            .contains_key(&PlanningTask::EnvironmentDesign)
    );

    let obsolete_runtime = runtime_source.replacen("version = 20", "version = 19", 1);
    assert!(
        runtime_fixture
            .parse(&obsolete_runtime)
            .and_then(|file| file.resolve(Path::new("runtime.toml")))
            .is_err()
    );
    let obsolete_planning = planning_source.replacen("version = 17", "version = 16", 1);
    assert!(
        crate::common::config_with_source(
            "planning_config",
            &obsolete_planning,
            Path::new("."),
            &runtime_fixture
        )
        .is_err()
    );

    let planning = crate::common::config_with_source(
        "planning_config",
        planning_source,
        Path::new("."),
        &runtime_fixture,
    )
    .unwrap();
    let env = &planning
        .drama_designer
        .as_ref()
        .unwrap()
        .event_designer()
        .environment;
    assert!(env.enabled);
    assert!((env.entry_probability - 0.50).abs() < f64::EPSILON);
    assert!((env.offbeat_probability - 0.20).abs() < f64::EPSILON);
    assert_eq!(env.cooldown_turns, 2);
    assert_eq!(env.dedup_window, 8);
    assert_eq!(env.candidate_count, 4);

    for bad in [
        planning_source.replace("entry_probability = 0.50", "entry_probability = -0.1"),
        planning_source.replace("entry_probability = 0.50", "entry_probability = 1.1"),
        planning_source.replace("offbeat_probability = 0.20", "offbeat_probability = -0.1"),
        planning_source.replace("offbeat_probability = 0.20", "offbeat_probability = 1.1"),
        planning_source.replace("minutes_per_pressure = 10.0", "minutes_per_pressure = 0.0"),
        planning_source.replace("probability_divisor = 16.0", "probability_divisor = 0.0"),
        planning_source.replace("candidate_count = 4", "candidate_count = 0"),
        planning_source.replace("dedup_window = 8", "dedup_window = 0"),
        planning_source.replace(
            "[drama_designer.event_designer.environment]\n",
            "[drama_designer.event_designer.environment]\nextra_key = true\n",
        ),
    ] {
        assert!(
            crate::common::config_with_source(
                "planning_config",
                &bad,
                Path::new("."),
                &runtime_fixture
            )
            .is_err()
        );
    }

    // Disabling environment skips requiring planner.instructions_files.environment_gate.
    let disabled_env_planning = planning_source
        .replace(
            "[drama_designer.event_designer.environment]\nenabled = true",
            "[drama_designer.event_designer.environment]\nenabled = false",
        )
        .replace(
            "environment_gate = [\n  \"prompts/nekopara-shared-sequence-guide.md\",\n  \"prompts/planning/environment-gate.md\",\n]",
            "",
        );
    assert!(
        crate::common::config_with_source(
            "planning_config",
            &disabled_env_planning,
            Path::new("."),
            &runtime_fixture
        )
        .is_ok()
    );
}

#[test]
fn startup_fixture_conversion_preserves_explicit_capability_switches() {
    let runtime_fixture = RuntimeFixture::new();
    let config = runtime_fixture.load(Path::new("runtime.toml")).unwrap();
    let relationship_enabled = config.planner().as_ref().unwrap().relationships.enabled;
    let options_enabled = config.options().enabled;
    let fixture = common::StartupFixture::from(config);
    assert_eq!(
        fixture.planner.as_ref().unwrap().relationships.enabled,
        relationship_enabled
    );
    assert_eq!(fixture.options.enabled, options_enabled);
    let roundtrip = fixture.into_unchecked().unwrap().check().unwrap();
    assert_eq!(
        roundtrip.planner().as_ref().unwrap().relationships.enabled,
        relationship_enabled
    );
    assert_eq!(roundtrip.options().enabled, options_enabled);
}

#[test]
fn counterpart_selection_requires_explicit_versioned_mode_and_valid_roster_pairs() {
    use nekos::components::planning::config::file::PlanningConfigFile;
    let source = include_str!("../planning.toml");
    let resolve = |source: &str| {
        PlanningConfigFile::parse(source).and_then(|file| file.resolve_checked(Path::new(".")))
    };
    assert!(resolve(source).is_ok());
    for version in [0, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16] {
        assert!(
            resolve(&source.replacen("version = 17", &format!("version = {version}"), 1)).is_err()
        );
    }
    for (from, to) in [
        ("core_share = 0.25\n", ""),
        ("include_player = true\n", ""),
        ("mode = \"core_partner_bias\"", "mode = \"uniform\""),
        ("core_share = 0.25", "core_share = 0.5"),
        ("core_share = 0.25", "core_share = 1e-16"),
        ("[\"巧克力\", \"香草\"]", "[\"巧克力\", \"未知人物\"]"),
        ("[\"巧克力\", \"香草\"]", "[\"巧克力\", \"巧克力\"]"),
        ("[\"红豆\", \"椰子\"]", "[\"香草\", \"巧克力\"]"),
        ("[\"红豆\", \"椰子\"]", "[\"巧克力\", \"椰子\"]"),
    ] {
        let modified = source.replacen(from, to, 1);
        assert_ne!(modified, source);
        assert!(resolve(&modified).is_err(), "{from} -> {to}");
    }
    let disabled = source.replacen(
        "[drama_designer]\nenabled = true",
        "[drama_designer]\nenabled = false",
        1,
    );
    assert!(resolve(&disabled).unwrap().unwrap().drama().is_none());
    // Disabled Drama skips roster-dependent partner_pairs and external catalog checks,
    // while still validating static numeric ranges (such as core_share).
    assert!(
        resolve(&disabled.replacen("core_share = 0.25", "core_share = 0.0", 1)).is_err(),
        "disabled drama must still validate static core_share range"
    );
    for dormant in [
        disabled.replacen("[\"巧克力\", \"香草\"]", "[\"巧克力\", \"不存在\"]", 1),
        disabled.replacen("drama-facets.json", "missing-facets.json", 1),
    ] {
        assert!(resolve(&dormant).is_ok(), "{dormant}");
    }
    let start = source
        .find("[drama_designer.intervention.counterpart_selection]")
        .unwrap();
    let end = start + source[start + 1..].find("\n[").unwrap() + 1;
    let uniform = format!(
        "{}[drama_designer.intervention.counterpart_selection]\nmode = \"uniform\"\n{}",
        &source[..start],
        &source[end..]
    );
    let resolved = resolve(&uniform).unwrap().unwrap();
    assert!(matches!(
        resolved
            .drama()
            .unwrap()
            .intervention()
            .counterpart_selection,
        nekos::components::planning::drama::CounterpartSelectionConfig::Uniform {}
    ));
    assert!(resolve(&format!("{}{}", &source[..start], &source[end..])).is_err());
}

#[test]
fn runtime_context_limit_policy_requires_valid_ratios_windows_and_active_model_coverage() {
    let runtime_fixture = RuntimeFixture::new();
    let base: toml::Value = toml::from_str(include_str!("../runtime.toml")).unwrap();

    // 1. Missing required context limit fields on enabled backend fails parsing.
    for key in [
        "context_warn_ratio",
        "context_error_ratio",
        "model_context_windows",
    ] {
        let mut file = base.clone();
        file["llm_backends"]["antigravity"]
            .as_table_mut()
            .unwrap()
            .remove(key);
        assert!(
            runtime_fixture
                .parse(&toml::to_string(&file).unwrap())
                .is_err(),
            "missing {key} must be rejected"
        );
    }

    // 2. Invalid ratio combinations fail validation.
    for (warn, err) in [
        (0.0, 0.90),
        (-0.1, 0.90),
        (0.90, 0.90),
        (0.95, 0.90),
        (0.80, 1.05),
        (f64::NAN, 0.90),
        (0.80, f64::INFINITY),
    ] {
        let mut file = base.clone();
        file["llm_backends"]["codex_app_server"]["context_warn_ratio"] = warn.into();
        file["llm_backends"]["codex_app_server"]["context_error_ratio"] = err.into();
        let parsed = runtime_fixture
            .parse(&toml::to_string(&file).unwrap())
            .unwrap();
        assert!(
            parsed.resolve(Path::new("runtime.toml")).is_err(),
            "ratios warn={warn}, error={err} must be rejected"
        );
    }

    // 3. Invalid model_context_windows (empty, zero, collapsed thresholds, blank key) fail.
    for bad_windows in [
        toml::Table::new(),
        toml::Table::from_iter([("gpt-6.1-sol".into(), 0.into())]),
        toml::Table::from_iter([("gpt-6.1-sol".into(), 5.into())]),
        toml::Table::from_iter([
            ("gpt-6.1-sol".into(), 450_000.into()),
            ("   ".into(), 128_000.into()),
        ]),
    ] {
        let mut file = base.clone();
        file["llm_backends"]["codex_app_server"]["model_context_windows"] =
            toml::Value::Table(bad_windows.clone());
        let parsed = runtime_fixture
            .parse(&toml::to_string(&file).unwrap())
            .unwrap();
        assert!(
            parsed.resolve(Path::new("runtime.toml")).is_err(),
            "bad model_context_windows {bad_windows:?} must be rejected"
        );
    }

    // 4. Active function using a model not declared in its backend's model_context_windows fails.
    {
        let mut file = base.clone();
        file["llm_backends"]["antigravity"]["model_context_windows"]
            .as_table_mut()
            .unwrap()
            .remove("gemini-4-neon-low");
        let parsed = runtime_fixture
            .parse(&toml::to_string(&file).unwrap())
            .unwrap();
        let err = parsed
            .resolve(Path::new("runtime.toml"))
            .err()
            .expect("missing active model window must fail");
        let diagnostic = format!("{:#}", anyhow::Error::new(err));
        assert!(
            diagnostic.contains("gemini-4-neon-low"),
            "diagnostic should name missing model: {diagnostic}"
        );
        assert!(
            diagnostic.contains("model_context_windows"),
            "diagnostic should mention model_context_windows: {diagnostic}"
        );
    }

    // 5. Removed legacy claude_code.rotation_input_limit field is rejected.
    {
        let mut file = base.clone();
        let table = file["llm_backends"]["claude_code"].as_table_mut().unwrap();
        table.insert("enabled".into(), true.into());
        table.insert("bin".into(), "claude".into());
        table.insert("turn_timeout_seconds".into(), 120.into());
        table.insert("rotation_input_limit".into(), 150_000.into());
        table.insert("context_warn_ratio".into(), 0.80.into());
        table.insert("context_error_ratio".into(), 0.90.into());
        table.insert(
            "model_context_windows".into(),
            toml::Value::Table(toml::Table::from_iter([("sonnet".into(), 200_000.into())])),
        );
        let claude_work = tempfile::tempdir().unwrap();
        let mut environment = base["llm_backends"]["antigravity"]["environment"].clone();
        environment["profile_dir"] = ".nekos/backends/claude_code".into();
        environment["work_dir"] = claude_work
            .path()
            .join("claude-work")
            .to_str()
            .unwrap()
            .into();
        table.insert("environment".into(), environment);
        let err = runtime_fixture
            .parse(&toml::to_string(&file).unwrap())
            .err()
            .expect("legacy rotation_input_limit must be rejected");
        let diagnostic = format!("{err:?}");
        assert!(
            diagnostic.contains("rotation_input_limit"),
            "diagnostic should reject rotation_input_limit: {diagnostic}"
        );
    }
}

#[test]
fn review_shared_prefix_scope_rejects_mismatched_history_policies() {
    let source = include_str!("../review.toml");

    // Mismatch between two audits sharing `prefix_scope = "review_full"`.
    let mut mismatch_audits: toml::Value = toml::from_str(source).unwrap();
    let second_shared_audit = mismatch_audits["audits"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .filter(|audit| audit["prefix_scope"].as_str() == Some("review_full"))
        .nth(1)
        .expect("review.toml should have at least two audits sharing review_full");
    second_shared_audit["history"] = toml::Value::Table(toml::Table::from_iter([
        ("compaction_limit".into(), 45_000.into()),
        ("retain_turns".into(), 5.into()),
    ]));
    let err = ReviewConfigFile::parse(&toml::to_string(&mismatch_audits).unwrap())
        .unwrap()
        .resolve(Path::new("."))
        .expect_err("mismatched history policies on shared prefix_scope must be rejected");
    let msg = err.to_string();
    assert!(msg.contains("prefix_scope"), "{msg}");
    assert!(msg.contains("review_full"), "{msg}");

    // Mismatch between verification and revision_continuity sharing `prefix_scope = "review_full"`.
    let mut mismatch_stage: toml::Value = toml::from_str(source).unwrap();
    mismatch_stage["verification"]["history"] = toml::Value::Table(toml::Table::from_iter([
        ("compaction_limit".into(), 50_000.into()),
        ("retain_turns".into(), 8.into()),
    ]));
    let err = ReviewConfigFile::parse(&toml::to_string(&mismatch_stage).unwrap())
        .unwrap()
        .resolve(Path::new("."))
        .expect_err("verification/audit mismatch on shared prefix_scope must be rejected");
    assert!(err.to_string().contains("mismatched history policies"), "{err}");

    // Unknown / legacy keys are rejected at parse time.
    for (current, legacy) in [
        ("prefix_scope = \"review_full\"", "legacy_scope = \"review_full\""),
        ("history = \"full\"", "history_window = \"full\""),
    ] {
        assert!(
            ReviewConfigFile::parse(&source.replacen(current, legacy, 1)).is_err(),
            "legacy key {legacy} must be rejected"
        );
    }
}

#[test]
fn compact_history_rejects_retain_turns_below_logical_window() {
    use nekos::components::planning::config::file::PlanningConfigFile;

    let planning_source = include_str!("../planning.toml");
    // 1. planner.persona (metric_window = 8 -> retain_turns = 7 rejected)
    // 2. planner.relationships (opportunity_window = 8 -> retain_turns = 7 rejected)
    // 3. planner.characterizations (metric_window = 8 -> retain_turns = 7 rejected)
    for (section, label) in [
        ("persona", "planner.persona.metric_window"),
        ("relationships", "planner.relationships.opportunity_window"),
        ("characterizations", "planner.characterizations.metric_window"),
    ] {
        let mut edited: toml::Value = toml::from_str(planning_source).unwrap();
        edited["planner"][section]["history"]["retain_turns"] = 7.into();
        let err = PlanningConfigFile::parse(&toml::to_string(&edited).unwrap())
            .unwrap()
            .resolve_checked(Path::new("."))
            .err()
            .unwrap_or_else(|| panic!("{section} must reject retain_turns < logical window"));
        let msg = err.to_string();
        assert!(msg.contains("retain_turns"), "{section}: {msg}");
        assert!(msg.contains(label), "{section}: {msg}");
    }

    let review_source = include_str!("../review.toml");
    // 4. repetition (replay_window = 16 -> retain_turns = 15 rejected)
    {
        let mut edited: toml::Value = toml::from_str(review_source).unwrap();
        edited["repetition"]["history"]["retain_turns"] = 15.into();
        let err = ReviewConfigFile::parse(&toml::to_string(&edited).unwrap())
            .unwrap()
            .resolve(Path::new("."))
            .expect_err("repetition must reject retain_turns < replay_window");
        let msg = err.to_string();
        assert!(msg.contains("retain_turns"), "{msg}");
        assert!(msg.contains("repetition.replay_window"), "{msg}");
    }

    // 5. expression_tasks (context.recent_turns = 5 -> retain_turns = 4 rejected)
    {
        let mut edited: toml::Value = toml::from_str(review_source).unwrap();
        edited["expression_tasks"][0]["history"]["retain_turns"] = 4.into();
        let err = ReviewConfigFile::parse(&toml::to_string(&edited).unwrap())
            .unwrap()
            .resolve(Path::new("."))
            .expect_err("expression_tasks must reject retain_turns < recent_turns");
        let msg = err.to_string();
        assert!(msg.contains("retain_turns"), "{msg}");
        assert!(msg.contains("expression_tasks.context.recent_turns"), "{msg}");
    }
}

#[test]
fn startup_rejects_compaction_limit_at_or_above_context_error_threshold() {
    use nekos::components::context::HistoryPolicy;

    let runtime_fixture = RuntimeFixture::new();
    let base = crate::common::load_config(Path::new("runtime.toml"), &runtime_fixture).unwrap();
    // codex-app-server gpt-6.2-sol has window=450_000, error_ratio=0.95 => error_tokens = 427_500.
    // antigravity gemini-4-neon-low has window=512_000, error_ratio=0.95 => error_tokens = 486_400.
    let codex_error_tokens: u64 = 427_500;
    let agy_error_tokens: u64 = 486_400;

    for bad_limit in [codex_error_tokens, codex_error_tokens + 1] {
        // Planning task (persona on codex-app-server)
        let mut cfg = base.clone();
        cfg.planner.as_mut().unwrap().histories.persona =
            HistoryPolicy::compact(bad_limit, 8).unwrap();
        let err = cfg
            .into_unchecked()
            .unwrap()
            .check()
            .err()
            .expect("planning compaction_limit >= error_tokens must fail");
        let rendered = format!("{:#}", anyhow::Error::new(err));
        assert!(rendered.contains("planning.persona"), "{rendered}");
        assert!(rendered.contains("compaction_limit"), "{rendered}");

        // Audit (self_reference on codex-app-server; detach from its named prefix_scope
        // so compaction_limit >= error_tokens is exercised directly rather than scope mismatch)
        let mut cfg = base.clone();
        let self_ref = cfg
            .review
            .audits
            .iter_mut()
            .find(|a| a.id.as_str() == "self_reference")
            .unwrap();
        self_ref.prefix_scope = nekos::components::context::PrefixScope::Private;
        self_ref.history = HistoryPolicy::compact(bad_limit, 5).unwrap();
        let err = cfg
            .into_unchecked()
            .unwrap()
            .check()
            .err()
            .expect("audit compaction_limit >= error_tokens must fail");
        let rendered = format!("{:#}", anyhow::Error::new(err));
        assert!(rendered.contains("audits.self_reference"), "{rendered}");
        assert!(rendered.contains("compaction_limit"), "{rendered}");

        // Repetition (codex-app-server)
        let mut cfg = base.clone();
        cfg.review.repetition.history = HistoryPolicy::compact(bad_limit, 16).unwrap();
        let err = cfg
            .into_unchecked()
            .unwrap()
            .check()
            .err()
            .expect("repetition compaction_limit >= error_tokens must fail");
        let rendered = format!("{:#}", anyhow::Error::new(err));
        assert!(rendered.contains("repetition"), "{rendered}");
        assert!(rendered.contains("compaction_limit"), "{rendered}");

        // Expression task (argon_expression on codex-app-server)
        let enabled_review_source =
            include_str!("../review.toml").replace("enabled = false", "enabled = true");
        let enabled_review = ReviewConfigFile::parse(&enabled_review_source)
            .unwrap()
            .resolve(Path::new("."))
            .unwrap();
        let mut cfg = base.clone();
        cfg.review = enabled_review.into_unchecked();
        let mut task = cfg.review.expression_tasks.remove(0).into_unchecked();
        task.history = HistoryPolicy::compact(bad_limit, 5).unwrap();
        cfg.review
            .expression_tasks
            .insert(0, task.check().unwrap());
        let err = cfg
            .into_unchecked()
            .unwrap()
            .check()
            .err()
            .expect("expression_task compaction_limit >= error_tokens must fail");
        let rendered = format!("{:#}", anyhow::Error::new(err));
        assert!(rendered.contains("expression_tasks.argon_expression"), "{rendered}");
        assert!(rendered.contains("compaction_limit"), "{rendered}");
    }

    // Draft writer (antigravity) at exact threshold vs one below threshold
    {
        let mut bad = base.clone();
        bad.writer.history = HistoryPolicy::compact(agy_error_tokens, 4).unwrap();
        let err = bad
            .into_unchecked()
            .unwrap()
            .check()
            .err()
            .expect("draft compaction_limit == error_tokens must fail");
        let rendered = format!("{:#}", anyhow::Error::new(err));
        assert!(rendered.contains("draft"), "{rendered}");
        assert!(rendered.contains("compaction_limit"), "{rendered}");

        let mut ok = base;
        ok.writer.history = HistoryPolicy::compact(agy_error_tokens - 1, 4).unwrap();
        ok.into_unchecked()
            .unwrap()
            .check()
            .expect("compaction_limit < error_tokens must succeed");
    }
}

#[test]
fn disabled_optional_features_allow_swapping_roster_and_writer_model_without_editing_dormant_files() {
    use nekos::components::{
        options::config::file::OptionsConfigFile,
        planning::config::file::PlanningConfigFile,
    };

    let planning_source = include_str!("../planning.toml")
        .replacen(
            "characters = [\"巧克力\", \"香草\", \"红豆\", \"椰子\", \"枫\", \"桂\", \"水无月时雨\", \"草莓\"]",
            "characters = [\"爱丽丝\", \"鲍勃\"]",
            1,
        )
        .replacen(
            "[drama_designer]\nenabled = true",
            "[drama_designer]\nenabled = false",
            1,
        )
        .replacen(
            "[relationship_characterizations]\nenabled = true",
            "[relationship_characterizations]\nenabled = false",
            1,
        )
        .replace("drama-facets.json", "missing-facets.json")
        .replace("relationship-groups.json", "missing-groups.json");
    let planner = PlanningConfigFile::parse(&planning_source)
        .unwrap()
        .resolve_checked(Path::new("."))
        .unwrap()
        .unwrap();
    assert!(planner.drama().is_none());
    assert!(!planner.relationships.enabled);
    assert!(planner.relationships.groups.is_empty());

    let review_source = include_str!("../review.toml")
        .replacen("[repetition]\nenabled = true", "[repetition]\nenabled = false", 1)
        .replace("prompts/review/repetition.md", "missing-repetition.md")
        .replace("argon-expression-rules.json", "missing-ruleset.json");
    let review = ReviewConfigFile::parse(&review_source)
        .unwrap()
        .resolve(Path::new("."))
        .unwrap();
    assert!(!review.repetition.enabled);
    assert!(review.expression_tasks.iter().all(|t| !t.enabled));

    let options_source = include_str!("../options.toml")
        .replace("enabled = true", "enabled = false")
        .replace("prompts/nekopara-options.md", "missing-options.md");
    let options = OptionsConfigFile::parse(&options_source)
        .unwrap()
        .resolve(Path::new("."))
        .unwrap();
    assert!(!options.enabled);

    let runtime_fixture = RuntimeFixture::new();
    let mut config =
        crate::common::load_config(Path::new("runtime.toml"), &runtime_fixture).unwrap();
    let (planner_unchecked, drama) = planner.into_unchecked();
    assert!(drama.is_none());
    config.planner = Some(planner_unchecked);
    config.drama_designer = None;
    config.review = review.into_unchecked();
    config.options = options.into_unchecked();
    *config.draft.model_mut() = "gemini-4-hydrogen-low".into();
    config.expression_tasks.remove("argon_expression");
    config
        .into_unchecked()
        .unwrap()
        .check()
        .expect("swapping roster and draft model with disabled optional features must succeed");
}

#[test]
fn backend_settings_reject_cross_backend_work_dir_and_profile_dir_overlap() {
    use nekos_inference::backends::environment::CliEnvironment;

    let runtime_fixture = RuntimeFixture::new();
    let base = crate::common::load_config(Path::new("runtime.toml"), &runtime_fixture).unwrap();
    let root = tempfile::tempdir().unwrap();

    // Case 1: antigravity work_dir overlaps codex profile_dir (equal and nested child).
    for agy_work in [
        root.path().join("codex-profile"),
        root.path().join("codex-profile/sub"),
    ] {
        let mut cfg = base.llm_backends.clone();
        cfg.antigravity.as_mut().unwrap().environment = CliEnvironment::new(
            root.path().join("agy-profile"),
            agy_work,
            vec![],
        );
        cfg.codex_app_server.as_mut().unwrap().environment = CliEnvironment::new(
            root.path().join("codex-profile"),
            root.path().join("codex-work"),
            vec![],
        );
        let err = cfg
            .resolve(root.path())
            .err()
            .expect("antigravity work_dir overlapping codex profile_dir must be rejected");
        assert!(
            err.to_string().contains("work_dir and profile_dir"),
            "{err}"
        );
    }

    // Case 2: codex work_dir overlaps antigravity profile_dir (ancestor).
    {
        let mut cfg = base.llm_backends.clone();
        cfg.antigravity.as_mut().unwrap().environment = CliEnvironment::new(
            root.path().join("shared-root/agy-profile"),
            root.path().join("agy-work"),
            vec![],
        );
        cfg.codex_app_server.as_mut().unwrap().environment = CliEnvironment::new(
            root.path().join("codex-profile"),
            root.path().join("shared-root"),
            vec![],
        );
        let err = cfg
            .resolve(root.path())
            .err()
            .expect("codex work_dir enclosing antigravity profile_dir must be rejected");
        assert!(
            err.to_string().contains("work_dir and profile_dir"),
            "{err}"
        );
    }

    // Case 3: disjoint profiles and work dirs resolve cleanly.
    {
        let mut cfg = base.llm_backends.clone();
        cfg.antigravity.as_mut().unwrap().environment = CliEnvironment::new(
            root.path().join("agy-profile"),
            root.path().join("agy-work"),
            vec![],
        );
        cfg.codex_app_server.as_mut().unwrap().environment = CliEnvironment::new(
            root.path().join("codex-profile"),
            root.path().join("codex-work"),
            vec![],
        );
        assert!(cfg.resolve(root.path()).is_ok());
    }
}

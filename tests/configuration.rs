use nekos_inference::types::StructuredClient;
#[path = "support/adv_portraits.rs"]
mod adv_portraits;
mod common;
use common::RuntimeFixture;
use nekos::config::Error as ConfigError;
use nekos::{
    components::planning::{
        PlanningTask,
        config::{CheckedPlanningConfig, file::PlanningConfigFile},
    },
    components::review::{AuditId, client::AuditTask, config::file::ReviewConfigFile},
    config::{BackendKind, prepare_client},
};

use std::path::Path;
use strum::VariantArray;

const RUNTIME: &str = include_str!("fixtures/config/runtime.toml");
const REVIEW: &str = include_str!("fixtures/config/review.toml");
const PLANNING: &str = include_str!("fixtures/config/planning.toml");
const WRITING: &str = include_str!("fixtures/config/writing.toml");
const OPTIONS: &str = include_str!("fixtures/config/options.toml");

fn fixture_dir() -> &'static Path {
    Path::new(common::RUNTIME_PATH).parent().unwrap()
}

fn remove_field(table: &mut toml::Value, field: &str) -> toml::Value {
    table
        .as_table_mut()
        .unwrap()
        .remove(field)
        .unwrap_or_else(|| panic!("fixture missing {field}"))
}

fn rename_field(table: &mut toml::Value, field: &str, legacy: &str) {
    let old = remove_field(table, field);
    assert!(
        table
            .as_table_mut()
            .unwrap()
            .insert(legacy.into(), old)
            .is_none()
    );
}

fn resolve_planning(
    document: &toml::Value,
) -> nekos::config::Result<Option<CheckedPlanningConfig>> {
    PlanningConfigFile::parse(&toml::to_string(document).unwrap())?.resolve_checked(fixture_dir())
}

#[track_caller]
fn rejects_planning(document: &toml::Value, field: &str) {
    let err = resolve_planning(document).expect_err("invalid planning fixture was accepted");
    let reason = format!("{:#}", anyhow::Error::new(err));
    assert!(
        reason.contains(field),
        "expected error for {field}, got {reason}"
    );
}

fn resolve_diagnostic(file: &toml::Value) -> anyhow::Error {
    let runtime_fixture = RuntimeFixture::new();
    runtime_fixture
        .parse(&toml::to_string(file).unwrap())
        .unwrap()
        .resolve(Path::new("tests/fixtures/config/chosen-runtime.toml"))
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
    let config = common::load_config(&runtime_fixture).unwrap();
    let backends = config.llm_backends.clone().resolve(fixture_dir()).unwrap();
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
        let mut review: toml::Value = toml::from_str(REVIEW).unwrap();
        review["audits"][0]["id"] = invalid.into();
        let error = ReviewConfigFile::parse(&toml::to_string(&review).unwrap())
            .err()
            .unwrap();
        assert!(error.to_string().contains("audit id must not be empty"));

        let mut runtime: toml::Value = toml::from_str(RUNTIME).unwrap();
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
fn review_requires_current_version_and_explicit_ids_without_revision_continuity_metadata() {
    let source = REVIEW;
    for stale in [3, 4, 5, 6, 7, 8, 9] {
        let mut review: toml::Value = toml::from_str(source).unwrap();
        review["version"] = stale.into();
        let error = ReviewConfigFile::parse(&toml::to_string(&review).unwrap())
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
    let mut review: toml::Value = toml::from_str(source).unwrap();
    rename_field(&mut review["audits"][0], "id", "name");
    assert!(ReviewConfigFile::parse(&toml::to_string(&review).unwrap()).is_err());
    remove_field(&mut review["audits"][0], "name");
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
    let mut config = common::load_config(&runtime_fixture).unwrap();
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
    let config = common::load_config(&runtime_fixture).unwrap();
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
    missing.audits.remove(&id).unwrap();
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
    let mut file: toml::Value = toml::from_str(RUNTIME).unwrap();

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
    let mut file: toml::Value = toml::from_str(RUNTIME).unwrap();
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
    let file: toml::Value = toml::from_str(RUNTIME).unwrap();
    for &kind in BackendKind::VARIANTS {
        let backend = kind.backends_table_key();
        let mut missing = file.clone();
        remove_field(&mut missing["llm_backends"], backend);
        assert!(
            runtime_fixture
                .parse(&toml::to_string(&missing).unwrap())
                .is_err(),
            "{backend}"
        );
        let mut implicit = file.clone();
        remove_field(&mut implicit["llm_backends"][backend], "enabled");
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
    let mut config: common::StartupFixture = runtime_fixture
        .parse(RUNTIME)
        .unwrap()
        .resolve(Path::new(common::RUNTIME_PATH))
        .unwrap()
        .into();
    assert!(config.llm_backends.claude_code.is_none());
    config.llm_backends.antigravity = None;
    config.llm_backends.codex_app_server = None;
    let checked_backends = config.llm_backends.clone().resolve(fixture_dir()).unwrap();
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
    let source = RUNTIME;
    let file: toml::Value = toml::from_str(source).unwrap();
    for section in ["logging", "llm_backends"] {
        let mut missing = file.clone();
        remove_field(&mut missing, section);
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

    let mut old = file.clone();
    let backends = old.as_table_mut().unwrap().remove("llm_backends").unwrap();
    old.as_table_mut()
        .unwrap()
        .insert("infrastructure".into(), backends);
    assert!(
        runtime_fixture
            .parse(&toml::to_string(&old).unwrap())
            .is_err()
    );

    for stale in [18, 19, 21, 24, 25, 26] {
        let mut obsolete = file.clone();
        obsolete["version"] = stale.into();
        let error = resolve_diagnostic(&obsolete);
        assert!(format!("{error:#}").contains("unsupported runtime config version"));
    }
    let config = runtime_fixture
        .parse(source)
        .unwrap()
        .resolve(Path::new(common::RUNTIME_PATH))
        .unwrap();
    assert_eq!(config.logging().filter.to_string(), "nekos=warn");
    assert_eq!(
        Path::new(config.llm_backends().codex_app_server().unwrap().bin()).file_name(),
        Some(std::ffi::OsStr::new("codex"))
    );
}

#[test]
fn complete_configuration_is_required_and_removed_http_backends_are_rejected() {
    let runtime_fixture = RuntimeFixture::new();
    let source = RUNTIME;
    let mut without_model: toml::Value = toml::from_str(source).unwrap();
    remove_field(&mut without_model["draft"], "model");
    assert!(
        runtime_fixture
            .parse(&toml::to_string(&without_model).unwrap())
            .is_err()
    );
    let mut old_role: toml::Value = toml::from_str(source).unwrap();
    old_role
        .as_table_mut()
        .unwrap()
        .insert("writer".into(), toml::toml! { model = "old-role" }.into());
    let error = runtime_fixture
        .parse(&toml::to_string(&old_role).unwrap())
        .err()
        .unwrap();
    assert!(error.to_string().contains("writer"), "{error}");
    let c = runtime_fixture
        .parse(source)
        .unwrap()
        .resolve(Path::new(common::RUNTIME_PATH))
        .unwrap();
    assert_eq!(
        c.draft().backend().kind(),
        nekos::config::BackendKind::Antigravity
    );
    for removed in ["gemini", "openai", "openrouter", "deepseek"] {
        let mut with_removed: toml::Value = toml::from_str(source).unwrap();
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
    let mut runtime: toml::Value = toml::from_str(RUNTIME).unwrap();
    runtime["planning"]["interaction"]["model"] = "interaction-model".into();
    runtime["llm_backends"]["codex_app_server"]["model_context_windows"]
        .as_table_mut()
        .unwrap()
        .insert("interaction-model".into(), 450_000.into());
    let source = toml::to_string(&runtime).unwrap();
    let mut c: common::StartupFixture = runtime_fixture
        .parse(&source)
        .unwrap()
        .resolve(Path::new(common::RUNTIME_PATH))
        .unwrap()
        .into();
    assert_eq!(
        c.planning[&PlanningTask::Interaction].model(),
        "interaction-model"
    );
    assert_eq!(
        c.planning[&PlanningTask::Persona].model(),
        "fixture-analysis"
    );
    assert_eq!(
        c.planning[&PlanningTask::Events].model(),
        "fixture-analysis"
    );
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
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("persona.md");
    std::fs::write(
        &file,
        "arbitrary headings and entirely independent instructions",
    )
    .unwrap();
    let mut planning: toml::Value = toml::from_str(PLANNING).unwrap();
    planning["planner"]["instructions_files"]["persona"] =
        toml::Value::Array(vec![file.to_str().unwrap().into()]);
    let checked = resolve_planning(&planning).unwrap().unwrap();
    let map = &checked.instructions;
    assert!(map[&PlanningTask::Persona].contains("entirely independent"));
    assert!(!map[&PlanningTask::Interaction].contains("entirely independent"));
    remove_field(&mut planning["planner"]["characterizations"], "history");
    rejects_planning(&planning, "history");
}
#[test]
fn prompt_config_rejects_old_shape_and_missing_explicit_fields() {
    let source: toml::Value = toml::from_str(PLANNING).unwrap();
    let mut old = source.clone();
    old["version"] = 16.into();
    rejects_planning(&old, "unsupported planning config version");
    let mut missing = source.clone();
    remove_field(
        &mut missing["drama_designer"]["intervention"],
        "sampling_seed",
    );
    rejects_planning(&missing, "sampling_seed");
    for blank in ["", " \t "] {
        let mut planning = source.clone();
        planning["drama_designer"]["intervention"]["sampling_seed"] = blank.into();
        rejects_planning(&planning, "sampling_seed");
    }
    for (key, legacy) in [
        ("facet_catalog_file", "catalog_file"),
        ("cast_size_weights", "cast_weights"),
        ("strong_coupling_allowed_facets", "verbal_facets"),
    ] {
        let mut planning = source.clone();
        let drama = &mut planning["drama_designer"];
        let owner = match key {
            "strong_coupling_allowed_facets" => &mut drama["intervention"]["activity_coupling"],
            _ => drama,
        };
        rename_field(owner, key, legacy);
        if key == "cast_size_weights" {
            owner[legacy] = toml::Value::Array(vec![1.into(), 2.into(), 1.into()]);
        }
        rejects_planning(&planning, legacy);
    }
    for step in [
        "comedy",
        "comedy_review",
        "comedy_revision",
        "comedy_review_enabled",
    ] {
        let mut planning = source.clone();
        assert!(
            planning["drama_designer"]["event_designer"]
                .as_table_mut()
                .unwrap()
                .insert(step.into(), false.into())
                .is_none()
        );
        rejects_planning(&planning, &format!("unknown field `{step}`"));
    }
}

#[test]
fn disabled_expression_task_does_not_require_its_backend_to_be_enabled() {
    let runtime_fixture = RuntimeFixture::new();
    let mut data = common::load_config(&runtime_fixture).unwrap();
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
    let mut config = common::load_config(&runtime_fixture).unwrap();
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
        if !matches!(task, PlanningTask::Background | PlanningTask::Foreground) {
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
        if !matches!(task, PlanningTask::Background | PlanningTask::Foreground) {
            assert!(client.model().is_empty());
        }
    }
    let clients = ready.bindings();
    assert!(clients.expression_tasks.is_empty());
    assert_eq!(
        clients.planning.keys().copied().collect::<Vec<_>>(),
        vec![PlanningTask::Background, PlanningTask::Foreground]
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
    let mut config: common::StartupFixture = runtime_fixture
        .load(Path::new(common::RUNTIME_PATH))
        .unwrap()
        .into();
    config.llm_backends.codex_app_server.as_mut().unwrap().bin = codex_fixture.binary_string();
    let temp = tempfile::tempdir().unwrap();
    let store = Storage::open(temp.path().join("test.sqlite"))
        .await
        .unwrap();
    let checked_backends = config.llm_backends.clone().resolve(fixture_dir()).unwrap();
    let prepared = prepare_client(
        config.planning[&PlanningTask::Interaction].clone(),
        &checked_backends,
    )
    .unwrap();
    let binding = config.planning[&PlanningTask::Interaction].clone();
    let mut runtime: toml::Value = toml::from_str(RUNTIME).unwrap();
    runtime["llm_backends"]["codex_app_server"]["context_warn_ratio"] = 0.85.into();
    let source = toml::to_string(&runtime).unwrap();
    let mut changed: common::StartupFixture = runtime_fixture
        .parse(&source)
        .unwrap()
        .resolve(Path::new(common::RUNTIME_PATH))
        .unwrap()
        .into();
    let codex = changed.llm_backends.codex_app_server.as_mut().unwrap();
    codex.bin = codex_fixture.binary_string();
    let checked_changed_backends = changed.llm_backends.clone().resolve(fixture_dir()).unwrap();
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
    let mut config = common::load_config(&runtime_fixture).unwrap();
    config.enable_expression_task();
    for audit in &mut config.review.audits {
        if audit.task == nekos::components::review::client::AuditTask::Character {
            audit.task = nekos::components::review::client::AuditTask::General;
        }
    }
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
        "fixture-analysis"
    );
    assert_eq!(
        config.expression_tasks()["argon_expression"].model(),
        "independent-expression-task-model"
    );
}

#[test]
fn component_files_have_independent_schemas_and_external_sources() {
    use nekos::components::writing::config::file::WritingConfigFile;
    let planning = PLANNING;
    let writing = WRITING;
    let review = REVIEW;
    assert!(PlanningConfigFile::parse(writing).is_err());
    assert!(WritingConfigFile::parse(review).is_err());
    assert!(ReviewConfigFile::parse(planning).is_err());
    let mut missing: toml::Value = toml::from_str(writing).unwrap();
    missing["draft"]["instructions_files"] =
        toml::Value::Array(vec!["missing-writer-file.md".into()]);
    let error = WritingConfigFile::parse(&toml::to_string(&missing).unwrap())
        .unwrap()
        .draft(fixture_dir())
        .unwrap_err();
    assert!(format!("{:#}", anyhow::Error::new(error)).contains("missing-writer-file.md"));
    assert!(
        PlanningConfigFile::parse(planning)
            .unwrap()
            .planner(fixture_dir())
            .unwrap()
            .is_some()
    );
    assert!(
        !ReviewConfigFile::parse(review)
            .unwrap()
            .resolve(fixture_dir())
            .unwrap()
            .audits
            .is_empty()
    );
}

#[test]
fn writing_resources_resolve_from_the_writing_file_and_workflow_stays_in_runtime() {
    use nekos::components::writing::config::file::WritingConfigFile;
    let runtime_fixture = RuntimeFixture::new();
    let writing_source = WRITING;
    let base: toml::Value = toml::from_str(writing_source).unwrap();
    for stale in [1, 2, 3, 4, 5] {
        let mut legacy = base.clone();
        legacy["version"] = stale.into();
        assert!(WritingConfigFile::parse(&toml::to_string(&legacy).unwrap()).is_err());
    }
    let mut legacy = base.clone();
    rename_field(&mut legacy, "draft", "writer");
    assert!(WritingConfigFile::parse(&toml::to_string(&legacy).unwrap()).is_err());
    for section in ["draft", "revision"] {
        for (key, value) in [
            ("thinking_enabled", true),
            ("retain_attempt_thought_signatures", true),
            ("revision_thought_signatures", true),
            ("suggested_options_enabled", false),
        ] {
            let mut legacy = base.clone();
            legacy[section]
                .as_table_mut()
                .unwrap()
                .insert(key.into(), value.into());
            let error = WritingConfigFile::parse(&toml::to_string(&legacy).unwrap())
                .err()
                .unwrap();
            assert!(error.to_string().contains(key), "{section}.{key}: {error}");
        }
    }
    for blank in ["", " \t "] {
        let mut bad_reminder: toml::Value = toml::from_str(writing_source).unwrap();
        bad_reminder["draft"]["turn_reminder_file"] = blank.into();
        assert!(
            WritingConfigFile::parse(&toml::to_string(&bad_reminder).unwrap())
                .unwrap()
                .draft(fixture_dir())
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
        include_str!("fixtures/config/prompts/writing/world-boundary.md"),
    )
    .unwrap();
    std::fs::write(
        directory.path().join("draft-task.md"),
        include_str!("fixtures/config/prompts/writing/draft-task.md"),
    )
    .unwrap();
    std::fs::write(
        directory.path().join("revision-prompts.json"),
        include_str!("fixtures/config/prompts/writing/revision-prompts.json"),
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
    let mut runtime: toml::Value = toml::from_str(RUNTIME).unwrap();
    common::custom_pack(&mut runtime, directory.path(), |p| {
        p["writing_config"] = path.display().to_string().into();
    });
    runtime["workflow"]["max_revision_rounds"] = 5.into();
    let config = runtime_fixture
        .parse(&toml::to_string(&runtime).unwrap())
        .unwrap()
        .resolve(Path::new(common::RUNTIME_PATH))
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
    let source = PLANNING;
    let planning = PlanningConfigFile::parse(source)
        .unwrap()
        .resolve(fixture_dir())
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
    for section in ["background", "persona", "events", "turn_assessment"] {
        let mut missing: toml::Value = toml::from_str(source).unwrap();
        remove_field(&mut missing["planner"], section);
        assert!(
            PlanningConfigFile::parse(&toml::to_string(&missing).unwrap()).is_err(),
            "missing [planner.{section}] must be rejected"
        );
    }

    // Legacy [planner.input_windows] and [drama_designer.input_windows] are rejected.
    for owner in ["planner", "drama_designer"] {
        let mut legacy: toml::Value = toml::from_str(source).unwrap();
        legacy[owner].as_table_mut().unwrap().insert(
            "input_windows".into(),
            toml::Value::Table(toml::Table::from_iter([("events".into(), 0.into())])),
        );
        assert!(
            PlanningConfigFile::parse(&toml::to_string(&legacy).unwrap()).is_err(),
            "legacy [{owner}.input_windows] must be rejected"
        );
    }

    for field in ["max_active_hooks", "max_scheduled_hooks"] {
        let mut invalid: toml::Value = toml::from_str(source).unwrap();
        invalid["drama_designer"]["event_designer"]["setups"][field] = 0.into();
        rejects_planning(&invalid, field);
    }
    for schedule in [vec![], vec![0.into(), 6.into()]] {
        let mut invalid: toml::Value = toml::from_str(source).unwrap();
        invalid["drama_designer"]["event_designer"]["payoff"]["backoff_schedule_turns"] =
            toml::Value::Array(schedule);
        rejects_planning(&invalid, "backoff_schedule_turns");
    }
}

#[test]
fn startup_rejects_invalid_planning_and_drama_relationships() {
    let runtime_fixture = RuntimeFixture::new();
    let base = common::load_config(&runtime_fixture).unwrap();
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
        let mut config = common::load_config(&runtime_fixture).unwrap();
        let mut task = config.review.expression_tasks.remove(0).into_unchecked();
        task.writer_model = "different-writer".into();
        task.enabled = false;
        config
            .review
            .expression_tasks
            .insert(0, task.check().unwrap());
        config.expression_tasks.remove("argon_expression").unwrap();
        assert!(config.into_unchecked().unwrap().check().is_ok());
    }
    // Enabled expression task enforces exact writer_model and explicit client binding.
    {
        let mut config = common::load_config(&runtime_fixture).unwrap();
        config.enable_expression_task();
        let mut missing = config.clone();
        missing.expression_tasks.remove("argon_expression").unwrap();
        let error = missing.into_unchecked().unwrap().check().err().unwrap();
        assert!(
            error
                .to_string()
                .contains("missing expression_tasks.argon_expression client"),
            "{error}"
        );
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
    let mut review: toml::Value = toml::from_str(REVIEW).unwrap();
    review["expression_tasks"][0]["enabled"] = false.into();
    review["expression_tasks"][0]["ruleset_file"] = "missing-ruleset.json".into();
    let resolve = |review: &toml::Value| {
        ReviewConfigFile::parse(&toml::to_string(review).unwrap())
            .unwrap()
            .resolve(fixture_dir())
    };
    assert!(!resolve(&review).unwrap().expression_tasks[0].enabled);

    let mut enabled = review.clone();
    enabled["expression_tasks"][0]["enabled"] = true.into();
    let error = resolve(&enabled).unwrap_err();
    assert!(
        error.to_string().contains("missing-ruleset.json"),
        "{error}"
    );

    remove_field(&mut review["expression_tasks"][0], "writer_model");
    let error = ReviewConfigFile::parse(&toml::to_string(&review).unwrap())
        .err()
        .unwrap();
    assert!(error.to_string().contains("writer_model"), "{error}");
}

#[test]
fn repetition_configuration_and_binding_are_explicit_and_independent() {
    let runtime_fixture = RuntimeFixture::new();
    let source = REVIEW;
    let config = ReviewConfigFile::parse(source)
        .unwrap()
        .resolve(fixture_dir())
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
    let mut legacy: toml::Value = toml::from_str(source).unwrap();
    rename_field(&mut legacy["repetition"], "replay_window", "episode_window");
    assert!(ReviewConfigFile::parse(&toml::to_string(&legacy).unwrap()).is_err());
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
        remove_field(&mut edited["repetition"], field);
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
                .resolve(fixture_dir())
                .is_err()
        );
    }
    let mut runtime: toml::Value = toml::from_str(RUNTIME).unwrap();
    remove_field(&mut runtime, "repetition");
    assert!(
        runtime_fixture
            .parse(&toml::to_string(&runtime).unwrap())
            .is_err()
    );
    let mut startup = common::load_config(&runtime_fixture).unwrap();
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
    let mut config = common::load_config(&runtime_fixture).unwrap();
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
    for (field, value) in [
        ("window", toml::Value::Integer(8)),
        ("minimum_samples", 3.into()),
        ("persona_pressure", 2.0.into()),
    ] {
        let mut planning: toml::Value = toml::from_str(PLANNING).unwrap();
        planning["drama_designer"]["intervention"]
            .as_table_mut()
            .unwrap()
            .insert(field.into(), value);
        rejects_planning(&planning, field);
    }
    let mut legacy: toml::Value = toml::from_str(RUNTIME).unwrap();
    rename_field(&mut legacy["planning"], "persona", "metrics");
    assert!(
        RuntimeFixture::new()
            .parse(&toml::to_string(&legacy).unwrap())
            .is_err()
    );
    assert!(serde_json::from_value::<PlanningTask>(serde_json::json!("metrics")).is_err());
}

#[test]
fn facet_comedy_configuration_is_explicit_and_validated_even_when_disabled() {
    let source: toml::Value = toml::from_str(PLANNING).unwrap();
    let planning = resolve_planning(&source).unwrap().unwrap();
    let policy = &planning.drama().unwrap().event_designer().facet_comedy;
    assert!(policy.enabled);
    assert!((policy.probability - 0.25).abs() < f64::EPSILON);
    assert_eq!(
        policy.writer_contracts.as_ref().unwrap().single_beat,
        "FIXTURE_FACET_COMEDY_SINGLE"
    );
    assert_eq!(
        policy.writer_contracts.as_ref().unwrap().multi_beat,
        "FIXTURE_FACET_COMEDY_MULTI"
    );
    for enabled in [true, false] {
        let mut planning = source.clone();
        planning["drama_designer"]["event_designer"]["facet_comedy"]["enabled"] = enabled.into();
        for probability in [-0.1, 1.1, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            planning["drama_designer"]["event_designer"]["facet_comedy"]["probability"] =
                probability.into();
            rejects_planning(&planning, "facet_comedy.probability");
        }
        for probability in [0.0, 1.0] {
            planning["drama_designer"]["event_designer"]["facet_comedy"]["probability"] =
                probability.into();
            resolve_planning(&planning).unwrap();
        }
    }
    for field in ["probability", "enabled", "writer_contracts_file"] {
        let mut missing = source.clone();
        remove_field(
            &mut missing["drama_designer"]["event_designer"]["facet_comedy"],
            field,
        );
        rejects_planning(&missing, field);
    }
    let mut missing = source;
    remove_field(
        &mut missing["drama_designer"]["event_designer"],
        "facet_comedy",
    );
    rejects_planning(&missing, "facet_comedy");
}

#[test]
fn characterization_preference_and_relationship_probabilities_are_explicit_and_validated() {
    let source: toml::Value = toml::from_str(PLANNING).unwrap();
    let config = resolve_planning(&source).unwrap().unwrap();
    let drama = config.drama().unwrap();
    assert!((drama.characterization_preference_probability() - 0.65).abs() < f64::EPSILON);
    assert!(config.relationships.base_probability.abs() < f64::EPSILON);
    assert!((config.relationships.missed_probability_step - 0.02).abs() < f64::EPSILON);

    let field = "characterization_preference_probability";
    for drama_enabled in [true, false] {
        for char_enabled in [true, false] {
            let mut scoped = source.clone();
            scoped["drama_designer"]["enabled"] = drama_enabled.into();
            scoped["drama_designer"]["characterizations_enabled"] = char_enabled.into();
            for probability in [-0.1, 1.1, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                scoped["drama_designer"][field] = probability.into();
                rejects_planning(&scoped, field);
            }
            for probability in [0.0, 1.0] {
                scoped["drama_designer"][field] = probability.into();
                resolve_planning(&scoped).unwrap();
            }
            remove_field(&mut scoped["drama_designer"], field);
            rejects_planning(&scoped, field);
        }
    }
}

#[test]
fn repetition_actors_must_belong_to_planning_roster_when_planning_is_enabled() {
    let runtime_fixture = RuntimeFixture::new();
    let mut config = common::load_config(&runtime_fixture).unwrap();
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
fn runtime_client_schema_enforces_exact_per_backend_fields() {
    use nekos::config::ClientConfig;
    let runtime_fixture = RuntimeFixture::new();

    for &kind in BackendKind::VARIANTS {
        let valid = valid_client_json(kind);
        let decoded: ClientConfig = serde_json::from_value(valid.clone()).unwrap();
        assert_eq!(decoded.backend().kind(), kind);

        let keys: Vec<String> = valid.as_object().unwrap().keys().cloned().collect();
        for key in keys {
            let mut missing = valid.clone();
            missing.as_object_mut().unwrap().remove(&key).unwrap();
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

    let mut legacy_thinking: toml::Value = toml::from_str(RUNTIME).unwrap();
    legacy_thinking["draft"]
        .as_table_mut()
        .unwrap()
        .insert("thinking".into(), toml::Value::String("backend".into()));
    assert!(
        runtime_fixture
            .parse(&toml::to_string(&legacy_thinking).unwrap())
            .is_err()
    );

    let mut legacy_v5: toml::Value = toml::from_str(RUNTIME).unwrap();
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
    let base: toml::Value = toml::from_str(RUNTIME).unwrap();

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
                .resolve(Path::new(common::RUNTIME_PATH))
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
            .resolve(Path::new(common::RUNTIME_PATH))
            .err()
            .expect("zero CLI timeout must be rejected");
        let diagnostic = format!("{:#}", anyhow::Error::new(failure));
        assert!(
            diagnostic.contains(&format!("llm_backends.{backend}.{field}")),
            "{diagnostic}"
        );
        let mut missing = base.clone();
        remove_field(&mut missing["llm_backends"][backend], field);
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

    let mut review: toml::Value = toml::from_str(REVIEW).unwrap();
    rename_field(
        &mut review["expression_tasks"][0]["context"],
        "include_target_narrative",
        "candidate",
    );
    assert!(ReviewConfigFile::parse(&toml::to_string(&review).unwrap()).is_err());

    let rules_source = include_str!("fixtures/config/prompts/review/argon-expression-rules.json");
    let ruleset: RuleSet = serde_json::from_str(rules_source).unwrap();
    let wrap_ruleset = |ruleset| {
        nekos::components::expression_tasks::config::TaskConfig::new(
            nekos::components::expression_tasks::config::TaskConfigData {
                id: "test-ruleset".into(),
                enabled: true,
                writer_model: "writer".into(),
                history: nekos::components::context::HistoryPolicy::full(),
                instructions: "classify".into(),
                preservation_note: include_str!(
                    "fixtures/config/prompts/review/expression-preservation-note.md"
                )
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
        ("speaking_turn_window", "window"),
        ("allowed_hits", "allowance"),
        ("probability_step", "step"),
    ] {
        let mut rules: serde_json::Value = serde_json::from_str(rules_source).unwrap();
        let personal = rules["rules"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find_map(|rule| {
                rule["decision"]
                    .get_mut("personal")
                    .filter(|policy| policy.get(current).is_some())
            })
            .expect("fixture has a personal frequency policy");
        let value = personal.as_object_mut().unwrap().remove(current).unwrap();
        personal[legacy] = value;
        assert!(
            serde_json::from_value::<RuleSet>(rules).is_err(),
            "legacy field {legacy} must be rejected"
        );
    }
}

#[test]
fn continuation_uses_writer_contracts_without_a_separate_model() {
    let mut source: toml::Value = toml::from_str(PLANNING).unwrap();
    let policy = &mut source["drama_designer"]["event_designer"]["comedy_escalation"];
    policy["writer_contracts_file"] = "missing-continuation.json".into();
    rejects_planning(&source, "missing-continuation.json");
    source["drama_designer"]["event_designer"]["comedy_escalation"]["enabled"] = false.into();
    let disabled = resolve_planning(&source).unwrap().unwrap();
    assert!(disabled.writer_contracts().running_gag.is_none());

    let mut runtime: toml::Value = toml::from_str(RUNTIME).unwrap();
    rename_field(
        &mut runtime["planning"],
        "wish_generation",
        "comedy_escalation",
    );
    let error = RuntimeFixture::new()
        .parse(&toml::to_string(&runtime).unwrap())
        .err()
        .expect("a retired model binding must be rejected");
    assert!(error.to_string().contains("comedy_escalation"), "{error}");
}

#[test]
fn reactive_comedy_and_writer_continuation_have_explicit_contracts_and_bounds() {
    let runtime_fixture = RuntimeFixture::new();
    let runtime = common::load_config(&runtime_fixture).unwrap();
    assert!(runtime.planning.contains_key(&PlanningTask::TurnAssessment));
    let designer = runtime.drama_designer.as_ref().unwrap().event_designer();
    assert!(designer.reactive_comedy.enabled);
    assert!((designer.reactive_comedy.probability - 1.0).abs() < f64::EPSILON);
    assert_eq!(
        designer.reactive_comedy.writer_contract.as_deref(),
        Some("FIXTURE_REACTIVE_COMEDY_CONTRACT")
    );
    assert!(designer.comedy_escalation.enabled);
    assert_eq!(designer.comedy_escalation.soft_beats, 3);
    assert_eq!(designer.comedy_escalation.hard_max_beats, 5);

    let source: toml::Value = toml::from_str(PLANNING).unwrap();
    for enabled in [true, false] {
        for probability in [-0.1, 1.1, f64::NAN] {
            let mut invalid = source.clone();
            let reactive = &mut invalid["drama_designer"]["event_designer"]["reactive_comedy"];
            reactive["enabled"] = enabled.into();
            reactive["probability"] = probability.into();
            rejects_planning(&invalid, "reactive_comedy.probability");
        }
        for (field, value) in [("soft_beats", 1), ("hard_max_beats", 2)] {
            let mut invalid = source.clone();
            let escalation = &mut invalid["drama_designer"]["event_designer"]["comedy_escalation"];
            escalation["enabled"] = enabled.into();
            escalation[field] = value.into();
            rejects_planning(&invalid, field);
        }
    }
    let mut bad = source.clone();
    bad["drama_designer"]["event_designer"]["comedy_escalation"]
        .as_table_mut()
        .unwrap()
        .insert("extra_key".into(), true.into());
    rejects_planning(&bad, "extra_key");
    let mut missing = source.clone();
    remove_field(
        &mut missing["drama_designer"]["event_designer"]["reactive_comedy"],
        "writer_contract_file",
    );
    rejects_planning(&missing, "writer_contract_file");
    let mut missing = source.clone();
    remove_field(
        &mut missing["drama_designer"]["event_designer"]["comedy_escalation"],
        "soft_beats",
    );
    rejects_planning(&missing, "soft_beats");

    // Every consumer independently requires the joint assessment prompt.
    let mut without_assessment = source;
    remove_field(
        &mut without_assessment["planner"]["instructions_files"],
        "turn_assessment",
    );
    let consumers = ["reactive_comedy", "environment", "wish", "facet_comedy"];
    for consumer in consumers {
        without_assessment["drama_designer"]["event_designer"][consumer]["enabled"] = false.into();
    }
    resolve_planning(&without_assessment).unwrap();
    for consumer in consumers {
        let mut enabled = without_assessment.clone();
        enabled["drama_designer"]["event_designer"][consumer]["enabled"] = true.into();
        rejects_planning(&enabled, "planner.instructions_files.turn_assessment");
    }
    for key in ["turn_assessment", "wish_generation"] {
        let mut invalid: toml::Value = toml::from_str(RUNTIME).unwrap();
        rename_field(&mut invalid["planning"], key, "unused_planning_task");
        let error = runtime_fixture
            .parse(&toml::to_string(&invalid).unwrap())
            .err()
            .unwrap();
        assert!(
            error.to_string().contains("unused_planning_task"),
            "{error}"
        );
    }
}

#[test]
fn environment_validates_its_schedule_and_shares_the_assessment() {
    let runtime_fixture = RuntimeFixture::new();
    let runtime = common::load_config(&runtime_fixture).unwrap();
    assert!(runtime.planning.contains_key(&PlanningTask::TurnAssessment));
    let env = &runtime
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
    assert!(env.writer_contracts.is_some());

    let planning: toml::Value = toml::from_str(PLANNING).unwrap();
    for (field, value) in [
        ("entry_probability", toml::Value::Float(-0.1)),
        ("entry_probability", 1.1.into()),
        ("offbeat_probability", (-0.1).into()),
        ("offbeat_probability", 1.1.into()),
        ("minutes_per_pressure", 0.0.into()),
        ("probability_divisor", 0.0.into()),
        ("dedup_window", 0.into()),
    ] {
        let mut invalid = planning.clone();
        invalid["drama_designer"]["event_designer"]["environment"][field] = value;
        rejects_planning(&invalid, &format!("environment.{field}"));
    }
    let mut extra = planning.clone();
    assert!(
        extra["drama_designer"]["event_designer"]["environment"]
            .as_table_mut()
            .unwrap()
            .insert("extra_key".into(), true.into())
            .is_none()
    );
    rejects_planning(&extra, "unknown field `extra_key`");

    let mut missing = planning.clone();
    remove_field(
        &mut missing["drama_designer"]["event_designer"]["environment"],
        "cooldown_turns",
    );
    rejects_planning(&missing, "cooldown_turns");

    for retired in [
        "history",
        "timeout_seconds",
        "instructions_files",
        "candidate_count",
    ] {
        let mut bad = planning.clone();
        assert!(
            bad["drama_designer"]["event_designer"]["environment"]
                .as_table_mut()
                .unwrap()
                .insert(retired.into(), 1.into())
                .is_none()
        );
        rejects_planning(&bad, &format!("unknown field `{retired}`"));
    }
    let mut with_old_model: toml::Value = toml::from_str(RUNTIME).unwrap();
    rename_field(
        &mut with_old_model["planning"],
        "wish_generation",
        "environment_design",
    );
    let error = runtime_fixture
        .parse(&toml::to_string(&with_old_model).unwrap())
        .err()
        .unwrap();
    assert!(error.to_string().contains("environment_design"), "{error}");
    let mut missing_contract = planning.clone();
    missing_contract["drama_designer"]["event_designer"]["environment"]["writer_contracts_file"] =
        "missing-environment.json".into();
    rejects_planning(&missing_contract, "missing-environment.json");
    let mut no_environment = planning;
    no_environment["drama_designer"]["event_designer"]["environment"]["enabled"] = false.into();
    let disabled = resolve_planning(&no_environment).unwrap().unwrap();
    assert!(disabled.enabled(PlanningTask::TurnAssessment));
    assert!(disabled.writer_contracts().environment.is_none());
}

#[test]
fn startup_fixture_conversion_preserves_explicit_capability_switches() {
    let runtime_fixture = RuntimeFixture::new();
    let config = runtime_fixture
        .load(Path::new(common::RUNTIME_PATH))
        .unwrap();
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
    let source: toml::Value = toml::from_str(PLANNING).unwrap();
    resolve_planning(&source).unwrap();
    for version in [0, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16] {
        let mut old = source.clone();
        old["version"] = version.into();
        rejects_planning(&old, "unsupported planning config version");
    }

    let selection = "counterpart_selection";
    for field in ["core_share", "include_player"] {
        let mut missing = source.clone();
        remove_field(
            &mut missing["drama_designer"]["intervention"][selection],
            field,
        );
        rejects_planning(&missing, field);
    }
    let mut missing = source.clone();
    remove_field(&mut missing["drama_designer"]["intervention"], selection);
    rejects_planning(&missing, selection);
    for share in [0.5, 1e-16] {
        let mut invalid = source.clone();
        invalid["drama_designer"]["intervention"][selection]["core_share"] = share.into();
        rejects_planning(&invalid, "core_share");
    }
    for (index, pair) in [
        (0, ["巧克力", "未知人物"]),
        (0, ["巧克力", "巧克力"]),
        (1, ["香草", "巧克力"]),
        (1, ["巧克力", "椰子"]),
    ] {
        let mut invalid = source.clone();
        invalid["drama_designer"]["intervention"][selection]["partner_pairs"][index] =
            toml::Value::Array(pair.into_iter().map(Into::into).collect());
        rejects_planning(&invalid, "counterpart_selection.partner_pairs");
        invalid["drama_designer"]["enabled"] = false.into();
        assert!(
            resolve_planning(&invalid)
                .unwrap()
                .unwrap()
                .drama()
                .is_none()
        );
    }

    let mut disabled = source.clone();
    disabled["drama_designer"]["enabled"] = false.into();
    disabled["drama_designer"]["facet_catalog_file"] = "missing-facets.json".into();
    resolve_planning(&disabled).unwrap();
    disabled["drama_designer"]["intervention"][selection]["core_share"] = 0.0.into();
    rejects_planning(&disabled, "core_share");

    let mut uniform = source;
    uniform["drama_designer"]["intervention"][selection]["mode"] = "uniform".into();
    assert!(
        resolve_planning(&uniform).is_err(),
        "uniform mode must reject bias fields"
    );
    uniform["drama_designer"]["intervention"][selection] = toml::toml! { mode = "uniform" }.into();
    let resolved = resolve_planning(&uniform).unwrap().unwrap();
    assert!(matches!(
        resolved
            .drama()
            .unwrap()
            .intervention()
            .counterpart_selection,
        nekos::components::planning::drama::CounterpartSelectionConfig::Uniform {}
    ));
}

#[test]
fn runtime_context_limit_policy_requires_valid_ratios_windows_and_active_model_coverage() {
    let runtime_fixture = RuntimeFixture::new();
    let base: toml::Value = toml::from_str(RUNTIME).unwrap();

    // 1. Missing required context limit fields on enabled backend fails parsing.
    for key in [
        "context_warn_ratio",
        "context_error_ratio",
        "model_context_windows",
    ] {
        let mut file = base.clone();
        remove_field(&mut file["llm_backends"]["antigravity"], key);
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
        let field = if warn.is_finite() && warn > 0.0 {
            "context_error_ratio"
        } else {
            "context_warn_ratio"
        };
        let error = resolve_diagnostic(&file);
        let detail = format!("{error:#}");
        assert!(
            detail.contains(&format!("llm_backends.codex_app_server.{field}")),
            "warn={warn}, error={err}: {detail}"
        );
    }

    // 3. Invalid model_context_windows (empty, zero, collapsed thresholds, blank key) fail.
    for bad_windows in [
        toml::Table::new(),
        toml::Table::from_iter([("fixture-analysis".into(), 0.into())]),
        toml::Table::from_iter([("fixture-analysis".into(), 5.into())]),
        toml::Table::from_iter([
            ("fixture-analysis".into(), 450_000.into()),
            ("   ".into(), 128_000.into()),
        ]),
    ] {
        let mut file = base.clone();
        file["llm_backends"]["codex_app_server"]["model_context_windows"] =
            toml::Value::Table(bad_windows.clone());
        let error = resolve_diagnostic(&file);
        let detail = format!("{error:#}");
        assert!(
            detail.contains("llm_backends.codex_app_server.model_context_windows"),
            "{bad_windows:?}: {detail}"
        );
    }

    // 4. Active function using a model not declared in its backend's model_context_windows fails.
    {
        let mut file = base.clone();
        remove_field(
            &mut file["llm_backends"]["antigravity"]["model_context_windows"],
            "fixture-writer",
        );
        let parsed = runtime_fixture
            .parse(&toml::to_string(&file).unwrap())
            .unwrap();
        let err = parsed
            .resolve(Path::new(common::RUNTIME_PATH))
            .err()
            .expect("missing active model window must fail");
        let diagnostic = format!("{:#}", anyhow::Error::new(err));
        assert!(
            diagnostic.contains("fixture-writer"),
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
    let source = REVIEW;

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
        .resolve(fixture_dir())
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
        .resolve(fixture_dir())
        .expect_err("verification/audit mismatch on shared prefix_scope must be rejected");
    assert!(
        err.to_string().contains("mismatched history policies"),
        "{err}"
    );

    // Unknown / legacy keys are rejected at parse time.
    for (current, legacy) in [
        ("prefix_scope", "legacy_scope"),
        ("history", "history_window"),
    ] {
        let mut edited: toml::Value = toml::from_str(source).unwrap();
        rename_field(&mut edited["verification"], current, legacy);
        let err = ReviewConfigFile::parse(&toml::to_string(&edited).unwrap())
            .err()
            .unwrap();
        assert!(err.to_string().contains(legacy), "{err}");
    }
}

#[test]
fn compact_history_rejects_retain_turns_below_logical_window() {
    let planning_source = PLANNING;
    // 1. planner.persona (metric_window = 8 -> retain_turns = 7 rejected)
    // 2. planner.relationships (opportunity_window = 8 -> retain_turns = 7 rejected)
    // 3. planner.characterizations (metric_window = 8 -> retain_turns = 7 rejected)
    for (section, label) in [
        ("persona", "planner.persona.metric_window"),
        ("relationships", "planner.relationships.opportunity_window"),
        (
            "characterizations",
            "planner.characterizations.metric_window",
        ),
    ] {
        let mut edited: toml::Value = toml::from_str(planning_source).unwrap();
        edited["planner"][section]["history"]["retain_turns"] = 7.into();
        let err = PlanningConfigFile::parse(&toml::to_string(&edited).unwrap())
            .unwrap()
            .resolve_checked(fixture_dir())
            .err()
            .unwrap_or_else(|| panic!("{section} must reject retain_turns < logical window"));
        let msg = err.to_string();
        assert!(msg.contains("retain_turns"), "{section}: {msg}");
        assert!(msg.contains(label), "{section}: {msg}");
    }

    let review_source = REVIEW;
    // 4. repetition (replay_window = 16 -> retain_turns = 15 rejected)
    {
        let mut edited: toml::Value = toml::from_str(review_source).unwrap();
        edited["repetition"]["history"]["retain_turns"] = 15.into();
        let err = ReviewConfigFile::parse(&toml::to_string(&edited).unwrap())
            .unwrap()
            .resolve(fixture_dir())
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
            .resolve(fixture_dir())
            .expect_err("expression_tasks must reject retain_turns < recent_turns");
        let msg = err.to_string();
        assert!(msg.contains("retain_turns"), "{msg}");
        assert!(
            msg.contains("expression_tasks.context.recent_turns"),
            "{msg}"
        );
    }
}

#[test]
fn startup_rejects_compaction_limit_at_or_above_context_error_threshold() {
    use nekos::components::context::HistoryPolicy;

    let runtime_fixture = RuntimeFixture::new();
    let base = common::load_config(&runtime_fixture).unwrap();
    // codex-app-server fixture-analysis has window=450_000, error_ratio=0.95 => error_tokens = 427_500.
    // antigravity fixture-writer has window=512_000, error_ratio=0.95 => error_tokens = 486_400.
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
        let mut cfg = base.clone();
        cfg.enable_expression_task();
        let mut task = cfg.review.expression_tasks.remove(0).into_unchecked();
        task.history = HistoryPolicy::compact(bad_limit, 5).unwrap();
        cfg.review.expression_tasks.insert(0, task.check().unwrap());
        let err = cfg
            .into_unchecked()
            .unwrap()
            .check()
            .err()
            .expect("expression_task compaction_limit >= error_tokens must fail");
        let rendered = format!("{:#}", anyhow::Error::new(err));
        assert!(
            rendered.contains("expression_tasks.argon_expression"),
            "{rendered}"
        );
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
fn disabled_optional_features_allow_swapping_roster_and_writer_model_without_editing_dormant_files()
{
    use nekos::components::options::config::file::OptionsConfigFile;

    let mut planning: toml::Value = toml::from_str(PLANNING).unwrap();
    planning["planner"]["characters"] = toml::Value::Array(vec!["爱丽丝".into(), "鲍勃".into()]);
    planning["drama_designer"]["enabled"] = false.into();
    planning["drama_designer"]["facet_catalog_file"] = "missing-facets.json".into();
    planning["relationship_characterizations"]["enabled"] = false.into();
    planning["relationship_characterizations"]["group_catalog_file"] = "missing-groups.json".into();
    let planner = resolve_planning(&planning).unwrap().unwrap();
    assert_eq!(planner.characters, ["爱丽丝", "鲍勃"]);
    assert!(planner.drama().is_none());
    assert!(!planner.relationships.enabled);
    assert!(planner.relationships.groups.is_empty());

    let mut review: toml::Value = toml::from_str(REVIEW).unwrap();
    review["repetition"]["enabled"] = false.into();
    review["repetition"]["instructions_files"] =
        toml::Value::Array(vec!["missing-repetition.md".into()]);
    review["expression_tasks"][0]["enabled"] = false.into();
    review["expression_tasks"][0]["ruleset_file"] = "missing-ruleset.json".into();
    let review = ReviewConfigFile::parse(&toml::to_string(&review).unwrap())
        .unwrap()
        .resolve(fixture_dir())
        .unwrap();
    assert!(!review.repetition.enabled);
    assert!(review.expression_tasks.iter().all(|t| !t.enabled));

    let mut options: toml::Value = toml::from_str(OPTIONS).unwrap();
    options["enabled"] = false.into();
    options["instructions_files"] = toml::Value::Array(vec!["missing-options.md".into()]);
    let options = OptionsConfigFile::parse(&toml::to_string(&options).unwrap())
        .unwrap()
        .resolve(fixture_dir())
        .unwrap();
    assert!(!options.enabled);

    let runtime_fixture = RuntimeFixture::new();
    let mut config = common::load_config(&runtime_fixture).unwrap();
    let (planner_unchecked, drama) = planner.into_unchecked();
    assert!(drama.is_none());
    config.planner = Some(planner_unchecked);
    config.drama_designer = None;
    config.review = review.into_unchecked();
    config.options = options.into_unchecked();
    *config.draft.model_mut() = "fixture-secondary".into();
    config.expression_tasks.remove("argon_expression").unwrap();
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
    let base = common::load_config(&runtime_fixture).unwrap();
    let root = tempfile::tempdir().unwrap();

    // Case 1: antigravity work_dir overlaps codex profile_dir (equal and nested child).
    for agy_work in [
        root.path().join("codex-profile"),
        root.path().join("codex-profile/sub"),
    ] {
        let mut cfg = base.llm_backends.clone();
        cfg.antigravity.as_mut().unwrap().environment =
            CliEnvironment::new(root.path().join("agy-profile"), agy_work, vec![]);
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

#[test]
fn direction_requires_its_own_instructions_and_model_only_with_an_installed_edition() {
    let fixture = RuntimeFixture::new();
    let mut file: toml::Value = toml::from_str(RUNTIME).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let resolve = |f: &toml::Value| {
        fixture
            .parse(&toml::to_string(f).unwrap())
            .unwrap()
            .resolve(Path::new(common::RUNTIME_PATH))
    };
    file["adv"]["enabled"] = true.into();
    file["adv"]["direction"]["mode"] = "if_installed".into();
    common::custom_pack(&mut file, dir.path(), |p| {
        p["portrait_directory"] = dir.path().display().to_string().into();
        p["direction_file"] = "missing-direction.txt".into();
    });
    resolve(&file).unwrap();
    file["adv"]["direction"]["mode"] = "required".into();
    assert!(format!("{:#}", resolve_diagnostic(&file)).contains("立绘目录"));
    std::fs::write(dir.path().join("vanilla.png"), b"not a png").unwrap();
    assert!(format!("{:#}", resolve_diagnostic(&file)).contains("vanilla.png"));
    // Turning off portraits skips even a broken installation and its missing
    // instructions, while keeping the background selector available.
    let mut disabled = file.clone();
    disabled["adv"]["direction"]["mode"] = "disabled".into();
    let checked = resolve(&disabled).unwrap();
    checked
        .prepare_selected_client(nekos::config::StartupClient::Adv)
        .unwrap();
    assert!(
        checked
            .prepare_selected_client(nekos::config::StartupClient::AdvDirection)
            .is_err()
    );
    adv_portraits::install(dir.path(), &common::catalog_fixture::catalog());
    assert!(format!("{:#}", resolve_diagnostic(&file)).contains("missing-direction.txt"));
    common::custom_pack(&mut file, dir.path(), |p| {
        p["portrait_directory"] = dir.path().display().to_string().into();
    });
    resolve(&file).unwrap().prepare().unwrap();
    let mut bad = file.clone();
    assert!(bad["adv"]["direction"]["protocol_correction_file"].is_str());
    bad["adv"]["direction"]["protocol_correction_file"] = "missing-repair.txt".into();
    assert!(format!("{:#}", resolve_diagnostic(&bad)).contains("missing-repair.txt"));
    bad["adv"]["direction"]["mode"] = "disabled".into();
    resolve(&bad).unwrap();
    file["adv"]["direction"]["client"]["model"] = "no-model".into();
    assert!(format!("{:#}", resolve_diagnostic(&file)).contains("adv.direction.client"));
    remove_field(&mut file["adv"]["direction"], "client");
    assert!(fixture.parse(&toml::to_string(&file).unwrap()).is_err());
}

#[test]
fn adv_instructions_and_binding_are_resolved_only_when_enabled() {
    let fixture = RuntimeFixture::new();
    let mut file: toml::Value = toml::from_str(RUNTIME).unwrap();
    let resolve = |file: &toml::Value| {
        fixture
            .parse(&toml::to_string(file).unwrap())
            .unwrap()
            .resolve(Path::new(common::RUNTIME_PATH))
    };
    assert_eq!(file["adv"]["enabled"].as_bool(), Some(false));
    let original = file["adv"]["instructions_file"].clone();
    file["adv"]["instructions_file"] = "absent-adv.txt".into();
    assert!(resolve(&file).unwrap().adv().is_none());
    file["adv"]["enabled"] = true.into();
    let err = resolve_diagnostic(&file);
    assert!(format!("{err:#}").contains("absent-adv.txt"));
    file["adv"]["instructions_file"] = original;
    assert!(
        resolve(&file)
            .unwrap()
            .prepare()
            .unwrap()
            .bindings()
            .adv
            .is_some()
    );
    assert!(file["adv"]["client"]["model"].is_str());
    file["adv"]["client"]["model"] = "absent-model".into();
    let err = resolve_diagnostic(&file);
    assert!(format!("{err:#}").contains("adv.client"));
}

#[test]
fn adv_correction_requires_separate_bounded_budgets_and_prompt_paths() {
    fn section(file: &mut toml::Value, direction: bool) -> &mut toml::Value {
        if direction {
            &mut file["adv"]["direction"]
        } else {
            &mut file["adv"]
        }
    }
    let file: toml::Value = toml::from_str(RUNTIME).unwrap();
    let parse_error = |file: &toml::Value| {
        nekos::config::RuntimeConfigFile::parse(&toml::to_string(file).unwrap())
            .err()
            .expect("invalid correction config accepted")
            .to_string()
    };
    let mut missing = file.clone();
    remove_field(section(&mut missing, true), "history_turns");
    assert!(parse_error(&missing).contains("history_turns"));
    let mut zero = file.clone();
    section(&mut zero, true)["history_turns"] = 0.into();
    assert!(parse_error(&zero).contains("history_turns"));
    let mut too_many = file.clone();
    section(&mut too_many, true)["history_turns"] = 17.into();
    let error = format!("{:#}", resolve_diagnostic(&too_many));
    assert!(
        error.contains("configuration field adv: configuration field direction: configuration field history_turns")
            && error.contains("1..=16"),
        "{error}"
    );
    too_many["adv"]["enabled"] = true.into();
    let error = format!("{:#}", resolve_diagnostic(&too_many));
    assert!(
        error.contains("configuration field adv: configuration field direction: configuration field history_turns")
            && error.contains("1..=16"),
        "{error}"
    );
    for direction in [false, true] {
        for key in ["protocol_repair_attempts", "protocol_correction_file"] {
            let mut bad = file.clone();
            remove_field(section(&mut bad, direction), key);
            let error = parse_error(&bad);
            assert!(error.contains(key), "{error}");
        }
        let mut bad = file.clone();
        section(&mut bad, direction)["protocol_repair_attempts"] = 0.into();
        let error = parse_error(&bad);
        assert!(error.contains("protocol_repair_attempts"), "{error}");
        let (field_prefix, duplicate_prefix) = if direction {
            (
                "configuration field adv: configuration field direction: configuration field ",
                "adv.direction.protocol_",
            )
        } else {
            (
                "configuration field adv: configuration field ",
                "adv.protocol_",
            )
        };
        section(&mut bad, direction)["protocol_repair_attempts"] = 4.into();
        let error = format!("{:#}", resolve_diagnostic(&bad));
        assert!(
            error.contains(&format!("{field_prefix}protocol_repair_attempts"))
                && !error.contains(duplicate_prefix),
            "{error}"
        );
        section(&mut bad, direction)["protocol_repair_attempts"] = 1.into();
        section(&mut bad, direction)["protocol_correction_file"] = "".into();
        let error = format!("{:#}", resolve_diagnostic(&bad));
        assert!(
            error.contains(&format!("{field_prefix}protocol_correction_file"))
                && !error.contains(duplicate_prefix),
            "{error}"
        );
        let mut legacy = file.clone();
        assert!(
            section(&mut legacy, direction)
                .as_table_mut()
                .unwrap()
                .insert("on_failure".into(), "neutral".into())
                .is_none()
        );
        assert!(parse_error(&legacy).contains("on_failure"));
    }
    let dir = tempfile::tempdir().unwrap();
    let blank = dir.path().join("blank-correction.txt");
    std::fs::write(&blank, "  \n").unwrap();
    let mut bad = file;
    bad["adv"]["protocol_correction_file"] = blank.display().to_string().into();
    let fixture = RuntimeFixture::new();
    let disabled = fixture.parse(&toml::to_string(&bad).unwrap()).unwrap();
    assert!(
        disabled
            .resolve(Path::new(common::RUNTIME_PATH))
            .unwrap()
            .adv()
            .is_none()
    );
    bad["adv"]["enabled"] = true.into();
    let error = format!("{:#}", resolve_diagnostic(&bad));
    assert!(
        error.contains("protocol_correction_file") && error.contains("blank-correction.txt"),
        "{error}"
    );
}

#[test]
fn image_config_checks_activation_limits_assets_and_backend_before_gameplay() {
    let fixture = RuntimeFixture::new();
    let mut file: toml::Value = toml::from_str(RUNTIME).unwrap();
    assert_eq!(file["adv"]["images"]["enabled"].as_bool(), Some(false));
    file["adv"]["images"]["enabled"] = true.into();
    assert!(format!("{:#}", resolve_diagnostic(&file)).contains("requires adv.enabled"));
    assert_eq!(file["adv"]["enabled"].as_bool(), Some(false));
    file["adv"]["enabled"] = true.into();
    let config = fixture
        .parse(&toml::to_string(&file).unwrap())
        .unwrap()
        .resolve(Path::new(common::RUNTIME_PATH))
        .unwrap()
        .prepare()
        .unwrap();
    assert!(config.bindings().adv.as_ref().unwrap().painting().is_some());
    for (key, reason) in [
        ("style_file", "missing"),
        ("instructions_file", "missing"),
        ("selection_file", "missing"),
        ("composition_file", "missing"),
        ("codex_model", "codex_model"),
    ] {
        let mut bad = file.clone();
        let dir = tempfile::tempdir().unwrap();
        if matches!(key, "style_file" | "composition_file") {
            common::custom_pack(&mut bad, dir.path(), |p| {
                assert!(p[key].is_str());
                p[key] = "missing".into();
            });
        } else {
            assert!(bad["adv"]["images"][key].is_str());
            bad["adv"]["images"][key] = "missing".into();
        }
        assert!(format!("{:#}", resolve_diagnostic(&bad)).contains(reason));
    }
    assert!(file["adv"]["images"]["policy"]["concurrency"].is_integer());
    file["adv"]["images"]["policy"]["concurrency"] = 99.into();
    assert!(format!("{:#}", resolve_diagnostic(&file)).contains("adv.images.policy"));
}

#[test]
fn runtime_selects_one_pack_and_keeps_catalogs_and_databases_separate() {
    let fixture = RuntimeFixture::new();
    let first = fixture.load(Path::new(common::RUNTIME_PATH)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut runtime: toml::Value = toml::from_str(RUNTIME).unwrap();
    let mut backgrounds: serde_json::Value = serde_json::from_str(include_str!(
        "fixtures/config/assets/backgrounds/manifest.json"
    ))
    .unwrap();
    backgrounds["scenes"] = serde_json::json!({"station":"shop-day"});
    for entry in backgrounds["backgrounds"].as_array().unwrap() {
        let name = format!("{}.png", entry["id"].as_str().unwrap());
        std::fs::copy(
            fixture_dir().join("assets/backgrounds").join(&name),
            dir.path().join(name),
        )
        .unwrap();
    }
    std::fs::write(dir.path().join("images.json"), backgrounds.to_string()).unwrap();
    std::fs::write(dir.path().join("info.txt"), "Test station").unwrap();
    std::fs::create_dir(dir.path().join("openings")).unwrap();
    common::custom_pack(&mut runtime, dir.path(), |pack| {
        pack["id"] = "station".into();
        pack["notice"] = "info.txt".into();
        pack["scenes"] = "openings".into();
        pack["backgrounds"] = "images.json".into();
    });
    assert!(format!("{:#}", resolve_diagnostic(&runtime)).contains("missing database for station"));
    let same = runtime["databases"]["fixture"].clone();
    runtime["databases"]
        .as_table_mut()
        .unwrap()
        .insert("station".into(), same);
    assert!(format!("{:#}", resolve_diagnostic(&runtime)).contains("separate database"));
    runtime["databases"]["station"] = "station.db".into();
    let second = fixture
        .parse(&toml::to_string(&runtime).unwrap())
        .unwrap()
        .resolve(Path::new(common::RUNTIME_PATH))
        .unwrap();
    assert_eq!(second.catalog().id(), "station");
    assert_eq!(second.catalog().notice(), "Test station");
    assert_eq!(second.scenes(), &dir.path().join("openings"));
    assert_eq!(second.database(), &fixture_dir().join("station.db"));
    assert_eq!(
        second.catalog().opening_background(Some("station")),
        Some("/adv/shop-day.png")
    );
    assert_eq!(
        second
            .catalog()
            .opening_background(Some("la-soleil-friday")),
        None
    );
    assert_eq!(first.catalog().opening_background(Some("station")), None);
    assert_eq!(
        first.catalog().opening_background(Some("la-soleil-friday")),
        Some("/adv/living-morning.png")
    );
    assert!(second.catalog().background("/adv/../info.txt").is_none());
    backgrounds["backgrounds"][0]["id"] = "../info".into();
    std::fs::write(dir.path().join("images.json"), backgrounds.to_string()).unwrap();
    assert!(format!("{:#}", resolve_diagnostic(&runtime)).contains("背景条目无效"));
}

#[test]
fn runtime_compares_database_destinations_without_creating_them() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let fixture = RuntimeFixture::new();
    let mut file: toml::Value = toml::from_str(RUNTIME).unwrap();
    common::custom_pack(&mut file, base, |_| {});
    let resolve = |first: &str, second: &Path| {
        let mut file = file.clone();
        let bindings = file["databases"].as_table_mut().unwrap();
        assert!(bindings["fixture"].is_str());
        bindings["fixture"] = first.into();
        assert!(
            bindings
                .insert("station".into(), second.to_str().unwrap().into())
                .is_none()
        );
        fixture
            .parse(&toml::to_string(&file).unwrap())
            .unwrap()
            .resolve(&base.join("runtime.toml"))
    };
    let reject = |first: &str, second: &Path| {
        let error = anyhow::Error::new(resolve(first, second).err().unwrap());
        let message = format!("{error:#}");
        for expected in ["databases", "fixture", "station", "separate database"] {
            assert!(message.contains(expected), "{message}");
        }
    };
    let first = "saves/session.db";
    std::fs::create_dir(base.join("existing")).unwrap();
    reject(first, &base.join(first));
    reject(first, Path::new("existing/../saves/session.db"));
    reject(first, Path::new("other/missing/../../saves/session.db"));
    #[cfg(windows)]
    reject(first, Path::new("SAVES/Session.DB"));
    let empty = anyhow::Error::new(resolve(first, Path::new("")).err().unwrap());
    assert!(format!("{empty:#}").contains("databases.station: empty database path"));
    let distinct = resolve(first, Path::new("other/session.db")).unwrap();
    assert_eq!(distinct.database(), &base.join(first));
    assert!(!base.join("saves").exists());
    assert!(!base.join("other").exists());

    let original = base.join("existing/session.db");
    std::fs::write(&original, b"not a SQLite database").unwrap();
    std::fs::hard_link(&original, base.join("link.db")).unwrap();
    reject("existing/session.db", Path::new("link.db"));
    std::fs::copy(&original, base.join("copy.db")).unwrap();
    resolve("existing/session.db", Path::new("copy.db")).unwrap();
    assert_eq!(std::fs::read(original).unwrap(), b"not a SQLite database");

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("existing", base.join("alias")).unwrap();
        reject("existing/new/game.db", Path::new("alias/new/game.db"));
        std::fs::create_dir(base.join("existing/child")).unwrap();
        std::os::unix::fs::symlink("existing/child", base.join("deep")).unwrap();
        reject("existing/new/game.db", Path::new("deep/../new/game.db"));
        resolve("new/game.db", Path::new("deep/../new/game.db")).unwrap();
    }
}

#[test]
fn portrait_metadata_is_checked_even_without_private_pngs() {
    let dir = tempfile::tempdir().unwrap();
    let mut runtime: toml::Value = toml::from_str(RUNTIME).unwrap();
    common::custom_pack(&mut runtime, dir.path(), |p| {
        p["portraits"] = "layout.json".into();
    });
    let text = include_str!("fixtures/config/assets/characters/v1-internal/manifest.json");
    for (key, value, reason) in [
        ("/actors/0/id", serde_json::json!("../external"), "actors"),
        ("/actors/0/aliases", serde_json::json!(["香草"]), "actors"),
        (
            "/layouts/1/positions",
            serde_json::json!([75, 30]),
            "layouts",
        ),
        ("/lenses/near/crop", serde_json::json!(9999), "lenses"),
    ] {
        let mut layout: serde_json::Value = serde_json::from_str(text).unwrap();
        *layout.pointer_mut(key).unwrap() = value;
        std::fs::write(dir.path().join("layout.json"), layout.to_string()).unwrap();
        let err = format!("{:#}", resolve_diagnostic(&runtime));
        assert!(err.contains("立绘清单") && err.contains(reason), "{err}");
    }
    for crop in [0, 9999, u32::MAX] {
        let mut layout: serde_json::Value = serde_json::from_str(text).unwrap();
        let actor = layout["actors"][0].as_object_mut().unwrap();
        assert!(
            actor
                .insert(
                    "nearFrame".into(),
                    serde_json::json!({"anchorY": 10, "crop": crop})
                )
                .is_none()
        );
        std::fs::write(dir.path().join("layout.json"), layout.to_string()).unwrap();
        let err = format!("{:#}", resolve_diagnostic(&runtime));
        assert!(err.contains("立绘清单") && err.contains("actors."), "{err}");
    }
}

#[test]
fn required_idle_cannot_be_skipped_by_an_absent_or_disabled_static_cast() {
    let dir = tempfile::tempdir().unwrap();
    let mut file: toml::Value = toml::from_str(RUNTIME).unwrap();
    common::custom_pack(&mut file, dir.path(), |pack| {
        pack["portrait_directory"] = dir.path().join("absent-cast").display().to_string().into();
    });
    file["adv"]["enabled"] = true.into();
    file["adv"]["direction"]["mode"] = "if_installed".into();
    file["adv"]["direction"]["idle"]["mode"] = "if_installed".into();
    let fixture = RuntimeFixture::new();
    fixture
        .parse(&toml::to_string(&file).unwrap())
        .unwrap()
        .resolve(Path::new(common::RUNTIME_PATH))
        .unwrap();

    file["adv"]["direction"]["idle"]["mode"] = "required".into();
    let err = format!("{:#}", resolve_diagnostic(&file));
    assert!(
        err.contains("portrait_directory") && err.contains("absent-cast"),
        "{err}"
    );

    for (enabled, mode) in [(false, "if_installed"), (true, "disabled")] {
        file["adv"]["enabled"] = enabled.into();
        file["adv"]["direction"]["mode"] = mode.into();
        let err = format!("{:#}", resolve_diagnostic(&file));
        assert!(
            err.contains("required idle library needs ADV") && err.contains("field idle"),
            "{err}"
        );
    }
}

#[test]
fn direction_idle_configuration_is_explicit_validated_and_attributed() {
    let fixture = RuntimeFixture::new();
    let base: toml::Value = toml::from_str(RUNTIME).unwrap();
    let resolve = |f: &toml::Value| {
        fixture
            .parse(&toml::to_string(f).unwrap())
            .unwrap()
            .resolve(Path::new(common::RUNTIME_PATH))
    };

    // Missing [adv.direction.idle] fails parse.
    let mut missing_section = base.clone();
    remove_field(&mut missing_section["adv"]["direction"], "idle");
    assert!(
        fixture
            .parse(&toml::to_string(&missing_section).unwrap())
            .is_err()
    );

    // PackFile no longer accepts emote_directory.
    let pack_dir = tempfile::tempdir().unwrap();
    let mut with_legacy_pack_emote = base.clone();
    common::custom_pack(&mut with_legacy_pack_emote, pack_dir.path(), |p| {
        p.as_table_mut()
            .unwrap()
            .insert("emote_directory".into(), "legacy".into());
    });
    assert!(
        format!("{:#}", resolve_diagnostic(&with_legacy_pack_emote)).contains("emote_directory")
    );

    // Empty path or empty/padded pack key in libraries fails even when adv or direction/idle is disabled.
    for (enabled, dir_mode, idle_mode) in [
        (false, "disabled", "disabled"),
        (true, "disabled", "disabled"),
        (true, "if_installed", "disabled"),
    ] {
        for (key, value) in [
            ("fixture", ""),
            ("", "some-dir"),
            ("   ", "some-dir"),
            (" fixture", "some-dir"),
            ("fixture ", "some-dir"),
        ] {
            let mut bad = base.clone();
            bad["adv"]["enabled"] = enabled.into();
            bad["adv"]["direction"]["mode"] = dir_mode.into();
            bad["adv"]["direction"]["idle"]["mode"] = idle_mode.into();
            let libs = bad["adv"]["direction"]["idle"]["libraries"]
                .as_table_mut()
                .unwrap();
            libs.clear();
            libs.insert(key.into(), value.into());
            let err = format!("{:#}", resolve_diagnostic(&bad));
            assert!(
                err.contains("configuration field direction")
                    && err.contains("configuration field idle")
                    && err.contains("configuration field libraries"),
                "enabled={enabled}, dir={dir_mode}, idle={idle_mode}, {key:?}={value:?}: {err}"
            );
        }
    }

    // Install synthetic static portraits so direction loads and reaches idle resolution.
    let work = tempfile::tempdir().unwrap();
    let portrait_dir = work.path().join("cast");
    adv_portraits::install(&portrait_dir, &common::catalog_fixture::catalog());
    let corrupt_idle = work.path().join("corrupt-idle");
    std::fs::create_dir_all(&corrupt_idle).unwrap();
    std::fs::write(corrupt_idle.join("manifest.json"), b"{not json").unwrap();
    let absent_idle = work.path().join("absent-idle");

    let mut active = base.clone();
    active["adv"]["enabled"] = true.into();
    active["adv"]["direction"]["mode"] = "required".into();
    common::custom_pack(&mut active, work.path(), |p| {
        p["portrait_directory"] = portrait_dir.display().to_string().into();
    });

    // mode = "disabled" skips a corrupt directory.
    active["adv"]["direction"]["idle"]["mode"] = "disabled".into();
    active["adv"]["direction"]["idle"]["libraries"]
        .as_table_mut()
        .unwrap()
        .insert("fixture".into(), corrupt_idle.display().to_string().into());
    resolve(&active).unwrap();

    // mode = "if_installed" skips absent mapping and absent directory.
    active["adv"]["direction"]["idle"]["mode"] = "if_installed".into();
    active["adv"]["direction"]["idle"]["libraries"]
        .as_table_mut()
        .unwrap()
        .clear();
    resolve(&active).unwrap();

    active["adv"]["direction"]["idle"]["libraries"]
        .as_table_mut()
        .unwrap()
        .insert("fixture".into(), absent_idle.display().to_string().into());
    resolve(&active).unwrap();

    // mode = "if_installed" fails with file path and attributes to direction.idle (not portrait_directory)
    // when the configured directory exists and is corrupt.
    active["adv"]["direction"]["idle"]["libraries"]
        .as_table_mut()
        .unwrap()
        .insert("fixture".into(), corrupt_idle.display().to_string().into());
    let corrupt_err = format!("{:#}", resolve_diagnostic(&active));
    assert!(
        corrupt_err.contains("manifest.json")
            && corrupt_err.contains("configuration field direction")
            && corrupt_err.contains("configuration field idle")
            && !corrupt_err.contains("portrait_directory"),
        "{corrupt_err}"
    );

    // mode = "required" fails when pack is absent from libraries or directory is absent.
    active["adv"]["direction"]["idle"]["mode"] = "required".into();
    active["adv"]["direction"]["idle"]["libraries"]
        .as_table_mut()
        .unwrap()
        .clear();
    let missing_key_err = format!("{:#}", resolve_diagnostic(&active));
    assert!(
        missing_key_err.contains("missing idle library for pack fixture")
            && missing_key_err.contains("configuration field direction")
            && missing_key_err.contains("configuration field idle")
            && missing_key_err.contains("configuration field libraries"),
        "{missing_key_err}"
    );

    active["adv"]["direction"]["idle"]["libraries"]
        .as_table_mut()
        .unwrap()
        .insert("fixture".into(), absent_idle.display().to_string().into());
    let missing_dir_err = format!("{:#}", resolve_diagnostic(&active));
    assert!(
        missing_dir_err.contains("absent-idle")
            && missing_dir_err.contains("configuration field direction")
            && missing_dir_err.contains("configuration field idle")
            && !missing_dir_err.contains("portrait_directory"),
        "{missing_dir_err}"
    );
}

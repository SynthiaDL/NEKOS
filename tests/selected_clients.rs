mod common;
use common::RuntimeFixture;

use nekos::components::planning::PlanningTask;
use nekos::config::{Error, StartupClient, prepare_client};
use nekos_inference::types::{CallOptions, StructuredClient};
use std::path::Path;

#[tokio::test]
async fn selected_enabled_bindings_preserve_factory_identity_and_effective_options() {
    let runtime_fixture = RuntimeFixture::new();
    let mut runtime: toml::Value =
        toml::from_str(include_str!("fixtures/config/runtime.toml")).unwrap();
    assert_eq!(runtime["adv"]["enabled"].as_bool(), Some(false));
    runtime["adv"]["enabled"] = true.into();
    let revision = runtime["revision"].as_table_mut().unwrap();
    revision.insert("backend".into(), "claude-code".into());
    revision.insert("model".into(), "sonnet".into());
    revision.insert("reasoning_effort".into(), "medium".into());
    runtime["llm_backends"]["claude_code"] = toml::from_str::<toml::Value>(
        r#"
enabled = true
bin = "claude"
turn_timeout_seconds = 180
context_warn_ratio = 0.80
context_error_ratio = 0.90
model_context_windows = { "sonnet" = 200000 }
environment = { profile_dir = ".nekos/backends/claude-code/profile", work_dir = ".nekos/backends/claude-code/work", allowed_exceptions = [] }
"#,
    )
    .unwrap();
    let config = runtime_fixture
        .parse(&toml::to_string(&runtime).unwrap())
        .unwrap()
        .resolve(Path::new(common::RUNTIME_PATH))
        .unwrap();
    let mut fixture = common::StartupFixture::from(config);
    fixture.enable_expression_task();
    let config = fixture.into_unchecked().unwrap().check().unwrap();
    let mut bindings = vec![
        (StartupClient::Adv, &config.adv().as_ref().unwrap().client),
        (StartupClient::Draft, config.draft()),
        (StartupClient::Revision, config.revision()),
        (StartupClient::Verification, config.verification()),
        (
            StartupClient::RevisionContinuity,
            config.revision_continuity(),
        ),
    ];
    bindings.extend(
        config
            .audits()
            .iter()
            .map(|(id, client)| (StartupClient::Audit(id.clone()), client)),
    );
    bindings.extend(config.planning().iter().filter_map(|(task, client)| {
        config
            .planner()
            .as_ref()
            .is_some_and(|planner| planner.enabled(*task))
            .then_some((StartupClient::Planning(*task), client))
    }));
    for task in config
        .review()
        .expression_tasks
        .iter()
        .filter(|t| t.enabled)
    {
        bindings.push((
            StartupClient::ExpressionTask(task.id.clone()),
            &config.expression_tasks()[&task.id],
        ));
    }
    if config.review().repetition.enabled {
        bindings.push((StartupClient::Repetition, config.repetition()));
    }
    if config.options().enabled {
        bindings.push((StartupClient::Options, config.options_client()));
    }

    let storage = nekos_storage::Storage::open_in_memory().await.unwrap();
    for (selected, raw) in bindings {
        let selected = config.prepare_selected_client(selected).unwrap();
        let independent = prepare_client(raw.clone(), config.llm_backends()).unwrap();
        assert_eq!(selected.backend(), independent.backend());
        assert_eq!(selected.model(), independent.model());
        let selected = selected.build_structured(&storage).unwrap();
        let independent = independent.build_structured(&storage).unwrap();
        assert_eq!(selected.model_name(), independent.model_name());
        assert_eq!(selected.backend_name(), independent.backend_name());
        assert!(selected.cache_identity().is_some());
        assert_eq!(selected.cache_identity(), independent.cache_identity());
        let defaults = selected.effective_options(CallOptions::default());
        assert_eq!(defaults, raw.backend().call_options());
        for options in [
            CallOptions::default(),
            CallOptions {
                reasoning_effort: Some("explicit-request-effort".into()),
            },
        ] {
            assert_eq!(
                serde_json::to_value(selected.effective_options(options.clone())).unwrap(),
                serde_json::to_value(independent.effective_options(options)).unwrap(),
            );
        }
    }
}

#[test]
fn disabled_bindings_cannot_be_prepared_even_when_unchecked_settings_are_present() {
    let runtime_fixture = RuntimeFixture::new();
    for disable_planner in [false, true] {
        let mut fixture = common::load_config(&runtime_fixture).unwrap();
        fixture.drama_designer = None;
        fixture.planner.as_mut().unwrap().relationships.enabled = false;
        fixture.review.expression_tasks = std::mem::take(&mut fixture.review.expression_tasks)
            .into_iter()
            .map(|task| {
                let mut task = task.into_unchecked();
                task.enabled = false;
                task.check().unwrap()
            })
            .collect();
        fixture.review.repetition.enabled = false;
        fixture.options.enabled = false;
        for client in fixture.expression_tasks.values_mut() {
            client.model_mut().clear();
        }
        fixture.repetition.model_mut().clear();
        fixture.options_client.model_mut().clear();
        if disable_planner {
            fixture.planner = None;
        }
        let mut disabled = vec![
            StartupClient::ExpressionTask("argon_expression".into()),
            StartupClient::Repetition,
            StartupClient::Options,
            StartupClient::Adv,
        ];
        for (task, client) in &mut fixture.planning {
            if disable_planner
                || !matches!(task, PlanningTask::Background | PlanningTask::Foreground)
            {
                client.model_mut().clear();
                disabled.push(StartupClient::Planning(*task));
            }
        }
        let config = fixture.into_unchecked().unwrap().check().unwrap();
        for selected in disabled {
            let error = config.prepare_selected_client(selected).unwrap_err();
            assert!(matches!(
                error,
                Error::InvalidConfiguration(message) if message.contains("disabled")
            ));
        }
        if !disable_planner {
            config
                .prepare_selected_client(StartupClient::Planning(PlanningTask::Background))
                .unwrap();
        }
    }
}

#[test]
fn selecting_an_unknown_audit_reports_the_requested_id() {
    let runtime_fixture = RuntimeFixture::new();
    let config = runtime_fixture
        .load(Path::new(common::RUNTIME_PATH))
        .unwrap();
    let id = "unknown-selected-audit".parse().unwrap();
    let error = config
        .prepare_selected_client(StartupClient::Audit(id))
        .unwrap_err();
    assert!(matches!(
        error,
        Error::InvalidConfiguration(message)
            if message.contains("unknown audit") && message.contains("unknown-selected-audit")
    ));
}

//! Probe the isolated image binding without executing any model calls.
mod common;

use common::{RuntimeFixture, StartupFixture};
use nekos::{config::BackendKind, orchestrator::Orchestrator};
use nekos_storage::Storage;
use nekos_test_fakes::{ControlSpec, FakeBackend, FakeCliFixture, InitControl, sidecar_path};
use std::{fs, path::Path};

#[derive(Clone, Copy)]
enum CodexUse {
    Disabled,
    ImagesOnly,
    SharedModel,
    SeparateModels,
}

fn configuration(
    fixture: &RuntimeFixture,
    usage: CodexUse,
    codex: &FakeCliFixture,
    agy: &FakeCliFixture,
) -> nekos::config::StartupConfig {
    let mut file: toml::Value =
        toml::from_str(include_str!("fixtures/config/runtime.toml")).unwrap();
    file["llm_backends"]["codex_app_server"]["bin"] = codex.binary_string().into();
    file["llm_backends"]["antigravity"]["bin"] = agy.binary_string().into();
    assert_eq!(file["adv"]["enabled"].as_bool(), Some(false));
    file["adv"]["enabled"] = true.into();
    assert_eq!(file["adv"]["images"]["enabled"].as_bool(), Some(false));
    file["adv"]["images"]["enabled"] = (!matches!(usage, CodexUse::Disabled)).into();
    if !matches!(usage, CodexUse::SharedModel) {
        file["adv"]["images"]["codex_model"] = "fixture-image".into();
        let windows = file["llm_backends"]["codex_app_server"]["model_context_windows"]
            .as_table_mut()
            .unwrap();
        assert!(
            windows
                .insert("fixture-image".into(), 192_000.into())
                .is_none()
        );
    }
    let config = fixture
        .parse(&toml::to_string(&file).unwrap())
        .unwrap()
        .resolve(Path::new(common::RUNTIME_PATH))
        .unwrap();
    let mut config = StartupFixture::from(config);
    if matches!(usage, CodexUse::ImagesOnly | CodexUse::Disabled) {
        let text = config.options_client.clone();
        assert_eq!(text.backend().kind(), BackendKind::Antigravity);
        for binding in config
            .planning
            .values_mut()
            .chain(config.audits.values_mut())
            .chain(config.expression_tasks.values_mut())
            .chain([
                &mut config.verification,
                &mut config.revision_continuity,
                &mut config.repetition,
            ])
        {
            binding.clone_from(&text);
        }
    }
    config.into_unchecked().unwrap().check().unwrap()
}

async fn check_diagnostics(usage: CodexUse) {
    let root = tempfile::tempdir().unwrap();
    let rpc_started = root.path().join("rpc-started");
    let codex = FakeCliFixture::new(
        FakeBackend::Codex,
        &ControlSpec {
            version: Some("test-cli 1.2.3 private-version-output".into()),
            init: InitControl {
                pid_file: Some(rpc_started.clone()),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let count = sidecar_path(codex.binary_path(), "version-count");
    fs::write(&count, "0").unwrap();
    let agy = FakeCliFixture::new(FakeBackend::Antigravity, &ControlSpec::default());
    let fixture = RuntimeFixture::new();
    let config = configuration(&fixture, usage, &codex, &agy)
        .prepare()
        .unwrap();
    let storage = Storage::open(root.path().join("test.sqlite3"))
        .await
        .unwrap();
    let runtime = Orchestrator::from_startup(storage, config).unwrap();
    let backend = BackendKind::CodexAppServer.wire_id();
    let before = runtime.debug_config();
    let enabled = !matches!(usage, CodexUse::Disabled);
    assert_eq!(
        before
            .backend_environments
            .iter()
            .any(|line| line.starts_with(backend) && line.contains("CLI 版本=未探测")),
        enabled
    );
    tokio::join!(runtime.probe_cli_versions(), runtime.probe_cli_versions());
    let debug = runtime.debug_config();
    let summaries: Vec<_> = debug
        .backend_environments
        .iter()
        .filter(|line| line.starts_with(backend))
        .collect();
    assert_eq!(summaries.len(), usize::from(enabled));
    assert_eq!(
        fs::read_to_string(count).unwrap(),
        if enabled { "1" } else { "0" }
    );
    assert!(!rpc_started.exists());
    assert!(
        !serde_json::to_string(&debug)
            .unwrap()
            .contains("private-version-output")
    );
    let limits: Vec<_> = debug
        .context_limits
        .iter()
        .filter(|limit| limit.backend == backend)
        .collect();
    let windows = runtime.model_context_windows();
    let expected = if matches!(usage, CodexUse::SeparateModels) {
        2
    } else {
        usize::from(enabled)
    };
    assert_eq!(limits.len(), expected);
    assert_eq!(
        windows.keys().filter(|(name, _)| name == backend).count(),
        expected
    );
    if enabled {
        assert!(summaries[0].contains("CLI 版本=1.2.3"), "{summaries:?}");
        let (model, window) = if matches!(usage, CodexUse::SharedModel) {
            ("fixture-analysis", 450_000)
        } else {
            ("fixture-image", 192_000)
        };
        let limit = limits.iter().find(|limit| limit.model == model).unwrap();
        assert_eq!(limit.context_window, window);
        assert_eq!(windows[&(backend.into(), model.into())], window);
        assert_eq!((limit.warn_ratio, limit.error_ratio), (0.90, 0.95));
        assert_eq!(
            (limit.warn_tokens, limit.error_tokens),
            (window * 90 / 100, window * 95 / 100)
        );
    }
    runtime.shutdown().await;
}

#[tokio::test]
async fn image_exclusive_backend_is_probed_only_when_enabled() {
    check_diagnostics(CodexUse::ImagesOnly).await;
    check_diagnostics(CodexUse::Disabled).await;
}

#[tokio::test]
async fn image_and_text_share_one_probe_and_one_policy_per_model() {
    check_diagnostics(CodexUse::SharedModel).await;
    check_diagnostics(CodexUse::SeparateModels).await;
}

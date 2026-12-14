use super::*;
use nekos::config::{BackendKind, ClientConfig};
use nekos_inference::types::CallOptions;

fn cli_client(backend: &str, effort: &str) -> ClientConfig {
    serde_json::from_value(serde_json::json!({
        "backend": backend,
        "model": "fixture",
        "reasoning_effort": effort,
    }))
    .unwrap()
}

#[test]
fn backend_override_requires_explicit_effort_for_cli_backends() {
    let source = cli_client("antigravity", "low");
    for backend in [
        BackendKind::Antigravity,
        BackendKind::CodexAppServer,
        BackendKind::ClaudeCode,
    ] {
        assert!(reconfigure_client(&source, backend, "fixture", None).is_err());
    }
}

#[test]
fn backend_override_preserves_supported_explicit_options() {
    let source = cli_client("antigravity", "low");
    let changed =
        reconfigure_client(&source, BackendKind::CodexAppServer, "next-model", Some("high"))
            .unwrap();
    let (backend, model) = changed.into_parts();
    assert_eq!(backend.kind(), BackendKind::CodexAppServer);
    assert_eq!(backend.call_options(), CallOptions::default());
    assert_eq!(backend.reasoning_effort(), Some("high"));
    assert_eq!(model, "next-model");
}

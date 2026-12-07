mod common;

use nekos_contracts::Usage;
use nekos_inference::types::{
    CallOptions, ConfiguredClient, ModelMetrics, ModelOutput, StructuredClient, StructuredRequest,
};
use serde_json::{Value, json};
use std::{future::Future, pin::Pin};

#[derive(Clone)]
struct Echo(Option<&'static str>);
impl StructuredClient for Echo {
    fn model_name(&self) -> &'static str {
        "model"
    }
    fn backend_name(&self) -> &'static str {
        "test"
    }
    fn cache_identity(&self) -> Option<String> {
        self.0.map(str::to_owned)
    }
    fn complete(
        &self,
        request: StructuredRequest,
    ) -> Pin<Box<dyn Future<Output = nekos_inference::Result<ModelOutput<Value>>> + Send + '_>>
    {
        Box::pin(async move {
            Ok(ModelOutput {
                value: serde_json::to_value(&request.options)?,
                usage: Usage::ZERO,
                metrics: ModelMetrics::default(),
                input: None,
                context: (),
            })
        })
    }
}
fn request() -> StructuredRequest {
    StructuredRequest {
        logical_context: None,
        name: "task".into(),
        instructions: "system".into(),
        input: "input".into(),
        schema: json!({"type":"object"}),
        options: CallOptions::default(),
    }
}
#[test]
fn preparation_identity_covers_the_complete_request_and_client() {
    let original = request();
    let client = Echo(Some("config"));
    let key = original.preparation_key(&client).unwrap();
    assert!(key.is_some());
    assert_eq!(key, original.preparation_key(&client).unwrap());
    let mut variants = vec![];
    let mut r = original.clone();
    r.name = "other".into();
    variants.push(r);
    let mut r = original.clone();
    r.instructions = "other".into();
    variants.push(r);
    let mut r = original.clone();
    r.input = "other".into();
    variants.push(r);
    let mut r = original.clone();
    r.schema = json!({"type":"string"});
    variants.push(r);
    let mut r = original.clone();
    r.options.reasoning_effort = Some("high".into());
    variants.push(r);
    for variant in variants {
        assert_ne!(key, variant.preparation_key(&client).unwrap());
    }
    assert_ne!(
        key,
        original
            .preparation_key(&Echo(Some("changed-config")))
            .unwrap()
    );
    assert_eq!(original.preparation_key(&Echo(None)).unwrap(), None);
}
#[tokio::test]
async fn configured_defaults_affect_identity_and_preserve_call_overrides() {
    let inner = Echo(Some("config"));
    let passthrough = ConfiguredClient::new(inner.clone(), CallOptions::default());
    assert_eq!(passthrough.cache_identity(), inner.cache_identity());
    let low_effort = ConfiguredClient::new(
        inner.clone(),
        CallOptions {
            reasoning_effort: Some("low".into()),
        },
    );
    let medium_effort = ConfiguredClient::new(
        inner.clone(),
        CallOptions {
            reasoning_effort: Some("medium".into()),
        },
    );
    let high_effort = ConfiguredClient::new(
        inner,
        CallOptions {
            reasoning_effort: Some("high".into()),
        },
    );
    assert_ne!(passthrough.cache_identity(), low_effort.cache_identity());
    assert_ne!(passthrough.cache_identity(), high_effort.cache_identity());
    assert_ne!(low_effort.cache_identity(), medium_effort.cache_identity());
    assert_ne!(low_effort.cache_identity(), high_effort.cache_identity());
    // Repeated lookups stay stable and do not nest-hash the inner client identity.
    let low_id = low_effort.cache_identity().unwrap();
    assert_eq!(low_effort.cache_identity().as_deref(), Some(low_id.as_str()));
    assert!(low_id.contains("config"));
    let mut request = request();
    assert_eq!(
        low_effort.complete(request.clone()).await.unwrap().value["reasoning_effort"],
        "low"
    );
    request.options.reasoning_effort = Some("high".into());
    assert_eq!(
        low_effort.complete(request.clone()).await.unwrap().value["reasoning_effort"],
        "high"
    );
    assert_eq!(
        low_effort.complete(request.clone()).await.unwrap().value["reasoning_effort"],
        "high"
    );
    let unknown = ConfiguredClient::new(Echo(None), CallOptions::default());
    assert_eq!(unknown.cache_identity(), None);
    let unknown_with_defaults = ConfiguredClient::new(
        Echo(None),
        CallOptions {
            reasoning_effort: Some("high".into()),
        },
    );
    assert_eq!(unknown_with_defaults.cache_identity(), None);
}
#[test]
fn process_identity_is_stable_across_instances_and_tracks_configuration() {
    use nekos_inference::Backend;
    use nekos_inference::backends::{
        antigravity::AntigravityTransport, claude_code::ClaudeTransport,
        codex_app_server::CodexTransport,
    };
    let dir = tempfile::tempdir().unwrap();
    let bin_a = dir.path().join("bin-a.exe");
    let bin_b = dir.path().join("bin-b.exe");
    std::fs::write(&bin_a, "a").unwrap();
    std::fs::write(&bin_b, "b").unwrap();
    let bin_a = bin_a.to_string_lossy().into_owned();
    let bin_b = bin_b.to_string_lossy().into_owned();
    let policy = nekos_inference::ContextLimitPolicy::new(256_000, 0.8, 0.9).unwrap();
    let codex_environment = common::CliEnvironmentFixture::new(bin_a.clone(), "codex-app-server");
    let codex = |effort: &str| {
        CodexTransport::new(
            codex_environment.prepared(),
            "model".into(),
            effort.into(),
            policy,
        )
        .unwrap()
    };
    let codex_transport = codex("medium");
    let baseline = codex_transport.identity();
    assert_eq!(baseline, codex_transport.identity());
    assert_eq!(baseline, codex("medium").identity());
    assert_ne!(baseline, codex("high").identity());
    assert_ne!(
        baseline,
        CodexTransport::new(
            codex_environment.prepared(),
            "other-model".into(),
            "medium".into(),
            policy,
        )
        .unwrap()
        .identity()
    );
    let other_codex_environment =
        common::CliEnvironmentFixture::new(bin_b.clone(), "codex-app-server");
    assert_ne!(
        baseline,
        CodexTransport::new(
            other_codex_environment.prepared(),
            "model".into(),
            "medium".into(),
            policy,
        )
        .unwrap()
        .identity()
    );
    let agy_environment = common::CliEnvironmentFixture::new(bin_a.clone(), "antigravity");
    let agy = |effort: &str| {
        AntigravityTransport::new(
            agy_environment.prepared(),
            "model".into(),
            effort.into(),
            policy,
        )
        .unwrap()
    };
    let agy_transport = agy("medium");
    let baseline = agy_transport.identity();
    assert_eq!(baseline, agy_transport.identity());
    assert_eq!(baseline, agy("medium").identity());
    assert_ne!(baseline, agy("high").identity());
    assert_ne!(
        baseline,
        AntigravityTransport::new(
            agy_environment.prepared(),
            "other-model".into(),
            "medium".into(),
            policy,
        )
        .unwrap()
        .identity()
    );
    let other_agy_environment = common::CliEnvironmentFixture::new(bin_b.clone(), "antigravity");
    assert_ne!(
        baseline,
        AntigravityTransport::new(
            other_agy_environment.prepared(),
            "model".into(),
            "medium".into(),
            policy,
        )
        .unwrap()
        .identity()
    );
    let claude_environment = common::CliEnvironmentFixture::new(bin_a, "claude-code");
    let claude = |effort: &str| {
        ClaudeTransport::new(
            claude_environment.prepared(),
            "model".into(),
            effort.into(),
            policy,
        )
        .unwrap()
    };
    let claude_transport = claude("medium");
    let baseline = claude_transport.identity();
    assert_eq!(baseline, claude_transport.identity());
    assert_eq!(baseline, claude("medium").identity());
    assert_ne!(baseline, claude("high").identity());
    assert_ne!(
        baseline,
        ClaudeTransport::new(
            claude_environment.prepared(),
            "other-model".into(),
            "medium".into(),
            policy,
        )
        .unwrap()
        .identity()
    );
    let other_claude_environment = common::CliEnvironmentFixture::new(bin_b, "claude-code");
    assert_ne!(
        baseline,
        ClaudeTransport::new(
            other_claude_environment.prepared(),
            "model".into(),
            "medium".into(),
            policy,
        )
        .unwrap()
        .identity()
    );
}

#[test]
fn preparation_replays_across_attempts_but_not_changed_logical_messages() {
    let mut r = request();
    let authority = nekos_inference::Authority {
        session_id: "one".into(),
        lane: "persona".into(),
        context_revision: 0,
        parent_turn_id: None,
        attempt_id: Some("first".into()),
        request_id: "first-request".into(),
        committed_turn_ids: vec![],
    };
    r.logical_context = Some(nekos_inference::LogicalContext::snapshot(
        r.input.clone(),
        Some(authority),
    ));
    let key = r.preparation_key(&Echo(Some("client"))).unwrap();
    let a = r
        .logical_context
        .as_mut()
        .unwrap()
        .authority
        .as_mut()
        .unwrap();
    a.attempt_id = Some("retry".into());
    a.request_id = "retry-request".into();
    a.session_id = "fork".into();
    assert_eq!(key, r.preparation_key(&Echo(Some("client"))).unwrap());
    r.logical_context.as_mut().unwrap().history.push(
        nekos_inference::HistoryEntry::user_text("turn-1", "changed history"),
    );
    assert_ne!(key, r.preparation_key(&Echo(Some("client"))).unwrap());
}

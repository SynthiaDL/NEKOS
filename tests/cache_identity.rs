mod common;

use nekos_contracts::Usage;
use nekos_inference::{
    backends::http::{GeminiClient, OpenAiClient},
    types::{
        CallOptions, ConfiguredClient, ModelMetrics, ModelOutput, StructuredClient,
        StructuredRequest,
    },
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
    r.options.thinking_enabled = Some(false);
    variants.push(r);
    let mut r = original.clone();
    r.options.reasoning_effort = Some("high".into());
    variants.push(r);
    let mut r = original.clone();
    r.options.max_output_tokens = Some(32);
    variants.push(r);
    let mut r = original.clone();
    r.options.cache_key = Some("other".into());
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
    let disabled = ConfiguredClient::new(
        inner.clone(),
        CallOptions {
            thinking_enabled: Some(false),
            ..Default::default()
        },
    );
    let enabled = ConfiguredClient::new(
        inner,
        CallOptions {
            thinking_enabled: Some(true),
            ..Default::default()
        },
    );
    assert_ne!(disabled.cache_identity(), enabled.cache_identity());
    let mut request = request();
    assert_eq!(
        disabled.complete(request.clone()).await.unwrap().value["thinking_enabled"],
        false
    );
    request.options.thinking_enabled = Some(true);
    assert_eq!(
        disabled.complete(request.clone()).await.unwrap().value["thinking_enabled"],
        true
    );
    assert_eq!(
        disabled.complete(request.clone()).await.unwrap().value["thinking_enabled"],
        true
    );
    let unknown = ConfiguredClient::new(Echo(None), CallOptions::default());
    assert_eq!(unknown.cache_identity(), None);
}
#[test]
fn http_identities_cover_inference_settings_but_exclude_credentials() {
    let openai = |key: &str, endpoint: &str, effort: &str| {
        OpenAiClient::new(
            key.into(),
            endpoint,
            "model".into(),
            1,
            effort.into(),
            nekos_inference::backends::http::NetworkSettings::new(None).unwrap(),
            nekos_inference::ContextLimitPolicy::new(128_000, 0.8, 0.9).unwrap(),
        )
        .unwrap()
    };
    let baseline = openai("secret-a", "http://localhost/a", "medium").cache_identity();
    assert_eq!(
        baseline,
        openai("secret-b", "http://localhost/a", "medium").cache_identity()
    );
    assert_ne!(
        baseline,
        openai("secret-a", "http://localhost/b", "medium").cache_identity()
    );
    assert_ne!(
        baseline,
        openai("secret-a", "http://localhost/a", "high").cache_identity()
    );
    let router = |provider: &str| {
        OpenAiClient::new(
            "key".into(),
            "http://localhost",
            "model".into(),
            1,
            "medium".into(),
            nekos_inference::backends::http::NetworkSettings::new(None).unwrap(),
            nekos_inference::ContextLimitPolicy::new(128_000, 0.8, 0.9).unwrap(),
        )
        .unwrap()
        .with_openrouter_provider(provider.into())
        .unwrap()
    };
    assert_ne!(
        router("first").cache_identity(),
        router("second").cache_identity()
    );
    let gemini = |thinking| {
        GeminiClient::new_with_network(
            "key".into(),
            "http://localhost",
            "model",
            1,
            nekos_inference::backends::http::NetworkSettings::new(None).unwrap(),
            None,
            nekos_inference::ContextLimitPolicy::new(128_000, 0.8, 0.9).unwrap(),
        )
        .unwrap()
        .with_thinking(thinking)
    };
    assert_ne!(
        gemini(true).cache_identity(),
        gemini(false).cache_identity()
    );
}

#[test]
fn process_identity_is_stable_across_instances_and_tracks_configuration() {
    use nekos_inference::Backend;
    use nekos_inference::backends::{
        antigravity::AntigravityTransport, codex_app_server::CodexTransport,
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
    let baseline = codex("medium").identity();
    assert_eq!(baseline, codex("medium").identity());
    assert_ne!(baseline, codex("high").identity());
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
    let agy_environment = common::CliEnvironmentFixture::new(bin_a, "antigravity");
    let agy = |effort: &str| {
        AntigravityTransport::new(
            agy_environment.prepared(),
            "model".into(),
            effort.into(),
            policy,
        )
        .unwrap()
    };
    let baseline = agy("medium").identity();
    assert_eq!(baseline, agy("medium").identity());
    assert_ne!(baseline, agy("high").identity());
    let other_agy_environment = common::CliEnvironmentFixture::new(bin_b, "antigravity");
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

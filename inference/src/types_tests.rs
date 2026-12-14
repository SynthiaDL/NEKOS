use super::*;
use serde_json::json;

struct OptionEcho;
impl StructuredClient for OptionEcho {
    fn effective_options(&self, mut options: CallOptions) -> CallOptions {
        options
            .reasoning_effort
            .get_or_insert_with(|| "custom".into());
        options
    }
    fn model_name(&self) -> &'static str {
        "echo"
    }
    fn backend_name(&self) -> &'static str {
        "echo"
    }
    fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
        Box::pin(async move {
            Ok(ModelOutput {
                value: serde_json::to_value(request.options)?,
                usage: nekos_contracts::Usage::ZERO,
                metrics: ModelMetrics::default(),
                input: None,
                context: (),
            })
        })
    }
}

fn request(options: CallOptions) -> StructuredRequest {
    StructuredRequest {
        logical_context: None,
        name: "options".into(),
        instructions: String::new(),
        input: "".into(),
        schema: json!({}),
        options,
    }
}
fn options(label: &str) -> CallOptions {
    CallOptions {
        reasoning_effort: Some(label.into()),
    }
}

#[tokio::test]
async fn nested_defaults_preserve_completion_and_native_precedence() {
    let client = ConfiguredClient::new(
        ConfiguredClient::new(OptionEcho, options("inner")),
        options("outer"),
    );
    let completion = client
        .complete(request(CallOptions::default()))
        .await
        .unwrap();
    assert_eq!(
        completion.value,
        serde_json::to_value(options("outer")).unwrap()
    );
    let native = client
        .complete_native(request(CallOptions::default()))
        .await
        .unwrap();
    assert_eq!(
        native.value,
        serde_json::to_value(options("custom")).unwrap()
    );
    let explicit = options("explicit");
    let expected = serde_json::to_value(&explicit).unwrap();
    assert_eq!(
        client.complete(request(explicit)).await.unwrap().value,
        expected
    );
    assert_eq!(
        client
            .complete_native(request(options("explicit")))
            .await
            .unwrap()
            .value,
        expected
    );
}

#[test]
fn model_content_plain_user_text_and_visible_text_preserve_part_semantics() {
    let empty = ModelContent {
        role: "user".into(),
        parts: vec![],
    };
    assert!(empty.is_plain_user_text());
    assert_eq!(empty.visible_text(), "");

    let multi_plain = ModelContent {
        role: "user".into(),
        parts: vec![
            serde_json::json!({"text": "first"}),
            serde_json::json!({"text": "second"}),
        ],
    };
    assert!(multi_plain.is_plain_user_text());
    assert_eq!(multi_plain.visible_text(), "first\nsecond");

    let with_extra_field = ModelContent {
        role: "user".into(),
        parts: vec![serde_json::json!({"text": "first", "thoughtSignature": "sig"})],
    };
    assert!(!with_extra_field.is_plain_user_text());

    let non_string_text = ModelContent {
        role: "user".into(),
        parts: vec![serde_json::json!({"text": 42})],
    };
    assert!(!non_string_text.is_plain_user_text());
    assert!(!ModelContent::model_text("reply").is_plain_user_text());

    let mixed_model = ModelContent {
        role: "model".into(),
        parts: vec![
            serde_json::json!({"thought": true, "text": "internal"}),
            serde_json::json!({"text": "line 1"}),
            serde_json::json!({"thought": false, "text": "line 2"}),
            serde_json::json!({"inlineData": {}}),
        ],
    };
    assert_eq!(mixed_model.visible_text(), "line 1\nline 2");
}

#[test]
fn context_limit_policy_validates_bounds_and_evaluates_thresholds() {
    for (window, warn, error) in [
        (0, 0.8, 0.9),
        (100_000, 0.0, 0.9),
        (100_000, -0.1, 0.9),
        (100_000, 0.9, 0.9),
        (100_000, 0.95, 0.9),
        (100_000, 0.8, 1.01),
        (100_000, f64::NAN, 0.9),
        (100_000, 0.8, f64::INFINITY),
        (5, 0.8, 0.9),
    ] {
        assert!(
            ContextLimitPolicy::new(window, warn, error).is_err(),
            "expected ({window}, {warn}, {error}) to fail"
        );
    }
    let policy = ContextLimitPolicy::new(450_000, 0.80, 0.90).unwrap();
    assert_eq!(policy.context_window(), 450_000);
    assert_eq!(policy.warn_tokens(), 360_000);
    assert_eq!(policy.error_tokens(), 405_000);
    assert_eq!(policy.evaluate(359_999), ContextStatus::Ok);
    assert_eq!(
        policy.evaluate(360_000),
        ContextStatus::Warning(ContextWarning {
            physical_input_tokens: 360_000,
            context_window: 450_000,
            warn_tokens: 360_000,
            error_tokens: 405_000,
        })
    );
    assert_eq!(
        policy.evaluate(404_999),
        ContextStatus::Warning(ContextWarning {
            physical_input_tokens: 404_999,
            context_window: 450_000,
            warn_tokens: 360_000,
            error_tokens: 405_000,
        })
    );
    assert_eq!(policy.evaluate(405_000), ContextStatus::Exceeded);
}

struct DynamicIdentityClient {
    identity: std::sync::Arc<std::sync::atomic::AtomicBool>,
    label: &'static str,
}
impl StructuredClient for DynamicIdentityClient {
    fn model_name(&self) -> &'static str {
        "dynamic"
    }
    fn backend_name(&self) -> &'static str {
        "dynamic"
    }
    fn cache_identity(&self) -> Option<String> {
        self.identity
            .load(std::sync::atomic::Ordering::SeqCst)
            .then(|| self.label.to_owned())
    }
    fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
        OptionEcho.complete(request)
    }
}

#[test]
fn configured_client_cache_identity_is_flat_injective_and_tracks_dynamic_invalidation() {
    let active = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let inner = DynamicIdentityClient {
        identity: active.clone(),
        label: "runtime:explicit:abc:def",
    };
    let passthrough = ConfiguredClient::new(
        DynamicIdentityClient {
            identity: active.clone(),
            label: "runtime:explicit:abc:def",
        },
        CallOptions::default(),
    );
    assert_eq!(
        passthrough.cache_identity().as_deref(),
        Some("runtime:explicit:abc:def")
    );

    let with_effort = ConfiguredClient::new(
        inner,
        CallOptions {
            reasoning_effort: Some("high".into()),
        },
    );
    let id = with_effort.cache_identity().unwrap();
    assert!(id.contains("runtime:explicit:abc:def"));
    assert_ne!(Some(id), passthrough.cache_identity());

    // Swapped nested defaults must remain distinct even when inner labels contain colons.
    let nested_a = ConfiguredClient::new(
        ConfiguredClient::new(
            DynamicIdentityClient {
                identity: active.clone(),
                label: "a:b",
            },
            options("low"),
        ),
        options("high"),
    );
    let nested_b = ConfiguredClient::new(
        ConfiguredClient::new(
            DynamicIdentityClient {
                identity: active.clone(),
                label: "a:b",
            },
            options("high"),
        ),
        options("low"),
    );
    assert_ne!(nested_a.cache_identity(), nested_b.cache_identity());

    // Dynamic auth-epoch invalidation must propagate immediately without stale cached Some.
    active.store(false, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(passthrough.cache_identity(), None);
    assert_eq!(with_effort.cache_identity(), None);
    assert_eq!(nested_a.cache_identity(), None);
}

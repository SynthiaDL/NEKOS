//! Explicit remote caches are delivery optimizations over an already selected logical history.
pub use crate::contracts::backend::PrefixCache;
use crate::inference::{Error, Result};
use crate::{
    inference::{
        Backend, ContextKind, Delivery, LogicalContext,
        types::{ModelContent, StructuredRequest, configuration_fingerprint},
    },
    storage::Storage,
};
use serde_json::json;
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
pub(crate) async fn prepare(
    store: Option<&Storage>,
    backend: &dyn Backend,
    task: &StructuredRequest,
    context: &LogicalContext,
    messages: &[ModelContent],
) -> Result<Delivery> {
    let (Some(cache), Some(store), Some(authority)) =
        (backend.explicit_cache(), store, &context.authority)
    else {
        return Ok(inline(messages));
    };
    if context.kind != ContextKind::History {
        return Ok(inline(messages));
    }
    let key = configuration_fingerprint(
        &json!({"format":"backend-prefix-v1","backend":backend.identity(),"session":authority.session_id,"lane":authority.lane,"revision":authority.context_revision,"instructions":task.instructions,"developer":task.developer_instructions,"fixed":context.fixed}),
    );
    if let Some(mut saved) = store.backend_prefix_cache(&key).await? {
        let expiry = OffsetDateTime::parse(&saved.expires_at, &Rfc3339)
            .map_err(|e| Error::InvalidModelOutput(format!("invalid cache expiry: {e}")))?;
        if saved.message_count <= messages.len()
            && saved.digest == configuration_fingerprint(&json!(&messages[..saved.message_count]))
            && expiry > OffsetDateTime::now_utc()
        {
            let tail = &messages[saved.message_count..];
            let size = serde_json::to_string(tail)?.chars().count() as u64;
            let fits = if size < 6144 {
                true
            } else {
                cache.count_tokens(tail).await.is_ok_and(|n| n < 8192)
            };
            if fits {
                if expiry < OffsetDateTime::now_utc() + Duration::minutes(15) {
                    match cache.renew_cache(&saved.name, 3600).await {
                        Ok(v) => {
                            saved.expires_at = v.expires_at;
                            saved.cached_tokens = v.cached_tokens;
                            store.save_backend_prefix_cache(&key, &saved).await?;
                        }
                        Err(e) => {
                            tracing::warn!(%e,"explicit cache renewal unavailable; retaining unexpired prefix");
                        }
                    }
                }
                tracing::info!(
                    backend = backend.name(),
                    cache_action = "reuse",
                    cached_messages = saved.message_count,
                    "explicit prefix cache selected"
                );
                return Ok(Delivery::Cached {
                    name: saved.name,
                    tail: tail.to_vec(),
                });
            }
        }
    }
    match cache
        .create_cache(
            &task.instructions,
            messages,
            &format!("nekos-{}", authority.session_id),
            3600,
        )
        .await
    {
        Ok(v) => {
            let saved = PrefixCache {
                name: v.name,
                expires_at: v.expires_at,
                cached_tokens: v.cached_tokens,
                message_count: messages.len(),
                digest: configuration_fingerprint(&json!(messages)),
            };
            store.save_backend_prefix_cache(&key, &saved).await?;
            tracing::info!(
                backend = backend.name(),
                cache_action = "create",
                cached_messages = messages.len(),
                "explicit prefix cache selected"
            );
            Ok(Delivery::Cached {
                name: saved.name,
                tail: vec![],
            })
        }
        Err(e)
            if matches!(
                e,
                Error::Http(_)
                    | Error::Json(_)
                    | Error::Refusal(_)
                    | Error::Incomplete(_)
                    | Error::OutputLimit(_)
                    | Error::InvalidModelOutput(_)
                    | Error::Api { .. }
            ) =>
        {
            tracing::warn!(%e,"explicit cache unavailable; delivering complete logical history inline");
            Ok(inline(messages))
        }
        Err(e) => Err(e),
    }
}

fn inline(messages: &[ModelContent]) -> Delivery {
    Delivery::Inline {
        messages: messages.to_vec(),
    }
}

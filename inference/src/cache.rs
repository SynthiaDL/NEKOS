//! Explicit remote caches are delivery optimizations over an already selected logical history.
use crate::{
    Backend, ContextKind, Delivery, LogicalContext,
    types::{ModelContent, StructuredRequest, configuration_fingerprint},
};
use crate::{Error, Result};
pub use nekos_contracts::backend::PrefixCache;
use nekos_storage::Storage;
use serde::Serialize;
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
pub(crate) async fn prepare<'a>(
    store: &Storage,
    backend: &dyn Backend,
    task: &StructuredRequest,
    context: &LogicalContext,
    messages: &'a [&'a ModelContent],
) -> Result<Delivery<'a>> {
    #[derive(Serialize)]
    struct PrefixKey<'a> {
        format: &'static str,
        backend: String,
        session: &'a str,
        lane: &'a str,
        revision: u64,
        instructions: &'a str,
        fixed: &'a [ModelContent],
    }
    let (Some(cache), Some(authority)) = (backend.explicit_cache(), &context.authority) else {
        return Ok(inline(messages));
    };
    if context.kind != ContextKind::History {
        return Ok(inline(messages));
    }
    let key = configuration_fingerprint(&PrefixKey {
        format: "backend-prefix-v1",
        backend: backend.identity(),
        session: &authority.session_id,
        lane: &authority.lane,
        revision: authority.context_revision,
        instructions: &task.instructions,
        fixed: &context.fixed,
    });
    let lock = crate::prefix_cache_locks()
        .get(&authority.session_id, &key)
        .await;
    let _guard = lock.lock().await;
    if let Some(mut saved) = store.backend_prefix_cache(&key).await? {
        let expiry = OffsetDateTime::parse(&saved.expires_at, &Rfc3339)
            .map_err(|e| Error::InvalidModelOutput(format!("invalid cache expiry: {e}")))?;
        if saved.message_count <= messages.len()
            && saved.digest == configuration_fingerprint(&messages[..saved.message_count])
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
                tracing::debug!(
                    backend = backend.name(),
                    cache_action = "reuse",
                    cached_messages = saved.message_count,
                    "explicit prefix cache selected"
                );
                return Ok(Delivery::Cached {
                    name: saved.name,
                    tail,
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
                digest: configuration_fingerprint(messages),
            };
            store.save_backend_prefix_cache(&key, &saved).await?;
            tracing::debug!(
                backend = backend.name(),
                cache_action = "create",
                cached_messages = messages.len(),
                "explicit prefix cache selected"
            );
            Ok(Delivery::Cached {
                name: saved.name,
                tail: &[],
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

fn inline<'a>(messages: &'a [&'a ModelContent]) -> Delivery<'a> {
    Delivery::Inline { messages }
}

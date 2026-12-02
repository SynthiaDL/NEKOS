//! Implicit anchor keys and explicit remote prefix-cache lifecycle (e.g. Gemini `cachedContents`).
use crate::{
    Authority, CompactionPolicy, ContextKind, Delivery, Error, ImmutablePrefixCacheTransport,
    LogicalContext, PrefixScope, Result,
    compaction::{
        PrefixWindowInput, PrefixWindowPlan, SavedAnchorState, entries_start_with, now_unix_secs,
        plan_prefix_window,
    },
    types::{ModelContent, StructuredRequest, configuration_fingerprint},
};
pub use nekos_contracts::backend::PrefixCache;
use nekos_storage::Storage;
use serde::Serialize;
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};

#[derive(Serialize)]
struct ScopePrefixKey<'a> {
    format: &'static str,
    backend_identity: &'a str,
    session_id: &'a str,
    scope: &'a str,
    context_revision: u64,
    kind: ContextKind,
    compaction: CompactionPolicy,
    instructions: &'a str,
    fixed: &'a [ModelContent],
}

fn scope_label(scope: &PrefixScope, lane: &str) -> String {
    match scope {
        PrefixScope::Shared(name) => format!("shared:{name}"),
        PrefixScope::Private => format!("lane:{lane}"),
    }
}

pub(crate) fn implicit_prefix_storage_key(
    backend_identity: &str,
    authority: &Authority,
    task: &StructuredRequest,
    context: &LogicalContext,
) -> String {
    let scope = scope_label(&context.prefix_scope, &authority.lane);
    configuration_fingerprint(&ScopePrefixKey {
        format: "backend-implicit-prefix-v2",
        backend_identity,
        session_id: &authority.session_id,
        scope: &scope,
        context_revision: authority.context_revision,
        kind: context.kind,
        compaction: context.compaction,
        instructions: &task.instructions,
        fixed: &context.fixed,
    })
}

pub(crate) fn explicit_remote_storage_key(
    backend_identity: &str,
    authority: &Authority,
    task: &StructuredRequest,
    context: &LogicalContext,
) -> String {
    let scope = scope_label(&context.prefix_scope, &authority.lane);
    configuration_fingerprint(&ScopePrefixKey {
        format: "backend-explicit-remote-v2",
        backend_identity,
        session_id: &authority.session_id,
        scope: &scope,
        context_revision: authority.context_revision,
        kind: context.kind,
        compaction: context.compaction,
        instructions: &task.instructions,
        fixed: &context.fixed,
    })
}

/// Owned handle-level outcome of preparing an explicit remote prefix cache.
/// Separating owned preparation from borrowed `Delivery` lets `PrefixGroup` prepare once
/// and fan out concurrent calls without holding the lock during model generation.
#[derive(Debug, Clone)]
pub(crate) struct PreparedRemoteCache {
    pub storage_key: String,
    pub plan: PrefixWindowPlan,
    /// `Some(name)` for `Delivery::Cached`, `None` for `Delivery::Inline` fallback or empty prefix.
    pub cache_name: Option<String>,
    /// Number of leading flat messages (`fixed` + `active_entries`) already inside `cache_name`.
    pub cached_message_count: usize,
    /// True when an existing remote cache handle was reused (or renewed in place).
    pub cache_reused: bool,
    /// True when this preparation created or renewed the remote cache handle.
    pub mutated_remote: bool,
    /// Saved remote record name, if any, so post-call token observation can update it.
    pub remote_record_name: Option<String>,
}

impl PreparedRemoteCache {
    pub(crate) fn delivery<'a>(&self, messages: &'a [&'a ModelContent]) -> Delivery<'a> {
        match &self.cache_name {
            Some(name) => Delivery::Cached {
                name: name.clone(),
                tail: &messages[self.cached_message_count.min(messages.len())..],
            },
            None => Delivery::Inline { messages },
        }
    }
}

pub(crate) async fn prepare_explicit_remote(
    store: &Storage,
    backend_name: &str,
    backend_identity: &str,
    transport: &dyn ImmutablePrefixCacheTransport,
    task: &StructuredRequest,
    context: &LogicalContext,
    authority: &Authority,
) -> Result<PreparedRemoteCache> {
    let storage_key = explicit_remote_storage_key(backend_identity, authority, task, context);
    let lock = crate::prefix_cache_locks()
        .get(&authority.session_id, &storage_key)
        .await;
    let _guard = lock.lock().await;

    let saved = store.backend_prefix_cache(&storage_key).await?;
    let now = OffsetDateTime::now_utc();
    let saved_expiry = match &saved {
        Some(PrefixCache::ExplicitRemote { expires_at, .. }) => Some(
            OffsetDateTime::parse(expires_at, &Rfc3339)
                .map_err(|e| Error::InvalidModelOutput(format!("invalid cache expiry: {e}")))?,
        ),
        _ => None,
    };
    let cache_expired = saved_expiry.is_some_and(|expiry| expiry <= now);
    let saved_anchor_state = saved.as_ref().map(|cache| match cache {
        PrefixCache::ExplicitRemote {
            anchor_entry_id,
            synced_entry_ids,
            compaction_generation,
            last_input_tokens,
            ..
        } => SavedAnchorState {
            anchor_entry_id: anchor_entry_id.as_deref(),
            synced_entry_ids: Some(synced_entry_ids.as_slice()),
            synced_entry_count: synced_entry_ids.len(),
            compaction_generation: *compaction_generation,
            last_input_tokens: *last_input_tokens,
            last_used_at: None,
        },
        PrefixCache::ImplicitAnchor {
            anchor_entry_id,
            active_turns,
            compaction_generation,
            last_input_tokens,
            last_used_at,
        } => SavedAnchorState {
            anchor_entry_id: anchor_entry_id.as_deref(),
            synced_entry_ids: None,
            synced_entry_count: *active_turns,
            compaction_generation: *compaction_generation,
            last_input_tokens: *last_input_tokens,
            last_used_at: *last_used_at,
        },
    });

    let plan = plan_prefix_window(PrefixWindowInput {
        saved: saved_anchor_state,
        entries: &context.history,
        compaction: context.compaction,
        required_from_entry_id: context.required_from_entry_id.as_deref(),
        input_bytes: context.input.text().len(),
        linear_calls: 0,
        include_input_in_delta: false,
        cache_idle_ttl: None,
        now_unix_secs: now.unix_timestamp(),
        cache_expired,
    })?;

    let active_entries = &context.history[plan.anchor_idx..];
    let messages = context.messages_for_entries(active_entries);

    if !plan.compacted
        && !plan.anchor_reset
        && let Some(expiry) = saved_expiry
        && let Some(PrefixCache::ExplicitRemote {
            name,
            expires_at: _,
            cached_tokens: _,
            anchor_entry_id,
            synced_entry_ids,
            message_count,
            digest,
            compaction_generation,
            last_input_tokens,
        }) = saved
        && expiry > now
        && entries_start_with(active_entries, &synced_entry_ids)
        && message_count <= messages.len()
        && digest == configuration_fingerprint(&messages[..message_count])
    {
        let tail = &messages[message_count..];
        let size = serde_json::to_string(tail)?.chars().count() as u64;
        let fits = if size < 6144 {
            true
        } else {
            transport.count_tokens(tail).await.is_ok_and(|n| n < 8192)
        };
        if fits {
            let mut mutated_remote = false;
            if expiry < OffsetDateTime::now_utc() + Duration::minutes(15) {
                match transport.renew_cache(&name, 3600).await {
                    Ok(v) => {
                        let updated = PrefixCache::ExplicitRemote {
                            name: name.clone(),
                            expires_at: v.expires_at,
                            cached_tokens: v.cached_tokens,
                            anchor_entry_id,
                            synced_entry_ids,
                            message_count,
                            digest,
                            compaction_generation,
                            last_input_tokens,
                        };
                        store
                            .save_backend_prefix_cache(&storage_key, &updated)
                            .await?;
                        mutated_remote = true;
                    }
                    Err(e) => {
                        tracing::warn!(
                            %e,
                            "explicit cache renewal unavailable; retaining unexpired prefix"
                        );
                    }
                }
            }
            tracing::debug!(
                backend = backend_name,
                cache_action = "reuse",
                cached_messages = message_count,
                "explicit prefix cache selected"
            );
            return Ok(PreparedRemoteCache {
                storage_key,
                plan,
                cache_name: Some(name.clone()),
                cached_message_count: message_count,
                cache_reused: true,
                mutated_remote,
                remote_record_name: Some(name),
            });
        }
    }

    if messages.is_empty() {
        return Ok(PreparedRemoteCache {
            storage_key,
            plan,
            cache_name: None,
            cached_message_count: 0,
            cache_reused: false,
            mutated_remote: false,
            remote_record_name: None,
        });
    }

    match transport
        .create_cache(
            &task.instructions,
            &messages,
            &format!("nekos-{}", authority.session_id),
            3600,
        )
        .await
    {
        Ok(created) => {
            let saved = PrefixCache::ExplicitRemote {
                name: created.name.clone(),
                expires_at: created.expires_at,
                cached_tokens: created.cached_tokens,
                anchor_entry_id: plan.anchor_entry_id.clone(),
                synced_entry_ids: active_entries.iter().map(|e| e.id.clone()).collect(),
                message_count: messages.len(),
                digest: configuration_fingerprint(&messages),
                compaction_generation: plan.compaction_generation,
                last_input_tokens: (created.cached_tokens > 0).then_some(created.cached_tokens),
            };
            store.save_backend_prefix_cache(&storage_key, &saved).await?;
            tracing::debug!(
                backend = backend_name,
                cache_action = "create",
                cached_messages = messages.len(),
                compacted = plan.compacted,
                "explicit prefix cache selected"
            );
            Ok(PreparedRemoteCache {
                storage_key,
                plan,
                cache_name: Some(created.name.clone()),
                cached_message_count: messages.len(),
                cache_reused: false,
                mutated_remote: true,
                remote_record_name: Some(created.name),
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
            tracing::warn!(
                %e,
                "explicit cache unavailable; delivering complete logical history inline"
            );
            Ok(PreparedRemoteCache {
                storage_key,
                plan,
                cache_name: None,
                cached_message_count: 0,
                cache_reused: false,
                mutated_remote: false,
                remote_record_name: None,
            })
        }
        Err(e) => Err(e),
    }
}

pub(crate) async fn record_explicit_remote_observation(
    store: &Storage,
    session_id: &str,
    prepared: &PreparedRemoteCache,
    active_turns: usize,
    physical_input_tokens: Option<u64>,
) -> Result<()> {
    let lock = crate::prefix_cache_locks()
        .get(session_id, &prepared.storage_key)
        .await;
    let _guard = lock.lock().await;
    if let Some(expected_name) = &prepared.remote_record_name {
        let Some(actual) = physical_input_tokens else {
            return Ok(());
        };
        if let Some(PrefixCache::ExplicitRemote {
            name,
            expires_at,
            cached_tokens,
            anchor_entry_id,
            synced_entry_ids,
            message_count,
            digest,
            compaction_generation,
            ..
        }) = store.backend_prefix_cache(&prepared.storage_key).await?
            && name == *expected_name
        {
            store
                .save_backend_prefix_cache(
                    &prepared.storage_key,
                    &PrefixCache::ExplicitRemote {
                        name,
                        expires_at,
                        cached_tokens,
                        anchor_entry_id,
                        synced_entry_ids,
                        message_count,
                        digest,
                        compaction_generation,
                        last_input_tokens: Some(actual),
                    },
                )
                .await?;
        }
    } else {
        // Inline fallback: persist anchor progress without overwriting a live ExplicitRemote handle.
        let current = store.backend_prefix_cache(&prepared.storage_key).await?;
        if !matches!(current, Some(PrefixCache::ExplicitRemote { .. })) {
            store
                .save_backend_prefix_cache(
                    &prepared.storage_key,
                    &PrefixCache::ImplicitAnchor {
                        anchor_entry_id: prepared.plan.anchor_entry_id.clone(),
                        active_turns,
                        compaction_generation: prepared.plan.compaction_generation,
                        last_input_tokens: physical_input_tokens,
                        last_used_at: Some(now_unix_secs()),
                    },
                )
                .await?;
        }
    }
    Ok(())
}

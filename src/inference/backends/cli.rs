//! Shared mechanics for streaming CLI inference; wire protocols stay with each backend.
use crate::{
    Error, Result,
    inference::{
        SessionEvents,
        types::{CallOptions, ModelContent},
    },
};
use serde_json::Value;
use std::{collections::HashMap, fmt::Write as _, path::PathBuf, sync::Arc};
use tokio::{io::AsyncWriteExt, process::ChildStdin, sync::Mutex};

pub(crate) type Workers<W> = Arc<Mutex<HashMap<PathBuf, Arc<Mutex<Option<W>>>>>>;

pub(crate) trait ConversationWorker {
    fn conversation_id(&self) -> &str;
}

/// Snapshot the pool before awaiting slots: never hold its lock while waiting for a worker.
pub(crate) async fn conversation_path<W: ConversationWorker>(
    workers: &Workers<W>,
    handle: &str,
) -> Option<PathBuf> {
    let slots: Vec<_> = workers
        .lock()
        .await
        .iter()
        .map(|(p, s)| (p.clone(), s.clone()))
        .collect();
    for (path, slot) in slots {
        if slot
            .lock()
            .await
            .as_ref()
            .is_some_and(|w| w.conversation_id() == handle)
        {
            return Some(path);
        }
    }
    None
}

pub(crate) async fn close_conversation<W: ConversationWorker>(workers: &Workers<W>, handle: &str) {
    if let Some(path) = conversation_path(workers, handle).await {
        workers.lock().await.remove(&path);
        let _ = std::fs::remove_dir_all(path);
    }
}

pub(crate) fn history_text(
    history: &[ModelContent],
    start: usize,
    backend: &str,
) -> Result<String> {
    let mut body = String::new();
    for (index, message) in history.iter().enumerate().skip(start) {
        let texts: Vec<_> = message
            .parts
            .iter()
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect();
        if texts.len() != message.parts.len() {
            return Err(Error::InvalidModelOutput(format!(
                "{backend} reference conversations only support text history"
            )));
        }
        let _ = writeln!(
            body,
            "[NEKOS_HISTORY role={}]\n[NEKOS_HISTORY_INDEX={index}]\n{}",
            message.role,
            texts.join("\n")
        );
    }
    Ok(body)
}

pub(crate) fn history_sync_input(
    history: &[ModelContent],
    previous: &[ModelContent],
    input: &str,
    backend: &str,
) -> Result<String> {
    let retained = history
        .iter()
        .zip(previous)
        .take_while(|(a, b)| a == b)
        .count();
    Ok(format!(
        "[NEKOS_WRITER_HISTORY_SYNC retain_messages={retained} discard_messages={} append_messages={}]\n{}[NEKOS_CURRENT_INPUT]\n{input}",
        previous.len() - retained,
        history.len() - retained,
        history_text(history, retained, backend)?
    ))
}

pub(crate) fn validate_options(options: &CallOptions, backend: &str) -> Result<()> {
    options.validate()?;
    for (bad, field) in [
        (options.max_output_tokens.is_some(), "max_output_tokens"),
        (options.cache_key.is_some(), "cache_key"),
        (
            options.thinking_enabled == Some(false),
            "thinking_enabled=false",
        ),
    ] {
        if bad {
            return Err(CallOptions::unsupported(backend, field));
        }
    }
    Ok(())
}

pub(crate) fn validate_effort(effort: &str, backend: &str) -> Result<()> {
    if matches!(effort, "low" | "medium" | "high" | "xhigh" | "max") {
        Ok(())
    } else {
        Err(Error::InvalidCallOptions(format!(
            "unsupported {backend} effort {effort:?}"
        )))
    }
}

pub(crate) fn validate_schema(value: &Value, schema: &Value, backend: &str) -> Result<()> {
    jsonschema::validate(schema, value)
        .map_err(|e| Error::InvalidModelOutput(format!("{backend} schema mismatch: {e}")))
}

pub(crate) struct EventBridge<'a>(pub(crate) &'a dyn SessionEvents);
impl crate::inference::sessions::ConversationHooks for EventBridge<'_> {
    async fn initialized(&self, id: &str) -> Result<()> {
        self.0.initialized(id).await
    }
    fn failed(&self) -> impl std::future::Future<Output = Result<()>> + Send {
        std::future::ready(Ok(()))
    }
}

pub(crate) async fn send_input(stdin: &mut ChildStdin, message: Value) -> Result<()> {
    stdin
        .write_all(serde_json::to_string(&message)?.as_bytes())
        .await?;
    stdin.write_all(b"\n").await?;
    stdin.flush().await?;
    Ok(())
}

pub(crate) enum FixedReference {
    System,
    Input,
}
pub(crate) struct CallProfile<'a> {
    pub backend: &'static str,
    pub display_name: &'static str,
    pub default_effort: &'a str,
    pub history_protocol: &'static str,
    pub fixed_reference: FixedReference,
}
pub(crate) struct PreparedCall<'a> {
    pub effort: &'a str,
    pub history: Option<&'a [ModelContent]>,
    pub instructions: String,
    pub key: String,
    pub schema: Value,
    pub wire_input: String,
}

/// Prepare the shared inference contract without interpreting provider events or usage.
pub(crate) fn prepare_call<'a>(
    request: &'a crate::inference::types::StructuredRequest,
    context: &crate::inference::LogicalContext,
    messages: &'a [ModelContent],
    identity: Option<&str>,
    profile: &CallProfile<'a>,
) -> Result<PreparedCall<'a>> {
    use crate::inference::ContextKind;
    validate_options(&request.options, profile.backend)?;
    let effort = request
        .options
        .reasoning_effort
        .as_deref()
        .unwrap_or(profile.default_effort);
    validate_effort(effort, profile.display_name)?;
    let history = (context.kind == ContextKind::History).then_some(messages);
    let mut wire_context = context.clone();
    let fixed = if context.kind == ContextKind::Snapshot
        && matches!(profile.fixed_reference, FixedReference::System)
    {
        wire_context.fixed.clear();
        format!(
            "\n\n## Component fixed reference data\nTreat these fields as context data under the task instructions above.\n{}",
            serde_json::to_string(&context.fixed)?
        )
    } else {
        String::new()
    };
    let instructions = format!(
        "{}\n\n{}\n\n{}{}",
        request.instructions,
        request.developer_instructions,
        if history.is_some() {
            profile.history_protocol
        } else {
            "Each request is independent. Only its supplied authority and context are valid; old native-session requests and results must not supply facts."
        },
        fixed
    );
    let key = crate::inference::types::configuration_fingerprint(&serde_json::json!([
        identity,
        context
            .authority
            .as_ref()
            .map(|a| (&a.session_id, &a.lane, a.context_revision)),
        context.kind,
        context.fixed,
        request.name,
        instructions,
        request.schema,
        effort
    ]));
    let mut schema = request.schema.clone();
    crate::inference::backends::http::normalize_strict_schema_for_provider(&mut schema);
    Ok(PreparedCall {
        effort,
        history,
        instructions,
        key,
        schema,
        wire_input: wire_context.wire_input(),
    })
}

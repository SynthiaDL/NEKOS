//! One managed stdio peer per image. It cannot be inserted into the structured
//! transport pool and has no resume, fork, history or tool-dispatch interface.
use super::{
    Process, Rpc, USAGE_GRACE, event_matches_thread, event_matches_turn, find_string, parse_usage,
    push_zero_tool_cli_overrides, zero_tool_config,
};
use crate::{Error, Result, backends::environment::PreparedEnvironment, types::ModelMetrics};
use base64::{Engine, engine::general_purpose::STANDARD};
use nekos_contracts::Usage;
use serde_json::{Value, json};
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct ImageClient {
    binary: PreparedEnvironment,
    output: PathBuf,
    model: String,
    effort: String,
    policy: crate::ContextLimitPolicy,
}

pub struct ImageReport {
    pub result: Result<Vec<u8>>,
    pub submitted: bool,
    pub usage: Usage,
    pub metrics: ModelMetrics,
}

fn image_config() -> Value {
    let mut config = zero_tool_config();
    config["features"]["image_generation"] = Value::Bool(true);
    config
}

fn configure(command: &mut Command) {
    let mut overrides = Vec::new();
    push_zero_tool_cli_overrides("", &image_config(), &mut overrides);
    command.args([
        "app-server",
        "--listen",
        "stdio://",
        "-c",
        "cli_auth_credentials_store=\"file\"",
    ]);
    for entry in overrides {
        command.arg("-c").arg(entry);
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
}

fn invalid(reason: &str) -> Error {
    Error::AppServer(reason.to_owned())
}

fn turn_input(prompt: &str, reference: Option<&[u8]>, limit: u64) -> Result<Value> {
    let mut input = vec![json!({"type":"text","text":prompt,"text_elements":[]})];
    if let Some(bytes) = reference {
        if bytes.len() as u64 > limit || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err(invalid("invalid PNG reference or image exceeds byte limit"));
        }
        // The peer never needs access to the caller's files or their paths.
        let mut url = String::from("data:image/png;base64,");
        STANDARD.encode_string(bytes, &mut url);
        let mut image = json!({"type":"image"});
        image["url"] = Value::String(url);
        input.push(image);
    }
    Ok(Value::Array(input))
}

// Provider error text can echo the input, including the entire data URL.
const CONTEXT_REJECTED: &str = "image request exceeded provider context limit";

fn image_rpc_error(error: Error) -> Error {
    match error {
        Error::AppServer(_) => invalid("image RPC rejected"),
        Error::ContextLimit(mut limit) => {
            limit.detail = CONTEXT_REJECTED.into();
            Error::ContextLimit(limit)
        }
        other => other,
    }
}

fn read_image(root: &Path, path: &Path, limit: u64) -> Result<Vec<u8>> {
    let base = root.canonicalize()?;
    let file = path.canonicalize()?;
    if !path.is_absolute()
        || !file.starts_with(&base)
        || file.extension().is_none_or(|ext| ext != "png")
        || root.symlink_metadata()?.is_symlink()
        || path.symlink_metadata()?.is_symlink()
    {
        return Err(invalid("unexpected image output path"));
    }
    let source = std::fs::File::open(file)?;
    if !source.metadata()?.is_file() {
        return Err(invalid("invalid image output"));
    }
    let mut bytes = Vec::new();
    source
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(invalid("image exceeds byte limit"));
    }
    Ok(bytes)
}

impl ImageClient {
    pub fn prepare(
        binary: PreparedEnvironment,
        model: String,
        effort: String,
        policy: crate::ContextLimitPolicy,
    ) -> Result<Self> {
        if binary.backend_name() != "codex-app-server" {
            return Err(Error::InvalidConfiguration(
                "image generation requires a Codex environment".into(),
            ));
        }
        binary.check_identity()?;
        if model.trim().is_empty() || effort.trim().is_empty() {
            return Err(Error::InvalidConfiguration(
                "missing image model or effort".into(),
            ));
        }
        Ok(Self {
            output: binary.profile_dir().join("home/.codex/generated_images"),
            binary,
            model,
            effort,
            policy,
        })
    }

    pub fn model_name(&self) -> &str {
        &self.model
    }

    pub fn context_limit(&self) -> crate::ContextLimitPolicy {
        self.policy
    }

    pub fn configuration_summary(&self) -> String {
        super::environment_summary(&self.binary)
    }

    pub async fn check_cli_version(&self) {
        self.binary.version.probe_or_refresh(&self.binary).await;
    }

    pub async fn generate(
        &self,
        prompt: &str,
        reference: Option<&[u8]>,
        timeout: Duration,
        limit: u64,
        stop: &CancellationToken,
        before_submit: impl FnOnce() -> std::io::Result<()>,
    ) -> ImageReport {
        let rpc = Rpc::new(self.binary.clone());
        let started = Instant::now();
        let mut submitted = false;
        let mut usage = Usage::ZERO;
        let mut metrics = ModelMetrics {
            // The entire request is a single user input. No instructions or reusable session.
            instructions_bytes: Some(0),
            session_reused: Some(false),
            context_window: Some(self.policy.context_window()),
            ..ModelMetrics::default()
        };
        let result = tokio::select! {
            biased;
            () = stop.cancelled() => Err(Error::Incomplete("image cancelled".into())),
            result = super::bounded("image generation",timeout,async {
                let input = turn_input(prompt, reference, limit)?;
                let peer = rpc.connect(configure).await?;
                metrics.cli_version.clone_from(&peer.cli_version);
                let start = rpc.request_on(&peer,"thread/start",json!({
                    "model":self.model, "cwd":self.binary.work_dir(), "config":image_config(),
                    "approvalPolicy":"never","sandbox":"read-only","ephemeral":true,
                    "dynamicTools":[], "environments":[], "selectedCapabilityRoots":[], "runtimeWorkspaceRoots":[]
                }),Some((&self.model,self.policy))).await?;
                if start["model"]!=self.model {return Err(invalid("unexpected image model"));}
                let thread = find_string(&start,&["thread","id"]).ok_or_else(||invalid("missing image thread"))?;
                self.binary.check_identity()?;
                before_submit()?;
                submitted = true;
                metrics.request_attempts = 1;
                let path = self.run(&rpc,&peer,&thread,input,&mut usage,&mut metrics).await?;
                let root = self.output.clone();
                tokio::task::spawn_blocking(move||read_image(&root,&path,limit)).await?
            }) => result,
        };
        // Closing the sole registration sender tears down the peer's entire
        // process tree. Wait even when timeout/cancellation dropped the RPC.
        rpc.tasks.close();
        rpc.tasks.wait().await;
        metrics.duration_ms = crate::backends::elapsed_ms(started);
        let result = result.and_then(|bytes| {
            self.binary.check_identity()?;
            Ok(bytes)
        });
        ImageReport {
            result,
            submitted,
            usage,
            metrics,
        }
    }

    async fn run(
        &self,
        rpc: &Rpc,
        peer: &Process,
        thread: &str,
        input: Value,
        usage: &mut Usage,
        metrics: &mut ModelMetrics,
    ) -> Result<PathBuf> {
        let mut events = peer.events.subscribe();
        let mut params = json!({"threadId":thread, "model":self.model, "effort":self.effort});
        params["input"] = input;
        let reply = rpc
            .request_on(peer, "turn/start", params, Some((&self.model, self.policy)))
            .await
            .map_err(image_rpc_error)?;
        let turn =
            find_string(&reply, &["turn", "id"]).ok_or_else(|| invalid("missing image turn"))?;
        let mut observe = |p: &Value| {
            let last = p.pointer("/tokenUsage/last").unwrap_or(p);
            if last.get("inputTokens").is_some() || last.get("totalTokens").is_some() {
                *usage = parse_usage(last);
            }
            if let Some(tokens) = last.get("inputTokens").and_then(Value::as_u64) {
                metrics.physical_input_tokens = Some(tokens);
                crate::check_context_metrics(
                    "codex-app-server",
                    &self.model,
                    "image",
                    self.policy,
                    metrics,
                )?;
            }
            Ok::<_, Error>(())
        };
        let outcome = async {
            let mut saved = None;
            let mut seen_usage = false;
            let mut done = None;
            let mut started = false;
            loop {
                let event = if let Some(deadline) = done {
                    if seen_usage {
                        break;
                    }
                    let Ok(next) = tokio::time::timeout_at(deadline, events.recv()).await else {
                        break;
                    };
                    next
                } else {
                    events.recv().await
                }
                .map_err(|_| invalid("image event channel failed"))?;
                let p = &event["params"];
                if event["method"] == "nekos/eof" {
                    return Err(invalid("image peer exited"));
                }
                if !event_matches_turn(p, &turn) || !event_matches_thread(p, thread) {
                    continue;
                }
                match event["method"].as_str() {
                    Some("thread/tokenUsage/updated") => {
                        observe(p)?;
                        seen_usage = true;
                    }
                    Some("item/started" | "item/completed") => match p["item"]["type"].as_str() {
                        Some("imageGeneration") => {
                            if event["method"] == "item/started" {
                                if started || saved.is_some() {
                                    return Err(invalid("multiple image calls"));
                                }
                                started = true;
                            } else {
                                if saved.is_some() || p["item"]["status"] != "completed" {
                                    return Err(invalid("image generation failed or repeated"));
                                }
                                saved = Some(PathBuf::from(
                                    p["item"]["savedPath"]
                                        .as_str()
                                        .ok_or_else(|| invalid("missing image path"))?,
                                ));
                            }
                        }
                        Some("userMessage" | "agentMessage" | "reasoning" | "plan") => (),
                        _ => return Err(invalid("unexpected item on image peer")),
                    },
                    Some("turn/completed") if p["turn"]["status"] == "completed" => {
                        done = Some(tokio::time::Instant::now() + USAGE_GRACE);
                    }
                    Some("error" | "turn/completed") => {
                        let error = p.pointer("/turn/error").or_else(|| p.get("error"));
                        let code = error.and_then(super::turn_error_code);
                        let detail = super::turn_failure_detail(p);
                        if crate::error::is_provider_context_limit_message(code.as_deref(), &detail)
                        {
                            return Err(Error::ContextLimit(Box::new(
                                crate::ContextLimitError::provider_reported(
                                    "codex-app-server",
                                    &self.model,
                                    Some(self.policy),
                                    CONTEXT_REJECTED,
                                ),
                            )));
                        }
                        return Err(invalid("image turn failed"));
                    }
                    _ => (),
                }
            }
            saved.ok_or_else(|| invalid("no completed image"))
        }
        .await;
        // The peer may have delivered receipts before acknowledging turn/start.
        // A rejected item must not discard those receipts or wait for more work.
        if outcome.is_err() {
            while let Ok(event) = events.try_recv() {
                let p = &event["params"];
                if event["method"] == "thread/tokenUsage/updated"
                    && event_matches_turn(p, &turn)
                    && event_matches_thread(p, thread)
                {
                    observe(p)?;
                }
            }
        }
        outcome
    }
}

#[cfg(test)]
#[path = "images_tests.rs"]
mod tests;

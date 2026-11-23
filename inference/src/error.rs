//! Typed failures owned by this boundary.
use crate::types::{ContextLimitPolicy, ModelMetrics};
use nekos_contracts::Usage;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::time::Duration;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ContextLimitSource {
    PolicyThreshold,
    ObservedSessionLimit,
    ProviderReported,
}

impl ContextLimitSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PolicyThreshold => "policy_threshold",
            Self::ObservedSessionLimit => "observed_session_limit",
            Self::ProviderReported => "provider_reported",
        }
    }
}

#[derive(Debug, Clone)]
pub struct RejectedStageUsage {
    pub input: Option<String>,
    pub output: String,
    pub usage: Usage,
    pub metrics: ModelMetrics,
}

#[derive(Debug, Clone)]
pub struct ContextLimitError {
    pub backend: String,
    pub model: String,
    pub lane: Option<String>,
    pub source: ContextLimitSource,
    pub physical_input_tokens: Option<u64>,
    pub context_window: Option<u64>,
    pub error_tokens: Option<u64>,
    pub detail: String,
    pub recorded_attempt: Option<String>,
    pub stage_record: Option<RejectedStageUsage>,
}

impl ContextLimitError {
    pub fn policy_threshold(
        backend: impl Into<String>,
        model: impl Into<String>,
        lane: Option<String>,
        physical_input_tokens: u64,
        policy: ContextLimitPolicy,
        stage_record: Option<RejectedStageUsage>,
    ) -> Self {
        let pct = utilization_percent(physical_input_tokens, policy.context_window());
        let detail = format!(
            "单步实测输入 {physical_input_tokens} tokens 已达到错误阈值 {} tokens（模型上限 {} tokens，占比 {pct:.1}%）",
            policy.error_tokens(),
            policy.context_window(),
        );
        Self {
            backend: backend.into(),
            model: model.into(),
            lane,
            source: ContextLimitSource::PolicyThreshold,
            physical_input_tokens: Some(physical_input_tokens),
            context_window: Some(policy.context_window()),
            error_tokens: Some(policy.error_tokens()),
            detail,
            recorded_attempt: None,
            stage_record,
        }
    }

    pub fn observed_session_limit(
        backend: impl Into<String>,
        model: impl Into<String>,
        lane: Option<String>,
        observed_tokens: u64,
        policy: ContextLimitPolicy,
    ) -> Self {
        let pct = utilization_percent(observed_tokens, policy.context_window());
        let detail = format!(
            "物理会话已观测输入 {observed_tokens} tokens 已达到错误阈值 {} tokens（模型上限 {} tokens，占比 {pct:.1}%），已阻止继续发送",
            policy.error_tokens(),
            policy.context_window(),
        );
        Self {
            backend: backend.into(),
            model: model.into(),
            lane,
            source: ContextLimitSource::ObservedSessionLimit,
            physical_input_tokens: Some(observed_tokens),
            context_window: Some(policy.context_window()),
            error_tokens: Some(policy.error_tokens()),
            detail,
            recorded_attempt: None,
            stage_record: None,
        }
    }

    pub fn provider_reported(
        backend: impl Into<String>,
        model: impl Into<String>,
        policy: Option<ContextLimitPolicy>,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            backend: backend.into(),
            model: model.into(),
            lane: None,
            source: ContextLimitSource::ProviderReported,
            physical_input_tokens: None,
            context_window: policy.map(|p| p.context_window()),
            error_tokens: policy.map(|p| p.error_tokens()),
            detail: detail.into(),
            recorded_attempt: None,
            stage_record: None,
        }
    }
}

impl fmt::Display for ContextLimitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(lane) = &self.lane {
            write!(
                f,
                "模型上下文达到上限 [{lane}] ({}:{}): {}",
                self.backend, self.model, self.detail
            )
        } else {
            write!(
                f,
                "模型上下文达到上限 ({}:{}): {}",
                self.backend, self.model, self.detail
            )
        }
    }
}

#[allow(
    clippy::cast_precision_loss,
    reason = "percentage formatting is a display-only floating-point ratio"
)]
pub fn utilization_percent(tokens: u64, window: u64) -> f64 {
    if window == 0 {
        0.0
    } else {
        (tokens as f64 / window as f64) * 100.0
    }
}

pub(crate) fn is_provider_context_limit_message(code: Option<&str>, message: &str) -> bool {
    if let Some(code) = code {
        let lower_code = code.trim().to_ascii_lowercase();
        if matches!(
            lower_code.as_str(),
            "context_length_exceeded"
                | "contextwindowexceeded"
                | "context_window_exceeded"
                | "prompt_too_long"
                | "model_context_window_exceeded"
        ) {
            return true;
        }
    }
    let lower = message.to_ascii_lowercase();

    [
        "context_length_exceeded",
        "contextwindowexceeded",
        "context window exceeded",
        "context_window_exceeded",
        "maximum context length",
        "prompt is too long",
        "input is too long",
        "exceeds the context window",
        "exceeds context window",
        "exceeds the maximum context",
        "exceeds maximum context",
        "context limit exceeded",
        "context length limit",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
        || ((lower.contains("input token") || lower.contains("prompt token"))
            && lower.contains("exceed")
            && lower.contains("maximum number of tokens"))
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid LLM call options: {0}")]
    InvalidCallOptions(String),
    #[error("{backend} does not support LLM call option {option}")]
    UnsupportedCallOption { backend: String, option: String },
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("inference file task failed: {0}")]
    FileTask(#[from] tokio::task::JoinError),
    #[error("Antigravity conversation unavailable: {0}")]
    AntigravityConversationMissing(String),
    #[error("Antigravity CLI error: {0}")]
    Antigravity(String),
    #[error("Claude Code conversation unavailable: {0}")]
    ClaudeConversationMissing(String),
    #[error("Claude Code CLI error: {0}")]
    ClaudeCode(String),
    #[error("Codex thread unavailable: {0}")]
    CodexThreadMissing(String),
    #[error("Codex app-server error: {0}")]
    AppServer(String),
    #[error("request timed out: {0}")]
    RequestTimeout(String),
    #[error("model refused the request: {0}")]
    Refusal(String),
    #[error("model response was incomplete: {0}")]
    Incomplete(String),
    #[error("model output token limit reached: {0}")]
    OutputLimit(String),
    #[error("{0}")]
    ContextLimit(Box<ContextLimitError>),
    #[error("invalid model output: {0}")]
    InvalidModelOutput(String),
    #[error("invalid configuration: {0}")]
    InvalidConfiguration(String),
    #[error("API request failed ({status}): {message}")]
    Api {
        status: u16,
        message: String,
        retry_after: Option<Duration>,
    },
    #[error("inference state persistence failed: {0}")]
    Storage(#[from] nekos_storage::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    pub(crate) fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::Api { retry_after, .. } => *retry_after,
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_provider_context_limit_message;

    #[test]
    fn provider_context_limit_classifier_distinguishes_input_overflow_from_output_limits() {
        assert!(is_provider_context_limit_message(
            Some("context_length_exceeded"),
            "request failed"
        ));
        assert!(is_provider_context_limit_message(
            Some("contextWindowExceeded"),
            "failed"
        ));
        assert!(is_provider_context_limit_message(
            None,
            "This model's maximum context length is 128000 tokens."
        ));
        assert!(is_provider_context_limit_message(
            None,
            "The input token count (600000) exceeds the maximum number of tokens allowed (512000)."
        ));
        assert!(is_provider_context_limit_message(
            None,
            "Prompt is too long: 210000 tokens > 200000 maximum"
        ));
        assert!(is_provider_context_limit_message(
            None,
            "input tokens + max_output_tokens exceeds context window"
        ));
        assert!(!is_provider_context_limit_message(
            None,
            "completion_tokens exceeds the maximum number of tokens allowed for output"
        ));
        assert!(!is_provider_context_limit_message(
            None,
            "max_output_tokens must be <= 8192"
        ));
        assert!(!is_provider_context_limit_message(
            Some("rate_limit_exceeded"),
            "rate limit reached"
        ));
    }
}

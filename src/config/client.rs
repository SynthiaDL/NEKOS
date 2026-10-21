use super::backends::require_backend;
use crate::config::{LlmBackendsConfig, Result};
use crate::{
    components::review::client::{AuditFormat, ReviewAdapter, WriterAdapter},
    inference::{
        Backend, InferenceClient,
        types::{CallOptions, ConfiguredClient, StructuredClient},
    },
    storage::Storage,
};
use std::sync::Arc;

#[derive(strum::VariantArray, Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BackendKind {
    ClaudeCode,
    Antigravity,
    CodexAppServer,
    Gemini,
    Openai,
    Openrouter,
    Deepseek,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ClientSettings {
    pub backend: BackendKind,
    pub model: String,
    pub reasoning_effort: String,
    pub thinking_enabled: Option<bool>,
    pub openrouter_provider: Option<String>,
    pub max_output_tokens: Option<u32>,
}
use crate::contracts::state::Unchecked;
#[derive(Clone)]
pub struct ClientConfig<State = Unchecked> {
    settings: ClientSettings,
    state: State,
}
#[derive(Clone)]
pub struct ClientChecked {
    backends: Arc<LlmBackendsConfig>,
}
#[derive(Clone)]
pub struct ClientReady {
    backend: Arc<dyn Backend>,
}
impl<State> std::fmt::Debug for ClientConfig<State> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.settings.fmt(f)
    }
}
impl<State> std::ops::Deref for ClientConfig<State> {
    type Target = ClientSettings;
    fn deref(&self) -> &ClientSettings {
        &self.settings
    }
}
impl std::ops::DerefMut for ClientConfig<Unchecked> {
    fn deref_mut(&mut self) -> &mut ClientSettings {
        &mut self.settings
    }
}
impl From<ClientSettings> for ClientConfig<Unchecked> {
    fn from(settings: ClientSettings) -> Self {
        Self {
            settings,
            state: Unchecked,
        }
    }
}
impl<State> ClientConfig<State> {
    pub fn into_settings(self) -> ClientSettings {
        self.settings
    }
}
impl ClientConfig<Unchecked> {
    pub fn check(self, backends: &LlmBackendsConfig) -> Result<ClientConfig<ClientChecked>> {
        self.check_with(Arc::new(backends.clone()))
    }
    pub(super) fn check_with(
        self,
        backends: Arc<LlmBackendsConfig>,
    ) -> Result<ClientConfig<ClientChecked>> {
        self.validate(&backends)?;
        Ok(ClientConfig {
            settings: self.settings,
            state: ClientChecked { backends },
        })
    }

    fn validate(&self, backends: &LlmBackendsConfig) -> Result<()> {
        let require = |label: &str, value: &str| -> Result<()> {
            if value.trim().is_empty() {
                Err(crate::config::Error::InvalidConfiguration(format!(
                    "{label} must be set"
                )))
            } else {
                Ok(())
            }
        };
        require("model", &self.model)?;
        if self.backend == BackendKind::Gemini && self.reasoning_effort != "none" {
            return Err(crate::inference::Error::UnsupportedCallOption {
                backend: "gemini".into(),
                option: "reasoning_effort (use none; configure thinking explicitly)".into(),
            }
            .into());
        }

        CallOptions {
            thinking_enabled: self.thinking_enabled,
            max_output_tokens: self.max_output_tokens,
            ..Default::default()
        }
        .validate()?;
        if self.max_output_tokens.is_some()
            && matches!(
                self.backend,
                BackendKind::ClaudeCode | BackendKind::Antigravity | BackendKind::CodexAppServer
            )
        {
            return Err(crate::inference::Error::UnsupportedCallOption {
                backend: self.backend.name().into(),
                option: "max_output_tokens".into(),
            }
            .into());
        }
        if self.backend != BackendKind::Openrouter && self.openrouter_provider.is_some() {
            return Err(crate::config::Error::InvalidConfiguration(
                "provider is only supported for OpenRouter".into(),
            ));
        }

        if self.thinking_enabled == Some(false)
            && matches!(
                self.backend,
                BackendKind::ClaudeCode | BackendKind::Antigravity | BackendKind::CodexAppServer
            )
        {
            return Err(crate::inference::Error::UnsupportedCallOption {
                backend: self.backend.name().into(),
                option: "thinking_enabled=false".into(),
            }
            .into());
        }
        match self.backend {
            BackendKind::ClaudeCode => {
                require_backend(backends.claude_code.as_ref(), self.backend.name())?;
            }
            BackendKind::Antigravity => {
                require_backend(backends.antigravity.as_ref(), self.backend.name())?;
            }
            BackendKind::CodexAppServer => {
                require_backend(backends.codex_app_server.as_ref(), self.backend.name())?;
            }
            BackendKind::Gemini => {
                let config = require_backend(backends.gemini.as_ref(), self.backend.name())?;
                config.api_key.value()?;
            }
            BackendKind::Openai => {
                let config = require_backend(backends.openai.as_ref(), self.backend.name())?;
                config.api_key.value()?;
            }
            BackendKind::Deepseek => {
                let config = require_backend(backends.deepseek.as_ref(), self.backend.name())?;
                config.api_key.value()?;
            }
            BackendKind::Openrouter => {
                let config = require_backend(backends.openrouter.as_ref(), self.backend.name())?;
                config.api_key.value()?;
                require(
                    "OpenRouter provider",
                    self.openrouter_provider.as_deref().unwrap_or(""),
                )?;
            }
        }
        Ok(())
    }
}
impl ClientConfig<ClientChecked> {
    pub fn prepare(self) -> Result<ClientConfig<ClientReady>> {
        let backend = self.build_backend()?;
        Ok(ClientConfig {
            settings: self.settings,
            state: ClientReady { backend },
        })
    }
    fn build_backend(&self) -> Result<Arc<dyn Backend>> {
        use crate::inference::backends::{
            antigravity::AntigravityTransport,
            claude_code::ClaudeTransport,
            codex_app_server::CodexTransport,
            http::{GeminiClient, OpenAiClient, OpenRouterClient},
        };
        let backends = &self.state.backends;
        Ok(match self.backend {
            BackendKind::ClaudeCode => {
                let config = require_backend(backends.claude_code.as_ref(), self.backend.name())?;
                Arc::new(ClaudeTransport::new(
                    config.bin.clone(),
                    self.model.clone(),
                    self.reasoning_effort.clone(),
                    config.rotation_input_limit,
                )?)
            }
            BackendKind::Antigravity => {
                let config = require_backend(backends.antigravity.as_ref(), self.backend.name())?;
                Arc::new(AntigravityTransport::new(
                    config.bin.clone(),
                    self.model.clone(),
                    self.reasoning_effort.clone(),
                )?)
            }
            BackendKind::CodexAppServer => {
                let config =
                    require_backend(backends.codex_app_server.as_ref(), self.backend.name())?;
                Arc::new(
                    CodexTransport::new(
                        config.bin.clone(),
                        self.model.clone(),
                        self.reasoning_effort.clone(),
                    )?
                    .with_cache_read_ratio(config.cache_read_ratio)?,
                )
            }
            BackendKind::Gemini => {
                let config = require_backend(backends.gemini.as_ref(), self.backend.name())?;
                Arc::new(GeminiClient::new_with_network(
                    config.api_key.value()?.to_owned(),
                    &config.api_base,
                    &self.model,
                    config.max_attempts,
                    config.proxy.as_deref(),
                    config.bind_address,
                )?)
            }
            BackendKind::Openai => {
                let config = require_backend(backends.openai.as_ref(), self.backend.name())?;
                Arc::new(OpenAiClient::new(
                    config.api_key.value()?.to_owned(),
                    &config.api_base,
                    self.model.clone(),
                    config.max_attempts,
                    self.reasoning_effort.clone(),
                )?)
            }
            BackendKind::Deepseek => {
                let config = require_backend(backends.deepseek.as_ref(), self.backend.name())?;
                Arc::new(
                    OpenAiClient::new(
                        config.api_key.value()?.to_owned(),
                        &config.api_base,
                        self.model.clone(),
                        config.max_attempts,
                        self.reasoning_effort.clone(),
                    )?
                    .with_deepseek()?,
                )
            }
            BackendKind::Openrouter => {
                let config = require_backend(backends.openrouter.as_ref(), self.backend.name())?;
                Arc::new(OpenRouterClient::new(
                    config.api_key.value()?.to_owned(),
                    &config.api_base,
                    self.model.clone(),
                    self.openrouter_provider.clone().ok_or_else(|| {
                        crate::config::Error::InvalidConfiguration(
                            "OpenRouter provider must be set".into(),
                        )
                    })?,
                    self.reasoning_effort.clone(),
                    config.max_attempts,
                )?)
            }
        })
    }
}
impl ClientConfig<ClientReady> {
    fn call_options(&self) -> CallOptions {
        CallOptions {
            thinking_enabled: self.thinking_enabled,
            max_output_tokens: self.max_output_tokens,
            ..Default::default()
        }
    }
    pub fn build_writer(&self, storage: &Storage) -> Result<WriterAdapter> {
        Ok(WriterAdapter::new(InferenceClient::new(
            self.state.backend.clone(),
            Some(storage.clone()),
        ))
        .with_call_options(self.call_options()))
    }
    pub fn build_review(&self, storage: &Storage) -> Result<ReviewAdapter> {
        let format = if self.backend == BackendKind::Openai {
            AuditFormat::Outcome
        } else {
            AuditFormat::Review
        };
        Ok(ReviewAdapter::new(
            InferenceClient::new(self.state.backend.clone(), Some(storage.clone())),
            format,
        )
        .with_call_options(self.call_options()))
    }
    pub fn build_voice(
        &self,
        storage: &Storage,
    ) -> Result<crate::components::review::client::VoiceAdapter> {
        Ok(crate::components::review::client::VoiceAdapter::new(
            InferenceClient::new(self.state.backend.clone(), Some(storage.clone())),
            self.call_options(),
        ))
    }
    pub fn build_balance(
        &self,
        storage: &Storage,
    ) -> Result<crate::components::review::client::BalanceAdapter> {
        Ok(crate::components::review::client::BalanceAdapter::new(
            InferenceClient::new(self.state.backend.clone(), Some(storage.clone())),
            self.call_options(),
        ))
    }
    pub fn build_structured(&self, storage: Option<&Storage>) -> Result<Arc<dyn StructuredClient>> {
        let backend = self.state.backend.clone();
        Ok(Arc::new(ConfiguredClient::new(
            Arc::new(InferenceClient::new(backend, storage.cloned())),
            CallOptions {
                thinking_enabled: self.thinking_enabled,
                max_output_tokens: self.max_output_tokens,
                ..Default::default()
            },
        )))
    }
}
impl BackendKind {
    pub fn configuration_key(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude_code",
            Self::CodexAppServer => "codex_app_server",
            _ => self.name(),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Antigravity => "antigravity",
            Self::CodexAppServer => "codex-app-server",
            Self::Gemini => "gemini",
            Self::Openai => "openai",
            Self::Openrouter => "openrouter",
            Self::Deepseek => "deepseek",
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ClientFile {
    backend: BackendKind,
    model: String,
    reasoning_effort: String,
    thinking: Thinking,
    provider: String,
    max_output_tokens: u32,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum Thinking {
    Backend,
    Enabled,
    Disabled,
}
impl<'de> serde::Deserialize<'de> for ClientConfig {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let r = ClientFile::deserialize(d)?;
        Ok(ClientSettings {
            backend: r.backend,
            model: r.model,
            reasoning_effort: r.reasoning_effort,
            thinking_enabled: match r.thinking {
                Thinking::Backend => None,
                Thinking::Enabled => Some(true),
                Thinking::Disabled => Some(false),
            },
            openrouter_provider: if r.provider.is_empty() {
                None
            } else {
                Some(r.provider)
            },
            max_output_tokens: if r.max_output_tokens == 0 {
                None
            } else {
                Some(r.max_output_tokens)
            },
        }
        .into())
    }
}

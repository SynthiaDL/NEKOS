use super::backends::require_backend;
use crate::components::review::client::AuditFormat;
use crate::components::review::client::ReviewAdapter;
use crate::components::writing::client::WriterAdapter;
use crate::config::{LlmBackendsConfig, Result};
use crate::inference::Backend;
use crate::inference::InferenceClient;
use crate::inference::types::CallOptions;
use crate::inference::types::ConfiguredClient;
use crate::inference::types::StructuredClient;
use crate::storage::Storage;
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
/// Backend selection owns exactly the options supported by that backend.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackendSettings {
    ClaudeCode(CliSettings),
    Antigravity(CliSettings),
    CodexAppServer(CliSettings),
    Gemini(HttpSettings),
    Openai {
        reasoning_effort: String,
        options: HttpSettings,
    },
    Openrouter {
        provider: String,
        reasoning_effort: String,
        options: HttpSettings,
    },
    Deepseek {
        reasoning_effort: String,
        options: HttpSettings,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CliSettings {
    pub reasoning_effort: String,
    pub thinking: CliThinking,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CliThinking {
    Backend,
    Enabled,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpSettings {
    pub thinking_enabled: Option<bool>,
    pub max_output_tokens: Option<u32>,
}
impl BackendSettings {
    pub fn kind(&self) -> BackendKind {
        match self {
            Self::ClaudeCode(_) => BackendKind::ClaudeCode,
            Self::Antigravity(_) => BackendKind::Antigravity,
            Self::CodexAppServer(_) => BackendKind::CodexAppServer,
            Self::Gemini(_) => BackendKind::Gemini,
            Self::Openai { .. } => BackendKind::Openai,
            Self::Openrouter { .. } => BackendKind::Openrouter,
            Self::Deepseek { .. } => BackendKind::Deepseek,
        }
    }
    pub fn reasoning_effort(&self) -> Option<&str> {
        match self {
            Self::ClaudeCode(options)
            | Self::Antigravity(options)
            | Self::CodexAppServer(options) => Some(&options.reasoning_effort),
            Self::Openai {
                reasoning_effort, ..
            }
            | Self::Openrouter {
                reasoning_effort, ..
            }
            | Self::Deepseek {
                reasoning_effort, ..
            } => Some(reasoning_effort),
            Self::Gemini(_) => None,
        }
    }
    pub fn call_options(&self) -> CallOptions {
        match self {
            Self::ClaudeCode(options)
            | Self::Antigravity(options)
            | Self::CodexAppServer(options) => CallOptions {
                thinking_enabled: match options.thinking {
                    CliThinking::Backend => None,
                    CliThinking::Enabled => Some(true),
                },
                ..CallOptions::default()
            },
            Self::Gemini(options)
            | Self::Openai { options, .. }
            | Self::Openrouter { options, .. }
            | Self::Deepseek { options, .. } => CallOptions {
                thinking_enabled: options.thinking_enabled,
                max_output_tokens: options.max_output_tokens,
                ..CallOptions::default()
            },
        }
    }
}
use crate::contracts::state::Unchecked;

/// Client settings can be read after their backend configuration has been checked.
/// ```compile_fail
/// use nekos::config::ClientConfig;
/// fn read(raw: ClientConfig) { raw.model(); }
/// ```
/// ```compile_fail
/// use nekos::config::{ClientChecked, ClientConfig};
/// fn edit(mut checked: ClientConfig<ClientChecked>) { checked.model_mut(); }
/// ```
#[derive(Clone, accessory::Accessors)]
#[access(get, bounds(State: ClientValidatedState))]
pub struct ClientConfig<State = Unchecked> {
    backend: BackendSettings,
    model: String,
    #[access(skip)]
    state: State,
}
mod sealed {
    pub trait Validated {}
}
/// States whose client settings passed backend validation.
pub trait ClientValidatedState: sealed::Validated {}
#[derive(Clone)]
pub struct ClientChecked {
    backends: Arc<LlmBackendsConfig>,
}
#[derive(Clone)]
pub struct ClientReady {
    backend: Arc<dyn Backend>,
}
impl sealed::Validated for ClientChecked {}
impl sealed::Validated for ClientReady {}
impl ClientValidatedState for ClientChecked {}
impl ClientValidatedState for ClientReady {}
impl<State> std::fmt::Debug for ClientConfig<State> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientConfig")
            .field("backend", &self.backend)
            .field("model", &self.model)
            // Validation and prepared transport state may retain credentials.
            .finish_non_exhaustive()
    }
}
impl<State: ClientValidatedState> ClientConfig<State> {
    /// Discard validation before deliberately changing client settings.
    pub fn into_unchecked(self) -> ClientConfig<Unchecked> {
        ClientConfig::new(self.backend, self.model)
    }
}
impl ClientConfig<Unchecked> {
    pub fn new(backend: BackendSettings, model: String) -> Self {
        Self {
            backend,
            model,
            state: Unchecked,
        }
    }
    /// Recover unvalidated inputs for explicit inspection or reconstruction.
    pub fn into_parts(self) -> (BackendSettings, String) {
        (self.backend, self.model)
    }
    pub fn backend_mut(&mut self) -> &mut BackendSettings {
        &mut self.backend
    }
    pub fn model_mut(&mut self) -> &mut String {
        &mut self.model
    }
    pub fn check(self, backends: &LlmBackendsConfig) -> Result<ClientConfig<ClientChecked>> {
        self.check_with(Arc::new(backends.clone()))
    }
    pub(super) fn check_with(
        self,
        backends: Arc<LlmBackendsConfig>,
    ) -> Result<ClientConfig<ClientChecked>> {
        self.validate(&backends)?;
        Ok(ClientConfig {
            backend: self.backend,
            model: self.model,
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
        self.backend.call_options().validate()?;
        match &self.backend {
            BackendSettings::ClaudeCode(_) => {
                require_backend(backends.claude_code.as_ref(), self.backend.kind().name())?;
            }
            BackendSettings::Antigravity(_) => {
                require_backend(backends.antigravity.as_ref(), self.backend.kind().name())?;
            }
            BackendSettings::CodexAppServer(_) => {
                require_backend(
                    backends.codex_app_server.as_ref(),
                    self.backend.kind().name(),
                )?;
            }
            BackendSettings::Gemini(_) => {
                let config = require_backend(backends.gemini.as_ref(), self.backend.kind().name())?;
                config.api_key.value()?;
            }
            BackendSettings::Openai { .. } => {
                let config = require_backend(backends.openai.as_ref(), self.backend.kind().name())?;
                config.api_key.value()?;
            }
            BackendSettings::Deepseek { .. } => {
                let config =
                    require_backend(backends.deepseek.as_ref(), self.backend.kind().name())?;
                config.api_key.value()?;
            }
            BackendSettings::Openrouter { provider, .. } => {
                let config =
                    require_backend(backends.openrouter.as_ref(), self.backend.kind().name())?;
                config.api_key.value()?;
                require("OpenRouter provider", provider)?;
            }
        }
        Ok(())
    }
}
impl ClientConfig<ClientChecked> {
    pub fn prepare(self) -> Result<ClientConfig<ClientReady>> {
        let backend = self.build_backend()?;
        Ok(ClientConfig {
            backend: self.backend,
            model: self.model,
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
        Ok(match &self.backend {
            BackendSettings::ClaudeCode(options) => {
                let config =
                    require_backend(backends.claude_code.as_ref(), self.backend.kind().name())?;
                Arc::new(ClaudeTransport::new(
                    config.bin.clone(),
                    self.model.clone(),
                    options.reasoning_effort.clone(),
                    config.rotation_input_limit,
                )?)
            }
            BackendSettings::Antigravity(options) => {
                let config =
                    require_backend(backends.antigravity.as_ref(), self.backend.kind().name())?;
                Arc::new(AntigravityTransport::new(
                    config.bin.clone(),
                    self.model.clone(),
                    options.reasoning_effort.clone(),
                )?)
            }
            BackendSettings::CodexAppServer(options) => {
                let config = require_backend(
                    backends.codex_app_server.as_ref(),
                    self.backend.kind().name(),
                )?;
                Arc::new(
                    CodexTransport::new(
                        config.bin.clone(),
                        self.model.clone(),
                        options.reasoning_effort.clone(),
                    )?
                    .with_cache_read_ratio(config.cache_read_ratio)?,
                )
            }
            BackendSettings::Gemini(_) => {
                let config = require_backend(backends.gemini.as_ref(), self.backend.kind().name())?;
                Arc::new(GeminiClient::new_with_network(
                    config.api_key.value()?.to_owned(),
                    &config.api_base,
                    &self.model,
                    config.max_attempts,
                    config.proxy.as_deref(),
                    config.bind_address,
                )?)
            }
            BackendSettings::Openai {
                reasoning_effort, ..
            } => {
                let config = require_backend(backends.openai.as_ref(), self.backend.kind().name())?;
                Arc::new(OpenAiClient::new(
                    config.api_key.value()?.to_owned(),
                    &config.api_base,
                    self.model.clone(),
                    config.max_attempts,
                    reasoning_effort.clone(),
                )?)
            }
            BackendSettings::Deepseek {
                reasoning_effort, ..
            } => {
                let config =
                    require_backend(backends.deepseek.as_ref(), self.backend.kind().name())?;
                Arc::new(
                    OpenAiClient::new(
                        config.api_key.value()?.to_owned(),
                        &config.api_base,
                        self.model.clone(),
                        config.max_attempts,
                        reasoning_effort.clone(),
                    )?
                    .with_deepseek()?,
                )
            }
            BackendSettings::Openrouter {
                provider,
                reasoning_effort,
                ..
            } => {
                let config =
                    require_backend(backends.openrouter.as_ref(), self.backend.kind().name())?;
                Arc::new(OpenRouterClient::new(
                    config.api_key.value()?.to_owned(),
                    &config.api_base,
                    self.model.clone(),
                    provider.clone(),
                    reasoning_effort.clone(),
                    config.max_attempts,
                )?)
            }
        })
    }
}
impl ClientConfig<ClientReady> {
    fn call_options(&self) -> CallOptions {
        self.backend.call_options()
    }
    pub fn build_writer(&self, storage: &Storage) -> Result<WriterAdapter> {
        Ok(WriterAdapter::new(InferenceClient::new(
            self.state.backend.clone(),
            Some(storage.clone()),
        ))
        .with_call_options(self.call_options()))
    }
    pub fn build_review(&self, storage: &Storage) -> Result<ReviewAdapter> {
        let format = if self.backend.kind() == BackendKind::Openai {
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
    ) -> Result<crate::components::voice::client::VoiceAdapter> {
        Ok(crate::components::voice::client::VoiceAdapter::new(
            InferenceClient::new(self.state.backend.clone(), Some(storage.clone())),
            self.call_options(),
        ))
    }
    pub fn build_balance(
        &self,
        storage: &Storage,
    ) -> Result<crate::components::balance::client::BalanceAdapter> {
        Ok(crate::components::balance::client::BalanceAdapter::new(
            InferenceClient::new(self.state.backend.clone(), Some(storage.clone())),
            self.call_options(),
        ))
    }
    pub fn build_structured(&self, storage: Option<&Storage>) -> Result<Arc<dyn StructuredClient>> {
        let backend = self.state.backend.clone();
        Ok(Arc::new(ConfiguredClient::new(
            Arc::new(InferenceClient::new(backend, storage.cloned())),
            self.call_options(),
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
pub(super) struct ClientFile {
    backend: BackendKind,
    model: String,
    reasoning_effort: String,
    thinking: Thinking,
    provider: String,
    max_output_tokens: u32,
}
#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum Thinking {
    Backend,
    Enabled,
    Disabled,
}
impl ClientFile {
    pub(super) fn resolve(self) -> Result<ClientConfig> {
        let r = self;
        let unsupported = |option: &str| crate::inference::Error::UnsupportedCallOption {
            backend: r.backend.name().into(),
            option: option.into(),
        };
        if r.backend != BackendKind::Openrouter && !r.provider.is_empty() {
            return Err(crate::config::Error::InvalidConfiguration(
                "provider is only supported for OpenRouter".into(),
            ));
        }
        let cli = matches!(
            r.backend,
            BackendKind::ClaudeCode | BackendKind::Antigravity | BackendKind::CodexAppServer
        );
        if cli && r.max_output_tokens != 0 {
            return Err(unsupported("max_output_tokens").into());
        }
        if r.backend == BackendKind::Gemini && r.reasoning_effort != "none" {
            return Err(
                unsupported("reasoning_effort (use none; configure thinking explicitly)").into(),
            );
        }
        let http = HttpSettings {
            thinking_enabled: match r.thinking {
                Thinking::Backend => None,
                Thinking::Enabled => Some(true),
                Thinking::Disabled => Some(false),
            },
            max_output_tokens: std::num::NonZeroU32::new(r.max_output_tokens)
                .map(std::num::NonZeroU32::get),
        };
        let cli = || -> Result<CliSettings> {
            Ok(CliSettings {
                reasoning_effort: r.reasoning_effort.clone(),
                thinking: match r.thinking {
                    Thinking::Backend => CliThinking::Backend,
                    Thinking::Enabled => CliThinking::Enabled,
                    Thinking::Disabled => return Err(unsupported("thinking_enabled=false").into()),
                },
            })
        };
        let backend = match r.backend {
            BackendKind::ClaudeCode => BackendSettings::ClaudeCode(cli()?),
            BackendKind::Antigravity => BackendSettings::Antigravity(cli()?),
            BackendKind::CodexAppServer => BackendSettings::CodexAppServer(cli()?),
            BackendKind::Gemini => BackendSettings::Gemini(http),
            BackendKind::Openai => BackendSettings::Openai {
                reasoning_effort: r.reasoning_effort,
                options: http,
            },
            BackendKind::Deepseek => BackendSettings::Deepseek {
                reasoning_effort: r.reasoning_effort,
                options: http,
            },
            BackendKind::Openrouter => BackendSettings::Openrouter {
                provider: r.provider,
                reasoning_effort: r.reasoning_effort,
                options: http,
            },
        };
        Ok(ClientConfig::new(backend, r.model))
    }
}
impl<'de> serde::Deserialize<'de> for ClientConfig {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        ClientFile::deserialize(d)?
            .resolve()
            .map_err(serde::de::Error::custom)
    }
}

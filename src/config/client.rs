use super::backends::require_backend;
use crate::components::review::client::AuditFormat;
use crate::components::review::client::ReviewAdapter;
use crate::components::writing::client::WriterAdapter;
use crate::config::{LlmBackendsConfig, Result};
use crate::inference::Backend;
use crate::inference::InferenceClient;
use crate::inference::types::CallOptions;
use crate::inference::types::ConfiguredClient;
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
/// Unvalidated client settings. Reading settings does not prove backend availability.
/// Transport construction is available only through startup preparation or `prepare_client`.
/// ```compile_fail
/// use nekos::config::ClientConfig;
/// fn build(raw: ClientConfig) { raw.build_structured(None); }
/// ```
#[derive(Clone, Debug, accessory::Accessors)]
#[access(get)]
pub struct ClientConfig {
    backend: BackendSettings,
    model: String,
}

/// An immutable client with a prepared transport and no backend configuration dependency.
/// ```compile_fail
/// use nekos::config::PreparedClient;
/// fn edit(mut ready: PreparedClient) { ready.model_mut(); }
/// ```
/// ```compile_fail
/// use nekos::config::PreparedClient;
/// fn decode(source: &str) { let _: PreparedClient = serde_json::from_str(source).unwrap(); }
/// ```
#[derive(Clone)]
pub struct PreparedClient {
    config: ClientConfig,
    transport: Arc<dyn Backend>,
}
impl std::fmt::Debug for PreparedClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedClient")
            .field("config", &self.config)
            // The transport may retain credentials.
            .finish_non_exhaustive()
    }
}

/// Validate one explicit client binding and construct its transport in the same operation.
pub fn prepare_client(
    config: ClientConfig,
    backends: &LlmBackendsConfig,
) -> Result<PreparedClient> {
    config.validate(backends)?;
    config.prepare_validated(backends)
}

impl ClientConfig {
    pub fn new(backend: BackendSettings, model: String) -> Self {
        Self { backend, model }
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
    pub(super) fn validate(&self, backends: &LlmBackendsConfig) -> Result<()> {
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
    // Startup calls this only after validating the entire immutable configuration.
    // Independent callers must use prepare_client, which validates the binding first.
    pub(super) fn prepare_validated(self, backends: &LlmBackendsConfig) -> Result<PreparedClient> {
        let transport = self.build_backend(backends)?;
        Ok(PreparedClient {
            config: self,
            transport,
        })
    }
    fn build_backend(&self, backends: &LlmBackendsConfig) -> Result<Arc<dyn Backend>> {
        use crate::inference::backends::{
            antigravity::AntigravityTransport,
            claude_code::ClaudeTransport,
            codex_app_server::CodexTransport,
            http::{GeminiClient, OpenAiClient, OpenRouterClient},
        };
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
impl PreparedClient {
    pub fn backend(&self) -> &BackendSettings {
        self.config.backend()
    }
    pub fn model(&self) -> &String {
        self.config.model()
    }
    /// Discard the prepared transport before editing and preparing new settings.
    pub fn into_config(self) -> ClientConfig {
        self.config
    }
    /// Keep settings in their owner while transferring the prepared transport.
    pub(super) fn into_binding(self) -> (ClientConfig, PreparedBinding) {
        let options = self.config.backend.call_options();
        let format = if self.config.backend.kind() == BackendKind::Openai {
            AuditFormat::Outcome
        } else {
            AuditFormat::Review
        };
        (
            self.config,
            PreparedBinding {
                transport: self.transport,
                options,
                format,
            },
        )
    }
    pub fn build_writer(self, storage: &Storage) -> Result<WriterAdapter> {
        self.into_binding().1.build_writer(storage)
    }
    pub fn build_review(self, storage: &Storage) -> Result<ReviewAdapter> {
        self.into_binding().1.build_review(storage)
    }
    pub fn build_voice(
        self,
        storage: &Storage,
    ) -> Result<crate::components::voice::client::VoiceAdapter> {
        self.into_binding().1.build_voice(storage)
    }
    pub fn build_balance(
        self,
        storage: &Storage,
    ) -> Result<crate::components::balance::client::BalanceAdapter> {
        self.into_binding().1.build_balance(storage)
    }
    pub fn build_structured(
        self,
        storage: Option<&Storage>,
    ) -> Result<ConfiguredClient<InferenceClient>> {
        self.into_binding().1.build_structured(storage)
    }
}
/// A validated transport binding. Full settings remain in the startup configuration.
/// Bindings can only be produced by successful transport preparation.
pub struct PreparedBinding {
    transport: Arc<dyn Backend>,
    options: CallOptions,
    format: AuditFormat,
}
impl PreparedBinding {
    pub fn build_writer(self, storage: &Storage) -> Result<WriterAdapter> {
        Ok(
            WriterAdapter::new(InferenceClient::new(self.transport, Some(storage.clone())))
                .with_call_options(self.options),
        )
    }
    pub fn build_review(self, storage: &Storage) -> Result<ReviewAdapter> {
        Ok(ReviewAdapter::new(
            InferenceClient::new(self.transport, Some(storage.clone())),
            self.format,
        )
        .with_call_options(self.options))
    }
    pub fn build_voice(
        self,
        storage: &Storage,
    ) -> Result<crate::components::voice::client::VoiceAdapter> {
        Ok(crate::components::voice::client::VoiceAdapter::new(
            InferenceClient::new(self.transport, Some(storage.clone())),
            self.options,
        ))
    }
    pub fn build_balance(
        self,
        storage: &Storage,
    ) -> Result<crate::components::balance::client::BalanceAdapter> {
        Ok(crate::components::balance::client::BalanceAdapter::new(
            InferenceClient::new(self.transport, Some(storage.clone())),
            self.options,
        ))
    }
    pub fn build_structured(
        self,
        storage: Option<&Storage>,
    ) -> Result<ConfiguredClient<InferenceClient>> {
        Ok(ConfiguredClient::new(
            InferenceClient::new(self.transport, storage.cloned()),
            self.options,
        ))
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
        let cli = |reasoning_effort| -> Result<CliSettings> {
            Ok(CliSettings {
                reasoning_effort,
                thinking: match r.thinking {
                    Thinking::Backend => CliThinking::Backend,
                    Thinking::Enabled => CliThinking::Enabled,
                    Thinking::Disabled => return Err(unsupported("thinking_enabled=false").into()),
                },
            })
        };
        let backend = match r.backend {
            BackendKind::ClaudeCode => BackendSettings::ClaudeCode(cli(r.reasoning_effort)?),
            BackendKind::Antigravity => BackendSettings::Antigravity(cli(r.reasoning_effort)?),
            BackendKind::CodexAppServer => {
                BackendSettings::CodexAppServer(cli(r.reasoning_effort)?)
            }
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

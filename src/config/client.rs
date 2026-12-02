use super::backends::require_backend;
use crate::config::{LlmBackendsConfig, Result};
use nekos_inference::Backend;
use nekos_inference::InferenceClient;
use nekos_inference::types::CallOptions;
use nekos_inference::types::ConfiguredClient;
use nekos_storage::Storage;
use std::sync::Arc;

#[derive(strum::VariantArray, Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BackendKind {
    ClaudeCode,
    Antigravity,
    CodexAppServer,
    Gemini,
    #[serde(rename = "openai")]
    OpenAi,
    #[serde(rename = "openrouter")]
    OpenRouter,
    #[serde(rename = "deepseek")]
    DeepSeek,
}
/// Backend selection owns exactly the options supported by that backend.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum BackendSettings {
    ClaudeCode(CliSettings),
    Antigravity(CliSettings),
    CodexAppServer(CliSettings),
    Gemini(HttpSettings),
    OpenAi {
        reasoning_effort: String,
        options: HttpSettings,
    },
    OpenRouter {
        provider: String,
        reasoning_effort: String,
        options: HttpSettings,
    },
    DeepSeek {
        reasoning_effort: String,
        options: HttpSettings,
    },
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CliSettings {
    pub reasoning_effort: String,
    pub thinking: CliThinking,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CliThinking {
    Backend,
    Enabled,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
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
            Self::OpenAi { .. } => BackendKind::OpenAi,
            Self::OpenRouter { .. } => BackendKind::OpenRouter,
            Self::DeepSeek { .. } => BackendKind::DeepSeek,
        }
    }
    pub fn reasoning_effort(&self) -> Option<&str> {
        match self {
            Self::ClaudeCode(options)
            | Self::Antigravity(options)
            | Self::CodexAppServer(options) => Some(&options.reasoning_effort),
            Self::OpenAi {
                reasoning_effort, ..
            }
            | Self::OpenRouter {
                reasoning_effort, ..
            }
            | Self::DeepSeek {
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
            | Self::OpenAi { options, .. }
            | Self::OpenRouter { options, .. }
            | Self::DeepSeek { options, .. } => CallOptions {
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
/// use nekos_storage::Storage;
/// fn build(raw: ClientConfig, storage: &Storage) { raw.build_structured(storage); }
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
    PreparedBackends::default().prepare_validated(config, backends)
}

#[derive(Default)]
pub(super) struct PreparedBackends {
    claude_code: Option<nekos_inference::backends::environment::PreparedEnvironment>,
    antigravity: Option<nekos_inference::backends::environment::PreparedEnvironment>,
    codex_rpc: Option<nekos_inference::backends::codex_app_server::CodexRpc>,
    gemini_http: Option<nekos_inference::backends::http::HttpPool>,
    openai_http: Option<nekos_inference::backends::http::HttpPool>,
    openrouter_http: Option<nekos_inference::backends::http::HttpPool>,
    deepseek_http: Option<nekos_inference::backends::http::HttpPool>,
    transports: std::collections::HashMap<(BackendSettings, String), Arc<dyn Backend>>,
}

impl PreparedBackends {
    pub(super) fn prepare_validated(
        &mut self,
        config: ClientConfig,
        backends: &LlmBackendsConfig,
    ) -> Result<PreparedClient> {
        let transport = self.build_backend(&config, backends)?;
        Ok(PreparedClient { config, transport })
    }

    fn build_backend(
        &mut self,
        config: &ClientConfig,
        backends: &LlmBackendsConfig,
    ) -> Result<Arc<dyn Backend>> {
        use nekos_inference::backends::{
            antigravity::AntigravityTransport,
            claude_code::ClaudeTransport,
            codex_app_server::CodexTransport,
            http::{DEEPSEEK_REQUEST_TIMEOUT, DEFAULT_REQUEST_TIMEOUT, GeminiClient, OpenAiClient},
        };
        let key = (config.backend.clone(), config.model.clone());
        if let Some(existing) = self.transports.get(&key) {
            return Ok(Arc::clone(existing));
        }
        let context_limit = backends.context_policy(config.backend.kind(), &config.model)?;
        let transport: Arc<dyn Backend> = match &config.backend {
            BackendSettings::ClaudeCode(options) => {
                let backend = backends.claude_code.as_ref().expect("validated backend");
                let env = match &self.claude_code {
                    Some(env) => env,
                    None => self
                        .claude_code
                        .insert(backend.environment.prepare(&backend.bin, "claude-code")?),
                };
                Arc::new(
                    ClaudeTransport::new(
                        env.clone(),
                        config.model.clone(),
                        options.reasoning_effort.clone(),
                        context_limit,
                    )?
                    .with_turn_timeout(std::time::Duration::from_secs(
                        backend.turn_timeout_seconds,
                    ))?,
                )
            }
            BackendSettings::Antigravity(options) => {
                let backend = backends.antigravity.as_ref().expect("validated backend");
                let env = match &self.antigravity {
                    Some(env) => env,
                    None => self
                        .antigravity
                        .insert(backend.environment.prepare(&backend.bin, "antigravity")?),
                };
                Arc::new(
                    AntigravityTransport::new(
                        env.clone(),
                        config.model.clone(),
                        options.reasoning_effort.clone(),
                        context_limit,
                    )?
                    .with_init_timeout(std::time::Duration::from_secs(
                        backend.init_timeout_seconds,
                    ))?
                    .with_turn_timeout(std::time::Duration::from_secs(
                        backend.turn_timeout_seconds,
                    ))?,
                )
            }
            BackendSettings::CodexAppServer(options) => {
                let backend = backends
                    .codex_app_server
                    .as_ref()
                    .expect("validated backend");
                let rpc = match &self.codex_rpc {
                    Some(rpc) => rpc,
                    None => self.codex_rpc.insert(CodexTransport::new_rpc(
                        backend
                            .environment
                            .prepare(&backend.bin, "codex-app-server")?,
                    )),
                };
                Arc::new(
                    CodexTransport::with_shared_rpc(
                        rpc,
                        config.model.clone(),
                        options.reasoning_effort.clone(),
                        context_limit,
                    )?
                    .with_turn_timeout(std::time::Duration::from_secs(
                        backend.turn_timeout_seconds,
                    ))?,
                )
            }
            BackendSettings::Gemini(_) => {
                let backend = backends.gemini.as_ref().expect("validated backend");
                let pool = match &self.gemini_http {
                    Some(pool) => pool.clone(),
                    None => self
                        .gemini_http
                        .insert(
                            backend
                                .network
                                .pool(backend.bind_address, DEFAULT_REQUEST_TIMEOUT)?,
                        )
                        .clone(),
                };
                Arc::new(GeminiClient::new_with_pool(
                    backend.api_key.validated_value().to_owned(),
                    &backend.api_base,
                    &config.model,
                    backend.max_attempts,
                    backend.network.clone(),
                    backend.bind_address,
                    pool,
                    context_limit,
                ))
            }
            BackendSettings::OpenAi {
                reasoning_effort, ..
            } => {
                let backend = backends.openai.as_ref().expect("validated backend");
                let pool = match &self.openai_http {
                    Some(pool) => pool.clone(),
                    None => self
                        .openai_http
                        .insert(backend.network.pool(None, DEFAULT_REQUEST_TIMEOUT)?)
                        .clone(),
                };
                Arc::new(OpenAiClient::new_with_pool(
                    backend.api_key.validated_value().to_owned(),
                    &backend.api_base,
                    config.model.clone(),
                    backend.max_attempts,
                    reasoning_effort.clone(),
                    backend.network.clone(),
                    pool,
                    context_limit,
                )?)
            }
            BackendSettings::DeepSeek {
                reasoning_effort, ..
            } => {
                let backend = backends.deepseek.as_ref().expect("validated backend");
                let pool = match &self.deepseek_http {
                    Some(pool) => pool.clone(),
                    None => self
                        .deepseek_http
                        .insert(backend.network.pool(None, DEEPSEEK_REQUEST_TIMEOUT)?)
                        .clone(),
                };
                Arc::new(OpenAiClient::new_deepseek_with_pool(
                    backend.api_key.validated_value().to_owned(),
                    &backend.api_base,
                    config.model.clone(),
                    backend.max_attempts,
                    reasoning_effort.clone(),
                    backend.network.clone(),
                    pool,
                    context_limit,
                )?)
            }
            BackendSettings::OpenRouter {
                provider,
                reasoning_effort,
                ..
            } => {
                let backend = backends.openrouter.as_ref().expect("validated backend");
                let pool = match &self.openrouter_http {
                    Some(pool) => pool.clone(),
                    None => self
                        .openrouter_http
                        .insert(backend.network.pool(None, DEFAULT_REQUEST_TIMEOUT)?)
                        .clone(),
                };
                Arc::new(OpenAiClient::new_openrouter_with_pool(
                    backend.api_key.validated_value().to_owned(),
                    &backend.api_base,
                    config.model.clone(),
                    backend.max_attempts,
                    reasoning_effort.clone(),
                    provider.clone(),
                    backend.network.clone(),
                    pool,
                    context_limit,
                )?)
            }
        };
        self.transports.insert(key, Arc::clone(&transport));
        Ok(transport)
    }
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
    pub(super) fn validate(
        &self,
        backends: &LlmBackendsConfig,
    ) -> Result<nekos_inference::ContextLimitPolicy> {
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
        if let Some(effort) = self.backend.reasoning_effort() {
            require("reasoning_effort", effort)?;
        }
        self.backend.call_options().validate()?;
        let check_http_backend = |api_base: &str, max_attempts: u32| -> Result<()> {
            require("api_base", api_base)?;
            if max_attempts == 0 {
                return Err(crate::config::Error::InvalidConfiguration(
                    "max_attempts must be at least 1".into(),
                ));
            }
            Ok(())
        };
        match &self.backend {
            BackendSettings::ClaudeCode(_) => {
                let config =
                    require_backend(backends.claude_code.as_ref(), self.backend.kind().wire_id())?;
                require("claude_code bin", &config.bin)?;
            }
            BackendSettings::Antigravity(_) => {
                let config =
                    require_backend(backends.antigravity.as_ref(), self.backend.kind().wire_id())?;
                require("antigravity bin", &config.bin)?;
            }
            BackendSettings::CodexAppServer(_) => {
                let config = require_backend(
                    backends.codex_app_server.as_ref(),
                    self.backend.kind().wire_id(),
                )?;
                require("codex_app_server bin", &config.bin)?;
            }
            BackendSettings::Gemini(_) => {
                let config =
                    require_backend(backends.gemini.as_ref(), self.backend.kind().wire_id())?;
                config.api_key.value()?;
                check_http_backend(&config.api_base, config.max_attempts)?;
            }
            BackendSettings::OpenAi { .. } => {
                let config =
                    require_backend(backends.openai.as_ref(), self.backend.kind().wire_id())?;
                config.api_key.value()?;
                check_http_backend(&config.api_base, config.max_attempts)?;
            }
            BackendSettings::DeepSeek { .. } => {
                let config =
                    require_backend(backends.deepseek.as_ref(), self.backend.kind().wire_id())?;
                config.api_key.value()?;
                check_http_backend(&config.api_base, config.max_attempts)?;
            }
            BackendSettings::OpenRouter { provider, .. } => {
                let config =
                    require_backend(backends.openrouter.as_ref(), self.backend.kind().wire_id())?;
                config.api_key.value()?;
                check_http_backend(&config.api_base, config.max_attempts)?;
                require("OpenRouter provider", provider)?;
            }
        }
        backends.context_policy(self.backend.kind(), &self.model)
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
        (
            self.config,
            PreparedBinding {
                transport: self.transport,
                options,
            },
        )
    }
    pub fn build_structured(self, storage: &Storage) -> Result<ConfiguredClient<InferenceClient>> {
        self.into_binding().1.build_structured(storage)
    }
}
/// A validated transport binding. Full settings remain in the startup configuration.
/// Bindings can only be produced by successful transport preparation.
pub struct PreparedBinding {
    transport: Arc<dyn Backend>,
    options: CallOptions,
}
impl PreparedBinding {
    pub fn build_structured(self, storage: &Storage) -> Result<ConfiguredClient<InferenceClient>> {
        Ok(ConfiguredClient::new(
            InferenceClient::new(self.transport, storage.clone()),
            self.options,
        ))
    }
}

impl BackendKind {
    /// Table key under `[llm_backends]` in `runtime.toml`.
    pub fn backends_table_key(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude_code",
            Self::CodexAppServer => "codex_app_server",
            _ => self.wire_id(),
        }
    }

    /// Kebab-case identifier used in `backend = "..."` bindings and inference diagnostics.
    pub fn wire_id(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Antigravity => "antigravity",
            Self::CodexAppServer => "codex-app-server",
            Self::Gemini => "gemini",
            Self::OpenAi => "openai",
            Self::OpenRouter => "openrouter",
            Self::DeepSeek => "deepseek",
        }
    }

    /// Unified cache strategy class owned by this backend transport.
    pub fn cache_strategy(self) -> nekos_contracts::backend::CacheStrategyKind {
        use nekos_contracts::backend::CacheStrategyKind;
        match self {
            Self::OpenAi | Self::OpenRouter | Self::DeepSeek => {
                CacheStrategyKind::ImplicitCrossSession
            }
            Self::Gemini | Self::CodexAppServer => CacheStrategyKind::ExplicitCrossSession,
            Self::Antigravity | Self::ClaudeCode => CacheStrategyKind::SingleSessionOnly,
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(tag = "backend", rename_all = "kebab-case")]
pub(super) enum ClientFile {
    ClaudeCode(CliClientFile),
    Antigravity(CliClientFile),
    CodexAppServer(CliClientFile),
    Gemini(GeminiClientFile),
    #[serde(rename = "openai")]
    OpenAi(ReasoningHttpClientFile),
    #[serde(rename = "deepseek")]
    DeepSeek(ReasoningHttpClientFile),
    #[serde(rename = "openrouter")]
    OpenRouter(OpenRouterClientFile),
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CliClientFile {
    model: String,
    reasoning_effort: String,
    thinking: CliThinkingFile,
}

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum CliThinkingFile {
    Backend,
    Enabled,
}

impl CliClientFile {
    fn into_settings(self) -> (CliSettings, String) {
        (
            CliSettings {
                reasoning_effort: self.reasoning_effort,
                thinking: match self.thinking {
                    CliThinkingFile::Backend => CliThinking::Backend,
                    CliThinkingFile::Enabled => CliThinking::Enabled,
                },
            },
            self.model,
        )
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GeminiClientFile {
    model: String,
    thinking: HttpThinkingFile,
    max_output_tokens: MaxOutputTokensFile,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReasoningHttpClientFile {
    model: String,
    reasoning_effort: String,
    thinking: HttpThinkingFile,
    max_output_tokens: MaxOutputTokensFile,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OpenRouterClientFile {
    model: String,
    provider: String,
    reasoning_effort: String,
    thinking: HttpThinkingFile,
    max_output_tokens: MaxOutputTokensFile,
}

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum HttpThinkingFile {
    Backend,
    Enabled,
    Disabled,
}

impl HttpThinkingFile {
    fn into_option(self) -> Option<bool> {
        match self {
            Self::Backend => None,
            Self::Enabled => Some(true),
            Self::Disabled => Some(false),
        }
    }
}

#[derive(Clone, Copy)]
struct MaxOutputTokensFile(Option<u32>);

impl<'de> serde::Deserialize<'de> for MaxOutputTokensFile {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        struct Visitor;

        impl serde::de::Visitor<'_> for Visitor {
            type Value = MaxOutputTokensFile;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a positive integer or \"unlimited\"")
            }

            fn visit_str<E: serde::de::Error>(
                self,
                value: &str,
            ) -> std::result::Result<Self::Value, E> {
                if value == "unlimited" {
                    Ok(MaxOutputTokensFile(None))
                } else {
                    Err(E::custom(
                        "max_output_tokens must be a positive integer or \"unlimited\"",
                    ))
                }
            }

            fn visit_u64<E: serde::de::Error>(
                self,
                value: u64,
            ) -> std::result::Result<Self::Value, E> {
                let tokens = u32::try_from(value)
                    .ok()
                    .and_then(std::num::NonZeroU32::new)
                    .ok_or_else(|| {
                        E::custom("max_output_tokens must be a positive integer or \"unlimited\"")
                    })?;
                Ok(MaxOutputTokensFile(Some(tokens.get())))
            }

            fn visit_i64<E: serde::de::Error>(
                self,
                value: i64,
            ) -> std::result::Result<Self::Value, E> {
                u64::try_from(value).map_or_else(
                    |_| {
                        Err(E::custom(
                            "max_output_tokens must be a positive integer or \"unlimited\"",
                        ))
                    },
                    |v| self.visit_u64(v),
                )
            }
        }

        deserializer.deserialize_any(Visitor)
    }
}

impl ClientFile {
    pub(super) fn into_config(self) -> ClientConfig {
        let http =
            |thinking: HttpThinkingFile, max_output_tokens: MaxOutputTokensFile| HttpSettings {
                thinking_enabled: thinking.into_option(),
                max_output_tokens: max_output_tokens.0,
            };
        match self {
            Self::ClaudeCode(cli) => {
                let (settings, model) = cli.into_settings();
                ClientConfig::new(BackendSettings::ClaudeCode(settings), model)
            }
            Self::Antigravity(cli) => {
                let (settings, model) = cli.into_settings();
                ClientConfig::new(BackendSettings::Antigravity(settings), model)
            }
            Self::CodexAppServer(cli) => {
                let (settings, model) = cli.into_settings();
                ClientConfig::new(BackendSettings::CodexAppServer(settings), model)
            }
            Self::Gemini(g) => ClientConfig::new(
                BackendSettings::Gemini(http(g.thinking, g.max_output_tokens)),
                g.model,
            ),
            Self::OpenAi(r) => ClientConfig::new(
                BackendSettings::OpenAi {
                    reasoning_effort: r.reasoning_effort,
                    options: http(r.thinking, r.max_output_tokens),
                },
                r.model,
            ),
            Self::DeepSeek(r) => ClientConfig::new(
                BackendSettings::DeepSeek {
                    reasoning_effort: r.reasoning_effort,
                    options: http(r.thinking, r.max_output_tokens),
                },
                r.model,
            ),
            Self::OpenRouter(r) => ClientConfig::new(
                BackendSettings::OpenRouter {
                    provider: r.provider,
                    reasoning_effort: r.reasoning_effort,
                    options: http(r.thinking, r.max_output_tokens),
                },
                r.model,
            ),
        }
    }
}

impl<'de> serde::Deserialize<'de> for ClientConfig {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        ClientFile::deserialize(d).map(ClientFile::into_config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nekos_contracts::backend::CacheStrategyKind;
    use strum::VariantArray;

    #[test]
    fn backend_kind_and_backends_config_expose_unified_cache_strategy() {
        for &kind in BackendKind::VARIANTS {
            let expected = match kind {
                BackendKind::OpenAi | BackendKind::OpenRouter | BackendKind::DeepSeek => {
                    CacheStrategyKind::ImplicitCrossSession
                }
                BackendKind::Gemini | BackendKind::CodexAppServer => {
                    CacheStrategyKind::ExplicitCrossSession
                }
                BackendKind::Antigravity | BackendKind::ClaudeCode => {
                    CacheStrategyKind::SingleSessionOnly
                }
            };
            assert_eq!(kind.cache_strategy(), expected);
            assert_eq!(LlmBackendsConfig::cache_strategy(kind), expected);
        }
    }
}

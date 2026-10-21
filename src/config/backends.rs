//! Independent connection settings for each LLM backend.
use super::{ApiCredential, BackendKind, Error, Result};
use serde::Deserialize;
use std::net::IpAddr;

#[derive(Clone)]
pub struct LlmBackendsConfig {
    pub claude_code: Option<ClaudeCodeConfig>,
    pub antigravity: Option<AntigravityConfig>,
    pub codex_app_server: Option<CodexAppServerConfig>,
    pub gemini: Option<GeminiConfig>,
    pub openai: Option<OpenAiConfig>,
    pub openrouter: Option<OpenRouterConfig>,
    pub deepseek: Option<DeepSeekConfig>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaudeCodeConfig {
    pub bin: String,
    pub rotation_input_limit: u64,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AntigravityConfig {
    pub bin: String,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodexAppServerConfig {
    pub bin: String,
    pub cache_read_ratio: f64,
}

/// Credentials are excluded from Debug and serialized diagnostics.
#[derive(Clone)]
pub struct GeminiConfig {
    pub api_key: ApiCredential,
    pub api_base: String,
    pub max_attempts: u32,
    pub proxy: Option<String>,
    pub bind_address: Option<IpAddr>,
}

/// Credentials are excluded from Debug and serialized diagnostics.
#[derive(Clone)]
pub struct OpenAiConfig {
    pub api_key: ApiCredential,
    pub api_base: String,
    pub max_attempts: u32,
}

/// Credentials are excluded from Debug and serialized diagnostics.
#[derive(Clone)]
pub struct OpenRouterConfig {
    pub api_key: ApiCredential,
    pub api_base: String,
    pub max_attempts: u32,
}

/// Credentials are excluded from Debug and serialized diagnostics.
#[derive(Clone)]
pub struct DeepSeekConfig {
    pub api_key: ApiCredential,
    pub api_base: String,
    pub max_attempts: u32,
}

/// File sections are required even when explicitly disabled.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LlmBackendsFile {
    pub claude_code: BackendFile<ClaudeCodeConfig>,
    pub antigravity: BackendFile<AntigravityConfig>,
    pub codex_app_server: BackendFile<CodexAppServerConfig>,
    pub gemini: BackendFile<GeminiFile>,
    pub openai: BackendFile<HttpBackendFile>,
    pub openrouter: BackendFile<HttpBackendFile>,
    pub deepseek: BackendFile<HttpBackendFile>,
}

pub(super) struct BackendFile<T>(pub Option<T>);

impl<'de, T: serde::de::DeserializeOwned> Deserialize<'de> for BackendFile<T> {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        use serde::de::Error as _;
        let mut fields = toml::Table::deserialize(deserializer)?;
        match fields.remove("enabled") {
            Some(toml::Value::Boolean(false)) if fields.is_empty() => Ok(Self(None)),
            Some(toml::Value::Boolean(false)) => Err(D::Error::custom(
                "disabled backend must only specify enabled = false",
            )),
            Some(toml::Value::Boolean(true)) => toml::Value::Table(fields)
                .try_into()
                .map(|config| Self(Some(config)))
                .map_err(D::Error::custom),
            _ => Err(D::Error::custom(
                "backend requires explicit boolean enabled",
            )),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HttpBackendFile {
    pub api_key_env: String,
    pub api_base: String,
    pub max_attempts: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GeminiFile {
    pub api_key_env: String,
    pub api_base: String,
    pub max_attempts: u32,
    pub proxy: String,
    pub bind_address: String,
}

pub(super) fn require_backend<'a, T>(config: Option<&'a T>, name: &str) -> Result<&'a T> {
    config.ok_or_else(|| Error::InvalidConfiguration(format!("LLM backend {name} is disabled")))
}

impl LlmBackendsFile {
    pub(super) fn resolve(
        self,
        mut key: impl FnMut(BackendKind, &str) -> Result<ApiCredential>,
    ) -> Result<LlmBackendsConfig> {
        let i = self;
        Ok(LlmBackendsConfig {
            claude_code: i.claude_code.0,
            antigravity: i.antigravity.0,
            codex_app_server: i.codex_app_server.0,
            gemini: i
                .gemini
                .0
                .map(|config| -> Result<GeminiConfig> {
                    Ok(GeminiConfig {
                        api_key: key(BackendKind::Gemini, &config.api_key_env)?,
                        api_base: config.api_base,
                        max_attempts: config.max_attempts,
                        proxy: if config.proxy == "none" {
                            None
                        } else {
                            Some(config.proxy)
                        },
                        bind_address: if config.bind_address == "none" {
                            None
                        } else {
                            Some(config.bind_address.parse().map_err(|_| {
                                Error::InvalidConfiguration("invalid IP address".into())
                                    .at_field("llm_backends.gemini.bind_address")
                            })?)
                        },
                    })
                })
                .transpose()?,
            openai: i
                .openai
                .0
                .map(|config| -> Result<OpenAiConfig> {
                    Ok(OpenAiConfig {
                        api_key: key(BackendKind::Openai, &config.api_key_env)?,
                        api_base: config.api_base,
                        max_attempts: config.max_attempts,
                    })
                })
                .transpose()?,
            openrouter: i
                .openrouter
                .0
                .map(|config| -> Result<OpenRouterConfig> {
                    Ok(OpenRouterConfig {
                        api_key: key(BackendKind::Openrouter, &config.api_key_env)?,
                        api_base: config.api_base,
                        max_attempts: config.max_attempts,
                    })
                })
                .transpose()?,
            deepseek: i
                .deepseek
                .0
                .map(|config| -> Result<DeepSeekConfig> {
                    Ok(DeepSeekConfig {
                        api_key: key(BackendKind::Deepseek, &config.api_key_env)?,
                        api_base: config.api_base,
                        max_attempts: config.max_attempts,
                    })
                })
                .transpose()?,
        })
    }
}

//! Independent connection settings for each LLM backend.
use super::{ApiCredential, BackendKind, Error, Result};
use nekos_inference::{ContextLimitPolicy, backends::http::NetworkSettings};
use serde::Deserialize;
use std::collections::BTreeMap;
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

impl LlmBackendsConfig {
    pub(super) fn context_policy(
        &self,
        backend: BackendKind,
        model: &str,
    ) -> Result<ContextLimitPolicy> {
        let table = backend.backends_table_key();
        let (warn_ratio, error_ratio, windows) = match backend {
            BackendKind::ClaudeCode => {
                let c = require_backend(self.claude_code.as_ref(), backend.wire_id())?;
                (
                    c.context_warn_ratio,
                    c.context_error_ratio,
                    &c.model_context_windows,
                )
            }
            BackendKind::Antigravity => {
                let c = require_backend(self.antigravity.as_ref(), backend.wire_id())?;
                (
                    c.context_warn_ratio,
                    c.context_error_ratio,
                    &c.model_context_windows,
                )
            }
            BackendKind::CodexAppServer => {
                let c = require_backend(self.codex_app_server.as_ref(), backend.wire_id())?;
                (
                    c.context_warn_ratio,
                    c.context_error_ratio,
                    &c.model_context_windows,
                )
            }
            BackendKind::Gemini => {
                let c = require_backend(self.gemini.as_ref(), backend.wire_id())?;
                (
                    c.context_warn_ratio,
                    c.context_error_ratio,
                    &c.model_context_windows,
                )
            }
            BackendKind::OpenAi => {
                let c = require_backend(self.openai.as_ref(), backend.wire_id())?;
                (
                    c.context_warn_ratio,
                    c.context_error_ratio,
                    &c.model_context_windows,
                )
            }
            BackendKind::OpenRouter => {
                let c = require_backend(self.openrouter.as_ref(), backend.wire_id())?;
                (
                    c.context_warn_ratio,
                    c.context_error_ratio,
                    &c.model_context_windows,
                )
            }
            BackendKind::DeepSeek => {
                let c = require_backend(self.deepseek.as_ref(), backend.wire_id())?;
                (
                    c.context_warn_ratio,
                    c.context_error_ratio,
                    &c.model_context_windows,
                )
            }
        };

        let Some(&window) = windows.get(model) else {
            return Err(Error::InvalidConfiguration(format!(
                "model {model:?} is missing an explicit context window in llm_backends.{table}.model_context_windows"
            ))
            .at_field(format!("llm_backends.{table}.model_context_windows")));
        };
        ContextLimitPolicy::new(window, warn_ratio, error_ratio).map_err(|err| {
            Error::InvalidConfiguration(err.to_string())
                .at_field(format!("llm_backends.{table}.model_context_windows"))
        })
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaudeCodeConfig {
    pub environment: nekos_inference::backends::environment::CliEnvironment,
    pub bin: String,
    pub turn_timeout_seconds: u64,
    pub context_warn_ratio: f64,
    pub context_error_ratio: f64,
    pub model_context_windows: BTreeMap<String, u64>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AntigravityConfig {
    pub environment: nekos_inference::backends::environment::CliEnvironment,
    pub bin: String,
    pub init_timeout_seconds: u64,
    pub turn_timeout_seconds: u64,
    pub context_warn_ratio: f64,
    pub context_error_ratio: f64,
    pub model_context_windows: BTreeMap<String, u64>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodexAppServerConfig {
    pub environment: nekos_inference::backends::environment::CliEnvironment,
    pub bin: String,
    pub cache_read_ratio: f64,
    pub turn_timeout_seconds: u64,
    pub context_warn_ratio: f64,
    pub context_error_ratio: f64,
    pub model_context_windows: BTreeMap<String, u64>,
}

/// Credentials are excluded from Debug and serialized diagnostics.
#[derive(Clone)]
pub struct GeminiConfig {
    pub network: NetworkSettings,
    pub api_key: ApiCredential,
    pub api_base: String,
    pub max_attempts: u32,
    pub bind_address: Option<IpAddr>,
    pub context_warn_ratio: f64,
    pub context_error_ratio: f64,
    pub model_context_windows: BTreeMap<String, u64>,
}

/// Credentials are excluded from Debug and serialized diagnostics.
#[derive(Clone)]
pub struct StandardHttpConfig {
    pub network: NetworkSettings,
    pub api_key: ApiCredential,
    pub api_base: String,
    pub max_attempts: u32,
    pub context_warn_ratio: f64,
    pub context_error_ratio: f64,
    pub model_context_windows: BTreeMap<String, u64>,
}

pub type OpenAiConfig = StandardHttpConfig;
pub type OpenRouterConfig = StandardHttpConfig;
pub type DeepSeekConfig = StandardHttpConfig;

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
    pub proxy: String,
    pub api_key_env: String,
    pub api_base: String,
    pub max_attempts: u32,
    pub context_warn_ratio: f64,
    pub context_error_ratio: f64,
    pub model_context_windows: BTreeMap<String, u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GeminiFile {
    pub api_key_env: String,
    pub api_base: String,
    pub max_attempts: u32,
    pub proxy: String,
    pub bind_address: String,
    pub context_warn_ratio: f64,
    pub context_error_ratio: f64,
    pub model_context_windows: BTreeMap<String, u64>,
}

pub(super) fn require_backend<'a, T>(config: Option<&'a T>, name: &str) -> Result<&'a T> {
    config.ok_or_else(|| Error::InvalidConfiguration(format!("LLM backend {name} is disabled")))
}

fn check_non_blank(field: &str, value: &str) -> Result<()> {
    if value.trim().is_empty() {
        Err(Error::InvalidConfiguration("value must not be blank".into()).at_field(field))
    } else {
        Ok(())
    }
}

fn check_positive_seconds(field: &str, value: u64) -> Result<()> {
    if value == 0 {
        Err(Error::InvalidConfiguration("timeout must be at least 1 second".into()).at_field(field))
    } else {
        Ok(())
    }
}

fn check_context_settings(
    table: &str,
    warn_ratio: f64,
    error_ratio: f64,
    windows: &BTreeMap<String, u64>,
) -> Result<()> {
    if !warn_ratio.is_finite() || warn_ratio <= 0.0 || warn_ratio >= 1.0 {
        return Err(Error::InvalidConfiguration(
            "context_warn_ratio must be finite and within (0.0, 1.0)".into(),
        )
        .at_field(format!("llm_backends.{table}.context_warn_ratio")));
    }
    if !error_ratio.is_finite() || error_ratio <= warn_ratio || error_ratio > 1.0 {
        return Err(Error::InvalidConfiguration(
            "context_error_ratio must be finite and satisfy context_warn_ratio < context_error_ratio <= 1.0"
                .into(),
        )
        .at_field(format!("llm_backends.{table}.context_error_ratio")));
    }
    if windows.is_empty() {
        return Err(Error::InvalidConfiguration(
            "model_context_windows must declare at least one model".into(),
        )
        .at_field(format!("llm_backends.{table}.model_context_windows")));
    }
    for (model, &window) in windows {
        if model.trim().is_empty() {
            return Err(Error::InvalidConfiguration(
                "model_context_windows keys must not be blank".into(),
            )
            .at_field(format!("llm_backends.{table}.model_context_windows")));
        }
        ContextLimitPolicy::new(window, warn_ratio, error_ratio).map_err(|err| {
            Error::InvalidConfiguration(format!("model {model:?}: {err}"))
                .at_field(format!("llm_backends.{table}.model_context_windows"))
        })?;
    }
    Ok(())
}

fn check_http(backend: BackendKind, api_base: &str, max_attempts: u32) -> Result<()> {
    let table = backend.backends_table_key();
    check_non_blank(&format!("llm_backends.{table}.api_base"), api_base)?;
    if max_attempts == 0 {
        return Err(
            Error::InvalidConfiguration("max_attempts must be at least 1".into())
                .at_field(format!("llm_backends.{table}.max_attempts")),
        );
    }
    Ok(())
}

fn resolve_gemini(
    config: GeminiFile,
    key: &mut impl FnMut(BackendKind, &str) -> Result<ApiCredential>,
) -> Result<GeminiConfig> {
    check_http(BackendKind::Gemini, &config.api_base, config.max_attempts)?;
    check_context_settings(
        BackendKind::Gemini.backends_table_key(),
        config.context_warn_ratio,
        config.context_error_ratio,
        &config.model_context_windows,
    )?;
    let network =
        resolve_network(&config.proxy).map_err(|e| e.at_field("llm_backends.gemini.network"))?;
    let bind_address = if config.bind_address == "none" {
        None
    } else {
        Some(config.bind_address.parse().map_err(|_| {
            Error::InvalidConfiguration("invalid IP address".into())
                .at_field("llm_backends.gemini.bind_address")
        })?)
    };
    Ok(GeminiConfig {
        api_key: key(BackendKind::Gemini, &config.api_key_env)?,
        api_base: config.api_base,
        max_attempts: config.max_attempts,
        network,
        bind_address,
        context_warn_ratio: config.context_warn_ratio,
        context_error_ratio: config.context_error_ratio,
        model_context_windows: config.model_context_windows,
    })
}

fn resolve_standard_http(
    backend: BackendKind,
    config: HttpBackendFile,
    key: &mut impl FnMut(BackendKind, &str) -> Result<ApiCredential>,
) -> Result<StandardHttpConfig> {
    let table = backend.backends_table_key();
    check_http(backend, &config.api_base, config.max_attempts)?;
    check_context_settings(
        table,
        config.context_warn_ratio,
        config.context_error_ratio,
        &config.model_context_windows,
    )?;
    Ok(StandardHttpConfig {
        network: resolve_network(&config.proxy)
            .map_err(|e| e.at_field(format!("llm_backends.{table}.network")))?,
        api_key: key(backend, &config.api_key_env)?,
        api_base: config.api_base,
        max_attempts: config.max_attempts,
        context_warn_ratio: config.context_warn_ratio,
        context_error_ratio: config.context_error_ratio,
        model_context_windows: config.model_context_windows,
    })
}

impl LlmBackendsFile {
    pub(super) fn resolve(
        mut self,
        base: &std::path::Path,
        mut key: impl FnMut(BackendKind, &str) -> Result<ApiCredential>,
    ) -> Result<LlmBackendsConfig> {
        for (backend, environment) in [
            self.claude_code
                .0
                .as_mut()
                .map(|c| ("claude-code", &mut c.environment)),
            self.antigravity
                .0
                .as_mut()
                .map(|c| ("antigravity", &mut c.environment)),
            self.codex_app_server
                .0
                .as_mut()
                .map(|c| ("codex-app-server", &mut c.environment)),
        ]
        .into_iter()
        .flatten()
        {
            environment.resolve(base, backend)?;
        }
        let environments: Vec<_> = [
            self.claude_code.0.as_ref().map(|c| &c.environment),
            self.antigravity.0.as_ref().map(|c| &c.environment),
            self.codex_app_server.0.as_ref().map(|c| &c.environment),
        ]
        .into_iter()
        .flatten()
        .collect();
        for (index, environment) in environments.iter().enumerate() {
            for other in &environments[..index] {
                if nekos_inference::backends::environment::paths_overlap(
                    &environment.profile_dir,
                    &other.profile_dir,
                )? {
                    return Err(Error::InvalidConfiguration(
                        "CLI backend profiles overlap".into(),
                    ));
                }
            }
        }
        if let Some(config) = &self.claude_code.0 {
            check_non_blank("llm_backends.claude_code.bin", &config.bin)?;
            check_positive_seconds(
                "llm_backends.claude_code.turn_timeout_seconds",
                config.turn_timeout_seconds,
            )?;
            check_context_settings(
                "claude_code",
                config.context_warn_ratio,
                config.context_error_ratio,
                &config.model_context_windows,
            )?;
        }
        if let Some(config) = &self.antigravity.0 {
            check_non_blank("llm_backends.antigravity.bin", &config.bin)?;
            check_positive_seconds(
                "llm_backends.antigravity.init_timeout_seconds",
                config.init_timeout_seconds,
            )?;
            check_positive_seconds(
                "llm_backends.antigravity.turn_timeout_seconds",
                config.turn_timeout_seconds,
            )?;
            check_context_settings(
                "antigravity",
                config.context_warn_ratio,
                config.context_error_ratio,
                &config.model_context_windows,
            )?;
        }
        if let Some(config) = &self.codex_app_server.0 {
            check_non_blank("llm_backends.codex_app_server.bin", &config.bin)?;
            check_positive_seconds(
                "llm_backends.codex_app_server.turn_timeout_seconds",
                config.turn_timeout_seconds,
            )?;
            if !config.cache_read_ratio.is_finite()
                || !(0.0..=1.0).contains(&config.cache_read_ratio)
            {
                return Err(Error::InvalidConfiguration(
                    "cache_read_ratio must be within 0.0..=1.0".into(),
                )
                .at_field("llm_backends.codex_app_server.cache_read_ratio"));
            }
            check_context_settings(
                "codex_app_server",
                config.context_warn_ratio,
                config.context_error_ratio,
                &config.model_context_windows,
            )?;
        }
        Ok(LlmBackendsConfig {
            claude_code: self.claude_code.0,
            antigravity: self.antigravity.0,
            codex_app_server: self.codex_app_server.0,
            gemini: self
                .gemini
                .0
                .map(|config| resolve_gemini(config, &mut key))
                .transpose()?,
            openai: self
                .openai
                .0
                .map(|config| resolve_standard_http(BackendKind::OpenAi, config, &mut key))
                .transpose()?,
            openrouter: self
                .openrouter
                .0
                .map(|config| resolve_standard_http(BackendKind::OpenRouter, config, &mut key))
                .transpose()?,
            deepseek: self
                .deepseek
                .0
                .map(|config| resolve_standard_http(BackendKind::DeepSeek, config, &mut key))
                .transpose()?,
        })
    }
}

fn resolve_network(proxy: &str) -> Result<NetworkSettings> {
    Ok(NetworkSettings::new((proxy != "none").then_some(proxy))?)
}

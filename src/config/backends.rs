//! Independent connection settings for each LLM backend.
use super::{ApiCredential, BackendKind, Error, Result};
use crate::inference::backends::http::NetworkSettings;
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
    pub environment: crate::inference::backends::environment::CliEnvironment,
    pub bin: String,
    pub rotation_input_limit: u64,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AntigravityConfig {
    pub environment: crate::inference::backends::environment::CliEnvironment,
    pub bin: String,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodexAppServerConfig {
    pub environment: crate::inference::backends::environment::CliEnvironment,
    pub bin: String,
    pub cache_read_ratio: f64,
}

/// Credentials are excluded from Debug and serialized diagnostics.
#[derive(Clone)]
pub struct GeminiConfig {
    pub network: NetworkSettings,
    pub api_key: ApiCredential,
    pub api_base: String,
    pub max_attempts: u32,
    pub bind_address: Option<IpAddr>,
}

/// Credentials are excluded from Debug and serialized diagnostics.
#[derive(Clone)]
pub struct OpenAiConfig {
    pub network: NetworkSettings,
    pub api_key: ApiCredential,
    pub api_base: String,
    pub max_attempts: u32,
}

/// Credentials are excluded from Debug and serialized diagnostics.
#[derive(Clone)]
pub struct OpenRouterConfig {
    pub network: NetworkSettings,
    pub api_key: ApiCredential,
    pub api_base: String,
    pub max_attempts: u32,
}

/// Credentials are excluded from Debug and serialized diagnostics.
#[derive(Clone)]
pub struct DeepSeekConfig {
    pub network: NetworkSettings,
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
    pub tls: TlsFile,
    pub proxy: String,
    pub api_key_env: String,
    pub api_base: String,
    pub max_attempts: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GeminiFile {
    pub tls: TlsFile,
    pub api_key_env: String,
    pub api_base: String,
    pub max_attempts: u32,
    pub proxy: String,
    pub bind_address: String,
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
    base: &std::path::Path,
    key: &mut impl FnMut(BackendKind, &str) -> Result<ApiCredential>,
) -> Result<GeminiConfig> {
    check_http(BackendKind::Gemini, &config.api_base, config.max_attempts)?;
    let network = resolve_network(&config.proxy, config.tls, base)
        .map_err(|e| e.at_field("llm_backends.gemini.network"))?;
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
    })
}

impl LlmBackendsFile {
    pub(super) fn resolve(
        mut self,
        base: &std::path::Path,
        mut key: impl FnMut(BackendKind, &str) -> Result<ApiCredential>,
    ) -> Result<LlmBackendsConfig> {
        for environment in [
            self.claude_code.0.as_mut().map(|c| &mut c.environment),
            self.antigravity.0.as_mut().map(|c| &mut c.environment),
            self.codex_app_server.0.as_mut().map(|c| &mut c.environment),
        ]
        .into_iter()
        .flatten()
        {
            environment.resolve(base)?;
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
                if environment.profile_dir.starts_with(&other.profile_dir)
                    || other.profile_dir.starts_with(&environment.profile_dir)
                {
                    return Err(Error::InvalidConfiguration(
                        "CLI backend profiles overlap".into(),
                    ));
                }
            }
        }
        if let Some(config) = &self.claude_code.0 {
            check_non_blank("llm_backends.claude_code.bin", &config.bin)?;
        }
        if let Some(config) = &self.antigravity.0 {
            check_non_blank("llm_backends.antigravity.bin", &config.bin)?;
        }
        if let Some(config) = &self.codex_app_server.0 {
            check_non_blank("llm_backends.codex_app_server.bin", &config.bin)?;
            if !config.cache_read_ratio.is_finite()
                || !(0.0..=1.0).contains(&config.cache_read_ratio)
            {
                return Err(Error::InvalidConfiguration(
                    "cache_read_ratio must be within 0.0..=1.0".into(),
                )
                .at_field("llm_backends.codex_app_server.cache_read_ratio"));
            }
        }
        Ok(LlmBackendsConfig {
            claude_code: self.claude_code.0,
            antigravity: self.antigravity.0,
            codex_app_server: self.codex_app_server.0,
            gemini: self
                .gemini
                .0
                .map(|config| resolve_gemini(config, base, &mut key))
                .transpose()?,
            openai: self
                .openai
                .0
                .map(|config| -> Result<OpenAiConfig> {
                    check_http(BackendKind::OpenAi, &config.api_base, config.max_attempts)?;
                    Ok(OpenAiConfig {
                        network: resolve_network(&config.proxy, config.tls, base)
                            .map_err(|e| e.at_field("llm_backends.openai.network"))?,
                        api_key: key(BackendKind::OpenAi, &config.api_key_env)?,
                        api_base: config.api_base,
                        max_attempts: config.max_attempts,
                    })
                })
                .transpose()?,
            openrouter: self
                .openrouter
                .0
                .map(|config| -> Result<OpenRouterConfig> {
                    check_http(
                        BackendKind::OpenRouter,
                        &config.api_base,
                        config.max_attempts,
                    )?;
                    Ok(OpenRouterConfig {
                        network: resolve_network(&config.proxy, config.tls, base)
                            .map_err(|e| e.at_field("llm_backends.openrouter.network"))?,
                        api_key: key(BackendKind::OpenRouter, &config.api_key_env)?,
                        api_base: config.api_base,
                        max_attempts: config.max_attempts,
                    })
                })
                .transpose()?,
            deepseek: self
                .deepseek
                .0
                .map(|config| -> Result<DeepSeekConfig> {
                    check_http(BackendKind::DeepSeek, &config.api_base, config.max_attempts)?;
                    Ok(DeepSeekConfig {
                        network: resolve_network(&config.proxy, config.tls, base)
                            .map_err(|e| e.at_field("llm_backends.deepseek.network"))?,
                        api_key: key(BackendKind::DeepSeek, &config.api_key_env)?,
                        api_base: config.api_base,
                        max_attempts: config.max_attempts,
                    })
                })
                .transpose()?,
        })
    }
}

#[derive(Deserialize)]
#[serde(tag = "mode", rename_all = "kebab-case", deny_unknown_fields)]
pub(super) enum TlsFile {
    Builtin,
    BuiltinAndFile { path: std::path::PathBuf },
}
fn resolve_network(proxy: &str, tls: TlsFile, base: &std::path::Path) -> Result<NetworkSettings> {
    let ca = match tls {
        TlsFile::Builtin => None,
        TlsFile::BuiltinAndFile { path } => {
            if path.as_os_str().is_empty() {
                return Err(Error::InvalidConfiguration(
                    "CA path must not be empty".into(),
                ));
            }
            Some(base.join(path))
        }
    };
    Ok(NetworkSettings::new(
        (proxy != "none").then_some(proxy),
        ca.as_deref(),
    )?)
}

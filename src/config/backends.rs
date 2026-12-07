//! Independent connection settings for each LLM backend.
use super::{BackendKind, Error, Result};
use nekos_contracts::state::Unchecked;
use nekos_inference::ContextLimitPolicy;
use nekos_inference::backends::antigravity::{AntigravityPoolConfig, CheckedAntigravityPoolConfig};
use nekos_inference::backends::environment::{CheckedCliEnvironment, CliEnvironment};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::Duration;

mod backends_state {
    pub trait Sealed {}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackendsChecked {
    _private: (),
}

/// Sealed state mapping for [`LlmBackendsConfig`].
pub trait BackendsState: backends_state::Sealed {
    type Data: Clone;
}

impl backends_state::Sealed for Unchecked {}
impl backends_state::Sealed for BackendsChecked {}

impl BackendsState for Unchecked {
    type Data = LlmBackendsConfigData;
}

impl BackendsState for BackendsChecked {
    type Data = CheckedBackendsView;
}

#[derive(Clone)]
pub struct LlmBackendsConfigData {
    pub claude_code: Option<ClaudeCodeConfig>,
    pub antigravity: Option<AntigravityConfig>,
    pub codex_app_server: Option<CodexAppServerConfig>,
}

/// Immutable read-only view over validated backend settings.
#[non_exhaustive]
#[derive(Clone)]
pub struct CheckedBackendsView {
    pub claude_code: Option<CheckedClaudeCodeConfig>,
    pub antigravity: Option<CheckedAntigravityConfig>,
    pub codex_app_server: Option<CheckedCodexAppServerConfig>,
}

/// Backend settings with typestate tracking environment isolation, timeout, and context-window validation.
///
/// ```compile_fail
/// use nekos::config::{ClientConfig, LlmBackendsConfig, prepare_client};
/// fn prepare_unchecked(client: ClientConfig, raw: &LlmBackendsConfig) {
///     let _ = prepare_client(client, raw);
/// }
/// ```
///
/// ```compile_fail
/// use nekos::config::CheckedLlmBackendsConfig;
/// fn mutate_checked(mut backends: CheckedLlmBackendsConfig) {
///     backends.codex_app_server = None;
/// }
/// ```
///
/// ```compile_fail
/// use nekos::config::CheckedLlmBackendsConfig;
/// fn decode_checked(source: &str) {
///     let _: CheckedLlmBackendsConfig = serde_json::from_str(source).unwrap();
/// }
/// ```
#[derive(Clone)]
pub struct LlmBackendsConfig<State: BackendsState = Unchecked> {
    data: State::Data,
    _state: State,
}

pub type CheckedLlmBackendsConfig = LlmBackendsConfig<BackendsChecked>;

impl LlmBackendsConfig {
    pub fn new(data: LlmBackendsConfigData) -> Self {
        Self {
            data,
            _state: Unchecked,
        }
    }

    pub fn cache_strategy(backend: BackendKind) -> nekos_contracts::backend::CacheStrategyKind {
        backend.cache_strategy()
    }

    pub fn resolve(self, base: &std::path::Path) -> Result<CheckedLlmBackendsConfig> {
        let claude_code = self
            .data
            .claude_code
            .map(|config| check_claude_code(config, base))
            .transpose()?;
        let antigravity = self
            .data
            .antigravity
            .map(|config| check_antigravity(config, base))
            .transpose()?;
        let codex_app_server = self
            .data
            .codex_app_server
            .map(|config| check_codex_app_server(config, base))
            .transpose()?;

        let environments: Vec<&CheckedCliEnvironment> = [
            claude_code.as_ref().map(CheckedClaudeCodeConfig::environment),
            antigravity.as_ref().map(CheckedAntigravityConfig::environment),
            codex_app_server
                .as_ref()
                .map(CheckedCodexAppServerConfig::environment),
        ]
        .into_iter()
        .flatten()
        .collect();
        for (index, environment) in environments.iter().enumerate() {
            for other in &environments[..index] {
                if nekos_inference::backends::environment::paths_overlap(
                    environment.profile_dir(),
                    other.profile_dir(),
                )? {
                    return Err(Error::InvalidConfiguration(
                        "CLI backend profiles overlap".into(),
                    ));
                }
                if nekos_inference::backends::environment::paths_overlap(
                    environment.work_dir(),
                    other.profile_dir(),
                )? || nekos_inference::backends::environment::paths_overlap(
                    environment.profile_dir(),
                    other.work_dir(),
                )? {
                    return Err(Error::InvalidConfiguration(
                        "CLI backend work_dir and profile_dir must not overlap".into(),
                    ));
                }
            }
        }
        Ok(LlmBackendsConfig {
            data: CheckedBackendsView {
                claude_code,
                antigravity,
                codex_app_server,
            },
            _state: BackendsChecked { _private: () },
        })
    }
}

impl std::ops::Deref for LlmBackendsConfig<Unchecked> {
    type Target = LlmBackendsConfigData;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl std::ops::DerefMut for LlmBackendsConfig<Unchecked> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.data
    }
}

impl std::ops::Deref for LlmBackendsConfig<BackendsChecked> {
    type Target = CheckedBackendsView;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl LlmBackendsConfig<BackendsChecked> {
    pub fn claude_code(&self) -> Option<&CheckedClaudeCodeConfig> {
        self.data.claude_code.as_ref()
    }

    pub fn antigravity(&self) -> Option<&CheckedAntigravityConfig> {
        self.data.antigravity.as_ref()
    }

    pub fn codex_app_server(&self) -> Option<&CheckedCodexAppServerConfig> {
        self.data.codex_app_server.as_ref()
    }

    pub fn into_unchecked(self) -> LlmBackendsConfig<Unchecked> {
        LlmBackendsConfig::new(LlmBackendsConfigData {
            claude_code: self
                .data
                .claude_code
                .map(CheckedClaudeCodeConfig::into_unchecked),
            antigravity: self
                .data
                .antigravity
                .map(CheckedAntigravityConfig::into_unchecked),
            codex_app_server: self
                .data
                .codex_app_server
                .map(CheckedCodexAppServerConfig::into_unchecked),
        })
    }

    pub fn context_policy(
        &self,
        backend: BackendKind,
        model: &str,
    ) -> Result<ContextLimitPolicy> {
        let table = backend.backends_table_key();
        let (warn_ratio, error_ratio, windows) = match backend {
            BackendKind::ClaudeCode => {
                let c = require_backend(self.claude_code(), backend.wire_id())?;
                (
                    c.context_warn_ratio(),
                    c.context_error_ratio(),
                    c.model_context_windows(),
                )
            }
            BackendKind::Antigravity => {
                let c = require_backend(self.antigravity(), backend.wire_id())?;
                (
                    c.context_warn_ratio(),
                    c.context_error_ratio(),
                    c.model_context_windows(),
                )
            }
            BackendKind::CodexAppServer => {
                let c = require_backend(self.codex_app_server(), backend.wire_id())?;
                (
                    c.context_warn_ratio(),
                    c.context_error_ratio(),
                    c.model_context_windows(),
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

#[derive(Clone)]
pub struct ClaudeCodeConfig {
    pub environment: CliEnvironment,
    pub bin: String,
    pub turn_timeout_seconds: u64,
    pub context_warn_ratio: f64,
    pub context_error_ratio: f64,
    pub model_context_windows: BTreeMap<String, u64>,
}

#[derive(Clone)]
pub struct CheckedClaudeCodeConfig {
    environment: CheckedCliEnvironment,
    bin: String,
    turn_timeout_seconds: u64,
    context_warn_ratio: f64,
    context_error_ratio: f64,
    model_context_windows: BTreeMap<String, u64>,
    _state: BackendsChecked,
}

impl CheckedClaudeCodeConfig {
    pub fn environment(&self) -> &CheckedCliEnvironment {
        &self.environment
    }
    pub fn bin(&self) -> &str {
        &self.bin
    }
    pub fn turn_timeout_seconds(&self) -> u64 {
        self.turn_timeout_seconds
    }
    pub fn turn_timeout(&self) -> Duration {
        Duration::from_secs(self.turn_timeout_seconds)
    }
    pub fn context_warn_ratio(&self) -> f64 {
        self.context_warn_ratio
    }
    pub fn context_error_ratio(&self) -> f64 {
        self.context_error_ratio
    }
    pub fn model_context_windows(&self) -> &BTreeMap<String, u64> {
        &self.model_context_windows
    }
    pub fn into_unchecked(self) -> ClaudeCodeConfig {
        ClaudeCodeConfig {
            environment: self.environment.into_unchecked(),
            bin: self.bin,
            turn_timeout_seconds: self.turn_timeout_seconds,
            context_warn_ratio: self.context_warn_ratio,
            context_error_ratio: self.context_error_ratio,
            model_context_windows: self.model_context_windows,
        }
    }
}

#[derive(Clone)]
pub struct AntigravityConfig {
    pub environment: CliEnvironment,
    pub bin: String,
    pub idle_evict_seconds: u64,
    pub init_timeout_seconds: u64,
    pub turn_timeout_seconds: u64,
    pub context_warn_ratio: f64,
    pub context_error_ratio: f64,
    pub model_context_windows: BTreeMap<String, u64>,
}

#[derive(Clone)]
pub struct CheckedAntigravityConfig {
    environment: CheckedCliEnvironment,
    bin: String,
    pool_config: CheckedAntigravityPoolConfig,
    turn_timeout_seconds: u64,
    context_warn_ratio: f64,
    context_error_ratio: f64,
    model_context_windows: BTreeMap<String, u64>,
    _state: BackendsChecked,
}

impl CheckedAntigravityConfig {
    pub fn environment(&self) -> &CheckedCliEnvironment {
        &self.environment
    }
    pub fn bin(&self) -> &str {
        &self.bin
    }
    pub fn pool_config(&self) -> CheckedAntigravityPoolConfig {
        self.pool_config
    }
    pub fn idle_evict_seconds(&self) -> u64 {
        self.pool_config.idle_evict().as_secs()
    }
    pub fn init_timeout_seconds(&self) -> u64 {
        self.pool_config.init_timeout().as_secs()
    }
    pub fn turn_timeout_seconds(&self) -> u64 {
        self.turn_timeout_seconds
    }
    pub fn turn_timeout(&self) -> Duration {
        Duration::from_secs(self.turn_timeout_seconds)
    }
    pub fn context_warn_ratio(&self) -> f64 {
        self.context_warn_ratio
    }
    pub fn context_error_ratio(&self) -> f64 {
        self.context_error_ratio
    }
    pub fn model_context_windows(&self) -> &BTreeMap<String, u64> {
        &self.model_context_windows
    }
    pub fn into_unchecked(self) -> AntigravityConfig {
        AntigravityConfig {
            environment: self.environment.into_unchecked(),
            bin: self.bin,
            idle_evict_seconds: self.pool_config.idle_evict().as_secs(),
            init_timeout_seconds: self.pool_config.init_timeout().as_secs(),
            turn_timeout_seconds: self.turn_timeout_seconds,
            context_warn_ratio: self.context_warn_ratio,
            context_error_ratio: self.context_error_ratio,
            model_context_windows: self.model_context_windows,
        }
    }
}

#[derive(Clone)]
pub struct CodexAppServerConfig {
    pub environment: CliEnvironment,
    pub bin: String,
    pub turn_timeout_seconds: u64,
    pub context_warn_ratio: f64,
    pub context_error_ratio: f64,
    pub model_context_windows: BTreeMap<String, u64>,
}

#[derive(Clone)]
pub struct CheckedCodexAppServerConfig {
    environment: CheckedCliEnvironment,
    bin: String,
    turn_timeout_seconds: u64,
    context_warn_ratio: f64,
    context_error_ratio: f64,
    model_context_windows: BTreeMap<String, u64>,
    _state: BackendsChecked,
}

impl CheckedCodexAppServerConfig {
    pub fn environment(&self) -> &CheckedCliEnvironment {
        &self.environment
    }
    pub fn bin(&self) -> &str {
        &self.bin
    }
    pub fn turn_timeout_seconds(&self) -> u64 {
        self.turn_timeout_seconds
    }
    pub fn turn_timeout(&self) -> Duration {
        Duration::from_secs(self.turn_timeout_seconds)
    }
    pub fn context_warn_ratio(&self) -> f64 {
        self.context_warn_ratio
    }
    pub fn context_error_ratio(&self) -> f64 {
        self.context_error_ratio
    }
    pub fn model_context_windows(&self) -> &BTreeMap<String, u64> {
        &self.model_context_windows
    }
    pub fn into_unchecked(self) -> CodexAppServerConfig {
        CodexAppServerConfig {
            environment: self.environment.into_unchecked(),
            bin: self.bin,
            turn_timeout_seconds: self.turn_timeout_seconds,
            context_warn_ratio: self.context_warn_ratio,
            context_error_ratio: self.context_error_ratio,
            model_context_windows: self.model_context_windows,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClaudeCodeFile {
    environment: CliEnvironment,
    bin: String,
    turn_timeout_seconds: u64,
    context_warn_ratio: f64,
    context_error_ratio: f64,
    model_context_windows: BTreeMap<String, u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AntigravityFile {
    environment: CliEnvironment,
    bin: String,
    idle_evict_seconds: u64,
    init_timeout_seconds: u64,
    turn_timeout_seconds: u64,
    context_warn_ratio: f64,
    context_error_ratio: f64,
    model_context_windows: BTreeMap<String, u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CodexAppServerFile {
    environment: CliEnvironment,
    bin: String,
    turn_timeout_seconds: u64,
    context_warn_ratio: f64,
    context_error_ratio: f64,
    model_context_windows: BTreeMap<String, u64>,
}

/// File sections are required even when explicitly disabled.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LlmBackendsFile {
    claude_code: BackendFile<ClaudeCodeFile>,
    antigravity: BackendFile<AntigravityFile>,
    codex_app_server: BackendFile<CodexAppServerFile>,
}

struct BackendFile<T>(Option<T>);

impl<'de, T: serde::de::DeserializeOwned> Deserialize<'de> for BackendFile<T> {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        use serde::de::Error as _;
        let mut fields = toml::Table::deserialize(deserializer)?;
        if fields
            .get("environment")
            .and_then(toml::Value::as_table)
            .is_some_and(|env| env.contains_key("execution_path"))
        {
            return Err(D::Error::custom(format!(
                "remove environment.execution_path, add backend binaries to NEKOS startup PATH, and set runtime version to {}",
                super::RUNTIME_CONFIG_VERSION
            )));
        }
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

fn check_claude_code(
    config: ClaudeCodeConfig,
    base: &std::path::Path,
) -> Result<CheckedClaudeCodeConfig> {
    let environment = config.environment.resolve(base, "claude-code")?;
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
    Ok(CheckedClaudeCodeConfig {
        environment,
        bin: config.bin,
        turn_timeout_seconds: config.turn_timeout_seconds,
        context_warn_ratio: config.context_warn_ratio,
        context_error_ratio: config.context_error_ratio,
        model_context_windows: config.model_context_windows,
        _state: BackendsChecked { _private: () },
    })
}

fn check_antigravity(
    config: AntigravityConfig,
    base: &std::path::Path,
) -> Result<CheckedAntigravityConfig> {
    let environment = config.environment.resolve(base, "antigravity")?;
    check_non_blank("llm_backends.antigravity.bin", &config.bin)?;
    check_positive_seconds(
        "llm_backends.antigravity.idle_evict_seconds",
        config.idle_evict_seconds,
    )?;
    check_positive_seconds(
        "llm_backends.antigravity.init_timeout_seconds",
        config.init_timeout_seconds,
    )?;
    check_positive_seconds(
        "llm_backends.antigravity.turn_timeout_seconds",
        config.turn_timeout_seconds,
    )?;
    let pool_config = AntigravityPoolConfig::new(
        Duration::from_secs(config.idle_evict_seconds),
        Duration::from_secs(config.init_timeout_seconds),
    )
    .check()
    .map_err(|err| {
        Error::InvalidConfiguration(err.to_string()).at_field("llm_backends.antigravity")
    })?;
    check_context_settings(
        "antigravity",
        config.context_warn_ratio,
        config.context_error_ratio,
        &config.model_context_windows,
    )?;
    Ok(CheckedAntigravityConfig {
        environment,
        bin: config.bin,
        pool_config,
        turn_timeout_seconds: config.turn_timeout_seconds,
        context_warn_ratio: config.context_warn_ratio,
        context_error_ratio: config.context_error_ratio,
        model_context_windows: config.model_context_windows,
        _state: BackendsChecked { _private: () },
    })
}

fn check_codex_app_server(
    config: CodexAppServerConfig,
    base: &std::path::Path,
) -> Result<CheckedCodexAppServerConfig> {
    let environment = config.environment.resolve(base, "codex-app-server")?;
    check_non_blank("llm_backends.codex_app_server.bin", &config.bin)?;
    check_positive_seconds(
        "llm_backends.codex_app_server.turn_timeout_seconds",
        config.turn_timeout_seconds,
    )?;
    check_context_settings(
        "codex_app_server",
        config.context_warn_ratio,
        config.context_error_ratio,
        &config.model_context_windows,
    )?;
    Ok(CheckedCodexAppServerConfig {
        environment,
        bin: config.bin,
        turn_timeout_seconds: config.turn_timeout_seconds,
        context_warn_ratio: config.context_warn_ratio,
        context_error_ratio: config.context_error_ratio,
        model_context_windows: config.model_context_windows,
        _state: BackendsChecked { _private: () },
    })
}

impl LlmBackendsFile {
    pub(super) fn resolve(self, base: &std::path::Path) -> Result<CheckedLlmBackendsConfig> {
        LlmBackendsConfig::new(LlmBackendsConfigData {
            claude_code: self.claude_code.0.map(|c| ClaudeCodeConfig {
                environment: c.environment,
                bin: c.bin,
                turn_timeout_seconds: c.turn_timeout_seconds,
                context_warn_ratio: c.context_warn_ratio,
                context_error_ratio: c.context_error_ratio,
                model_context_windows: c.model_context_windows,
            }),
            antigravity: self.antigravity.0.map(|c| AntigravityConfig {
                environment: c.environment,
                bin: c.bin,
                idle_evict_seconds: c.idle_evict_seconds,
                init_timeout_seconds: c.init_timeout_seconds,
                turn_timeout_seconds: c.turn_timeout_seconds,
                context_warn_ratio: c.context_warn_ratio,
                context_error_ratio: c.context_error_ratio,
                model_context_windows: c.model_context_windows,
            }),
            codex_app_server: self.codex_app_server.0.map(|c| CodexAppServerConfig {
                environment: c.environment,
                bin: c.bin,
                turn_timeout_seconds: c.turn_timeout_seconds,
                context_warn_ratio: c.context_warn_ratio,
                context_error_ratio: c.context_error_ratio,
                model_context_windows: c.model_context_windows,
            }),
        })
        .resolve(base)
    }
}

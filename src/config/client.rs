use crate::config::Result;
use crate::{
    components::review::client::{AuditFormat, RoleClient},
    inference::{
        Backend, InferenceClient,
        types::{CallOptions, ConfiguredClient, StructuredClient},
    },
    storage::Storage,
};
use std::{net::IpAddr, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BackendConfig {
    ClaudeCode,
    Antigravity,
    CodexAppServer,
    Gemini,
    Openai,
    Openrouter,
    Deepseek,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientPurpose {
    Writer,
    Corrector,
}

/// Credentials are deliberately excluded from Debug and serialized diagnostics.
#[derive(Clone)]
pub struct Infrastructure {
    pub log_filter: String,
    pub claude_bin: String,
    pub claude_rotation_input_limit: u64,
    pub antigravity_bin: String,
    pub codex_bin: String,
    pub codex_cache_read_ratio: f64,
    pub gemini_api_key: String,
    pub gemini_api_base: String,
    pub gemini_proxy: Option<String>,
    pub gemini_bind_address: Option<IpAddr>,
    pub openai_api_key: String,
    pub openai_api_base: String,
    pub openrouter_api_key: String,
    pub openrouter_api_base: String,
    pub deepseek_api_key: String,
    pub deepseek_api_base: String,
    pub max_attempts: u32,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ClientConfig {
    pub backend: BackendConfig,
    pub model: String,
    pub reasoning_effort: String,
    pub thinking_enabled: Option<bool>,
    pub provider: Option<String>,
    pub max_output_tokens: Option<u32>,
}
impl ClientConfig {
    pub fn validate(&self, infra: &Infrastructure) -> Result<()> {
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
        if self.backend == BackendConfig::Gemini && self.reasoning_effort != "none" {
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
                BackendConfig::ClaudeCode
                    | BackendConfig::Antigravity
                    | BackendConfig::CodexAppServer
            )
        {
            return Err(crate::inference::Error::UnsupportedCallOption {
                backend: self.backend.name().into(),
                option: "max_output_tokens".into(),
            }
            .into());
        }
        if self.backend != BackendConfig::Openrouter && self.provider.is_some() {
            return Err(crate::config::Error::InvalidConfiguration(
                "provider is only supported for OpenRouter".into(),
            ));
        }

        if self.thinking_enabled == Some(false)
            && matches!(
                self.backend,
                BackendConfig::ClaudeCode
                    | BackendConfig::Antigravity
                    | BackendConfig::CodexAppServer
            )
        {
            return Err(crate::inference::Error::UnsupportedCallOption {
                backend: self.backend.name().into(),
                option: "thinking_enabled=false".into(),
            }
            .into());
        }
        match self.backend {
            BackendConfig::Gemini => require("GEMINI_API_KEY", &infra.gemini_api_key)?,
            BackendConfig::Openai => require("OPENAI_API_KEY", &infra.openai_api_key)?,
            BackendConfig::Deepseek => require("DEEPSEEK_API_KEY", &infra.deepseek_api_key)?,
            BackendConfig::Openrouter => {
                require("OPENROUTER_API_KEY", &infra.openrouter_api_key)?;
                require(
                    "OpenRouter provider",
                    self.provider.as_deref().unwrap_or(""),
                )?;
            }
            _ => {}
        }
        Ok(())
    }
    fn backend(&self, i: &Infrastructure) -> Result<Arc<dyn Backend>> {
        use crate::inference::backends::{
            antigravity::AntigravityTransport,
            claude_code::ClaudeTransport,
            codex_app_server::CodexTransport,
            http::{GeminiClient, OpenAiClient, OpenRouterClient},
        };
        self.validate(i)?;
        Ok(match self.backend {
            BackendConfig::ClaudeCode => Arc::new(ClaudeTransport::new(
                i.claude_bin.clone(),
                self.model.clone(),
                self.reasoning_effort.clone(),
                i.claude_rotation_input_limit,
            )?),
            BackendConfig::Antigravity => Arc::new(AntigravityTransport::new(
                i.antigravity_bin.clone(),
                self.model.clone(),
                self.reasoning_effort.clone(),
            )?),
            BackendConfig::CodexAppServer => Arc::new(
                CodexTransport::new(
                    i.codex_bin.clone(),
                    self.model.clone(),
                    self.reasoning_effort.clone(),
                )?
                .with_cache_read_ratio(i.codex_cache_read_ratio)?,
            ),
            BackendConfig::Gemini => Arc::new(GeminiClient::new_with_network(
                i.gemini_api_key.clone(),
                &i.gemini_api_base,
                &self.model,
                i.max_attempts,
                i.gemini_proxy.as_deref(),
                i.gemini_bind_address,
            )?),
            BackendConfig::Openai => Arc::new(OpenAiClient::new(
                i.openai_api_key.clone(),
                &i.openai_api_base,
                self.model.clone(),
                i.max_attempts,
                self.reasoning_effort.clone(),
            )?),
            BackendConfig::Deepseek => Arc::new(
                OpenAiClient::new(
                    i.deepseek_api_key.clone(),
                    &i.deepseek_api_base,
                    self.model.clone(),
                    i.max_attempts,
                    self.reasoning_effort.clone(),
                )?
                .with_deepseek()?,
            ),
            BackendConfig::Openrouter => Arc::new(OpenRouterClient::new(
                i.openrouter_api_key.clone(),
                &i.openrouter_api_base,
                self.model.clone(),
                self.provider.clone().ok_or_else(|| {
                    crate::config::Error::InvalidConfiguration(
                        "OpenRouter provider must be set".into(),
                    )
                })?,
                self.reasoning_effort.clone(),
                i.max_attempts,
            )?),
        })
    }
    pub fn build_role(
        &self,
        infra: &Infrastructure,
        storage: &Storage,
        purpose: ClientPurpose,
    ) -> Result<RoleClient> {
        let client = InferenceClient::new(self.backend(infra)?, Some(storage.clone()));
        let format = if purpose == ClientPurpose::Corrector && self.backend == BackendConfig::Openai
        {
            AuditFormat::Outcome
        } else {
            AuditFormat::Review
        };
        let role = RoleClient::new(client, format).with_call_options(CallOptions {
            thinking_enabled: self.thinking_enabled,
            max_output_tokens: self.max_output_tokens,
            ..Default::default()
        });
        Ok(if let Some(limit) = self.max_output_tokens {
            role.with_writer_max_output_tokens(limit)
        } else {
            role
        })
    }
    pub fn build_structured(
        &self,
        infra: &Infrastructure,
        storage: Option<&Storage>,
    ) -> Result<Arc<dyn StructuredClient>> {
        let backend = self.backend(infra)?;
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
impl BackendConfig {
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
    backend: BackendConfig,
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
        Ok(Self {
            backend: r.backend,
            model: r.model,
            reasoning_effort: r.reasoning_effort,
            thinking_enabled: match r.thinking {
                Thinking::Backend => None,
                Thinking::Enabled => Some(true),
                Thinking::Disabled => Some(false),
            },
            provider: if r.provider.is_empty() {
                None
            } else {
                Some(r.provider)
            },
            max_output_tokens: if r.max_output_tokens == 0 {
                None
            } else {
                Some(r.max_output_tokens)
            },
        })
    }
}

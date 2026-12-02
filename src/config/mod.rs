//! Explicit startup configuration, independent of CLI parsing.
mod backends;
mod client;
mod load;
pub use backends::{
    AntigravityConfig, ClaudeCodeConfig, CodexAppServerConfig, LlmBackendsConfig,
};
pub use client::{
    BackendKind, BackendSettings, CliSettings, CliThinking, ClientConfig, PreparedBinding,
    PreparedClient, prepare_client,
};
pub use load::{RUNTIME_CONFIG_VERSION, RuntimeConfigFile};

/// Parsed process logging settings, independent of LLM backend connections.
#[derive(Clone, Debug)]
pub struct LoggingConfig {
    pub filter: tracing_subscriber::EnvFilter,
}

mod startup;
pub(crate) use startup::PreparedStartupParts;
pub use startup::{
    ClientBindings, StartupChecked, StartupClient, StartupConfig, StartupReady,
    StartupValidatedState,
};

mod error;
pub use error::{Error, Result};

pub mod files;

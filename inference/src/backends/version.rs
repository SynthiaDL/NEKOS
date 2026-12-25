//! External CLI `--version` probing and factual version reporting.
use super::environment::{BinaryRevision, PreparedEnvironment};
use std::{fmt, process::Stdio, sync::OnceLock, time::Duration};
use tokio::sync::{mpsc, oneshot, watch};

const VERSION_PROBE_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl SemVer {
    pub const fn new(major: u64, minor: u64, patch: u64) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Extract the first `X.Y.Z` semantic version token from CLI `--version` output.
pub fn parse_cli_version(raw: &str) -> Option<SemVer> {
    for token in raw.split_whitespace() {
        let trimmed = token.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.');
        let candidate = trimmed
            .strip_prefix(['v', 'V'])
            .filter(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
            .unwrap_or(trimmed);
        let core = candidate.split(['-', '+']).next().unwrap_or(candidate);
        let mut parts = core.split('.');
        let (Some(maj), Some(min), Some(pat), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if maj.is_empty()
            || min.is_empty()
            || pat.is_empty()
            || !maj.bytes().all(|b| b.is_ascii_digit())
            || !min.bytes().all(|b| b.is_ascii_digit())
            || !pat.bytes().all(|b| b.is_ascii_digit())
        {
            continue;
        }
        if let (Ok(major), Ok(minor), Ok(patch)) = (maj.parse(), min.parse(), pat.parse()) {
            return Some(SemVer {
                major,
                minor,
                patch,
            });
        }
    }
    None
}

/// Returns `true` when the named backend runs an external CLI executable.
pub fn is_cli_backend(backend: &str) -> bool {
    matches!(backend, "claude-code" | "antigravity" | "codex-app-server")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliVersionStatus {
    Detected { raw: String, version: SemVer },
    Unparseable { raw: String },
    ProbeFailed { error: String },
}

impl CliVersionStatus {
    pub fn from_raw(raw: &str) -> Self {
        let trimmed = raw.trim().to_owned();
        match parse_cli_version(&trimmed) {
            Some(version) => Self::Detected {
                raw: trimmed,
                version,
            },
            None => Self::Unparseable { raw: trimmed },
        }
    }

    pub fn version_string(&self) -> Option<String> {
        match self {
            Self::Detected { version, .. } => Some(version.to_string()),
            Self::Unparseable { .. } | Self::ProbeFailed { .. } => None,
        }
    }

    pub fn is_detected(&self) -> bool {
        matches!(self, Self::Detected { .. })
    }

    pub fn summary(&self) -> String {
        match self {
            Self::Detected { version, .. } => format!("CLI 版本={version}"),
            // Never surface arbitrary CLI output in the startup log or :debug config.
            Self::Unparseable { .. } => "CLI 版本=无法解析".into(),
            Self::ProbeFailed { .. } => "CLI 版本=探测失败".into(),
        }
    }
}

pub async fn probe_cli_version(environment: &PreparedEnvironment) -> CliVersionStatus {
    let child = match environment.spawn(|command| {
        command
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    }) {
        Ok(child) => child,
        Err(error) => {
            return CliVersionStatus::ProbeFailed {
                error: error.to_string(),
            };
        }
    };
    let output = match tokio::time::timeout(VERSION_PROBE_TIMEOUT, child.wait_with_output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => {
            return CliVersionStatus::ProbeFailed {
                error: error.to_string(),
            };
        }
        Err(_) => {
            return CliVersionStatus::ProbeFailed {
                error: format!(
                    "version probe timed out after {}s",
                    VERSION_PROBE_TIMEOUT.as_secs()
                ),
            };
        }
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = stderr.trim();
        let error = if stderr.is_empty() {
            format!("--version exited with {}", output.status)
        } else {
            format!("--version exited with {}: {stderr}", output.status)
        };
        return CliVersionStatus::ProbeFailed { error };
    }
    let raw = String::from_utf8_lossy(&output.stdout);
    CliVersionStatus::from_raw(&raw)
}

#[derive(Debug)]
pub(super) struct VersionProbeCache {
    initial: BinaryRevision,
    refresh:
        OnceLock<mpsc::UnboundedSender<(PreparedEnvironment, oneshot::Sender<CliVersionStatus>)>>,
    cached: watch::Sender<Option<(Option<BinaryRevision>, CliVersionStatus)>>,
}

impl VersionProbeCache {
    pub(super) fn new(initial: BinaryRevision) -> Self {
        Self {
            initial,
            refresh: OnceLock::new(),
            cached: watch::channel(None).0,
        }
    }

    pub(super) fn cached_status(&self) -> Option<CliVersionStatus> {
        self.cached
            .borrow()
            .as_ref()
            .map(|(_, status)| status.clone())
    }

    pub(super) async fn probe_or_refresh(
        &self,
        environment: &PreparedEnvironment,
    ) -> CliVersionStatus {
        let revision = environment.observe_binary_revision();
        if let Some((known, status)) = &*self.cached.borrow()
            && *known == revision
        {
            return status.clone();
        }
        let commands = self.refresh.get_or_init(|| {
            let (tx, mut rx) = mpsc::unbounded_channel::<(PreparedEnvironment, oneshot::Sender<CliVersionStatus>)>();
            let cached = self.cached.clone();
            let mut observed = self.initial.clone();
            tokio::spawn(async move {
                while let Some((env, reply)) = rx.recv().await {
                    let revision = env.observe_binary_revision();
                    if let Some((known,status)) = &*cached.borrow() && *known == revision {
                        let _ = reply.send(status.clone());
                        continue;
                    }
                    if let Some(new) = &revision && *new != observed {
                        tracing::warn!(backend = %env.backend_name(), "external CLI binary changed; refreshing version");
                        observed.clone_from(new);
                    }
                    let status = probe_cli_version(&env).await;
                    if !status.is_detected() {
                        tracing::warn!(backend = %env.backend_name(), status = %status.summary(), "CLI version probe failed");
                    }
                    cached.send_replace(Some((revision, status.clone())));
                    let _ = reply.send(status);
                }
            });
            tx
        });
        let (reply, result) = oneshot::channel();
        let _ = commands.send((environment.clone(), reply));
        result
            .await
            .unwrap_or_else(|_| CliVersionStatus::ProbeFailed {
                error: "version probe stopped".into(),
            })
    }
}

pub(super) fn configuration_version_summary(probed: Option<&CliVersionStatus>) -> String {
    match probed {
        Some(status) => status.summary(),
        None => "CLI 版本=未探测".into(),
    }
}

#[cfg(test)]
#[path = "version_tests.rs"]
mod tests;

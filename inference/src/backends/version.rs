//! External CLI verified version ranges and non-blocking `--version` probing.
use super::environment::{BinaryRevision, PreparedEnvironment};
use std::{fmt, process::Stdio, sync::RwLock, time::Duration};
use tokio::sync::Mutex;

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

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct VerifiedVersionRange {
    pub min: SemVer,
    pub max_exclusive: SemVer,
}

impl VerifiedVersionRange {
    pub const fn new(min: SemVer, max_exclusive: SemVer) -> Self {
        Self { min, max_exclusive }
    }

    pub fn matches(&self, version: &SemVer) -> bool {
        *version >= self.min && *version < self.max_exclusive
    }
}

impl fmt::Display for VerifiedVersionRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, ">={}, <{}", self.min, self.max_exclusive)
    }
}

pub fn verified_version_range(backend: &str) -> Option<VerifiedVersionRange> {
    match backend {
        "claude-code" => Some(VerifiedVersionRange::new(
            SemVer::new(2, 1, 303),
            SemVer::new(2, 2, 0),
        )),
        "antigravity" => Some(VerifiedVersionRange::new(
            SemVer::new(1, 5, 12),
            SemVer::new(1, 6, 0),
        )),
        "codex-app-server" => Some(VerifiedVersionRange::new(
            SemVer::new(0, 166, 0),
            SemVer::new(0, 167, 0),
        )),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliVersionStatus {
    Verified {
        raw: String,
        version: SemVer,
        range: VerifiedVersionRange,
    },
    Unverified {
        raw: String,
        version: SemVer,
        range: VerifiedVersionRange,
    },
    Unparseable {
        raw: String,
        range: VerifiedVersionRange,
    },
    ProbeFailed {
        error: String,
        range: VerifiedVersionRange,
    },
}

impl CliVersionStatus {
    pub fn version_string(&self) -> Option<String> {
        match self {
            Self::Verified { version, .. } | Self::Unverified { version, .. } => {
                Some(version.to_string())
            }
            Self::Unparseable { .. } | Self::ProbeFailed { .. } => None,
        }
    }

    pub fn is_verified(&self) -> bool {
        matches!(self, Self::Verified { .. })
    }

    pub fn summary(&self) -> String {
        match self {
            Self::Verified { version, range, .. } => {
                format!("CLI 版本={version}（已验证，已验证版本范围 {range}）")
            }
            Self::Unverified { version, range, .. } => {
                format!("CLI 版本={version}（未验证，已验证版本范围 {range}）")
            }
            Self::Unparseable { raw, range } => {
                format!("CLI 版本=无法解析（输出={raw:?}，未验证，已验证版本范围 {range}）")
            }
            Self::ProbeFailed { error, range } => {
                format!("CLI 版本=探测失败（{error}，未验证，已验证版本范围 {range}）")
            }
        }
    }
}

pub fn evaluate_cli_version(backend: &str, raw: &str) -> Option<CliVersionStatus> {
    let range = verified_version_range(backend)?;
    let trimmed = raw.trim().to_owned();
    match parse_cli_version(&trimmed) {
        Some(version) if range.matches(&version) => Some(CliVersionStatus::Verified {
            raw: trimmed,
            version,
            range,
        }),
        Some(version) => Some(CliVersionStatus::Unverified {
            raw: trimmed,
            version,
            range,
        }),
        None => Some(CliVersionStatus::Unparseable {
            raw: trimmed,
            range,
        }),
    }
}

pub async fn probe_cli_version(
    environment: &PreparedEnvironment,
    backend: &str,
) -> CliVersionStatus {
    let range = verified_version_range(backend)
        .unwrap_or_else(|| VerifiedVersionRange::new(SemVer::new(0, 0, 0), SemVer::new(0, 0, 0)));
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
                range,
            };
        }
    };
    let output = match tokio::time::timeout(VERSION_PROBE_TIMEOUT, child.wait_with_output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => {
            return CliVersionStatus::ProbeFailed {
                error: error.to_string(),
                range,
            };
        }
        Err(_) => {
            return CliVersionStatus::ProbeFailed {
                error: format!(
                    "version probe timed out after {}s",
                    VERSION_PROBE_TIMEOUT.as_secs()
                ),
                range,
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
        return CliVersionStatus::ProbeFailed { error, range };
    }
    let raw = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    evaluate_cli_version(backend, &raw)
        .unwrap_or(CliVersionStatus::Unparseable { raw, range })
}

#[derive(Default)]
pub(super) struct VersionProbeCache {
    probe_lock: Mutex<()>,
    cached: RwLock<Option<(Option<BinaryRevision>, CliVersionStatus)>>,
}

impl VersionProbeCache {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn cached_status(&self) -> Option<CliVersionStatus> {
        self.cached
            .read()
            .expect("version probe cache poisoned")
            .as_ref()
            .map(|(_, status)| status.clone())
    }

    pub(super) async fn probe_or_refresh(
        &self,
        environment: &PreparedEnvironment,
        backend: &str,
    ) -> CliVersionStatus {
        let revision = environment.observe_binary_revision();
        if let Some((cached_revision, status)) = self
            .cached
            .read()
            .expect("version probe cache poisoned")
            .as_ref()
            && *cached_revision == revision
        {
            return status.clone();
        }
        let _guard = self.probe_lock.lock().await;
        let revision = environment.observe_binary_revision();
        if let Some((cached_revision, status)) = self
            .cached
            .read()
            .expect("version probe cache poisoned")
            .as_ref()
            && *cached_revision == revision
        {
            return status.clone();
        }
        let status = probe_cli_version(environment, backend).await;
        if !status.is_verified() {
            tracing::warn!(
                backend,
                status = %status.summary(),
                "external CLI version is unverified or could not be probed"
            );
        }
        *self.cached.write().expect("version probe cache poisoned") =
            Some((revision, status.clone()));
        status
    }
}

pub(super) fn configuration_version_summary(
    backend: &str,
    probed: Option<&CliVersionStatus>,
) -> String {
    match probed {
        Some(status) => status.summary(),
        None => match verified_version_range(backend) {
            Some(range) => format!("CLI 版本=未探测（已验证版本范围 {range}）"),
            None => "CLI 版本=未探测".into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_cli_version_extracts_first_semver_from_real_outputs() {
        assert_eq!(
            parse_cli_version("2.1.303 (Claude Code)"),
            Some(SemVer::new(2, 1, 303))
        );
        assert_eq!(parse_cli_version("1.5.12"), Some(SemVer::new(1, 5, 12)));
        assert_eq!(
            parse_cli_version("codex-cli 0.166.0"),
            Some(SemVer::new(0, 166, 0))
        );
        assert_eq!(
            parse_cli_version("agy v1.5.14-beta.1+abc (extra 9.9.9)"),
            Some(SemVer::new(1, 5, 14))
        );
        assert_eq!(parse_cli_version(""), None);
        assert_eq!(parse_cli_version("no version here"), None);
        assert_eq!(parse_cli_version("1.2"), None);
        assert_eq!(parse_cli_version("1.2.3.4"), None);
        assert_eq!(parse_cli_version("1.two.3"), None);
    }

    #[test]
    fn verified_version_range_matches_half_open_bounds_and_formats() {
        let claude = verified_version_range("claude-code").unwrap();
        assert_eq!(claude.to_string(), ">=2.1.303, <2.2.0");
        assert!(!claude.matches(&SemVer::new(2, 1, 302)));
        assert!(claude.matches(&SemVer::new(2, 1, 303)));
        assert!(claude.matches(&SemVer::new(2, 1, 999)));
        assert!(!claude.matches(&SemVer::new(2, 2, 0)));

        let agy = verified_version_range("antigravity").unwrap();
        assert_eq!(agy.to_string(), ">=1.5.12, <1.6.0");
        assert!(!agy.matches(&SemVer::new(1, 5, 11)));
        assert!(agy.matches(&SemVer::new(1, 5, 12)));
        assert!(!agy.matches(&SemVer::new(1, 6, 0)));

        let codex = verified_version_range("codex-app-server").unwrap();
        assert_eq!(codex.to_string(), ">=0.166.0, <0.167.0");
        assert!(!codex.matches(&SemVer::new(0, 165, 9)));
        assert!(codex.matches(&SemVer::new(0, 166, 0)));
        assert!(codex.matches(&SemVer::new(0, 166, 5)));
        assert!(!codex.matches(&SemVer::new(0, 167, 0)));

        assert_eq!(verified_version_range("gemini"), None);
    }

    #[test]
    fn evaluate_cli_version_classifies_verified_unverified_and_unparseable() {
        let verified = evaluate_cli_version("claude-code", "2.1.303 (Claude Code)\n").unwrap();
        assert!(verified.is_verified());
        assert_eq!(verified.version_string().as_deref(), Some("2.1.303"));
        assert!(verified.summary().contains("2.1.303"));
        assert!(verified.summary().contains("已验证"));
        assert!(verified.summary().contains(">=2.1.303, <2.2.0"));

        let unverified = evaluate_cli_version("antigravity", "1.4.5").unwrap();
        assert!(!unverified.is_verified());
        assert_eq!(unverified.version_string().as_deref(), Some("1.4.5"));
        assert!(unverified.summary().contains("1.4.5"));
        assert!(unverified.summary().contains("未验证"));
        assert!(unverified.summary().contains(">=1.5.12, <1.6.0"));

        let unparseable = evaluate_cli_version("codex-app-server", "codex dev build").unwrap();
        assert!(!unparseable.is_verified());
        assert_eq!(unparseable.version_string(), None);
        assert!(unparseable.summary().contains("无法解析"));
        assert!(unparseable.summary().contains("未验证"));
        assert!(unparseable.summary().contains(">=0.166.0, <0.167.0"));

        assert_eq!(evaluate_cli_version("openai", "1.0.0"), None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn version_probe_cache_refreshes_when_binary_changes_on_disk() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().unwrap();
        let bin_dir = root.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let cli = bin_dir.join("agy-stub");
        std::fs::write(&cli, "#!/bin/sh\necho 1.5.16\n").unwrap();
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();

        let prepared = super::super::environment::CliEnvironment {
            profile_dir: root.path().join("profile"),
            work_dir: root.path().join("work"),
            execution_path: vec![bin_dir, "/bin".into(), "/usr/bin".into()],
            allowed_exceptions: vec![],
        }
        .prepare("agy-stub", "antigravity")
        .unwrap();

        let cache = VersionProbeCache::new();
        assert!(cache.cached_status().is_none());

        let first = cache.probe_or_refresh(&prepared, "antigravity").await;
        assert_eq!(first.version_string().as_deref(), Some("1.5.16"));
        assert_eq!(
            cache.cached_status().and_then(|s| s.version_string()),
            Some("1.5.16".into())
        );

        // Atomically replace binary with a new version (different inode/size).
        let updated = root.path().join("bin/agy-stub.new");
        std::fs::write(&updated, "#!/bin/sh\n# upgraded\necho 1.5.18\n").unwrap();
        std::fs::set_permissions(&updated, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::rename(&updated, &cli).unwrap();

        let second = cache.probe_or_refresh(&prepared, "antigravity").await;
        assert_eq!(second.version_string().as_deref(), Some("1.5.18"));
        assert_eq!(
            cache.cached_status().and_then(|s| s.version_string()),
            Some("1.5.18".into())
        );
    }
}

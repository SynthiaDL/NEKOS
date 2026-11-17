//! Explicit process environments for CLI inference and authentication.
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tokio::process::Command;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CliEnvironment {
    pub profile_dir: PathBuf,
    pub work_dir: PathBuf,
    pub execution_path: Vec<PathBuf>,
    pub allowed_exceptions: Vec<IsolationException>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum IsolationException {
    SharedKeyring,
    ManagedSettings,
}

impl CliEnvironment {
    /// Resolve explicit paths without creating directories or starting a process.
    pub fn resolve(&mut self, base: &Path) -> Result<()> {
        for path in std::iter::once(&mut self.profile_dir)
            .chain(std::iter::once(&mut self.work_dir))
            .chain(self.execution_path.iter_mut())
        {
            if path.as_os_str().is_empty() {
                return Err(Error::InvalidConfiguration(
                    "CLI isolation path must not be empty".into(),
                ));
            }
            *path = std::path::absolute(base.join(&*path))?;
            if path
                .components()
                .any(|part| matches!(part, std::path::Component::ParentDir))
            {
                return Err(Error::InvalidConfiguration(
                    "CLI isolation paths must not contain ..".into(),
                ));
            }
        }
        if self.execution_path.is_empty() {
            return Err(Error::InvalidConfiguration(
                "CLI execution_path must be explicit and nonempty".into(),
            ));
        }
        if self.profile_dir.starts_with(&self.work_dir)
            || self.work_dir.starts_with(&self.profile_dir)
        {
            return Err(Error::InvalidConfiguration(
                "CLI profile_dir and work_dir must not overlap".into(),
            ));
        }
        for (index, exception) in self.allowed_exceptions.iter().enumerate() {
            if self.allowed_exceptions[..index].contains(exception) {
                return Err(Error::InvalidConfiguration(
                    "duplicate CLI isolation exception".into(),
                ));
            }
        }
        reject_project_ancestors(&self.work_dir)?;
        Ok(())
    }

    pub fn prepare(&self, binary: &str, backend: &str) -> Result<PreparedEnvironment> {
        self.prepare_with_authentication_policy(binary, backend, false)
    }

    pub fn prepare_for_authentication(
        &self,
        binary: &str,
        backend: &str,
    ) -> Result<PreparedEnvironment> {
        self.prepare_with_authentication_policy(binary, backend, true)
    }

    fn prepare_with_authentication_policy(
        &self,
        binary: &str,
        backend: &str,
        allow_pending_authentication: bool,
    ) -> Result<PreparedEnvironment> {
        if !matches!(backend, "claude-code" | "codex-app-server" | "antigravity") {
            return Err(Error::InvalidConfiguration("unknown CLI backend".into()));
        }
        if self
            .allowed_exceptions
            .contains(&IsolationException::SharedKeyring)
            && backend != "antigravity"
        {
            return Err(Error::InvalidConfiguration(
                "shared-keyring is only supported for Antigravity on Linux".into(),
            ));
        }
        if backend == "antigravity"
            && self
                .allowed_exceptions
                .contains(&IsolationException::ManagedSettings)
        {
            return Err(Error::InvalidConfiguration(
                "Antigravity managed-settings scope has not been verified".into(),
            ));
        }
        if !cfg!(target_os = "linux") {
            return Err(Error::InvalidConfiguration(
                "CLI profile isolation currently supports Linux only".into(),
            ));
        }
        let mut checked = self.clone();
        checked.resolve(Path::new("."))?;
        let binary = if Path::new(binary).is_absolute() {
            PathBuf::from(binary)
        } else {
            checked
                .execution_path
                .iter()
                .map(|p| p.join(binary))
                .find(|p| p.is_file())
                .ok_or_else(|| {
                    Error::InvalidConfiguration(format!(
                        "CLI binary {binary:?} not found in explicit execution_path"
                    ))
                })?
        };
        let binary = std::path::absolute(binary)?;
        if !binary.is_file() {
            return Err(Error::InvalidConfiguration(
                "CLI binary is not a file".into(),
            ));
        }
        for directory in [&checked.profile_dir, &checked.work_dir] {
            private_directory(directory)?;
        }
        for directory in [
            "home",
            "config",
            "cache",
            "data",
            "state",
            "tmp",
            "home/.codex",
            "home/.claude",
        ] {
            private_directory(&checked.profile_dir.join(directory))?;
        }
        let authentication = checked.profile_dir.join("authentication");
        private_directory(&authentication)?;
        let _authentication_lock =
            authentication_lock(&authentication, false, allow_pending_authentication)?;
        // Creating a unique directory is atomic across processes. Its name is
        // the identity, so readers cannot observe a partially written UUID.
        let identity_dir = checked.profile_dir.join("identity");
        private_directory(&identity_dir)?;
        let lock = std::fs::File::open(&identity_dir)?;
        lock.lock()?;
        let mut identities =
            std::fs::read_dir(&identity_dir)?.collect::<std::io::Result<Vec<_>>>()?;
        if identities.is_empty() {
            let id = uuid::Uuid::now_v7().to_string();
            private_directory(&identity_dir.join(id))?;
            identities = std::fs::read_dir(&identity_dir)?.collect::<std::io::Result<Vec<_>>>()?;
        }
        if identities.len() != 1 {
            return Err(Error::InvalidConfiguration(
                "CLI profile identity is ambiguous".into(),
            ));
        }
        let identity = identities[0].file_name().to_string_lossy().into_owned();
        uuid::Uuid::parse_str(&identity)
            .map_err(|_| Error::InvalidConfiguration("invalid CLI profile identity".into()))?;
        lock.unlock()?;
        let cwd = checked.work_dir.join(&identity);
        private_directory(&cwd)?;
        Ok(PreparedEnvironment {
            settings: checked,
            binary_revision: binary_revision(&binary)?,
            binary,
            backend: backend.into(),
            identity,
            cwd,
        })
    }
}

#[derive(Clone, Debug)]
pub struct PreparedEnvironment {
    settings: CliEnvironment,
    binary: PathBuf,
    binary_revision: String,
    backend: String,
    identity: String,
    cwd: PathBuf,
}

/// Holds the cross-process authentication lock. An unfinished operation leaves
/// a durable marker; only a subsequent authentication operation may recover it.
#[must_use]
pub struct AuthenticationChange {
    directory: PathBuf,
    authentication: PathBuf,
    _lock: std::fs::File,
}
impl AuthenticationChange {
    pub fn finish(self) -> Result<()> {
        rotate_identity(&self.directory)?;
        std::fs::remove_dir(self.authentication.join("pending"))?;
        Ok(())
    }
}

fn rotate_identity(directory: &Path) -> Result<()> {
    let lock = std::fs::File::open(directory)?;
    lock.lock()?;
    let identities = std::fs::read_dir(directory)?.collect::<std::io::Result<Vec<_>>>()?;
    if identities.len() != 1 {
        return Err(Error::InvalidConfiguration(
            "CLI profile identity is ambiguous".into(),
        ));
    }
    std::fs::rename(
        identities[0].path(),
        directory.join(uuid::Uuid::now_v7().to_string()),
    )?;
    Ok(())
}

fn authentication_lock(
    directory: &Path,
    exclusive: bool,
    allow_pending_authentication: bool,
) -> Result<std::fs::File> {
    let lock = std::fs::File::open(directory)?;
    let result = if exclusive {
        lock.try_lock()
    } else {
        lock.try_lock_shared()
    };
    result.map_err(|_| Error::InvalidConfiguration("后端认证操作正在进行，请等待完成".into()))?;
    if !allow_pending_authentication && directory.join("pending").exists() {
        return Err(Error::InvalidConfiguration(
            "上次后端认证未完成；请重新执行 login/logout 恢复，暂不可生成".into(),
        ));
    }
    Ok(lock)
}

fn binary_revision(binary: &Path) -> Result<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let target = std::fs::canonicalize(binary)?;
        let metadata = std::fs::metadata(&target)?;
        Ok(crate::types::configuration_fingerprint(
            &serde_json::json!({
                "target": target, "device": metadata.dev(), "inode": metadata.ino(),
                "size": metadata.len(), "mtime": [metadata.mtime(), metadata.mtime_nsec()],
                "ctime": [metadata.ctime(), metadata.ctime_nsec()],
            }),
        ))
    }
    #[cfg(not(unix))]
    {
        Err(Error::InvalidConfiguration(
            "CLI isolation requires Linux".into(),
        ))
    }
}

impl PreparedEnvironment {
    pub fn summary(&self) -> String {
        format!(
            "{}：{}；profile={}；工作目录={}；例外={:?}",
            self.backend,
            if self.settings.allowed_exceptions.is_empty() {
                "隔离能力待实测"
            } else {
                "部分隔离"
            },
            self.settings.profile_dir.display(),
            self.cwd.display(),
            self.settings.allowed_exceptions
        )
    }
    /// Credential-changing operations rotate the profile generation before
    /// invoking the upstream CLI, including failed or cancelled login attempts.
    pub fn authentication_status_lock(&self) -> Result<std::fs::File> {
        let lock = authentication_lock(
            &self.settings.profile_dir.join("authentication"),
            false,
            true,
        )?;
        self.validate_identity_under_authentication_lock()?;
        Ok(lock)
    }
    pub fn begin_authentication_change(&self) -> Result<AuthenticationChange> {
        let authentication = self.settings.profile_dir.join("authentication");
        let lock = authentication_lock(&authentication, true, true)?;
        self.validate_identity_under_authentication_lock()?;
        private_directory(&authentication.join("pending"))?;
        let directory = self.settings.profile_dir.join("identity");
        rotate_identity(&directory)?;
        Ok(AuthenticationChange {
            directory,
            authentication,
            _lock: lock,
        })
    }
    pub fn check_identity(&self) -> Result<()> {
        let _lock = authentication_lock(
            &self.settings.profile_dir.join("authentication"),
            false,
            false,
        )?;
        self.validate_identity_under_authentication_lock()
    }
    fn validate_identity_under_authentication_lock(&self) -> Result<()> {
        if binary_revision(&self.binary)? != self.binary_revision {
            return Err(Error::InvalidConfiguration(
                "后端程序已更新，请重新启动 NEKOS".into(),
            ));
        }
        if !self
            .settings
            .profile_dir
            .join("identity")
            .join(&self.identity)
            .is_dir()
        {
            return Err(Error::InvalidConfiguration(
                "后端登录状态已变更，请重新启动 NEKOS；旧进程和会话不可复用".into(),
            ));
        }
        reject_project_ancestors(&self.cwd)?;
        let managed = match self.backend.as_str() {
            "claude-code" => Some("/etc/claude-code"),
            "codex-app-server" => Some("/etc/codex"),
            _ => None,
        };
        if managed.is_some_and(|path| Path::new(path).exists())
            && !self
                .settings
                .allowed_exceptions
                .contains(&IsolationException::ManagedSettings)
        {
            return Err(Error::InvalidConfiguration(
                "发现机器级 CLI 配置；需要显式 managed-settings 例外".into(),
            ));
        }
        Ok(())
    }
    pub fn work_dir(&self) -> &Path {
        &self.cwd
    }
    pub fn identity(&self) -> String {
        crate::types::configuration_fingerprint(&serde_json::json!({
            "policy": "cli-environment-v2", "binary_revision": self.binary_revision, "profile": self.identity,
            "settings": self.settings, "binary": self.binary, "backend": self.backend,
        }))
    }
    pub fn command(&self) -> Result<Command> {
        self.build_command_with_authentication_policy(false)
    }
    pub fn command_for_authentication(&self) -> Result<Command> {
        self.build_command_with_authentication_policy(true)
    }
    fn build_command_with_authentication_policy(
        &self,
        allow_pending_authentication: bool,
    ) -> Result<Command> {
        let _lock = authentication_lock(
            &self.settings.profile_dir.join("authentication"),
            false,
            allow_pending_authentication,
        )?;
        self.validate_identity_under_authentication_lock()?;
        let root = &self.settings.profile_dir;
        let mut command = Command::new(&self.binary);
        command
            .env_clear()
            .current_dir(&self.cwd)
            .env("HOME", root.join("home"))
            .env("XDG_CONFIG_HOME", root.join("config"))
            .env("XDG_CACHE_HOME", root.join("cache"))
            .env("XDG_DATA_HOME", root.join("data"))
            .env("XDG_STATE_HOME", root.join("state"))
            .env("TMPDIR", root.join("tmp"))
            .env(
                "PATH",
                std::env::join_paths(&self.settings.execution_path)
                    .map_err(|_| Error::InvalidConfiguration("invalid execution_path".into()))?,
            )
            .kill_on_drop(true);
        if self
            .settings
            .allowed_exceptions
            .contains(&IsolationException::SharedKeyring)
        {
            let address = std::env::var_os("DBUS_SESSION_BUS_ADDRESS").ok_or_else(|| {
                Error::InvalidConfiguration(
                    "shared-keyring requires DBUS_SESSION_BUS_ADDRESS".into(),
                )
            })?;
            command.env("DBUS_SESSION_BUS_ADDRESS", address);
        }
        match self.backend.as_str() {
            "codex-app-server" => {
                command.env("CODEX_HOME", root.join("home/.codex"));
            }
            "claude-code" => {
                command.env("CLAUDE_CONFIG_DIR", root.join("home/.claude"));
            }
            "antigravity" => {}
            _ => {
                return Err(Error::InvalidConfiguration(
                    "unknown CLI environment backend".into(),
                ));
            }
        }
        #[cfg(unix)]
        command.process_group(0);
        Ok(command)
    }
}

fn reject_project_ancestors(path: &Path) -> Result<()> {
    for ancestor in path.ancestors() {
        if [
            ".git",
            ".claude",
            ".codex",
            ".gemini",
            "AGENTS.md",
            "CLAUDE.md",
        ]
        .iter()
        .any(|name| ancestor.join(name).exists())
        {
            return Err(Error::InvalidConfiguration(format!(
                "CLI work directory has project/configuration ancestor {}",
                ancestor.display()
            )));
        }
    }
    Ok(())
}

fn private_directory(path: &Path) -> Result<()> {
    for ancestor in path.ancestors() {
        if let Ok(metadata) = std::fs::symlink_metadata(ancestor)
            && metadata.file_type().is_symlink()
        {
            return Err(Error::InvalidConfiguration(format!(
                "CLI directory contains symlink: {}",
                ancestor.display()
            )));
        }
    }
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if std::fs::metadata(path)?.permissions().mode() & 0o077 != 0 {
            return Err(Error::InvalidConfiguration(format!(
                "CLI directory must have private permissions: {}",
                path.display()
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(root: &Path) -> CliEnvironment {
        CliEnvironment {
            profile_dir: root.join("profile"),
            work_dir: root.join("work"),
            execution_path: vec!["/usr/bin".into(), "/bin".into()],
            allowed_exceptions: vec![],
        }
    }

    #[test]
    fn profile_identity_persists_and_environments_are_separate() {
        let root = tempfile::tempdir().unwrap();
        let config = settings(root.path());
        let first = config.prepare("/bin/true", "claude-code").unwrap();
        let second = config.prepare("/bin/true", "claude-code").unwrap();
        assert_eq!(first.identity(), second.identity());
        let other = tempfile::tempdir().unwrap();
        assert_ne!(
            first.identity(),
            settings(other.path())
                .prepare("/bin/true", "claude-code")
                .unwrap()
                .identity()
        );
        let command = first.command().unwrap();
        let environment: std::collections::BTreeMap<_, _> = command.as_std().get_envs().collect();
        assert_eq!(
            environment[std::ffi::OsStr::new("HOME")].unwrap(),
            root.path().join("profile/home")
        );
        assert!(!environment.contains_key(std::ffi::OsStr::new("OPENAI_API_KEY")));
        assert_eq!(command.as_std().get_current_dir(), Some(first.work_dir()));
    }

    #[test]
    fn rejects_project_ancestors_and_overlapping_directories() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("CLAUDE.md"), "must not be loaded").unwrap();
        assert!(
            settings(root.path())
                .prepare("/bin/true", "claude-code")
                .is_err()
        );
        std::fs::remove_file(root.path().join("CLAUDE.md")).unwrap();
        let mut config = settings(root.path());
        config.work_dir = config.profile_dir.join("work");
        assert!(config.resolve(Path::new(".")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_profiles() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), root.path().join("profile")).unwrap();
        assert!(
            settings(root.path())
                .prepare("/bin/true", "claude-code")
                .is_err()
        );
    }

    #[tokio::test]
    async fn child_receives_only_explicit_environment() {
        let root = tempfile::tempdir().unwrap();
        let prepared = settings(root.path())
            .prepare("/usr/bin/env", "claude-code")
            .unwrap();
        let output = prepared.command().unwrap().output().await.unwrap();
        assert!(output.status.success());
        let text = String::from_utf8(output.stdout).unwrap();
        let keys: std::collections::BTreeSet<_> = text
            .lines()
            .map(|line| line.split_once('=').unwrap().0)
            .collect();
        let expected = [
            "HOME",
            "XDG_CONFIG_HOME",
            "XDG_CACHE_HOME",
            "XDG_DATA_HOME",
            "XDG_STATE_HOME",
            "TMPDIR",
            "PATH",
            "CLAUDE_CONFIG_DIR",
        ]
        .into_iter()
        .collect();
        assert_eq!(keys, expected);
    }

    #[test]
    fn concurrent_preparation_uses_one_profile_identity() {
        let root = tempfile::tempdir().unwrap();
        let config = settings(root.path());
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let config = config.clone();
                std::thread::spawn(move || {
                    config
                        .prepare("/bin/true", "codex-app-server")
                        .unwrap()
                        .identity()
                })
            })
            .collect();
        let identities: std::collections::BTreeSet<_> =
            threads.into_iter().map(|t| t.join().unwrap()).collect();
        assert_eq!(identities.len(), 1);
    }

    #[test]
    fn authentication_change_invalidates_existing_preparations() {
        let directory = tempfile::tempdir().unwrap();
        let config = settings(directory.path());
        let first = config.prepare("/bin/true", "claude-code").unwrap();
        let other = config.prepare("/bin/true", "claude-code").unwrap();
        let credential = config.profile_dir.join("home/.claude/test-credential");
        std::fs::write(&credential, "test-only").unwrap();
        let change = first.begin_authentication_change().unwrap();
        assert!(first.command().is_err());
        assert!(other.check_identity().is_err());
        assert!(config.prepare("/bin/true", "claude-code").is_err());
        assert!(other.begin_authentication_change().is_err());
        change.finish().unwrap();
        let next = config.prepare("/bin/true", "claude-code").unwrap();
        assert_ne!(first.identity(), next.identity());
        assert_eq!(std::fs::read_to_string(credential).unwrap(), "test-only");
        assert!(next.command().is_ok());
    }

    #[test]
    fn interrupted_authentication_requires_explicit_recovery() {
        let root = tempfile::tempdir().unwrap();
        let config = settings(root.path());
        let first = config.prepare("/bin/true", "claude-code").unwrap();
        drop(first.begin_authentication_change().unwrap());
        assert!(config.prepare("/bin/true", "claude-code").is_err());
        let recovery = config
            .prepare_for_authentication("/bin/true", "claude-code")
            .unwrap();
        assert!(recovery.command().is_err());
        assert!(recovery.command_for_authentication().is_ok());
        recovery
            .begin_authentication_change()
            .unwrap()
            .finish()
            .unwrap();
        assert!(config.prepare("/bin/true", "claude-code").is_ok());
    }

    #[test]
    fn failed_authentication_finalization_keeps_profile_blocked() {
        let root = tempfile::tempdir().unwrap();
        let config = settings(root.path());
        let first = config.prepare("/bin/true", "claude-code").unwrap();
        let change = first.begin_authentication_change().unwrap();
        std::fs::create_dir(config.profile_dir.join("identity/invalid")).unwrap();
        assert!(change.finish().is_err());
        assert!(config.profile_dir.join("authentication/pending").exists());
        assert!(config.prepare("/bin/true", "claude-code").is_err());
    }

    #[test]
    fn binary_replacement_invalidates_prepared_client() {
        let root = tempfile::tempdir().unwrap();
        let binary = root.path().join("binary");
        std::fs::write(&binary, "first").unwrap();
        let config = settings(root.path());
        let first = config
            .prepare(binary.to_str().unwrap(), "claude-code")
            .unwrap();
        std::fs::write(&binary, "replacement").unwrap();
        assert!(first.check_identity().is_err());
        let next = config
            .prepare(binary.to_str().unwrap(), "claude-code")
            .unwrap();
        assert_ne!(first.identity(), next.identity());
    }

    #[test]
    fn exceptions_are_explicit_and_backend_scoped() {
        let directory = tempfile::tempdir().unwrap();
        let mut config = settings(directory.path());
        config.allowed_exceptions = vec![IsolationException::SharedKeyring];
        assert!(config.prepare("/bin/true", "codex-app-server").is_err());
        assert!(config.prepare("/bin/true", "claude-code").is_err());
        let agy = config.prepare("/bin/true", "antigravity").unwrap();
        assert!(agy.summary().contains("部分隔离"));
        config.allowed_exceptions = vec![IsolationException::ManagedSettings];
        assert!(
            config
                .prepare("/bin/true", "claude-code")
                .unwrap()
                .summary()
                .contains("部分隔离")
        );
    }
}

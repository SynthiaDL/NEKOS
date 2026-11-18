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
                "shared-keyring is only supported for Antigravity".into(),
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
        if !cfg!(any(target_os = "linux", target_os = "windows")) {
            return Err(Error::InvalidConfiguration(
                "CLI profile isolation currently supports Linux and Windows only".into(),
            ));
        }
        let mut checked = self.clone();
        checked.resolve(Path::new("."))?;
        let binary = resolve_binary(binary, &checked.execution_path)?;
        let binary = std::path::absolute(binary)?;
        if !binary.is_file() {
            return Err(Error::InvalidConfiguration(
                "CLI binary is not a file".into(),
            ));
        }
        private_directory_root(&checked.profile_dir)?;
        private_directory_root(&checked.work_dir)?;
        for directory in ["home", "config", "cache", "data", "state", "tmp"] {
            private_directory_under(&checked.profile_dir, directory)?;
        }
        match backend {
            "codex-app-server" => private_directory_under(&checked.profile_dir, "home/.codex")?,
            "claude-code" => private_directory_under(&checked.profile_dir, "home/.claude")?,
            _ => {}
        }
        let authentication = checked.profile_dir.join("authentication");
        private_directory_under(&checked.profile_dir, "authentication")?;
        let _authentication_lock = authentication_lock(&authentication, false)?;
        let state = load_or_init_state(&authentication)?;
        if !allow_pending_authentication && state.pending {
            return Err(Error::InvalidConfiguration(
                "上次后端认证未完成；请重新执行 login/logout 恢复，暂不可生成".into(),
            ));
        }
        let cwd = checked.work_dir.join(&state.identity);
        private_directory_under(&checked.work_dir, &state.identity)?;
        Ok(PreparedEnvironment {
            settings: checked,
            binary_revision: binary_revision(&binary)?,
            binary,
            backend: backend.into(),
            identity: state.identity,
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

#[derive(Clone, Debug, Deserialize, Serialize)]
struct ProfileState {
    identity: String,
    pending: bool,
}

fn state_path(authentication: &Path) -> PathBuf {
    authentication.join("state.json")
}

fn lock_file_path(authentication: &Path, name: &str) -> Result<std::fs::File> {
    let path = authentication.join(name);
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    Ok(options.open(path)?)
}

fn read_state(authentication: &Path) -> Result<ProfileState> {
    let raw = std::fs::read(state_path(authentication))?;
    let state: ProfileState = serde_json::from_slice(&raw)
        .map_err(|_| Error::InvalidConfiguration("invalid CLI profile state".into()))?;
    uuid::Uuid::parse_str(&state.identity)
        .map_err(|_| Error::InvalidConfiguration("invalid CLI profile identity".into()))?;
    Ok(state)
}

fn write_state(authentication: &Path, state: &ProfileState) -> Result<()> {
    let tmp = authentication.join(format!("state.json.tmp.{}", uuid::Uuid::now_v7()));
    let bytes = serde_json::to_vec(state)?;
    {
        use std::io::Write;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
    }
    std::fs::rename(tmp, state_path(authentication))?;
    Ok(())
}

fn load_or_init_state(authentication: &Path) -> Result<ProfileState> {
    if state_path(authentication).exists() {
        return read_state(authentication);
    }
    let init_lock = lock_file_path(authentication, "init.lock")?;
    init_lock.lock()?;
    let state = if state_path(authentication).exists() {
        read_state(authentication)?
    } else {
        let initial = ProfileState {
            identity: uuid::Uuid::now_v7().to_string(),
            pending: false,
        };
        write_state(authentication, &initial)?;
        initial
    };
    init_lock.unlock()?;
    Ok(state)
}

/// Holds the cross-process authentication lock. An unfinished operation leaves
/// a durable marker; only a subsequent authentication operation may recover it.
#[must_use]
pub struct AuthenticationChange {
    authentication: PathBuf,
    identity: String,
    lock: std::fs::File,
}
impl AuthenticationChange {
    pub fn finish(self) -> Result<()> {
        write_state(
            &self.authentication,
            &ProfileState {
                identity: uuid::Uuid::now_v7().to_string(),
                pending: false,
            },
        )?;
        let _ = &self.identity;
        self.lock.unlock()?;
        Ok(())
    }
}

impl Drop for AuthenticationChange {
    fn drop(&mut self) {
        let _ = self.lock.unlock();
    }
}

fn authentication_lock(directory: &Path, exclusive: bool) -> Result<std::fs::File> {
    let lock = lock_file_path(directory, "lock")?;
    let result = if exclusive {
        lock.try_lock()
    } else {
        lock.try_lock_shared()
    };
    result.map_err(|_| Error::InvalidConfiguration("后端认证操作正在进行，请等待完成".into()))?;
    Ok(lock)
}

fn resolve_binary(binary: &str, execution_path: &[PathBuf]) -> Result<PathBuf> {
    let candidate = Path::new(binary);
    if candidate.is_absolute() {
        #[cfg(windows)]
        if candidate.extension().is_none() {
            for ext in ["exe", "com", "cmd", "bat"] {
                let with_ext = candidate.with_extension(ext);
                if with_ext.is_file() {
                    return Ok(with_ext);
                }
            }
        }
        return Ok(candidate.to_path_buf());
    }
    #[cfg(unix)]
    {
        execution_path
            .iter()
            .map(|p| p.join(binary))
            .find(|p| p.is_file())
            .ok_or_else(|| {
                Error::InvalidConfiguration(format!(
                    "CLI binary {binary:?} not found in explicit execution_path"
                ))
            })
    }
    #[cfg(windows)]
    {
        if candidate.extension().is_some() {
            execution_path
                .iter()
                .map(|p| p.join(binary))
                .find(|p| p.is_file())
                .ok_or_else(|| {
                    Error::InvalidConfiguration(format!(
                        "CLI binary {binary:?} not found in explicit execution_path"
                    ))
                })
        } else {
            // Skip extensionless POSIX sh shims (e.g. npm's `claude` alongside `claude.cmd`).
            execution_path
                .iter()
                .find_map(|dir| {
                    ["exe", "com", "cmd", "bat"]
                        .into_iter()
                        .map(|ext| dir.join(format!("{binary}.{ext}")))
                        .find(|p| p.is_file())
                })
                .ok_or_else(|| {
                    Error::InvalidConfiguration(format!(
                        "CLI binary {binary:?} not found in explicit execution_path"
                    ))
                })
        }
    }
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
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        let target = std::fs::canonicalize(binary)?;
        let metadata = std::fs::metadata(&target)?;
        Ok(crate::types::configuration_fingerprint(
            &serde_json::json!({
                "target": target,
                "size": metadata.file_size(),
                "last_write_time": metadata.last_write_time(),
                "creation_time": metadata.creation_time(),
                "attributes": metadata.file_attributes(),
            }),
        ))
    }
}

/// Child process handle that keeps platform process-tree isolation (e.g. a
/// Windows Job Object) alive for the lifetime of the spawned backend process.
pub struct ManagedChild {
    child: tokio::process::Child,
    #[cfg(windows)]
    _job: nekos_windows_isolation::JobObject,
}

impl std::ops::Deref for ManagedChild {
    type Target = tokio::process::Child;

    fn deref(&self) -> &Self::Target {
        &self.child
    }
}

impl std::ops::DerefMut for ManagedChild {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.child
    }
}

impl ManagedChild {
    pub async fn wait_with_output(self) -> std::io::Result<std::process::Output> {
        #[cfg(windows)]
        let job = self._job;
        let output = self.child.wait_with_output().await?;
        #[cfg(windows)]
        drop(job);
        Ok(output)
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
        let authentication = self.settings.profile_dir.join("authentication");
        let lock = authentication_lock(&authentication, false)?;
        self.validate_identity_under_authentication_lock(true)?;
        Ok(lock)
    }
    pub fn begin_authentication_change(&self) -> Result<AuthenticationChange> {
        let authentication = self.settings.profile_dir.join("authentication");
        let lock = authentication_lock(&authentication, true)?;
        self.validate_identity_under_authentication_lock(true)?;
        let next_identity = uuid::Uuid::now_v7().to_string();
        write_state(
            &authentication,
            &ProfileState {
                identity: next_identity.clone(),
                pending: true,
            },
        )?;
        Ok(AuthenticationChange {
            authentication,
            identity: next_identity,
            lock,
        })
    }
    pub fn check_identity(&self) -> Result<()> {
        let authentication = self.settings.profile_dir.join("authentication");
        let _lock = authentication_lock(&authentication, false)?;
        self.validate_identity_under_authentication_lock(false)
    }
    fn validate_identity_under_authentication_lock(
        &self,
        allow_pending_authentication: bool,
    ) -> Result<()> {
        if binary_revision(&self.binary)? != self.binary_revision {
            return Err(Error::InvalidConfiguration(
                "后端程序已更新，请重新启动 NEKOS".into(),
            ));
        }
        let state = read_state(&self.settings.profile_dir.join("authentication"))?;
        if state.identity != self.identity {
            return Err(Error::InvalidConfiguration(
                "后端登录状态已变更，请重新启动 NEKOS；旧进程和会话不可复用".into(),
            ));
        }
        if !allow_pending_authentication && state.pending {
            return Err(Error::InvalidConfiguration(
                "上次后端认证未完成；请重新执行 login/logout 恢复，暂不可生成".into(),
            ));
        }
        reject_project_ancestors(&self.cwd)?;
        if managed_settings_exists(&self.backend)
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
            "policy": "cli-environment-v3",
            "binary_revision": self.binary_revision,
            "profile": self.identity,
            "settings": self.settings,
            "binary": self.binary,
            "backend": self.backend,
        }))
    }
    pub fn command(&self) -> Result<Command> {
        self.build_command_with_authentication_policy(false)
    }
    pub fn command_for_authentication(&self) -> Result<Command> {
        self.build_command_with_authentication_policy(true)
    }
    /// Validate identity and spawn while holding the shared authentication lock,
    /// eliminating the TOCTOU window between `command()` and `spawn()`.
    pub fn spawn(
        &self,
        configure: impl FnOnce(&mut Command) -> Result<()>,
    ) -> Result<ManagedChild> {
        let authentication = self.settings.profile_dir.join("authentication");
        let _lock = authentication_lock(&authentication, false)?;
        self.validate_identity_under_authentication_lock(false)?;
        let mut command = self.build_command_inner()?;
        configure(&mut command)?;
        #[cfg(windows)]
        let job = nekos_windows_isolation::JobObject::new()?;
        #[cfg_attr(not(windows), allow(unused_mut))]
        let mut child = command.spawn()?;
        #[cfg(windows)]
        if let Some(pid) = child.id()
            && let Err(error) = job.assign_pid(pid)
        {
            let _ = child.start_kill();
            return Err(error.into());
        }
        Ok(ManagedChild {
            child,
            #[cfg(windows)]
            _job: job,
        })
    }
    fn build_command_with_authentication_policy(
        &self,
        allow_pending_authentication: bool,
    ) -> Result<Command> {
        let authentication = self.settings.profile_dir.join("authentication");
        let _lock = authentication_lock(&authentication, false)?;
        self.validate_identity_under_authentication_lock(allow_pending_authentication)?;
        self.build_command_inner()
    }
    fn build_command_inner(&self) -> Result<Command> {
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
        #[cfg(windows)]
        {
            command
                .env("USERPROFILE", root.join("home"))
                .env("APPDATA", root.join("config"))
                .env("LOCALAPPDATA", root.join("data"))
                .env("TEMP", root.join("tmp"))
                .env("TMP", root.join("tmp"));
            for var in [
                "SystemRoot",
                "WINDIR",
                "COMSPEC",
                "PATHEXT",
                "NUMBER_OF_PROCESSORS",
                "PROCESSOR_ARCHITECTURE",
            ] {
                if let Some(value) = std::env::var_os(var) {
                    command.env(var, value);
                }
            }
            command.creation_flags(
                nekos_windows_isolation::CREATE_NEW_PROCESS_GROUP
                    | nekos_windows_isolation::CREATE_NO_WINDOW,
            );
        }
        #[cfg(unix)]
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

fn managed_settings_exists(backend: &str) -> bool {
    #[cfg(unix)]
    {
        let managed = match backend {
            "claude-code" => Some("/etc/claude-code"),
            "codex-app-server" => Some("/etc/codex"),
            _ => None,
        };
        managed.is_some_and(|path| Path::new(path).exists())
    }
    #[cfg(windows)]
    {
        let program_data = std::env::var_os("ProgramData")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        let program_files = std::env::var_os("ProgramFiles")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
        match backend {
            "claude-code" => {
                program_data.join("ClaudeCode").exists()
                    || program_files.join("ClaudeCode").exists()
            }
            "codex-app-server" => {
                program_data.join("codex").exists()
                    || program_data.join("OpenAI").join("Codex").exists()
            }
            _ => false,
        }
    }
}

fn reject_project_ancestors(path: &Path) -> Result<()> {
    const MARKERS: [&str; 6] = [
        ".git",
        ".claude",
        ".codex",
        ".gemini",
        "AGENTS.md",
        "CLAUDE.md",
    ];
    for ancestor in path.ancestors() {
        if let Some(name) = MARKERS.iter().find(|name| ancestor.join(name).exists()) {
            return Err(Error::InvalidConfiguration(format!(
                "CLI work directory has project/configuration ancestor {}",
                ancestor.join(name).display()
            )));
        }
    }
    Ok(())
}

fn check_no_symlink(path: &Path) -> Result<()> {
    if let Ok(metadata) = std::fs::symlink_metadata(path) {
        let is_symlink = metadata.file_type().is_symlink();
        #[cfg(windows)]
        let is_reparse = nekos_windows_isolation::is_reparse_point(&metadata);
        #[cfg(not(windows))]
        let is_reparse = false;
        if is_symlink || is_reparse {
            return Err(Error::InvalidConfiguration(format!(
                "CLI directory contains symlink: {}",
                path.display()
            )));
        }
    }
    Ok(())
}

fn ensure_private_dir(path: &Path) -> Result<()> {
    check_no_symlink(path)?;
    #[cfg(windows)]
    let existed = path.exists();
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)?;
    check_no_symlink(path)?;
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
    #[cfg(windows)]
    {
        if !existed {
            nekos_windows_isolation::ensure_private_directory_acl(path)?;
        }
        nekos_windows_isolation::verify_private_directory_acl(path).map_err(|error| {
            Error::InvalidConfiguration(format!(
                "CLI directory must have private permissions: {}: {error}",
                path.display()
            ))
        })?;
    }
    Ok(())
}

fn private_directory_root(root: &Path) -> Result<()> {
    ensure_private_dir(root)
}

fn private_directory_under(root: &Path, relative: &str) -> Result<()> {
    let mut current = root.to_path_buf();
    for component in Path::new(relative).components() {
        current.push(component);
        ensure_private_dir(&current)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_binary(root: &Path) -> String {
        let bin_dir = root.join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let path = bin_dir.join("dummy-cli");
        std::fs::write(&path, "dummy").unwrap();
        path.to_str().unwrap().to_string()
    }

    fn settings(root: &Path) -> CliEnvironment {
        CliEnvironment {
            profile_dir: root.join("profile"),
            work_dir: root.join("work"),
            execution_path: vec![root.join("bin")],
            allowed_exceptions: vec![],
        }
    }

    #[test]
    fn profile_identity_persists_and_environments_are_separate() {
        let root = tempfile::tempdir().unwrap();
        let binary = dummy_binary(root.path());
        let config = settings(root.path());
        let first = config.prepare(&binary, "claude-code").unwrap();
        let second = config.prepare(&binary, "claude-code").unwrap();
        assert_eq!(first.identity(), second.identity());
        let other = tempfile::tempdir().unwrap();
        let other_binary = dummy_binary(other.path());
        assert_ne!(
            first.identity(),
            settings(other.path())
                .prepare(&other_binary, "claude-code")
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
        let binary = dummy_binary(root.path());
        std::fs::write(root.path().join("CLAUDE.md"), "must not be loaded").unwrap();
        assert!(
            settings(root.path())
                .prepare(&binary, "claude-code")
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
        let binary = dummy_binary(root.path());
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), root.path().join("profile")).unwrap();
        assert!(
            settings(root.path())
                .prepare(&binary, "claude-code")
                .is_err()
        );
    }

    #[cfg(unix)]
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

    #[cfg(windows)]
    #[tokio::test]
    async fn windows_child_receives_isolated_profile_and_minimal_system_env() {
        let root = tempfile::tempdir().unwrap();
        let bin_dir = root.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        std::fs::write(bin_dir.join("claude"), "#!/bin/sh\necho wrong\n").unwrap();
        std::fs::write(
            bin_dir.join("claude.cmd"),
            "@echo off\r\nif defined OPENAI_API_KEY exit /b 80\r\necho USERPROFILE=%USERPROFILE%\r\necho APPDATA=%APPDATA%\r\necho LOCALAPPDATA=%LOCALAPPDATA%\r\necho CLAUDE_CONFIG_DIR=%CLAUDE_CONFIG_DIR%\r\n",
        )
        .unwrap();
        let prepared = settings(root.path())
            .prepare("claude", "claude-code")
            .unwrap();
        assert_eq!(
            prepared.binary.file_name().unwrap(),
            std::ffi::OsStr::new("claude.cmd")
        );
        let output = prepared.command().unwrap().output().await.unwrap();
        assert!(output.status.success());
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(text.contains(&format!(
            "USERPROFILE={}",
            root.path().join("profile").join("home").display()
        )));
        assert!(text.contains(&format!(
            "APPDATA={}",
            root.path().join("profile").join("config").display()
        )));
        assert!(text.contains(&format!(
            "LOCALAPPDATA={}",
            root.path().join("profile").join("data").display()
        )));
        assert!(text.contains(&format!(
            "CLAUDE_CONFIG_DIR={}",
            root.path().join("profile").join("home\\.claude").display()
        )));
    }

    #[test]
    fn concurrent_preparation_uses_one_profile_identity() {
        let root = tempfile::tempdir().unwrap();
        let binary = dummy_binary(root.path());
        let config = settings(root.path());
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let config = config.clone();
                let binary = binary.clone();
                std::thread::spawn(move || {
                    config
                        .prepare(&binary, "codex-app-server")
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
        let binary = dummy_binary(directory.path());
        let config = settings(directory.path());
        let first = config.prepare(&binary, "claude-code").unwrap();
        let other = config.prepare(&binary, "claude-code").unwrap();
        let credential = config.profile_dir.join("home/.claude/test-credential");
        std::fs::write(&credential, "test-only").unwrap();
        let change = first.begin_authentication_change().unwrap();
        assert!(first.command().is_err());
        assert!(other.check_identity().is_err());
        assert!(config.prepare(&binary, "claude-code").is_err());
        assert!(other.begin_authentication_change().is_err());
        change.finish().unwrap();
        let next = config.prepare(&binary, "claude-code").unwrap();
        assert_ne!(first.identity(), next.identity());
        assert_eq!(std::fs::read_to_string(credential).unwrap(), "test-only");
        assert!(next.command().is_ok());
    }

    #[test]
    fn interrupted_authentication_requires_explicit_recovery() {
        let root = tempfile::tempdir().unwrap();
        let binary = dummy_binary(root.path());
        let config = settings(root.path());
        let first = config.prepare(&binary, "claude-code").unwrap();
        drop(first.begin_authentication_change().unwrap());
        assert!(config.prepare(&binary, "claude-code").is_err());
        let recovery = config
            .prepare_for_authentication(&binary, "claude-code")
            .unwrap();
        assert!(recovery.command().is_err());
        assert!(recovery.command_for_authentication().is_ok());
        recovery
            .begin_authentication_change()
            .unwrap()
            .finish()
            .unwrap();
        assert!(config.prepare(&binary, "claude-code").is_ok());
    }

    #[test]
    fn failed_authentication_finalization_keeps_profile_blocked() {
        let root = tempfile::tempdir().unwrap();
        let binary = dummy_binary(root.path());
        let config = settings(root.path());
        let first = config.prepare(&binary, "claude-code").unwrap();
        let change = first.begin_authentication_change().unwrap();
        drop(change);
        let state = read_state(&config.profile_dir.join("authentication")).unwrap();
        assert!(state.pending);
        assert!(config.prepare(&binary, "claude-code").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn ancestor_symlink_above_profile_root_is_allowed() {
        let root = tempfile::tempdir().unwrap();
        let real = root.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = root.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let binary = dummy_binary(&link);
        let config = settings(&link);
        assert!(config.prepare(&binary, "antigravity").is_ok());
        assert!(!link.join("profile/home/.codex").exists());
        assert!(!link.join("profile/home/.claude").exists());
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
        let binary = dummy_binary(directory.path());
        let mut config = settings(directory.path());
        config.allowed_exceptions = vec![IsolationException::SharedKeyring];
        assert!(config.prepare(&binary, "codex-app-server").is_err());
        assert!(config.prepare(&binary, "claude-code").is_err());
        let agy = config.prepare(&binary, "antigravity").unwrap();
        assert!(agy.summary().contains("部分隔离"));
        config.allowed_exceptions = vec![IsolationException::ManagedSettings];
        assert!(
            config
                .prepare(&binary, "claude-code")
                .unwrap()
                .summary()
                .contains("部分隔离")
        );
    }
}

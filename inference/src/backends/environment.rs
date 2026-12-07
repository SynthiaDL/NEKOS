//! Explicit process environments for CLI inference and authentication.
use crate::{Error, Result};
use nekos_contracts::state::Unchecked;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::process::Command;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvironmentChecked {
    backend: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CliEnvironmentWire {
    profile_dir: PathBuf,
    work_dir: PathBuf,
    allowed_exceptions: Vec<IsolationException>,
}

#[derive(Serialize)]
struct CliEnvironmentIdentity<'a> {
    profile_dir: &'a Path,
    work_dir: &'a Path,
    allowed_exceptions: &'a [IsolationException],
}

#[derive(Serialize)]
pub(super) struct EnvironmentIdentityMaterial<'a> {
    policy: &'static str,
    profile: &'a str,
    settings: CliEnvironmentIdentity<'a>,
    path: &'a [u8],
    binary: &'a [u8],
    backend: &'a str,
}

/// Explicit process environment settings for CLI inference and authentication.
///
/// ```compile_fail
/// use nekos_inference::backends::environment::CliEnvironment;
/// fn prepare_unchecked(env: &CliEnvironment) {
///     let _ = env.prepare("claude", "claude-code");
/// }
/// ```
///
/// ```compile_fail
/// use nekos_inference::backends::environment::CheckedCliEnvironment;
/// fn decode_checked(source: &str) {
///     let _: CheckedCliEnvironment = serde_json::from_str(source).unwrap();
/// }
/// ```
///
/// ```compile_fail
/// use nekos_inference::backends::environment::CheckedCliEnvironment;
/// fn mutate_checked(mut env: CheckedCliEnvironment) {
///     env.profile_dir.clear();
/// }
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CliEnvironment<State = Unchecked> {
    profile_dir: PathBuf,
    work_dir: PathBuf,
    allowed_exceptions: Vec<IsolationException>,
    state: State,
}

pub type CheckedCliEnvironment = CliEnvironment<EnvironmentChecked>;

impl<'de> Deserialize<'de> for CliEnvironment<Unchecked> {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let wire = CliEnvironmentWire::deserialize(deserializer)?;
        Ok(Self::new(
            wire.profile_dir,
            wire.work_dir,
            wire.allowed_exceptions,
        ))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum IsolationException {
    SharedKeyring,
    ManagedSettings,
}

impl<State> CliEnvironment<State> {
    pub fn profile_dir(&self) -> &Path {
        &self.profile_dir
    }

    pub fn work_dir(&self) -> &Path {
        &self.work_dir
    }

    pub fn allowed_exceptions(&self) -> &[IsolationException] {
        &self.allowed_exceptions
    }
}

impl CliEnvironment<Unchecked> {
    pub fn new(
        profile_dir: PathBuf,
        work_dir: PathBuf,
        allowed_exceptions: Vec<IsolationException>,
    ) -> Self {
        Self {
            profile_dir,
            work_dir,
            allowed_exceptions,
            state: Unchecked,
        }
    }

    /// Resolve explicit paths without creating directories or starting a process.
    pub fn resolve(mut self, base: &Path, backend: &str) -> Result<CheckedCliEnvironment> {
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
        for path in [&mut self.profile_dir, &mut self.work_dir] {
            if path.as_os_str().is_empty() {
                return Err(Error::InvalidConfiguration(
                    "CLI isolation path must not be empty".into(),
                ));
            }
            if path
                .components()
                .any(|part| matches!(part, std::path::Component::ParentDir))
            {
                return Err(Error::InvalidConfiguration(
                    "CLI isolation paths must not contain ..".into(),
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
        if paths_overlap(&self.profile_dir, &self.work_dir)? {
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
        reject_project_ancestors(&self.work_dir, backend)?;
        Ok(CliEnvironment {
            profile_dir: self.profile_dir,
            work_dir: self.work_dir,
            allowed_exceptions: self.allowed_exceptions,
            state: EnvironmentChecked {
                backend: backend.to_owned(),
            },
        })
    }
}

impl CliEnvironment<EnvironmentChecked> {
    pub fn backend(&self) -> &str {
        &self.state.backend
    }

    pub fn into_unchecked(self) -> CliEnvironment<Unchecked> {
        CliEnvironment {
            profile_dir: self.profile_dir,
            work_dir: self.work_dir,
            allowed_exceptions: self.allowed_exceptions,
            state: Unchecked,
        }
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
        if self.state.backend != backend {
            return Err(Error::InvalidConfiguration(format!(
                "CLI environment was resolved for {} but prepared for {backend}",
                self.state.backend
            )));
        }
        if !cfg!(any(target_os = "linux", target_os = "windows")) {
            return Err(Error::InvalidConfiguration(
                "CLI profile isolation currently supports Linux and Windows only".into(),
            ));
        }
        let path = backend_path(&std::env::var_os("PATH").unwrap_or_default())?;
        let binary = resolve_binary(binary, &path)?;
        let binary = std::path::absolute(binary)?;
        if !binary.is_file() {
            return Err(Error::InvalidConfiguration(
                "CLI binary is not a file".into(),
            ));
        }
        private_directory_root(&self.profile_dir)?;
        private_directory_root(&self.work_dir)?;
        for directory in ["home", "config", "cache", "data", "state", "tmp"] {
            private_directory_under(&self.profile_dir, directory)?;
        }
        match backend {
            "codex-app-server" => private_directory_under(&self.profile_dir, "home/.codex")?,
            "claude-code" => private_directory_under(&self.profile_dir, "home/.claude")?,
            _ => {}
        }
        let authentication = self.profile_dir.join("authentication");
        private_directory_under(&self.profile_dir, "authentication")?;
        let _authentication_lock = authentication_lock(&authentication, false)?;
        let state = load_or_init_state(&authentication)?;
        if !allow_pending_authentication && state.pending {
            return Err(Error::InvalidConfiguration(
                "上次后端认证未完成；请重新执行 login/logout 恢复，暂不可生成".into(),
            ));
        }
        let cwd = self.work_dir.join(&state.identity);
        private_directory_under(&self.work_dir, &state.identity)?;
        let rev = binary_revision(&binary)?;
        let backend_name: String = backend.into();
        let identity = crate::types::configuration_fingerprint(&EnvironmentIdentityMaterial {
            policy: "cli-environment-v5",
            profile: &state.identity,
            settings: CliEnvironmentIdentity {
                profile_dir: &self.profile_dir,
                work_dir: &self.work_dir,
                allowed_exceptions: &self.allowed_exceptions,
            },
            path: path.as_encoded_bytes(),
            binary: binary.as_os_str().as_encoded_bytes(),
            backend: &backend_name,
        });
        Ok(PreparedEnvironment {
            settings: self.clone(),
            path,
            version: Arc::new(super::version::VersionProbeCache::new(rev)),
            binary,
            backend: backend_name,
            profile_identity: state.identity,
            identity,
            cwd,
        })
    }
}

#[derive(Clone, Debug)]
pub struct PreparedEnvironment {
    settings: CheckedCliEnvironment,
    path: std::ffi::OsString,
    binary: PathBuf,
    pub(super) version: Arc<super::version::VersionProbeCache>,
    backend: String,
    profile_identity: String,
    identity: String,
    cwd: PathBuf,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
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

mod auth_guard_sealed {
    pub trait Sealed {}
}

/// Proof that an authentication lock and its pinned working directory guards are held.
pub trait AuthenticationLockGuard: auth_guard_sealed::Sealed {
    #[doc(hidden)]
    fn authentication_dir(&self) -> &Path;
}

/// Holds the shared cross-process authentication status lock and pinned working directories.
#[must_use]
pub struct AuthenticationStatusGuard {
    authentication: PathBuf,
    lock: std::fs::File,
    _directories: Vec<DirectoryGuard>,
}

impl Drop for AuthenticationStatusGuard {
    fn drop(&mut self) {
        let _ = self.lock.unlock();
    }
}

impl auth_guard_sealed::Sealed for AuthenticationStatusGuard {}
impl AuthenticationLockGuard for AuthenticationStatusGuard {
    fn authentication_dir(&self) -> &Path {
        &self.authentication
    }
}

/// Holds the cross-process authentication lock. An unfinished operation leaves
/// a durable marker; only a subsequent authentication operation may recover it.
#[must_use]
pub struct AuthenticationChange {
    authentication: PathBuf,
    identity: String,
    lock: std::fs::File,
    _directories: Vec<DirectoryGuard>,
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

impl auth_guard_sealed::Sealed for AuthenticationChange {}
impl AuthenticationLockGuard for AuthenticationChange {
    fn authentication_dir(&self) -> &Path {
        &self.authentication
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

fn backend_path(path: &std::ffi::OsStr) -> Result<std::ffi::OsString> {
    let directories: Vec<_> = std::env::split_paths(path)
        .filter(|p| p.is_absolute())
        .collect();
    if directories.is_empty() {
        return Err(Error::InvalidConfiguration(
            "NEKOS startup PATH contains no absolute directories".into(),
        ));
    }
    std::env::join_paths(directories)
        .map_err(|e| Error::InvalidConfiguration(format!("invalid startup PATH: {e}")))
}

fn resolve_binary(binary: &str, path: &std::ffi::OsStr) -> Result<PathBuf> {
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
            return Err(Error::InvalidConfiguration(format!(
                "CLI binary {binary:?} has no Windows executable (.exe/.com/.cmd/.bat)"
            )));
        }
        return Ok(candidate.to_path_buf());
    }
    if candidate.file_name() != Some(candidate.as_os_str()) {
        return Err(Error::InvalidConfiguration(format!(
            "CLI binary {binary:?} must be a file name or absolute path"
        )));
    }
    #[cfg(unix)]
    {
        std::env::split_paths(path)
            .map(|p| p.join(binary))
            .find(|p| {
                p.is_file()
                    && nix::unistd::access(p.as_path(), nix::unistd::AccessFlags::X_OK).is_ok()
            })
            .ok_or_else(|| {
                Error::InvalidConfiguration(format!(
                    "CLI binary {binary:?} not found in NEKOS startup PATH"
                ))
            })
    }
    #[cfg(windows)]
    {
        if candidate.extension().is_some() {
            std::env::split_paths(path)
                .map(|p| p.join(binary))
                .find(|p| p.is_file())
                .ok_or_else(|| {
                    Error::InvalidConfiguration(format!(
                        "CLI binary {binary:?} not found in NEKOS startup PATH"
                    ))
                })
        } else {
            // Skip extensionless POSIX sh shims (e.g. npm's `claude` alongside `claude.cmd`).
            std::env::split_paths(path)
                .find_map(|dir| {
                    ["exe", "com", "cmd", "bat"]
                        .into_iter()
                        .map(|ext| dir.join(format!("{binary}.{ext}")))
                        .find(|p| p.is_file())
                })
                .ok_or_else(|| {
                    Error::InvalidConfiguration(format!(
                        "CLI binary {binary:?} not found in NEKOS startup PATH"
                    ))
                })
        }
    }
}

#[cfg(unix)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BinaryRevision {
    target: PathBuf,
    device: u64,
    inode: u64,
    size: u64,
    mtime: [i64; 2],
}

#[cfg(windows)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BinaryRevision {
    target: PathBuf,
    size: u64,
    last_write_time: u64,
}

fn binary_revision(binary: &Path) -> Result<BinaryRevision> {
    let target = std::fs::canonicalize(binary)?;
    let metadata = std::fs::metadata(&target)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(BinaryRevision {
            target,
            device: metadata.dev(),
            inode: metadata.ino(),
            size: metadata.len(),
            mtime: [metadata.mtime(), metadata.mtime_nsec()],
        })
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        Ok(BinaryRevision {
            target,
            size: metadata.file_size(),
            last_write_time: metadata.last_write_time(),
        })
    }
}

/// Spawns `command` in a suspended state, attaches it to a new Job Object before any
/// user code can execute, and then resumes its primary thread.
#[cfg(windows)]
fn spawn_windows_in_job(
    command: &mut Command,
    interactive: bool,
) -> std::io::Result<(tokio::process::Child, nekos_windows_isolation::JobObject)> {
    let mut flags = nekos_windows_isolation::CREATE_NEW_PROCESS_GROUP
        | nekos_windows_isolation::CREATE_SUSPENDED
        | nekos_windows_isolation::DEBUG_ONLY_THIS_PROCESS;
    if !interactive {
        flags |= nekos_windows_isolation::CREATE_NO_WINDOW;
    }
    command.creation_flags(flags);
    let job = nekos_windows_isolation::JobObject::new()?;
    let batch = Path::new(command.as_std().get_program())
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"));
    let mut child = command.spawn().map_err(|err| {
        if err.raw_os_error() == Some(206) {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("Windows process path or command line exceeds the OS limit: {err}"),
            )
        } else {
            err
        }
    })?;
    let pid = child
        .id()
        .ok_or_else(|| std::io::Error::other("spawned child exited before job attachment"))?;
    // No await between spawn and detach: the creating thread owns the debug connection.
    // If NEKOS exits before assignment the kernel kills the still-attached debuggee.
    if let Err(error) = job.assign_pid(pid) {
        let _ = child.start_kill();
        let _ = nekos_windows_isolation::detach_debugger(pid);
        return Err(error);
    }
    let setup = nekos_windows_isolation::detach_debugger(pid).and_then(|()| {
        if batch {
            nekos_windows_isolation::check_batch_pid(pid)?;
        }
        nekos_windows_isolation::resume_process_threads(pid)
    });
    if let Err(error) = setup {
        let _ = job.terminate(1);
        let _ = child.start_kill();
        return Err(error);
    }
    Ok((child, job))
}

/// Launch a configured backend command with a guard for its entire process tree.
pub fn spawn_backend_command(
    command: &mut Command,
    interactive: bool,
) -> std::io::Result<ManagedChild> {
    #[cfg(windows)]
    {
        let (child, job) = spawn_windows_in_job(command, interactive)?;
        Ok(ManagedChild { child, job })
    }
    #[cfg(unix)]
    {
        let _ = interactive;
        command.process_group(0);
        let child = command.spawn()?;
        let pid = child
            .id()
            .and_then(|id| i32::try_from(id).ok())
            .ok_or_else(|| std::io::Error::other("invalid backend process group"))?;
        Ok(ManagedChild {
            child,
            group: UnixProcessGroup(Some(nix::unistd::Pid::from_raw(pid))),
        })
    }
}

#[cfg(unix)]
struct UnixProcessGroup(Option<nix::unistd::Pid>);

#[cfg(unix)]
impl UnixProcessGroup {
    fn terminate(&mut self) -> std::io::Result<()> {
        if let Some(pid) = self.0 {
            match nix::sys::signal::killpg(pid, nix::sys::signal::Signal::SIGKILL) {
                Ok(()) | Err(nix::errno::Errno::ESRCH) => self.0 = None,
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }
}

#[cfg(unix)]
impl Drop for UnixProcessGroup {
    fn drop(&mut self) {
        if let Err(error) = self.terminate() {
            tracing::warn!(%error, "backend process group cleanup failed");
        }
    }
}

/// Child process handle that keeps platform process-tree isolation (e.g. a
/// Windows Job Object) alive for the lifetime of the spawned backend process.
pub struct ManagedChild {
    child: tokio::process::Child,
    #[cfg(windows)]
    job: nekos_windows_isolation::JobObject,
    #[cfg(unix)]
    group: UnixProcessGroup,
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
    /// Signal the group, reap the direct child, and on Windows wait for the job
    /// accounting to reach zero before reporting authentication cleanup complete.
    pub async fn terminate_tree(&mut self) -> std::io::Result<()> {
        #[cfg(unix)]
        self.group.terminate()?;
        #[cfg(windows)]
        self.job.terminate(1)?;
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            self.child.wait().await?;
            #[cfg(windows)]
            while self.job.active_process_count()? != 0 {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            Ok(())
        })
        .await
        .map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "backend tree cleanup timed out",
            )
        })?
    }

    pub async fn wait_with_output(mut self) -> std::io::Result<std::process::Output> {
        use tokio::io::AsyncReadExt;
        async fn read_pipe<T: tokio::io::AsyncRead + Unpin>(
            pipe: Option<T>,
        ) -> std::io::Result<Vec<u8>> {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                pipe.read_to_end(&mut bytes).await?;
            }
            Ok(bytes)
        }
        drop(self.child.stdin.take());
        let stdout = self.child.stdout.take();
        let stderr = self.child.stderr.take();
        let (status, stdout, stderr) = tokio::try_join!(
            async {
                let status = self.child.wait().await?;
                self.terminate_tree().await?;
                Ok(status)
            },
            read_pipe(stdout),
            read_pipe(stderr)
        )?;
        Ok(std::process::Output {
            status,
            stdout,
            stderr,
        })
    }
}

impl PreparedEnvironment {
    pub fn summary(&self) -> String {
        let status = if self.settings.allowed_exceptions.is_empty() {
            if cfg!(windows) && self.backend == "antigravity" {
                "隔离能力待实测（Windows 进程仍可访问当前用户 Credential Manager/DPAPI）"
            } else {
                "隔离能力待实测"
            }
        } else {
            "部分隔离"
        };
        format!(
            "{}：{}；profile={}；工作目录={}；例外={:?}",
            self.backend,
            status,
            self.settings.profile_dir.display(),
            self.cwd.display(),
            self.settings.allowed_exceptions
        )
    }
    /// Keep checked Windows directory objects open through the write or spawn.
    /// Each parent is pinned before a child component is opened or created.
    fn ensure_managed_subdir(&self, subdir: &Path) -> Result<Vec<DirectoryGuard>> {
        let relative = subdir.strip_prefix(&self.cwd).map_err(|_| {
            Error::InvalidConfiguration(format!(
                "CLI working directory escapes managed root: {}",
                subdir.display()
            ))
        })?;
        if !relative
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
        {
            return Err(Error::InvalidConfiguration(
                "invalid managed path component".into(),
            ));
        }
        let mut guards = vec![ensure_private_single_dir(&self.settings.work_dir)?];
        guards.extend(ensure_private_dir_under(&self.cwd, relative)?);
        reject_project_ancestors(subdir, &self.backend)?;
        Ok(guards)
    }

    /// Pin the authenticated working root while creating a new private worker directory.
    pub(super) fn create_worker_directory(&self) -> std::io::Result<super::cli::WorkerDirectory> {
        let _guards = self
            .ensure_managed_subdir(&self.cwd)
            .map_err(std::io::Error::other)?;
        super::cli::WorkerDirectory::create(&self.cwd)
    }

    pub(super) fn write_managed_file(&self, file: &Path, content: &[u8]) -> std::io::Result<()> {
        use std::io::Write;
        let parent = file
            .parent()
            .ok_or_else(|| std::io::Error::other("missing managed directory"))?;
        let _directories = self
            .ensure_managed_subdir(parent)
            .map_err(std::io::Error::other)?;
        check_no_symlink(file).map_err(std::io::Error::other)?;
        // Replace the directory entry itself. Never open an existing destination
        // for writing, including a link swapped in after the metadata check.
        let mut staged = tempfile::NamedTempFile::new_in(parent)?;
        staged.write_all(content)?;
        staged.persist(file)?;
        Ok(())
    }
    /// Acquire the shared authentication status lock and pin managed directories
    /// before building an authentication status command.
    pub fn authentication_status_lock(&self) -> Result<AuthenticationStatusGuard> {
        let authentication = self.settings.profile_dir.join("authentication");
        let lock = authentication_lock(&authentication, false)?;
        self.validate_identity_under_authentication_lock(true)?;
        let directories = self.ensure_managed_subdir(&self.cwd)?;
        Ok(AuthenticationStatusGuard {
            authentication,
            lock,
            _directories: directories,
        })
    }
    /// Credential-changing operations acquire the exclusive lock, pin managed directories,
    /// validate command environment preconditions, and rotate the profile generation before
    /// invoking the upstream CLI, including failed or cancelled login attempts.
    pub fn begin_authentication_change(&self) -> Result<AuthenticationChange> {
        let authentication = self.settings.profile_dir.join("authentication");
        let lock = authentication_lock(&authentication, true)?;
        self.validate_identity_under_authentication_lock(true)?;
        let directories = self.ensure_managed_subdir(&self.cwd)?;
        let _ = self.build_command_inner()?;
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
            _directories: directories,
        })
    }
    pub(super) fn backend_name(&self) -> &str {
        &self.backend
    }
    pub fn check_identity(&self) -> Result<()> {
        let authentication = self.settings.profile_dir.join("authentication");
        let _lock = authentication_lock(&authentication, false)?;
        self.validate_identity_under_authentication_lock(false)
    }
    /// Observe lightweight metadata of the configured CLI executable without
    /// blocking active calls. Logs a warning once per observed disk change so
    /// version probing can refresh while running sessions continue smoothly.
    pub(super) fn observe_binary_revision(&self) -> Option<BinaryRevision> {
        let current = match binary_revision(&self.binary) {
            Ok(revision) => revision,
            Err(error) => {
                tracing::warn!(
                    backend = %self.backend,
                    binary = %self.binary.display(),
                    %error,
                    "failed to inspect external CLI binary metadata"
                );
                return None;
            }
        };
        Some(current)
    }

    fn validate_identity_under_authentication_lock(
        &self,
        allow_pending_authentication: bool,
    ) -> Result<()> {
        let state = read_state(&self.settings.profile_dir.join("authentication"))?;
        if state.identity != self.profile_identity {
            return Err(Error::InvalidConfiguration(
                "后端登录状态已变更，请重新启动 NEKOS；旧进程和会话不可复用".into(),
            ));
        }
        if !allow_pending_authentication && state.pending {
            return Err(Error::InvalidConfiguration(
                "上次后端认证未完成；请重新执行 login/logout 恢复，暂不可生成".into(),
            ));
        }
        if managed_settings_exists(&self.backend)?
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
    pub fn identity(&self) -> &str {
        &self.identity
    }
    pub(super) fn identity_material(&self) -> EnvironmentIdentityMaterial<'_> {
        EnvironmentIdentityMaterial {
            policy: "cli-environment-v5",
            profile: &self.profile_identity,
            settings: CliEnvironmentIdentity {
                profile_dir: &self.settings.profile_dir,
                work_dir: &self.settings.work_dir,
                allowed_exceptions: &self.settings.allowed_exceptions,
            },
            path: self.path.as_encoded_bytes(),
            binary: self.binary.as_os_str().as_encoded_bytes(),
            backend: &self.backend,
        }
    }
    pub fn command(&self) -> Result<Command> {
        self.build_command_with_authentication_policy(false)
    }
    /// Build an authentication command while holding an active authentication lock
    /// and pinned working directory guards obtained from this environment.
    pub fn command_for_authentication(
        &self,
        guard: &impl AuthenticationLockGuard,
    ) -> Result<Command> {
        if guard.authentication_dir() != self.settings.profile_dir.join("authentication") {
            return Err(Error::InvalidConfiguration(
                "authentication lock does not match prepared CLI profile".into(),
            ));
        }
        self.build_command_inner()
    }
    /// Attribute a probed version only when the executable stays stable through spawn.
    pub(super) async fn spawn_versioned(
        &self,
        configure: impl FnOnce(&mut Command) -> Result<()>,
    ) -> Result<(ManagedChild, Option<String>)> {
        let before = self.observe_binary_revision();
        let status = self.version.probe_or_refresh(self).await;
        let child = self.spawn(configure)?;
        let version = if before.is_some() && before == self.observe_binary_revision() {
            status.version_string()
        } else {
            None
        };
        Ok((child, version))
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
        let cwd = command.as_std().get_current_dir().ok_or_else(|| {
            Error::InvalidConfiguration("missing backend working directory".into())
        })?;
        let _directories = self.ensure_managed_subdir(cwd)?;
        Ok(spawn_backend_command(&mut command, false)?)
    }
    fn build_command_with_authentication_policy(
        &self,
        allow_pending_authentication: bool,
    ) -> Result<Command> {
        let authentication = self.settings.profile_dir.join("authentication");
        let _lock = authentication_lock(&authentication, false)?;
        self.validate_identity_under_authentication_lock(allow_pending_authentication)?;
        reject_project_ancestors(&self.cwd, &self.backend)?;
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
            .env("PATH", &self.path)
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
                command
                    .env("CODEX_HOME", root.join("home").join(".codex"))
                    .env("GIT_CEILING_DIRECTORIES", &self.settings.work_dir);
            }
            "claude-code" => {
                command.env("CLAUDE_CONFIG_DIR", root.join("home").join(".claude"));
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

#[cfg(any(windows, test))]
fn claude_windows_file_managed_settings_exists(program_files: &Path) -> std::io::Result<bool> {
    let dir = program_files.join("ClaudeCode");
    for name in ["managed-settings.json", "managed-mcp.json"] {
        match std::fs::metadata(dir.join(name)) {
            Ok(metadata) if metadata.is_file() => return Ok(true),
            Ok(_) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
    }
    let entries = match std::fs::read_dir(dir.join("managed-settings.d")) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    for entry in entries {
        let path = entry?.path();
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("json"))
            && !path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .starts_with('.')
            && std::fs::metadata(path)?.is_file()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn managed_settings_exists(backend: &str) -> std::io::Result<bool> {
    #[cfg(unix)]
    {
        let managed = match backend {
            "claude-code" => Some("/etc/claude-code"),
            "codex-app-server" => Some("/etc/codex"),
            _ => None,
        };
        managed.map_or(Ok(false), |path| Path::new(path).try_exists())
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
            "claude-code" => Ok(
                nekos_windows_isolation::has_claude_registry_managed_settings()?
                    || claude_windows_file_managed_settings_exists(&program_files)?,
            ),
            "codex-app-server" => Ok(program_data.join("codex").try_exists()?
                || program_data.join("OpenAI").join("Codex").try_exists()?),
            _ => Ok(false),
        }
    }
}

fn resolve_physical_path(path: &Path) -> std::io::Result<PathBuf> {
    let mut existing = path.to_path_buf();
    let mut suffix = Vec::new();
    while !existing.try_exists()? {
        let Some(name) = existing.file_name() else {
            break;
        };
        suffix.push(name.to_os_string());
        if !existing.pop() {
            break;
        }
    }
    let mut resolved = if existing.try_exists()? {
        std::fs::canonicalize(&existing)?
    } else {
        existing
    };
    for part in suffix.into_iter().rev() {
        resolved.push(part);
    }
    Ok(resolved)
}

fn normalized_components(path: &Path) -> Vec<String> {
    path.components()
        .map(|component| {
            let text = component.as_os_str().to_string_lossy();
            #[cfg(windows)]
            {
                text.to_lowercase()
            }
            #[cfg(not(windows))]
            {
                text.into_owned()
            }
        })
        .collect()
}

fn components_overlap(a: &[String], b: &[String]) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

/// Returns `true` if `a` and `b` are the same directory or one is an ancestor of the other,
/// checking both lexical paths and resolved physical paths (resolving symlinks/junctions and
/// case aliases on Windows).
pub fn paths_overlap(a: &Path, b: &Path) -> Result<bool> {
    if a.starts_with(b) || b.starts_with(a) {
        return Ok(true);
    }
    let a_phys = resolve_physical_path(a)?;
    let b_phys = resolve_physical_path(b)?;
    Ok(components_overlap(
        &normalized_components(&a_phys),
        &normalized_components(&b_phys),
    ))
}

fn forbidden_ancestor_markers(backend: &str) -> Result<&'static [&'static [&'static str]]> {
    const CODEX_MARKERS: &[&[&str]] = &[&[".git"]];
    const CLAUDE_MARKERS: &[&[&str]] = &[&[".git"], &[".claude", "skills"]];
    const ANTIGRAVITY_MARKERS: &[&[&str]] = &[
        &[".git"],
        &[".hg"],
        &[".jj"],
        &[".citc"],
        &[".repo"],
        &[".codeium.yaml"],
        &[".codeium.yml"],
        &["codeium.yaml"],
        &["codeium.yml"],
    ];
    match backend {
        "codex-app-server" => Ok(CODEX_MARKERS),
        "claude-code" => Ok(CLAUDE_MARKERS),
        "antigravity" => Ok(ANTIGRAVITY_MARKERS),
        _ => Err(Error::InvalidConfiguration("unknown CLI backend".into())),
    }
}

fn reject_project_ancestors(path: &Path, backend: &str) -> Result<()> {
    let markers = forbidden_ancestor_markers(backend)?;
    let physical = resolve_physical_path(path)?;
    for candidate in [path, physical.as_path()] {
        for ancestor in candidate.ancestors() {
            for parts in markers {
                let mut marker = ancestor.to_path_buf();
                for part in *parts {
                    marker.push(part);
                }
                if marker.try_exists()? {
                    return Err(Error::InvalidConfiguration(format!(
                        "CLI work directory has project/configuration ancestor {}",
                        marker.display()
                    )));
                }
            }
        }
    }
    Ok(())
}

fn check_no_symlink(path: &Path) -> Result<()> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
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
    Ok(())
}

#[cfg(windows)]
type DirectoryGuard = nekos_windows_isolation::PrivateDirectory;
#[cfg(unix)]
struct DirectoryGuard;

fn ensure_private_single_dir(path: &Path) -> Result<DirectoryGuard> {
    check_no_symlink(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let mut builder = std::fs::DirBuilder::new();
        builder.mode(0o700);
        match builder.create(path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
        check_no_symlink(path)?;
        let metadata = std::fs::symlink_metadata(path)?;
        if !metadata.is_dir() {
            return Err(Error::InvalidConfiguration(format!(
                "CLI path is not a directory: {}",
                path.display()
            )));
        }
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(Error::InvalidConfiguration(format!(
                "CLI directory must have private permissions: {}",
                path.display()
            )));
        }
        Ok(DirectoryGuard)
    }
    #[cfg(windows)]
    {
        let created = nekos_windows_isolation::create_private_directory(path)?;
        if !created {
            check_no_symlink(path)?;
        }
        nekos_windows_isolation::open_private_directory(path).map_err(|error| {
            Error::InvalidConfiguration(format!(
                "CLI directory must have private permissions: {}: {error}",
                path.display()
            ))
        })
    }
}

/// Create `root` and any missing parent components step-by-step without recursive
/// directory creation, checking every newly created component and `root` itself for
/// symlinks/reparse points and private permissions. Pre-existing host symlinks strictly
/// above `root` (e.g. a symlinked home or temp root) remain allowed.
fn private_directory_root(root: &Path) -> Result<()> {
    let mut existing = root.to_path_buf();
    let mut missing = Vec::new();
    while match std::fs::symlink_metadata(&existing) {
        Ok(_) => false,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
        Err(error) => return Err(error.into()),
    } {
        let Some(name) = existing.file_name() else {
            break;
        };
        missing.push(name.to_os_string());
        if !existing.pop() {
            break;
        }
    }
    if missing.is_empty() {
        ensure_private_single_dir(root)?;
        return Ok(());
    }
    let mut current = std::fs::canonicalize(&existing)?;
    for part in missing.into_iter().rev() {
        current.push(part);
        ensure_private_single_dir(&current)?;
    }
    Ok(())
}

/// Ensure `root` and every intermediate and leaf component of `relative` (existing or
/// newly created) is a private non-symlink directory, keeping Windows directory guards open.
fn ensure_private_dir_under(root: &Path, relative: impl AsRef<Path>) -> Result<Vec<DirectoryGuard>> {
    let mut guards = vec![ensure_private_single_dir(root)?];
    let mut current = root.to_path_buf();
    for component in relative.as_ref().components() {
        if !matches!(component, std::path::Component::Normal(_)) {
            return Err(Error::InvalidConfiguration(
                "invalid managed path component".into(),
            ));
        }
        current.push(component);
        guards.push(ensure_private_single_dir(&current)?);
    }
    Ok(guards)
}

fn private_directory_under(root: &Path, relative: impl AsRef<Path>) -> Result<()> {
    ensure_private_dir_under(root, relative).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_binary(root: &Path) -> String {
        let bin_dir = root.join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let path = bin_dir.join("dummy-cli.exe");
        std::fs::write(&path, "dummy").unwrap();
        path.to_str().unwrap().to_string()
    }

    fn settings(root: &Path) -> CliEnvironment {
        CliEnvironment::new(root.join("profile"), root.join("work"), vec![])
    }

    fn resolve_and_prepare(
        env: CliEnvironment,
        binary: &str,
        backend: &str,
    ) -> Result<PreparedEnvironment> {
        env.resolve(Path::new("."), backend)?
            .prepare(binary, backend)
    }

    #[test]
    fn startup_path_filters_relative_entries_and_preserves_program_precedence() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let filename = format!("nekos-test-cli{}", std::env::consts::EXE_SUFFIX);
        for directory in [first.path(), second.path()] {
            let dest = directory.join(&filename);
            std::fs::write(&dest, "stub").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(dest, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        for (a, b) in [(first.path(), second.path()), (second.path(), first.path())] {
            let raw = std::env::join_paths([Path::new(""), a, Path::new("relative"), b]).unwrap();
            let path = backend_path(&raw).unwrap();
            assert_eq!(std::env::split_paths(&path).collect::<Vec<_>>(), [a, b]);
            assert_eq!(
                resolve_binary("nekos-test-cli", &path).unwrap(),
                a.join(&filename)
            );
            let error = resolve_binary("missing-cli", &path).unwrap_err();
            assert!(error.to_string().contains("NEKOS startup PATH"));
        }
    }

    #[test]
    fn profile_identity_persists_and_environments_are_separate() {
        let root = tempfile::tempdir().unwrap();
        let binary = dummy_binary(root.path());
        let config = settings(root.path())
            .resolve(Path::new("."), "claude-code")
            .unwrap();
        let first = config.prepare(&binary, "claude-code").unwrap();
        let second = config.prepare(&binary, "claude-code").unwrap();
        assert_eq!(first.identity(), second.identity());
        let other = tempfile::tempdir().unwrap();
        let other_binary = dummy_binary(other.path());
        assert_ne!(
            first.identity(),
            resolve_and_prepare(settings(other.path()), &other_binary, "claude-code")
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

        // Non-VCS personal directories (.claude/.codex/.gemini) and plain
        // instruction files without a VCS root are allowed under $HOME-like roots.
        std::fs::create_dir_all(root.path().join(".claude")).unwrap();
        std::fs::write(root.path().join(".claude/settings.json"), "{}").unwrap();
        std::fs::create_dir_all(root.path().join(".codex")).unwrap();
        std::fs::write(root.path().join(".codex/config.toml"), "").unwrap();
        std::fs::create_dir_all(root.path().join(".gemini")).unwrap();
        std::fs::write(root.path().join(".gemini/settings.json"), "{}").unwrap();
        std::fs::write(root.path().join("AGENTS.md"), "home note").unwrap();
        std::fs::write(root.path().join("CLAUDE.md"), "home note").unwrap();
        for backend in ["codex-app-server", "antigravity", "claude-code"] {
            assert!(
                resolve_and_prepare(settings(root.path()), &binary, backend).is_ok(),
                "{backend} should allow non-VCS home-style markers"
            );
        }

        // .claude/skills is conservatively rejected for claude-code, allowed for others.
        std::fs::create_dir_all(root.path().join(".claude/skills")).unwrap();
        assert!(resolve_and_prepare(settings(root.path()), &binary, "claude-code").is_err());
        assert!(resolve_and_prepare(settings(root.path()), &binary, "antigravity").is_ok());
        assert!(resolve_and_prepare(settings(root.path()), &binary, "codex-app-server").is_ok());
        std::fs::remove_dir_all(root.path().join(".claude/skills")).unwrap();

        // Antigravity-specific unbounded config / VCS markers.
        for marker in [".codeium.yaml", ".hg", ".jj"] {
            let marker_path = root.path().join(marker);
            std::fs::write(&marker_path, "canary").unwrap();
            assert!(
                resolve_and_prepare(settings(root.path()), &binary, "antigravity").is_err(),
                "antigravity must reject ancestor {marker}"
            );
            assert!(
                resolve_and_prepare(settings(root.path()), &binary, "codex-app-server").is_ok(),
                "codex-app-server should ignore antigravity marker {marker}"
            );
            std::fs::remove_file(&marker_path).unwrap();
        }

        // .git is rejected for every CLI backend.
        std::fs::create_dir_all(root.path().join(".git")).unwrap();
        for backend in ["codex-app-server", "antigravity", "claude-code"] {
            assert!(
                resolve_and_prepare(settings(root.path()), &binary, backend).is_err(),
                "{backend} must reject ancestor .git"
            );
        }
        std::fs::remove_dir_all(root.path().join(".git")).unwrap();

        let config = CliEnvironment::new(
            root.path().join("profile"),
            root.path().join("profile/work"),
            vec![],
        );
        assert!(config.resolve(Path::new("."), "claude-code").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_profiles() {
        let root = tempfile::tempdir().unwrap();
        let binary = dummy_binary(root.path());
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), root.path().join("profile")).unwrap();
        assert!(resolve_and_prepare(settings(root.path()), &binary, "claude-code").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_intermediate_directories_and_creates_private_ancestors() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().unwrap();
        let binary = dummy_binary(root.path());
        let outside = tempfile::tempdir().unwrap();

        // 1. Symlinked intermediate directory inside profile_dir must be rejected before creating children.
        let profile = root.path().join("profile");
        let work = root.path().join("work");
        private_directory_root(&profile).unwrap();
        std::os::unix::fs::symlink(outside.path(), profile.join("home")).unwrap();
        assert!(private_directory_under(&profile, "home/.codex").is_err());
        assert!(!outside.path().join(".codex").exists());
        let env = CliEnvironment::new(profile, work, vec![])
            .resolve(root.path(), "codex-app-server")
            .unwrap();
        assert!(env.prepare(&binary, "codex-app-server").is_err());
        assert!(!outside.path().join(".codex").exists());

        // 2. Symlinked intermediate directory inside managed work_dir must be rejected.
        let clean = tempfile::tempdir().unwrap();
        let clean_bin = dummy_binary(clean.path());
        let prepared = resolve_and_prepare(settings(clean.path()), &clean_bin, "claude-code")
            .unwrap();
        let mid_link = prepared.work_dir().join("mid");
        std::os::unix::fs::symlink(outside.path(), &mid_link).unwrap();
        assert!(
            prepared
                .ensure_managed_subdir(&mid_link.join("leaf"))
                .is_err()
        );
        assert!(!outside.path().join("leaf").exists());

        // 3. Newly created nested root components must all be private (0o700).
        let nested_root = clean.path().join("nested_a/nested_b/profile_leaf");
        private_directory_root(&nested_root).unwrap();
        for dir in [
            clean.path().join("nested_a"),
            clean.path().join("nested_a/nested_b"),
            nested_root,
        ] {
            let mode = std::fs::symlink_metadata(&dir).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "{} must be private", dir.display());
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn child_receives_only_explicit_environment() {
        let root = tempfile::tempdir().unwrap();
        let prepared = resolve_and_prepare(settings(root.path()), "/usr/bin/env", "claude-code")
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

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn cancelling_output_collection_kills_descendant_holding_pipe() {
        let root = tempfile::tempdir().unwrap();
        let pid_file = root.path().join("pid");
        let prepared = resolve_and_prepare(settings(root.path()), "/bin/sh", "claude-code")
            .unwrap();
        let child = prepared
            .spawn(|command| {
                command
                    .args(["-c", "/bin/sleep 60 & echo $! > \"$1\"; wait", "sh"])
                    .arg(&pid_file)
                    .stdout(std::process::Stdio::piped());
                Ok(())
            })
            .unwrap();
        let task = tokio::spawn(child.wait_with_output());
        let pause = std::time::Duration::from_millis(10);
        let deadline = std::time::Duration::from_secs(5);
        let pid = tokio::time::timeout(deadline, async {
            loop {
                if let Ok(text) = std::fs::read_to_string(&pid_file)
                    && let Ok(pid) = text.trim().parse::<u32>()
                {
                    break pid;
                }
                tokio::time::sleep(pause).await;
            }
        })
        .await
        .unwrap();
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        tokio::time::timeout(deadline, async {
            while let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
                if stat.split_whitespace().nth(2) == Some("Z") {
                    break;
                }
                tokio::time::sleep(pause).await;
            }
        })
        .await
        .expect("backend descendant survived cancellation");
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
        let prepared = resolve_and_prepare(
            settings(root.path()),
            bin_dir.join("claude").to_str().unwrap(),
            "claude-code",
        )
        .unwrap();
        assert_eq!(
            prepared.binary.file_name().unwrap(),
            std::ffi::OsStr::new("claude.cmd")
        );
        let output = prepared
            .spawn(|command| {
                command
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped());
                Ok(())
            })
            .unwrap()
            .wait_with_output()
            .await
            .unwrap();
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
            root.path()
                .join("profile")
                .join("home")
                .join(".claude")
                .display()
        )));
    }

    #[cfg(windows)]
    #[test]
    fn windows_absolute_path_rejects_extensionless_posix_shim_without_windows_binary() {
        let root = tempfile::tempdir().unwrap();
        let bin_dir = root.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let shim = bin_dir.join("claude");
        std::fs::write(&shim, "#!/bin/sh\necho posix\n").unwrap();
        let err = resolve_binary(shim.to_str().unwrap(), bin_dir.as_os_str()).unwrap_err();
        assert!(err.to_string().contains("Windows executable"), "{err}");

        let cmd = bin_dir.join("claude.cmd");
        std::fs::write(&cmd, "@echo off\r\n").unwrap();
        let resolved = resolve_binary(shim.to_str().unwrap(), bin_dir.as_os_str()).unwrap();
        assert_eq!(resolved, cmd);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn windows_managed_child_drop_reaps_descendant_tree() {
        let root = tempfile::tempdir().unwrap();
        let bin_dir = root.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let launcher = bin_dir.join("spawn-tree.cmd");
        std::fs::write(
            &launcher,
            "@echo off\r\n\"%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe\" -NoProfile -NonInteractive -Command \"[Console]::WriteLine($PID); [Threading.Thread]::Sleep(120000)\"\r\n",
        )
        .unwrap();
        let prepared = resolve_and_prepare(
            settings(root.path()),
            launcher.to_str().unwrap(),
            "claude-code",
        )
        .unwrap();
        let mut child = prepared
            .spawn(|command| {
                command
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::inherit());
                Ok(())
            })
            .unwrap();
        use tokio::io::{AsyncBufReadExt, BufReader};
        let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
        let descendant_pid: u32 =
            tokio::time::timeout(std::time::Duration::from_secs(60), output.next_line())
                .await
                .expect("PowerShell did not publish its PID within 60 seconds")
                .expect("failed to read launcher stdout")
                .expect("launcher closed stdout before publishing a descendant PID; see stderr")
                .trim()
                .parse()
                .expect("expected a numeric PowerShell PID");
        assert_ne!(
            Some(descendant_pid),
            child.id(),
            "expected a descendant of the batch launcher"
        );
        assert!(nekos_windows_isolation::is_process_alive(descendant_pid).unwrap());
        drop(child);
        let exit_deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while nekos_windows_isolation::is_process_alive(descendant_pid).unwrap() {
            assert!(
                std::time::Instant::now() < exit_deadline,
                "descendant process {descendant_pid} survived ManagedChild drop"
            );
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    }

    #[test]
    fn rejects_parent_dir_before_absolute_normalization() {
        let root = tempfile::tempdir().unwrap();
        let config = CliEnvironment::new(
            root.path().join("profile"),
            PathBuf::from("../escaped-work"),
            vec![],
        );
        assert!(config.resolve(root.path(), "claude-code").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_aliased_overlap_and_project_ancestors() {
        let root = tempfile::tempdir().unwrap();
        let real = root.path().join("real");
        std::fs::create_dir_all(&real).unwrap();
        let alias = root.path().join("alias");
        std::os::unix::fs::symlink(&real, &alias).unwrap();

        assert!(paths_overlap(&real.join("profile"), &alias.join("profile")).unwrap());

        std::fs::create_dir_all(real.join(".git")).unwrap();
        assert!(reject_project_ancestors(&alias.join("work"), "claude-code").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn managed_subdir_and_file_target_reject_symlinks() {
        let root = tempfile::tempdir().unwrap();
        let binary = dummy_binary(root.path());
        let prepared = resolve_and_prepare(settings(root.path()), &binary, "claude-code").unwrap();
        let outside = tempfile::tempdir().unwrap();
        let escaped_dir = prepared.work_dir().join("inference-link");
        std::os::unix::fs::symlink(outside.path(), &escaped_dir).unwrap();
        assert!(prepared.ensure_managed_subdir(&escaped_dir).is_err());

        let valid_dir = prepared.work_dir().join("inference-valid");
        prepared.ensure_managed_subdir(&valid_dir).unwrap();
        let escaped_file = valid_dir.join("system.txt");
        std::os::unix::fs::symlink(outside.path().join("target.txt"), &escaped_file).unwrap();
        assert!(
            prepared
                .write_managed_file(&escaped_file, b"must be refused")
                .is_err()
        );
    }

    #[cfg(windows)]
    #[test]
    fn lightweight_binary_revision_tracks_size_change_without_hashing() {
        let root = tempfile::tempdir().unwrap();
        let binary = root.path().join("binary.exe");
        std::fs::write(&binary, "aaaa").unwrap();
        let first = binary_revision(&binary).unwrap();
        std::fs::write(&binary, "aaaaaa").unwrap();
        let second = binary_revision(&binary).unwrap();
        assert_ne!(first, second);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn batch_limit_counts_percent_expansion_before_execution() {
        let root = tempfile::tempdir().unwrap();
        let script = root.path().join("length.cmd");
        std::fs::write(&script, "@exit /b 0").unwrap();
        let prepared = resolve_and_prepare(
            settings(root.path()),
            script.to_str().unwrap(),
            "claude-code",
        )
        .unwrap();
        let launch = |arg: &str| {
            prepared.spawn(|command| {
                command.arg(arg);
                Ok(())
            })
        };
        assert!(
            launch(&"a".repeat(7000))
                .unwrap()
                .wait()
                .await
                .unwrap()
                .success()
        );
        let error = launch(&"%".repeat(1200)).err().unwrap();
        assert!(error.to_string().contains("8191"), "{error}");
    }

    #[test]
    fn claude_windows_file_managed_settings_distinguishes_policy_files_from_empty_dirs() {
        let root = tempfile::tempdir().unwrap();
        let program_files = root.path().join("Program Files");
        let claude_dir = program_files.join("ClaudeCode");
        let drop_in = claude_dir.join("managed-settings.d");
        std::fs::create_dir_all(&drop_in).unwrap();

        // Empty ClaudeCode and managed-settings.d directories must not trigger.
        assert!(!claude_windows_file_managed_settings_exists(&program_files).unwrap());

        // Non-json files in managed-settings.d must not trigger.
        std::fs::write(drop_in.join("README.txt"), "note").unwrap();
        assert!(!claude_windows_file_managed_settings_exists(&program_files).unwrap());

        // A .json drop-in file must trigger.
        let drop_in_policy = drop_in.join("10-org.json");
        std::fs::write(&drop_in_policy, "{}").unwrap();
        assert!(claude_windows_file_managed_settings_exists(&program_files).unwrap());
        std::fs::remove_file(&drop_in_policy).unwrap();

        // managed-settings.json must trigger.
        let main_policy = claude_dir.join("managed-settings.json");
        std::fs::write(&main_policy, "{}").unwrap();
        assert!(claude_windows_file_managed_settings_exists(&program_files).unwrap());
        std::fs::remove_file(&main_policy).unwrap();

        // managed-mcp.json must trigger.
        let mcp_policy = claude_dir.join("managed-mcp.json");
        std::fs::write(&mcp_policy, "{}").unwrap();
        assert!(claude_windows_file_managed_settings_exists(&program_files).unwrap());
    }

    #[test]
    fn concurrent_preparation_uses_one_profile_identity() {
        let root = tempfile::tempdir().unwrap();
        let binary = dummy_binary(root.path());
        let config = settings(root.path())
            .resolve(Path::new("."), "codex-app-server")
            .unwrap();
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let config = config.clone();
                let binary = binary.clone();
                std::thread::spawn(move || {
                    config
                        .prepare(&binary, "codex-app-server")
                        .unwrap()
                        .identity()
                        .to_owned()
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
        let config = settings(directory.path())
            .resolve(Path::new("."), "claude-code")
            .unwrap();
        let first = config.prepare(&binary, "claude-code").unwrap();
        let other = config.prepare(&binary, "claude-code").unwrap();
        let credential = config.profile_dir().join("home/.claude/test-credential");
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
        let config = settings(root.path())
            .resolve(Path::new("."), "claude-code")
            .unwrap();
        let first = config.prepare(&binary, "claude-code").unwrap();
        drop(first.begin_authentication_change().unwrap());
        assert!(config.prepare(&binary, "claude-code").is_err());
        let recovery = config
            .prepare_for_authentication(&binary, "claude-code")
            .unwrap();
        assert!(recovery.command().is_err());
        let status_guard = recovery.authentication_status_lock().unwrap();
        assert!(recovery.command_for_authentication(&status_guard).is_ok());
        drop(status_guard);
        let change = recovery.begin_authentication_change().unwrap();
        assert!(recovery.command_for_authentication(&change).is_ok());
        change.finish().unwrap();
        assert!(config.prepare(&binary, "claude-code").is_ok());
    }

    #[test]
    fn failed_authentication_finalization_keeps_profile_blocked() {
        let root = tempfile::tempdir().unwrap();
        let binary = dummy_binary(root.path());
        let config = settings(root.path())
            .resolve(Path::new("."), "claude-code")
            .unwrap();
        let first = config.prepare(&binary, "claude-code").unwrap();
        let change = first.begin_authentication_change().unwrap();
        drop(change);
        let state = read_state(&config.profile_dir().join("authentication")).unwrap();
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
        let config = settings(&link)
            .resolve(Path::new("."), "antigravity")
            .unwrap();
        assert!(config.prepare(&binary, "antigravity").is_ok());
        assert!(!link.join("profile/home/.codex").exists());
        assert!(!link.join("profile/home/.claude").exists());
    }

    #[test]
    fn binary_replacement_refreshes_observation_without_invalidating_client() {
        let root = tempfile::tempdir().unwrap();
        let binary = root.path().join("binary.exe");
        std::fs::write(&binary, "first").unwrap();
        let config = settings(root.path())
            .resolve(Path::new("."), "claude-code")
            .unwrap();
        let first = config
            .prepare(binary.to_str().unwrap(), "claude-code")
            .unwrap();
        let initial_rev = first.observe_binary_revision().unwrap();

        #[cfg(unix)]
        {
            // Mutating st_ctime via hard-link/unlink must not look like a binary update.
            let hard_link = root.path().join("binary-hardlink.exe");
            std::fs::hard_link(&binary, &hard_link).unwrap();
            std::fs::remove_file(&hard_link).unwrap();
            assert_eq!(first.observe_binary_revision().unwrap(), initial_rev);
        }

        std::fs::write(&binary, "replacement-longer").unwrap();
        assert!(first.check_identity().is_ok());
        assert_ne!(first.observe_binary_revision().unwrap(), initial_rev);
        let next = config
            .prepare(binary.to_str().unwrap(), "claude-code")
            .unwrap();
        assert_eq!(first.identity(), next.identity());
    }

    #[test]
    fn codex_command_sets_codex_home_and_git_ceiling_directories() {
        let root = tempfile::tempdir().unwrap();
        let binary = dummy_binary(root.path());
        let config = settings(root.path())
            .resolve(Path::new("."), "codex-app-server")
            .unwrap();
        let prepared = config.prepare(&binary, "codex-app-server").unwrap();
        let command = prepared.command().unwrap();
        let env: std::collections::BTreeMap<_, _> = command.as_std().get_envs().collect();
        assert_eq!(
            env[std::ffi::OsStr::new("CODEX_HOME")].unwrap(),
            root.path().join("profile/home/.codex")
        );
        assert_eq!(
            env[std::ffi::OsStr::new("GIT_CEILING_DIRECTORIES")].unwrap(),
            root.path().join("work")
        );
    }

    #[test]
    fn check_identity_tolerates_transient_ancestor_git_while_spawn_rejects() {
        let root = tempfile::tempdir().unwrap();
        let binary = dummy_binary(root.path());
        let prepared = resolve_and_prepare(settings(root.path()), &binary, "codex-app-server")
            .unwrap();
        std::fs::create_dir_all(root.path().join(".git")).unwrap();
        assert!(prepared.check_identity().is_ok());
        assert!(prepared.command().is_err());
        assert!(prepared.spawn(|_| Ok(())).is_err());
    }

    #[test]
    fn exceptions_are_explicit_and_backend_scoped() {
        let directory = tempfile::tempdir().unwrap();
        let binary = dummy_binary(directory.path());
        let shared_keyring = CliEnvironment::new(
            directory.path().join("profile"),
            directory.path().join("work"),
            vec![IsolationException::SharedKeyring],
        );
        assert!(
            shared_keyring
                .clone()
                .resolve(Path::new("."), "codex-app-server")
                .is_err()
        );
        assert!(
            shared_keyring
                .clone()
                .resolve(Path::new("."), "claude-code")
                .is_err()
        );
        let agy_checked = shared_keyring
            .resolve(Path::new("."), "antigravity")
            .unwrap();
        // Resolved environment cannot be prepared for a different backend.
        assert!(agy_checked.prepare(&binary, "claude-code").is_err());
        let agy = agy_checked.prepare(&binary, "antigravity").unwrap();
        assert!(agy.summary().contains("部分隔离"));

        let managed = CliEnvironment::new(
            directory.path().join("profile"),
            directory.path().join("work"),
            vec![IsolationException::ManagedSettings],
        );
        assert!(
            managed
                .clone()
                .resolve(Path::new("."), "antigravity")
                .is_err()
        );
        assert!(
            managed
                .resolve(Path::new("."), "claude-code")
                .unwrap()
                .prepare(&binary, "claude-code")
                .unwrap()
                .summary()
                .contains("部分隔离")
        );
    }

    #[test]
    fn profile_state_rejects_unknown_fields() {
        let valid_id = uuid::Uuid::now_v7().to_string();
        let ok: ProfileState = serde_json::from_value(serde_json::json!({
            "identity": valid_id,
            "pending": false,
        }))
        .unwrap();
        assert!(!ok.pending);

        assert!(
            serde_json::from_value::<ProfileState>(serde_json::json!({
                "identity": valid_id,
                "pending": false,
                "extra_field": "unexpected",
            }))
            .is_err()
        );

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("state.json"),
            serde_json::to_vec(&serde_json::json!({
                "identity": valid_id,
                "pending": false,
                "extra_field": 123,
            }))
            .unwrap(),
        )
        .unwrap();
        assert!(matches!(
            read_state(dir.path()),
            Err(Error::InvalidConfiguration(_))
        ));
    }
}

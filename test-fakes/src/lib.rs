//! Shared control plane, fixture harness, and minimal JSON Schema generator for
//! offline fake CLI peers (`fake_claude`, `fake_agy`, `fake_codex`).

pub mod schema;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    ffi::OsString,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
    time::Duration,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FakeBackend {
    Claude,
    Antigravity,
    Codex,
}

impl FakeBackend {
    pub const fn binary_name(self) -> &'static str {
        match self {
            Self::Claude => "fake_claude",
            Self::Antigravity => "fake_agy",
            Self::Codex => "fake_codex",
        }
    }

    pub const fn backend_name(self) -> &'static str {
        match self {
            Self::Claude => "claude-code",
            Self::Antigravity => "antigravity",
            Self::Codex => "codex-app-server",
        }
    }

    pub const fn default_version(self) -> &'static str {
        match self {
            Self::Claude => "2.1.303 (Claude Code)",
            Self::Antigravity => "1.5.25",
            Self::Codex => "codex-cli 0.166.0",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ControlSpec {
    pub version: Option<String>,
    /// Optional simulated agy conversation store, with <id>.locked markers.
    pub cleanup_store: Option<PathBuf>,
    pub auth: AuthControl,
    pub init: InitControl,
    pub restore_missing: bool,
    pub evidence_dir: Option<PathBuf>,
    pub default_turn: TurnControl,
    /// 0-based per-turn overrides persisted across process restarts.
    pub turns: Vec<TurnControl>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AuthControl {
    pub logged_in: Option<bool>,
    pub auth_method: Option<String>,
    pub stdout: Option<String>,
    pub exit_code: Option<i32>,
    pub calls_file: Option<PathBuf>,
    pub pid_file: Option<PathBuf>,
    pub wait_for_file: Option<PathBuf>,
    pub kill_parent_once_marker: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct InitControl {
    pub delay_ms: Option<u64>,
    pub fail_first: bool,
    pub hang_first: bool,
    pub pid_file: Option<PathBuf>,
    /// Number of `thread/resume` calls after `thread/unsubscribe` that should
    /// return Codex's transient `-32600` "is closing" rejection before succeeding.
    pub closing_resume_rejects: usize,
    /// When set, `fake_codex` / `fake_agy` records every received session lifecycle RPC
    /// as one JSON line per call.
    pub lifecycle_log_file: Option<PathBuf>,
    /// When true, `fake_agy` omits ACP `sessionCapabilities.fork` in `initialize`.
    #[serde(default)]
    pub omit_fork_capability: bool,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TurnControl {
    /// Hold the Codex start reply after early notifications until this file exists.
    pub start_reply_gate: Option<PathBuf>,
    pub evidence_dir: Option<PathBuf>,
    pub ready_file: Option<PathBuf>,
    pub delay_ms: Option<u64>,
    pub eof: bool,
    pub exit_code: Option<i32>,
    pub bad_line: bool,
    pub emit_forbidden_tool: bool,
    #[serde(default)]
    pub sibling_tool_calls: usize,
    pub advertise_unexpected_tool: bool,
    pub omit_finish: bool,
    pub result_error: bool,
    pub wrong_session: bool,
    pub multi_step_usage: bool,
    pub finish_metadata_leak: bool,
    pub extra_field: bool,
    pub wrong_schema: bool,
    pub missing_output: bool,
    pub response_override: Option<Value>,
    pub response_patch: Option<Map<String, Value>>,
}

/// Owned per-test fake CLI binary instance with a sidecar control file.
pub struct FakeCliFixture {
    _directory: Option<tempfile::TempDir>,
    binary: PathBuf,
}

impl FakeCliFixture {
    /// Create a new isolated fake CLI instance in its own temporary directory.
    pub fn new(backend: FakeBackend, control: &ControlSpec) -> Self {
        let directory = tempfile::tempdir().expect("create fake CLI tempdir");
        let binary = link_binary_in(directory.path(), backend.binary_name(), backend);
        write_control(&binary, control);
        Self {
            _directory: Some(directory),
            binary,
        }
    }

    /// Create a fake CLI instance inside an existing directory under `name`.
    pub fn in_dir(dir: &Path, name: &str, backend: FakeBackend, control: &ControlSpec) -> Self {
        let binary = link_binary_in(dir, name, backend);
        write_control(&binary, control);
        Self {
            _directory: None,
            binary,
        }
    }

    pub fn binary_path(&self) -> &Path {
        &self.binary
    }

    pub fn binary_string(&self) -> String {
        self.binary.to_string_lossy().into_owned()
    }

    pub fn control_path(&self) -> PathBuf {
        sidecar_path(&self.binary, "control.json")
    }

    pub fn update_control(&self, control: &ControlSpec) {
        write_control(&self.binary, control);
    }
}

/// Build (once per test process) and return the compiled path for a fake CLI binary.
pub fn binary_path(backend: FakeBackend) -> PathBuf {
    let bin_dir = ensure_built_bins();
    let file_name = format!("{}{}", backend.binary_name(), std::env::consts::EXE_SUFFIX);
    bin_dir.join(file_name)
}

fn ensure_built_bins() -> &'static PathBuf {
    static BIN_DIR: OnceLock<PathBuf> = OnceLock::new();
    BIN_DIR.get_or_init(|| {
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let manifest_path = manifest_dir.join("Cargo.toml");
        let workspace_root = manifest_dir
            .parent()
            .expect("test-fakes must live inside workspace root");
        let target_dir = std::env::var_os("CARGO_TARGET_DIR")
            .map_or_else(|| workspace_root.join("target"), PathBuf::from)
            .join("test-fakes");
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
        let status = Command::new(cargo)
            .arg("build")
            .arg("--quiet")
            .arg("--manifest-path")
            .arg(&manifest_path)
            .arg("--bins")
            .arg("--target-dir")
            .arg(&target_dir)
            .status()
            .expect("invoke cargo build for nekos-test-fakes");
        assert!(
            status.success(),
            "failed to build nekos-test-fakes binaries (status: {status})"
        );
        target_dir.join("debug")
    })
}

fn link_binary_in(dir: &Path, name: &str, backend: FakeBackend) -> PathBuf {
    let source = binary_path(backend);
    let suffix = std::env::consts::EXE_SUFFIX;
    let file_name = if !suffix.is_empty() && !name.ends_with(suffix) {
        format!("{name}{suffix}")
    } else {
        name.to_owned()
    };
    let target = dir.join(file_name);
    if target.exists() {
        let _ = std::fs::remove_file(&target);
    }
    // Copy rather than hard-link so each fixture owns an independent inode;
    // concurrent hard-link/unlink mutates shared `st_ctime` and trips `binary_revision`.
    std::fs::copy(&source, &target).expect("copy fake CLI binary into fixture directory");
    target
}

/// Sidecar path derived by appending `.<suffix>` to the invoked binary path.
pub fn sidecar_path(invoked: &Path, suffix: &str) -> PathBuf {
    let mut os = invoked.as_os_str().to_os_string();
    os.push(".");
    os.push(suffix);
    PathBuf::from(os)
}

pub fn write_control(binary: &Path, control: &ControlSpec) {
    let path = sidecar_path(binary, "control.json");
    let pending = sidecar_path(binary, &format!("control-{}.tmp", uuid::Uuid::now_v7()));
    let encoded = serde_json::to_vec(control).expect("serialize ControlSpec");
    std::fs::write(&pending, encoded).expect("write pending control.json");
    std::fs::rename(&pending, &path).expect("atomically replace control.json");
}

pub fn load_control(invoked: &Path) -> ControlSpec {
    let path = sidecar_path(invoked, "control.json");
    match std::fs::read_to_string(&path) {
        Ok(raw) => serde_json::from_str(&raw)
            .unwrap_or_else(|error| panic!("invalid control file {}: {error}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => ControlSpec::default(),
        Err(error) => panic!("failed to read control file {}: {error}", path.display()),
    }
}

/// Atomically advance the persisted 0-based turn counter and return the matching
/// `(ControlSpec, TurnControl)` for this call.
pub fn next_turn_control(invoked: &Path) -> (ControlSpec, TurnControl) {
    let control = load_control(invoked);
    let index = next_counter(invoked, "turn-count");
    let turn = control
        .turns
        .get(index)
        .cloned()
        .unwrap_or_else(|| control.default_turn.clone());
    (control, turn)
}

fn next_counter(invoked: &Path, suffix: &str) -> usize {
    let path = sidecar_path(invoked, suffix);
    // Lock a stable inode across the entire read/replace, including the first call.
    let lock = std::fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(sidecar_path(invoked, &format!("{suffix}.lock")))
        .expect("open fake CLI counter lock");
    lock.lock().expect("lock fake CLI counter");
    let current: usize = match std::fs::read_to_string(&path) {
        Ok(raw) => raw.trim().parse().expect("parse fake CLI counter"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
        Err(e) => panic!("read fake CLI counter {}: {e}", path.display()),
    };
    let pending = sidecar_path(invoked, &format!("{suffix}-{}.tmp", uuid::Uuid::now_v7()));
    std::fs::write(&pending, (current + 1).to_string()).expect("write fake CLI counter");
    std::fs::rename(&pending, &path).expect("publish fake CLI counter");
    current
}

/// Assert that no ambient provider credentials leaked into the isolated subprocess.
pub fn assert_isolated_environment() {
    const FORBIDDEN_PREFIXES: &[&str] = &[
        "ANTHROPIC_",
        "CLAUDE_CODE_USE_",
        "CLAUDE_CODE_OAUTH_",
        "OPENAI_",
        "GEMINI_",
        "OPENROUTER_",
        "DEEPSEEK_",
    ];
    for (key, _) in std::env::vars() {
        assert!(
            !FORBIDDEN_PREFIXES
                .iter()
                .any(|prefix| key.starts_with(prefix)),
            "ambient provider environment variable leaked into fake CLI: {key}"
        );
    }
}

/// Handle `--version` uniformly across all fake CLIs.
pub fn handle_version_flag(args: &[String], control: &ControlSpec, backend: FakeBackend) -> bool {
    if args.iter().skip(1).any(|arg| arg == "--version") {
        let sidecar = args
            .first()
            .map(|bin| Path::new(bin).with_extension("version"))
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map(|raw| raw.trim().to_owned());
        let version = control
            .version
            .as_deref()
            .or(sidecar.as_deref())
            .unwrap_or_else(|| backend.default_version());
        if version.contains("FAIL") {
            std::process::exit(1);
        }
        println!("{version}");
        let _ = std::io::stdout().flush();
        return true;
    }
    false
}

/// Execute common auth-subcommand side effects (call logging, PID export, parent kill,
/// release-file blocking, custom stdout, and exit code).
pub fn run_auth_hooks(auth: &AuthControl, label: &str) -> i32 {
    if let Some(calls_file) = &auth.calls_file {
        if let Some(parent) = calls_file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(calls_file)
            .expect("open auth calls_file");
        writeln!(file, "{label}").expect("write auth call record");
    }
    if let Some(pid_file) = &auth.pid_file {
        write_ready_marker(pid_file);
    }
    #[cfg(unix)]
    if let Some(marker) = &auth.kill_parent_once_marker
        && std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(marker)
            .is_ok()
    {
        use nix::sys::signal::{Signal, kill};
        use nix::unistd::Pid;
        let _ = kill(Pid::parent(), Signal::SIGKILL);
        std::thread::sleep(Duration::from_secs(10));
    }
    if let Some(wait_file) = &auth.wait_for_file {
        while !wait_file.exists() {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    if let Some(stdout) = &auth.stdout {
        println!("{stdout}");
        let _ = std::io::stdout().flush();
    }
    auth.exit_code.unwrap_or(0)
}

pub fn write_ready_marker(path: &Path) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let pending = sidecar_path(path, &format!("pending-{}", uuid::Uuid::now_v7()));
    std::fs::write(&pending, std::process::id().to_string()).expect("write ready marker");
    std::fs::rename(&pending, path).expect("atomically publish ready marker");
}

pub fn write_evidence(dir: &Path, file_name: &str, payload: &Value) {
    std::fs::create_dir_all(dir).expect("create evidence directory");
    std::fs::write(dir.join(file_name), payload.to_string()).expect("write evidence JSON");
}

/// Build the structured output payload for a turn from the schema plus explicit
/// `TurnControl` overrides/fault injections.
pub fn build_structured_payload(schema: &Value, turn: &TurnControl) -> Value {
    if turn.missing_output {
        return Value::Null;
    }
    if turn.wrong_schema {
        return json!({"wrong": true});
    }
    let mut value = turn
        .response_override
        .clone()
        .unwrap_or_else(|| schema::minimal_valid_value(schema));
    if let (Some(patch), Value::Object(map)) = (&turn.response_patch, &mut value) {
        for (key, patch_value) in patch {
            map.insert(key.clone(), patch_value.clone());
        }
    }
    if turn.finish_metadata_leak
        && let Value::Object(map) = &mut value
    {
        map.insert("toolAction".into(), json!("Returning result"));
        map.insert("toolSummary".into(), json!("Structured result"));
    }
    if turn.extra_field
        && let Value::Object(map) = &mut value
    {
        map.insert("unexpected".into(), json!(1));
    }
    value
}

#[cfg(test)]
mod counter_tests {
    use super::*;

    #[test]
    fn concurrent_turns_claim_distinct_indices() {
        let dir = tempfile::tempdir().unwrap();
        let binary = dir.path().join("fake");
        let start = std::sync::Barrier::new(16);
        let mut indices = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..16)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        next_counter(&binary, "turn-count")
                    })
                })
                .collect();
            workers
                .into_iter()
                .map(|w| w.join().unwrap())
                .collect::<Vec<_>>()
        });
        indices.sort_unstable();
        assert_eq!(indices, (0..16).collect::<Vec<_>>());
    }
}

#![cfg(target_os = "linux")]
use std::{
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::Path,
    process::Command,
};
#[path = "support/process.rs"]
mod process;

fn run(config: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_nekos"))
        .args(["--config", config.to_str().unwrap(), "backend"])
        .args(args)
        .env("OPENAI_API_KEY", "ambient-secret")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
}

fn fixture(script: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let binary = root.path().join("fake-auth");
    std::fs::write(&binary, script).unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut config: toml::Value = toml::from_str(include_str!("../runtime.toml")).unwrap();
    config["llm_backends"]["antigravity"] = toml::toml! { enabled = false }.into();
    let codex = &mut config["llm_backends"]["codex_app_server"];
    codex["bin"] = binary.to_str().unwrap().into();
    codex["environment"]["profile_dir"] = root.path().join("profile").to_str().unwrap().into();
    codex["environment"]["work_dir"] = root.path().join("work").to_str().unwrap().into();
    let path = root.path().join("runtime.toml");
    std::fs::write(&path, toml::to_string(&config).unwrap()).unwrap();
    (root, path)
}

#[test]
fn management_uses_isolated_environment_without_business_startup() {
    let (root, path) = fixture(
        "#!/bin/sh\n[ -z \"$OPENAI_API_KEY\" ] || exit 80\ncase \"$*\" in\n  --version) echo fixture-version;;\n  *status) echo isolated-status;;\n  *logout) echo isolated-logout;;\n  *) exit 81;;\nesac\n",
    );
    let inspect = run(&path, &["inspect", "codex-app-server"]);
    assert!(
        inspect.status.success(),
        "{}",
        String::from_utf8_lossy(&inspect.stderr)
    );
    assert!(String::from_utf8_lossy(&inspect.stdout).contains("fixture-version"));
    let identity = || {
        std::fs::read_dir(root.path().join("profile/identity"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .file_name()
    };
    let original = identity();
    let status = run(&path, &["auth", "codex-app-server", "status"]);
    assert!(status.status.success());
    assert_eq!(identity(), original);
    let login = run(&path, &["auth", "codex-app-server", "login"]);
    assert!(!login.status.success());
    assert!(String::from_utf8_lossy(&login.stderr).contains("登录需要交互式终端"));
    assert_eq!(identity(), original);
    let logout = run(&path, &["auth", "codex-app-server", "logout"]);
    assert!(logout.status.success());
    assert_ne!(identity(), original);
    assert!(!root.path().join(".nekos").exists());
}

#[test]
fn authentication_excludes_other_management_processes() {
    let (root, path) = fixture(
        "#!/bin/sh\necho $$ > \"$HOME/worker-pid\"\nwhile [ ! -f \"$HOME/release\" ]; do sleep 0.05; done\n",
    );
    let child = Command::new(env!("CARGO_BIN_EXE_nekos"))
        .args([
            "--config",
            path.to_str().unwrap(),
            "backend",
            "auth",
            "codex-app-server",
            "logout",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .spawn()
        .unwrap();
    let mut child = process::ProcessTree::new(child, root.path().join("profile/home/worker-pid"));
    let marker = root.path().join("profile/authentication/pending");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !marker.exists() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    for action in [
        vec!["auth", "codex-app-server", "logout"],
        vec!["auth", "codex-app-server", "status"],
        vec!["inspect", "codex-app-server"],
    ] {
        let output = run(&path, &action);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("认证操作正在进行"));
    }
    std::fs::write(root.path().join("profile/home/release"), "").unwrap();
    assert!(child.wait().success());
    assert!(!marker.exists());
}

#[test]
fn killed_authentication_parent_leaves_recoverable_block() {
    let (root, path) = fixture(
        "#!/bin/sh\nif [ ! -f \"$HOME/once\" ]; then touch \"$HOME/once\"; kill -KILL $PPID; fi\n",
    );
    assert!(
        !run(&path, &["auth", "codex-app-server", "logout"])
            .status
            .success()
    );
    let marker = root.path().join("profile/authentication/pending");
    assert!(marker.exists());
    let inspect = run(&path, &["inspect", "codex-app-server"]);
    assert!(!inspect.status.success());
    assert!(String::from_utf8_lossy(&inspect.stderr).contains("上次后端认证未完成"));
    assert!(
        run(&path, &["auth", "codex-app-server", "logout"])
            .status
            .success()
    );
    assert!(!marker.exists());
}

#[test]
fn authentication_process_guard_reaps_peer_during_unwind() {
    let (root, path) = fixture(
        "#!/bin/sh\necho $$ > \"$HOME/worker-pid\"\nwhile [ ! -f \"$HOME/release\" ]; do sleep 0.05; done\n",
    );
    let worker_pid = root.path().join("profile/home/worker-pid");
    let mut observed_pid = None;
    let unwind = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let child = Command::new(env!("CARGO_BIN_EXE_nekos"))
            .args([
                "--config",
                path.to_str().unwrap(),
                "backend",
                "auth",
                "codex-app-server",
                "logout",
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap();
        let _guard = process::ProcessTree::new(child, worker_pid.clone());
        let deadline = std::time::Instant::now() + process::DEADLINE;
        loop {
            observed_pid = std::fs::read_to_string(&worker_pid)
                .ok()
                .and_then(|value| value.trim().parse::<i32>().ok());
            if observed_pid.is_some() {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "authentication peer did not become ready"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("simulate a failed assertion while the authentication peer is blocked");
    }));
    assert!(unwind.is_err());
    let pid = observed_pid.expect("must reach the intentional panic after peer readiness");
    assert_eq!(
        nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None),
        Err(nix::errno::Errno::ESRCH),
        "unwinding must terminate and reap the authentication peer",
    );
}

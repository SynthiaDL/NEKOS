//! Bounded process lifecycle helpers for tests that deliberately block a CLI peer.
#![allow(dead_code)]
use std::{
    path::Path,
    process::{Child, ExitStatus},
    time::{Duration, Instant},
};

pub const DEADLINE: Duration = Duration::from_secs(10);

/// Own both the test CLI and its independently grouped authentication peer.
#[cfg(unix)]
pub struct ProcessTree {
    child: Child,
    worker_pid: std::path::PathBuf,
    finished: bool,
}
#[cfg(unix)]
impl ProcessTree {
    pub fn new(child: Child, worker_pid: std::path::PathBuf) -> Self {
        Self {
            child,
            worker_pid,
            finished: false,
        }
    }
    pub fn wait(&mut self) -> ExitStatus {
        let deadline = Instant::now() + DEADLINE;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                self.finished = true;
                return status;
            }
            assert!(
                Instant::now() < deadline,
                "test CLI did not exit before deadline"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
#[cfg(unix)]
impl Drop for ProcessTree {
    fn drop(&mut self) {
        use nix::{
            sys::signal::{Signal, kill, killpg},
            unistd::Pid,
        };
        if self.finished {
            return;
        }
        let parent = i32::try_from(self.child.id()).unwrap();
        // Freeze the CLI before discovering children so it cannot create a peer
        // between discovery and cleanup. Peers use separate process groups.
        let _ = kill(Pid::from_raw(parent), Signal::SIGSTOP);
        let mut descendants = Vec::new();
        collect_descendants(self.child.id(), &mut descendants);
        if let Ok(pid) = std::fs::read_to_string(&self.worker_pid)
            && let Ok(pid) = pid.trim().parse::<i32>()
        {
            descendants.push(pid);
        }
        for &pid in descendants.iter().rev() {
            let _ = killpg(Pid::from_raw(pid), Signal::SIGKILL);
        }
        if !descendants.is_empty() {
            // Let the CLI reap its killed authentication peer before reaping the
            // CLI ourselves. This also avoids leaving the peer as an orphan zombie.
            let _ = kill(Pid::from_raw(parent), Signal::SIGCONT);
            let deadline = Instant::now() + Duration::from_secs(1);
            while Instant::now() < deadline {
                if matches!(self.child.try_wait(), Ok(Some(_))) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let _ = killpg(Pid::from_raw(parent), Signal::SIGKILL);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub async fn wait_for_path(path: &Path) {
    tokio::time::timeout(DEADLINE, async {
        while !path.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("peer did not publish {}", path.display()));
}

pub async fn wait_for_exit(pid: u32) {
    #[cfg(unix)]
    let is_alive = || {
        use nix::{errno::Errno, sys::signal::kill, unistd::Pid};
        match kill(Pid::from_raw(i32::try_from(pid).unwrap()), None) {
            Ok(()) => true,
            Err(Errno::ESRCH) => false,
            Err(error) => panic!("failed to check peer {pid}: {error}"),
        }
    };
    #[cfg(windows)]
    let is_alive = || nekos_windows_isolation::is_process_alive(pid).unwrap();
    tokio::time::timeout(DEADLINE, async {
        while is_alive() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("peer {pid} did not exit"));
}

#[cfg(target_os = "linux")]
fn collect_descendants(pid: u32, result: &mut Vec<i32>) {
    let Ok(tasks) = std::fs::read_dir(format!("/proc/{pid}/task")) else {
        return;
    };
    for task in tasks.flatten() {
        let Ok(children) = std::fs::read_to_string(task.path().join("children")) else {
            continue;
        };
        for child in children
            .split_whitespace()
            .filter_map(|s| s.parse::<u32>().ok())
        {
            if let Ok(child_pid) = i32::try_from(child) {
                result.push(child_pid);
            }
            collect_descendants(child, result);
        }
    }
}
#[cfg(all(unix, not(target_os = "linux")))]
fn collect_descendants(_pid: u32, _result: &mut Vec<i32>) {}

//! Foreground ownership for interactive authentication subprocess groups.
#[cfg(unix)]
pub(super) struct Foreground(nix::unistd::Pid);

#[cfg(unix)]
fn set_group(group: nix::unistd::Pid) -> nix::Result<()> {
    use nix::sys::signal::{SigSet, SigmaskHow, Signal, pthread_sigmask};
    let mut block = SigSet::empty();
    block.add(Signal::SIGTTOU);
    let mut previous = SigSet::empty();
    pthread_sigmask(SigmaskHow::SIG_BLOCK, Some(&block), Some(&mut previous))?;
    let result = nix::unistd::tcsetpgrp(std::io::stdin(), group);
    // No await occurs while the calling thread's mask is changed.
    let restored = pthread_sigmask(SigmaskHow::SIG_SETMASK, Some(&previous), None);
    result.and(restored)
}

#[cfg(unix)]
impl Foreground {
    pub(super) fn acquire(pid: u32) -> nekos::Result<Self> {
        use nix::{
            sys::signal::{Signal, killpg},
            unistd::{Pid, tcgetpgrp},
        };
        let previous = tcgetpgrp(std::io::stdin())?;
        let group = Pid::from_raw(i32::try_from(pid)?);
        set_group(group)?;
        let guard = Self(previous);
        // A fast child may have attempted a read before foreground handoff.
        if let Err(error) = killpg(group, Signal::SIGCONT)
            && error != nix::errno::Errno::ESRCH
        {
            return Err(error.into());
        }
        Ok(guard)
    }
}

#[cfg(unix)]
impl Drop for Foreground {
    fn drop(&mut self) {
        if let Err(error) = set_group(self.0) {
            eprintln!("恢复终端前台进程组失败：{error}");
        }
    }
}

pub(super) async fn authenticate(
    mut command: tokio::process::Command,
    interactive: bool,
) -> nekos::Result<std::process::ExitStatus> {
    authenticate_with_timeout(
        &mut command,
        interactive,
        std::time::Duration::from_secs(30),
    )
    .await
}

async fn authenticate_with_timeout(
    command: &mut tokio::process::Command,
    interactive: bool,
    timeout: std::time::Duration,
) -> nekos::Result<std::process::ExitStatus> {
    #[cfg(unix)]
    use std::io::IsTerminal;
    let mut child =
        nekos_inference::backends::environment::spawn_backend_command(command, interactive)?;
    #[cfg(unix)]
    let _foreground = if std::io::stdin().is_terminal() {
        let pid = child
            .id()
            .ok_or_else(|| anyhow::anyhow!("认证进程已退出"))?;
        Some(Foreground::acquire(pid)?)
    } else {
        None
    };
    let result = tokio::select! {
        status = child.wait() => status.map_err(anyhow::Error::from),
        signal = tokio::signal::ctrl_c() => { signal?; Err(anyhow::anyhow!("认证已取消")) },
        () = tokio::time::sleep(timeout), if !interactive => Err(anyhow::anyhow!("认证状态查询或注销超过 {} 秒期限", timeout.as_secs())),
    };
    child.terminate_tree().await?;
    result
}

#[cfg(all(test, target_os = "linux"))]
#[path = "backend_terminal_tests.rs"]
mod tests;

#[cfg(all(test, windows))]
#[path = "backend_terminal_windows_tests.rs"]
mod windows_tests;

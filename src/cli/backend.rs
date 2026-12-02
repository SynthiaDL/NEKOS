use super::args::{AuthAction, BackendAction, BackendCommand};
use nekos::{Result, config::RuntimeConfigFile};

use std::{io::IsTerminal, path::Path, process::ExitCode};

pub(super) async fn run(path: &Path, command: BackendCommand) -> Result<ExitCode> {
    let config = RuntimeConfigFile::load_backends(path)?;
    let BackendCommand::Backend { action } = command;
    let name = match &action {
        BackendAction::Inspect { backend } | BackendAction::Auth { backend, .. } => backend,
    };
    if matches!(action, BackendAction::Inspect { .. }) {
        let http = match name.as_str() {
            "gemini" => config
                .gemini
                .as_ref()
                .map(|c| (nekos::config::BackendKind::Gemini, &c.network)),
            "openai" => config
                .openai
                .as_ref()
                .map(|c| (nekos::config::BackendKind::OpenAi, &c.network)),
            "openrouter" => config
                .openrouter
                .as_ref()
                .map(|c| (nekos::config::BackendKind::OpenRouter, &c.network)),
            "deepseek" => config
                .deepseek
                .as_ref()
                .map(|c| (nekos::config::BackendKind::DeepSeek, &c.network)),
            _ => None,
        };
        if let Some((kind, network)) = http {
            println!(
                "后端：{name}\n缓存策略：{}\n网络：{}",
                kind.cache_strategy().as_str(),
                network.summary()
            );
            return Ok(ExitCode::SUCCESS);
        }
        if matches!(
            name.as_str(),
            "gemini" | "openai" | "openrouter" | "deepseek"
        ) {
            anyhow::bail!("后端 {name} 未启用");
        }
    }
    let (kind, binary, environment) = match name.as_str() {
        "claude-code" => config.claude_code.as_ref().map(|c| {
            (
                nekos::config::BackendKind::ClaudeCode,
                &c.bin,
                &c.environment,
            )
        }),
        "antigravity" => config.antigravity.as_ref().map(|c| {
            (
                nekos::config::BackendKind::Antigravity,
                &c.bin,
                &c.environment,
            )
        }),
        "codex-app-server" => config.codex_app_server.as_ref().map(|c| {
            (
                nekos::config::BackendKind::CodexAppServer,
                &c.bin,
                &c.environment,
            )
        }),
        _ => anyhow::bail!("此命令当前仅支持 CLI 后端"),
    }
    .ok_or_else(|| anyhow::anyhow!("后端 {name} 未启用"))?;
    if matches!(action, BackendAction::Inspect { .. }) {
        let isolation_status = if environment.allowed_exceptions.is_empty() {
            if cfg!(windows) && name == "antigravity" {
                "未验证（Windows 进程仍可访问当前用户 Credential Manager/DPAPI）"
            } else {
                "未验证"
            }
        } else {
            "部分隔离"
        };
        println!(
            "后端：{name}\n缓存策略：{}\n程序：{binary}\n隔离状态：{isolation_status}\n配置目录：{}\n工作目录：{}\n允许例外：{:?}",
            kind.cache_strategy().as_str(),
            environment.profile_dir.display(),
            environment.work_dir.display(),
            environment.allowed_exceptions
        );
        let prepared = environment.prepare(binary, name)?;
        eprintln!("正在检查 {name} 版本（不发送模型请求）…");
        let child = prepared.spawn(|command| {
            command
                .arg("--version")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped());
            Ok(())
        })?;
        let version =
            tokio::time::timeout(std::time::Duration::from_secs(10), child.wait_with_output())
                .await??;
        if !version.status.success() {
            anyhow::bail!("后端版本检查失败；无法确认兼容性");
        }
        let raw_version = String::from_utf8_lossy(&version.stdout).trim().to_owned();
        println!("版本：{raw_version}");
        match nekos_inference::backends::version::CliVersionStatus::from_raw(&raw_version) {
            nekos_inference::backends::version::CliVersionStatus::Detected { version, .. } => {
                println!("已解析版本：{version}");
            }
            nekos_inference::backends::version::CliVersionStatus::Unparseable { .. } => {
                println!("已解析版本：无法解析（仅提示；无法从 --version 输出解析语义版本号）");
            }
            nekos_inference::backends::version::CliVersionStatus::ProbeFailed { error } => {
                println!("已解析版本：探测失败（{error}）");
            }
        }
        return Ok(ExitCode::SUCCESS);
    }
    let BackendAction::Auth { action, .. } = action else {
        unreachable!()
    };
    if matches!(action, AuthAction::Login) && !std::io::stdin().is_terminal() {
        anyhow::bail!("登录需要交互式终端");
    }
    if matches!(action, AuthAction::Logout)
        && environment
            .allowed_exceptions
            .contains(&nekos_inference::backends::environment::IsolationException::SharedKeyring)
    {
        anyhow::bail!("共享 keyring 时无法保证独立注销，拒绝操作");
    }
    let prepared = environment.prepare_for_authentication(binary, name)?;
    let mut child = prepared.command_for_authentication()?;
    match (name.as_str(), action) {
        ("codex-app-server", action) => {
            child.args(["-c", "cli_auth_credentials_store=\"file\""]);
            match action {
                AuthAction::Login => {
                    child.arg("login");
                }
                AuthAction::Status => {
                    child.args(["login", "status"]);
                }
                AuthAction::Logout => {
                    child.arg("logout");
                }
            }
        }
        ("claude-code", action) => {
            child.args([
                "--safe-mode",
                "--setting-sources",
                "",
                "auth",
                match action {
                    AuthAction::Login => "login",
                    AuthAction::Status => "status",
                    AuthAction::Logout => "logout",
                },
            ]);
        }
        ("antigravity", AuthAction::Login) => {
            eprintln!("请在 Antigravity 界面中完成独立登录，完成后退出；不要发送生成请求。");
        }
        ("antigravity", _) => {
            anyhow::bail!("当前 Antigravity 版本没有经验证的独立认证状态或注销命令")
        }
        _ => unreachable!(),
    }
    child
        .stdin(std::process::Stdio::inherit())
        .stdout(std::process::Stdio::inherit())
        .stderr(std::process::Stdio::inherit());
    let _status_lock = if matches!(action, AuthAction::Status) {
        Some(prepared.authentication_status_lock()?)
    } else {
        None
    };
    let authentication_change = if matches!(action, AuthAction::Status) {
        None
    } else {
        Some(prepared.begin_authentication_change()?)
    };
    let result =
        super::backend_terminal::authenticate(child, matches!(action, AuthAction::Login)).await;
    let status = result?;
    if status.success()
        && let Some(change) = authentication_change
    {
        change.finish()?;
    }
    Ok(if status.success() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

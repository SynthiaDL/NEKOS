use clap::Parser;
use std::{net::SocketAddrV4, num::NonZeroU16, path::PathBuf, str::FromStr};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct LocalSocketAddrV4(SocketAddrV4);

impl LocalSocketAddrV4 {
    pub(super) const fn get(self) -> SocketAddrV4 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Bind {
    Address(LocalSocketAddrV4),
    Wifi(NonZeroU16),
}

impl FromStr for Bind {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if let Some(port) = value.strip_prefix("wifi:") {
            if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                return Err("Wi-Fi 端口须为 1 到 65535");
            }
            return port
                .parse()
                .map(Self::Wifi)
                .map_err(|_| "Wi-Fi 端口须为 1 到 65535");
        }
        let address: SocketAddrV4 = value
            .parse()
            .map_err(|_| "请指定 IPv4:端口 或 wifi:端口")?;
        if (address.ip().is_private() || address.ip().is_loopback()) && address.port() != 0 {
            Ok(Self::Address(LocalSocketAddrV4(address)))
        } else {
            Err("请指定回环或私网 IPv4 地址和非零端口")
        }
    }
}

#[derive(Debug, Parser)]
#[command(version, about)]
pub(super) struct Args {
    /// Path to the complete runtime configuration file.
    #[arg(long, env = "NEKOS_CONFIG")]
    pub config: PathBuf,
    #[command(subcommand)]
    pub command: Option<Entry>,
}

#[derive(Debug, clap::Subcommand)]
pub(super) enum Entry {
    /// 在本机回环或局域网 IPv4 地址启动 HTTPS Web 服务，供浏览器配对游玩
    Serve {
        /// 回环或私网 IPv4:端口，或 wifi:端口（自动选择 Wi-Fi 并按需用已有根证书重新签发）
        #[arg(long)]
        bind: Bind,
        /// 存放 server.pem 和 server-key.pem 的证书目录（wifi: 自动模式还需同目录的 root.crt 与 root-key.pem）
        #[arg(long, default_value = ".nekos/mobile")]
        tls_dir: PathBuf,
    },
    /// 后端配置与认证管理
    Backend {
        #[command(subcommand)]
        action: BackendAction,
    },
}

#[derive(Debug, clap::Subcommand)]
pub(super) enum BackendAction {
    /// 查看后端隔离配置（不输出凭据）
    Inspect { backend: String },
    /// 在后端专属环境中管理登录
    Auth {
        backend: String,
        #[arg(value_enum)]
        action: AuthAction,
    },
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub(super) enum AuthAction {
    Login,
    Status,
    Logout,
}

#[cfg(test)]
#[path = "args_tests.rs"]
mod tests;

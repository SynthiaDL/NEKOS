use clap::Parser;
use std::path::PathBuf;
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
    /// 在局域网 IPv4 地址启动手机 HTTPS 配对服务
    Serve {
        #[arg(long)]
        bind: std::net::SocketAddrV4,
        /// 存放 server.pem 和 server-key.pem 的证书目录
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
mod tests {
    use super::*;
    #[test]
    fn file_selection_is_explicit_and_old_role_flags_are_rejected() {
        assert_eq!(
            Args::try_parse_from(["nekos", "--config", "chosen.toml"])
                .unwrap()
                .config,
            PathBuf::from("chosen.toml")
        );
        assert!(
            Args::try_parse_from(["nekos", "--config", "chosen.toml", "--writer-model", "old"])
                .is_err()
        );
    }
}

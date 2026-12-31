use super::run_tool;
use anyhow::{Context, Result, ensure};
use std::{fs, io::Write, net::Ipv4Addr, path::Path, sync::Arc};
use tokio::process::Command;
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        self,
        crypto::ring,
        pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    },
};

const MINIMAL_OPENSSL_REQ_CONFIG: &str = "[req]\ndistinguished_name = dn\n\n[dn]\n";

pub(super) fn load(dir: &Path, server: &Path) -> Result<TlsAcceptor> {
    let certs = CertificateDer::pem_file_iter(server)
        .context("请先生成 Web 服务证书")?
        .collect::<Result<Vec<_>, _>>()?;
    let key = PrivateKeyDer::from_pem_file(dir.join("server-key.pem"))
        .context("无法读取 Web 服务私钥")?;
    // This LAN profile explicitly selects the classical ring suite.
    #[allow(deprecated)]
    let provider = rustls::crypto::CryptoProvider {
        cipher_suites: vec![ring::cipher_suite::TLS13_AES_256_GCM_SHA384],
        ..ring::default_provider()
    };
    let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(certs, key)?;
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(TlsAcceptor::from(Arc::new(config)))
}

#[cfg(any(test, windows))]
fn resolve_openssl_with_fallback(
    from_path: Result<Command>,
    program_files: Option<&std::ffi::OsStr>,
) -> Result<Command> {
    from_path.or_else(|err| {
        if let Some(program_files) = program_files {
            let git = Path::new(program_files)
                .join("Git")
                .join("usr")
                .join("bin")
                .join("openssl.exe");
            if git.is_absolute() && git.is_file() {
                return Ok(Command::new(git));
            }
        }
        Err(err)
    })
}

#[cfg(windows)]
fn openssl() -> Result<Command> {
    resolve_openssl_with_fallback(
        super::tool_on_path("openssl.exe"),
        std::env::var_os("ProgramFiles").as_deref(),
    )
    .context("Wi-Fi 自动签发需要 OpenSSL 3，请将其加入 PATH 或安装 Git for Windows")
}

#[cfg(not(windows))]
fn openssl() -> Result<Command> {
    super::tool_on_path("openssl").context("Wi-Fi 自动签发需要 OpenSSL 3，请安装并加入 PATH")
}

fn write_minimal_openssl_config() -> Result<tempfile::NamedTempFile> {
    let mut config = tempfile::NamedTempFile::new()?;
    config.write_all(MINIMAL_OPENSSL_REQ_CONFIG.as_bytes())?;
    config.flush()?;
    Ok(config)
}

fn certificate_file_exists(path: &Path) -> Result<bool> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err).with_context(|| format!("无法读取 {}", path.display())),
    };
    ensure!(metadata.is_file(), "证书和私钥必须为普通文件");
    #[cfg(windows)]
    ensure!(
        !nekos_windows_isolation::is_reparse_point(&metadata),
        "证书目录内不允许重解析点"
    );
    Ok(true)
}

fn require_file(path: &Path) -> Result<()> {
    ensure!(
        certificate_file_exists(path)?,
        "缺少 {}，请检查原证书目录或先运行 web-cert 签发脚本",
        path.display()
    );
    Ok(())
}

async fn matches_ip(dir: &Path, server: &Path, ip: Ipv4Addr) -> Result<bool> {
    let output = run_tool(
        openssl()?
            .args(["verify", "-trusted"])
            .arg(dir.join("root.crt"))
            .args(["-purpose", "sslserver", "-verify_ip", &ip.to_string()])
            .arg(server),
    )
    .await
    .context("无法运行 OpenSSL 证书检查")?;
    // OpenSSL verify distinguishes failed verification (2) from command errors.
    ensure!(
        output.status.success() || output.status.code() == Some(2),
        "无法检查 Web 证书，请检查根证书和 OpenSSL 版本"
    );
    Ok(output.status.success())
}

pub(super) async fn for_wifi(dir: &Path, ip: Ipv4Addr) -> Result<TlsAcceptor> {
    let dir = std::path::absolute(dir)?;
    #[cfg(windows)]
    let _guard = nekos_windows_isolation::open_private_directory(&dir)
        .context("请先用 web-cert 签发脚本创建私有证书目录")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let metadata = fs::symlink_metadata(&dir).context("请先运行 web-cert 签发脚本")?;
        ensure!(
            metadata.is_dir()
                && metadata.uid() == nix::unistd::geteuid().as_raw()
                && metadata.permissions().mode() & 0o077 == 0,
            "请使用私有证书目录"
        );
    }
    let server = dir.join("server.pem");
    require_file(&dir.join("root.crt"))?;
    require_file(&dir.join("server-key.pem"))?;
    if certificate_file_exists(&server)? && matches_ip(&dir, &server, ip).await? {
        tracing::debug!(%ip, "复用现有有效的 Web 服务证书");
        return load(&dir, &server);
    }

    require_file(&dir.join("root-key.pem"))?;
    tracing::debug!(%ip, "使用原根证书为当前 Wi-Fi 地址重新签发 Web 服务证书");
    let config = write_minimal_openssl_config()?;
    // Keep both keys in place. Only the public leaf certificate goes through stdout.
    let output = run_tool(
        openssl()?
            .args(["req", "-new", "-x509", "-config"])
            .arg(config.path())
            .arg("-key")
            .arg(dir.join("server-key.pem"))
            .arg("-CA")
            .arg(dir.join("root.crt"))
            .arg("-CAkey")
            .arg(dir.join("root-key.pem"))
            .args([
                "-days",
                "365",
                "-sha384",
                "-subj",
                "/CN=NEKOS",
                "-addext",
                &format!("subjectAltName=IP:{ip}"),
                "-addext",
                "basicConstraints=critical,CA:FALSE",
                "-addext",
                "keyUsage=critical,digitalSignature",
                "-addext",
                "extendedKeyUsage=serverAuth",
            ]),
    )
    .await
    .context("无法运行 OpenSSL 签发证书")?;
    drop(config);
    ensure!(
        output.status.success(),
        "重新签发失败，请检查原根证书、私钥及 OpenSSL 3"
    );
    let mut staged = tempfile::NamedTempFile::new_in(&dir)?;
    staged.write_all(&output.stdout)?;
    staged.as_file().sync_all()?;
    ensure!(
        matches_ip(&dir, staged.path(), ip).await?,
        "新证书校验失败，请检查根证书有效期和系统时间"
    );
    let tls = load(&dir, staged.path())?;
    staged.persist(server).context("无法替换服务端证书")?;
    eprintln!("已用原根证书为 {ip} 重新签发 Web 服务证书");
    Ok(tls)
}

#[cfg(test)]
#[path = "tls_tests.rs"]
mod tests;

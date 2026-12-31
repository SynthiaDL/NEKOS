mod tls;
mod wifi;

use super::{Message, Service, boundary};
use anyhow::{Context, Result, ensure};
use axum::{
    Router,
    body::Bytes,
    extract::State,
    http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, Version, header},
    response::{IntoResponse, Response},
};
use hyper::service::{Service as _, service_fn};
use hyper_util::{
    rt::{TokioExecutor, TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use std::{
    ffi::OsStr,
    net::SocketAddrV4,
    num::NonZeroU16,
    path::{Path, PathBuf},
    process::Stdio,
    str::FromStr,
    sync::Arc,
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{Notify, mpsc, oneshot},
    task::JoinSet,
};
use tokio_rustls::server::TlsStream;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LocalSocketAddrV4(SocketAddrV4);

impl LocalSocketAddrV4 {
    pub(crate) const fn get(self) -> SocketAddrV4 {
        self.0
    }
}

impl TryFrom<SocketAddrV4> for LocalSocketAddrV4 {
    type Error = &'static str;

    fn try_from(address: SocketAddrV4) -> std::result::Result<Self, Self::Error> {
        if (address.ip().is_private() || address.ip().is_loopback()) && address.port() != 0 {
            Ok(Self(address))
        } else {
            Err("请指定回环或私网 IPv4 地址和非零端口")
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bind {
    Address(LocalSocketAddrV4),
    Wifi(NonZeroU16),
}

impl FromStr for Bind {
    type Err = &'static str;

    fn from_str(value: &str) -> std::result::Result<Self, Self::Err> {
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
        LocalSocketAddrV4::try_from(address).map(Self::Address)
    }
}

type WebAssets = Arc<nekos::components::adv::Catalog>;

fn is_transient_accept_error(kind: std::io::ErrorKind) -> bool {
    matches!(
        kind,
        std::io::ErrorKind::ConnectionRefused
            | std::io::ErrorKind::ConnectionAborted
            | std::io::ErrorKind::ConnectionReset
            | std::io::ErrorKind::Interrupted
            | std::io::ErrorKind::WouldBlock
    )
}

fn apply_security_headers(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    headers.insert(header::REFERRER_POLICY, "no-referrer".parse().unwrap());
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        "default-src 'self'; img-src 'self' blob:; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'"
            .parse()
            .unwrap(),
    );
    response
}

const TOOL_STDERR_LOG_LIMIT: usize = 512;

fn is_executable_file(file: &Path) -> bool {
    #[cfg(unix)]
    {
        file.is_file() && nix::unistd::access(file, nix::unistd::AccessFlags::X_OK).is_ok()
    }
    #[cfg(not(unix))]
    {
        file.is_file()
    }
}

fn find_tool_in_path(name: &str, path: &OsStr) -> Result<PathBuf> {
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|file| is_executable_file(file))
        .with_context(|| format!("在 PATH 中找不到 {name}"))
}

fn tool_on_path(name: &str) -> Result<tokio::process::Command> {
    let path = std::env::var_os("PATH").context("找不到 PATH")?;
    Ok(tokio::process::Command::new(find_tool_in_path(name, &path)?))
}

fn bounded_stderr_snippet(stderr: &[u8], max_bytes: usize) -> String {
    let text = String::from_utf8_lossy(stderr);
    let trimmed = text.trim();
    if trimmed.len() <= max_bytes {
        return trimmed.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    trimmed[..end].trim_end().to_owned()
}

async fn run_tool(command: &mut tokio::process::Command) -> Result<std::process::Output> {
    command
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.env(
        "SystemRoot",
        std::env::var_os("SystemRoot").context("缺少 SystemRoot")?,
    );
    let child = nekos_inference::backends::environment::spawn_managed_command(command, false)?;
    let output = match tokio::time::timeout(Duration::from_secs(15), child.wait_with_output()).await
    {
        Ok(result) => result?,
        Err(elapsed) => {
            tracing::debug!(
                program = %Path::new(command.as_std().get_program()).display(),
                "Web 启动工具超时"
            );
            return Err(elapsed).context("Web 启动工具超时");
        }
    };
    let program = Path::new(command.as_std().get_program());
    if output.status.success() {
        tracing::debug!(
            program = %program.display(),
            status = %output.status,
            code = output.status.code(),
            "Web 启动工具执行完成"
        );
    } else {
        let stderr = bounded_stderr_snippet(&output.stderr, TOOL_STDERR_LOG_LIMIT);
        tracing::debug!(
            program = %program.display(),
            status = %output.status,
            code = output.status.code(),
            %stderr,
            "Web 启动工具返回非零状态"
        );
    }
    Ok(output)
}

impl Service {
    pub(crate) async fn bind(bind: Bind, dir: &Path) -> Result<Self> {
        let address = match bind {
            Bind::Address(address) => address.get(),
            Bind::Wifi(port) => SocketAddrV4::new(wifi::select().await?, port.get()),
        };
        ensure!(
            (address.ip().is_private() || address.ip().is_loopback()) && address.port() != 0,
            "请指定回环或私网 IPv4 地址和非零端口"
        );
        let listener = TcpListener::bind(address)
            .await
            .with_context(|| format!("无法监听 {address}"))?;
        let tls = match bind {
            Bind::Address(_) => tls::load(dir, &dir.join("server.pem"))?,
            Bind::Wifi(_) => tls::for_wifi(dir, *address.ip()).await?,
        };
        let host = if address.port() == 443 {
            address.ip().to_string()
        } else {
            address.to_string()
        };
        Ok(Self {
            listener,
            tls,
            host,
        })
    }

    pub(super) async fn listen(
        self,
        tx: mpsc::Sender<Message>,
        catalog: WebAssets,
        idle: Option<u32>,
    ) -> Result<()> {
        // The public catalog is immutable for the lifetime of this listener.
        // Its identity is independent of session switches and pairing secrets.
        let instance = HeaderValue::from_str(&uuid::Uuid::now_v7().to_string())?;
        let app = Router::new()
            .fallback(dispatch)
            .layer(axum::middleware::from_fn_with_state(
                instance,
                limit_body_time,
            ))
            .with_state((tx, self.host, catalog, idle));
        let mut tasks = JoinSet::new();
        loop {
            tokio::select! {
                Some(_) = tasks.join_next() => {},
                accepted = self.listener.accept(), if tasks.len() < 64 => {
                    let (socket, peer) = match accepted {
                        Ok(pair) => pair,
                        Err(error) => {
                            if is_transient_accept_error(error.kind()) {
                                tracing::debug!(%error, "Web 服务接收连接时遇到瞬态错误");
                            } else {
                                tracing::warn!(%error, "Web 服务接收连接失败，稍后重试");
                                tokio::time::sleep(Duration::from_millis(50)).await;
                            }
                            continue;
                        }
                    };
                    if !matches!(peer.ip(), std::net::IpAddr::V4(ip) if ip.is_private() || ip.is_loopback()) {
                        continue;
                    }
                    let tls = self.tls.clone();
                    let router = TowerToHyperService::new(app.clone());
                    tasks.spawn(async move {
                        if let Ok(Ok(stream)) = tokio::time::timeout(Duration::from_secs(8), tls.accept(socket)).await {
                            let _ = serve_connection(stream, router).await;
                        }
                    });
                }
            }
        }
    }
}

async fn serve_connection(
    stream: TlsStream<TcpStream>,
    router: TowerToHyperService<Router>,
) -> hyper::Result<()> {
    let header_timeout = Duration::from_secs(10);
    if stream.get_ref().1.alpn_protocol() != Some(b"h2") {
        // HTTP/1.1 also covers older clients that do not offer ALPN.
        return serve_http1(stream, router, header_timeout).await;
    }
    serve_http2(stream, router, header_timeout).await
}

async fn serve_http1<I>(
    stream: I,
    router: TowerToHyperService<Router>,
    header_timeout: Duration,
) -> hyper::Result<()>
where
    I: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    hyper::server::conn::http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(header_timeout)
        .serve_connection(TokioIo::new(stream), router)
        .await
}

async fn serve_http2<I>(
    stream: I,
    router: TowerToHyperService<Router>,
    header_timeout: Duration,
) -> hyper::Result<()>
where
    I: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    // Bound the HTTP/2 preface and first headers without imposing a lifetime
    // on SSE or on an active command. Each request body has its own deadline.
    let first = Notify::new();
    let service = service_fn(|request| {
        first.notify_one();
        router.call(request)
    });
    let connection = hyper::server::conn::http2::Builder::new(TokioExecutor::new())
        .timer(TokioTimer::new())
        .max_concurrent_streams(32)
        .keep_alive_interval(Duration::from_secs(30))
        .keep_alive_timeout(Duration::from_secs(10))
        .serve_connection(TokioIo::new(stream), service);
    tokio::pin!(connection);
    tokio::select! {
        result = &mut connection => result,
        () = first.notified() => connection.await,
        () = tokio::time::sleep(header_timeout) => Ok(()),
    }
}

async fn dispatch(
    State((tx, host, catalog, idle)): State<(
        mpsc::Sender<Message>,
        String,
        WebAssets,
        Option<u32>,
    )>,
    method: Method,
    version: Version,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let path = uri.path();
    if path.starts_with("/api/") {
        let wire = boundary::WireRequest {
            method,
            version,
            uri,
            headers,
            body,
        };
        let (reply, rx) = oneshot::channel();
        if tx.try_send(Message { wire, reply }).is_err() {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        rx.await
            .unwrap_or_else(|_| StatusCode::SERVICE_UNAVAILABLE.into_response())
    } else if method == Method::GET && boundary::targets_host(version, &uri, &headers, &host) {
        let (mime, data): (&str, &[u8]) = match path {
            "/" => (
                "text/html; charset=utf-8",
                include_bytes!(concat!(env!("OUT_DIR"), "/index.html")),
            ),
            "/app.js" => (
                "text/javascript",
                include_bytes!(concat!(env!("OUT_DIR"), "/app.js")),
            ),
            "/sw.js" => (
                "text/javascript",
                include_bytes!(concat!(env!("OUT_DIR"), "/sw.js")),
            ),
            "/app.css" => (
                "text/css",
                include_bytes!(concat!(env!("OUT_DIR"), "/app.css")),
            ),
            "/ui.css" => (
                "text/css",
                include_bytes!(concat!(env!("OUT_DIR"), "/ui.css")),
            ),
            "/adv/adv.css" => (
                "text/css",
                include_bytes!(concat!(env!("OUT_DIR"), "/adv/adv.css")),
            ),
            "/adv/replay.js" => (
                "text/javascript",
                include_bytes!(concat!(env!("OUT_DIR"), "/adv/replay.js")),
            ),
            "/content.json" => {
                return axum::Json(serde_json::json!({
                    "portraits":catalog.portrait_layout(),"notice":catalog.notice(),"idleBottom":idle
                }))
                .into_response();
            }
            path if path.starts_with("/adv/") => {
                let Some(bytes) = catalog.background(path) else {
                    return StatusCode::NOT_FOUND.into_response();
                };
                return (
                    [(header::CONTENT_TYPE, "image/png")],
                    Bytes::from_owner(bytes),
                )
                    .into_response();
            }
            "/manifest.webmanifest" => (
                "application/manifest+json",
                include_bytes!(concat!(env!("OUT_DIR"), "/manifest.webmanifest")),
            ),
            "/192.png" => (
                "image/png",
                include_bytes!(concat!(env!("OUT_DIR"), "/192.png")),
            ),
            "/512.png" => (
                "image/png",
                include_bytes!(concat!(env!("OUT_DIR"), "/512.png")),
            ),
            _ => return StatusCode::NOT_FOUND.into_response(),
        };
        ([(header::CONTENT_TYPE, mime)], data).into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

// Bound body reads separately so slow uploads cannot occupy every connection.
// Long-running commands and SSE responses are outside this deadline.
async fn limit_body_time(
    State(instance): State<HeaderValue>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let (parts, body) = request.into_parts();
    let identifies_content = matches!(parts.uri.path(), "/content.json" | "/api/state");
    let mut response = match tokio::time::timeout(
        Duration::from_secs(10),
        axum::body::to_bytes(body, 65536),
    )
    .await
    {
        Ok(Ok(bytes)) => {
            next.run(axum::extract::Request::from_parts(parts, bytes.into()))
                .await
        }
        Ok(Err(_)) => StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(_) => StatusCode::REQUEST_TIMEOUT.into_response(),
    };
    if identifies_content && response.status().is_success() {
        response.headers_mut().insert("x-nekos-host", instance);
    }
    apply_security_headers(response)
}

#[cfg(test)]
#[path = "transport_tests.rs"]
mod tests;

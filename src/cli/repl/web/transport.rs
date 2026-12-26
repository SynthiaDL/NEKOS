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
use std::{net::SocketAddrV4, path::Path, sync::Arc, time::Duration};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{Notify, mpsc, oneshot},
    task::JoinSet,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        self,
        crypto::ring,
        pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    },
    server::TlsStream,
};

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

impl Service {
    pub(in crate::cli) async fn bind(address: SocketAddrV4, dir: &Path) -> Result<Self> {
        ensure!(
            (address.ip().is_private() || address.ip().is_loopback()) && address.port() != 0,
            "请指定回环或私网 IPv4 地址和非零端口"
        );
        let certs = CertificateDer::pem_file_iter(dir.join("server.pem"))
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
        let listener = TcpListener::bind(address)
            .await
            .context("无法监听指定地址")?;
        let host = if address.port() == 443 {
            address.ip().to_string()
        } else {
            address.to_string()
        };
        Ok(Self {
            listener,
            tls: TlsAcceptor::from(Arc::new(config)),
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
                include_bytes!("frontend/index.html"),
            ),
            "/app.js" => (
                "text/javascript",
                include_bytes!(concat!(env!("OUT_DIR"), "/app.js")),
            ),
            "/sw.js" => ("text/javascript", include_bytes!("frontend/sw.js")),
            "/app.css" => ("text/css", include_bytes!("frontend/app.css")),
            "/ui.css" => (
                "text/css",
                include_bytes!(concat!(env!("OUT_DIR"), "/ui.css")),
            ),
            "/adv/adv.css" => ("text/css", include_bytes!("frontend/adv/adv.css")),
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
                include_bytes!("frontend/manifest.webmanifest"),
            ),
            "/192.png" => ("image/png", include_bytes!("frontend/192.png")),
            "/512.png" => ("image/png", include_bytes!("frontend/512.png")),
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

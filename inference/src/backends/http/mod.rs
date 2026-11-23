//! HTTP provider transports. Business roles and their output contracts live above this layer.
mod gemini;
mod network;
mod openai_compatible;
mod schema;
pub use network::{HttpPool, NetworkSettings};

pub use gemini::GeminiClient;
pub use openai_compatible::OpenAiClient;
pub(crate) use schema::{normalize_schema_for_provider, normalize_strict_schema_for_provider};

use super::duration_ms;
pub(super) use super::elapsed_ms;
use crate::{Error, Result};
use reqwest::header::RETRY_AFTER;
use serde::{Deserialize, de::DeserializeOwned};
#[cfg(test)]
use std::net::IpAddr;
use std::time::Duration;

pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
pub const DEEPSEEK_REQUEST_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Deserialize)]
struct ApiErrorEnvelope {
    error: ApiError,
}

#[derive(Deserialize)]
pub(super) struct ApiError {
    pub(super) message: String,
    pub(super) code: Option<serde_json::Value>,
    metadata: Option<ApiErrorMetadata>,
}

#[derive(Deserialize)]
struct ApiErrorMetadata {
    raw: Option<serde_json::Value>,
}
impl ApiError {
    pub(super) fn code_str(&self) -> Option<&str> {
        self.code.as_ref().and_then(serde_json::Value::as_str)
    }
}

#[cfg(test)]
fn http_client_with_timeout(
    proxy: Option<&str>,
    bind: Option<IpAddr>,
    timeout: Duration,
) -> Result<reqwest::Client> {
    NetworkSettings::new(proxy)?.client(bind, timeout)
}

pub(super) async fn decode_api_response<T: DeserializeOwned>(
    response: reqwest::Response,
    backend: &str,
    model: &str,
    context_limit: crate::ContextLimitPolicy,
) -> Result<T> {
    let status = response.status();
    let retry_after = retry_after(response.headers().get(RETRY_AFTER));
    let bytes = response.bytes().await?;
    if !status.is_success() || backend == "openrouter" {
        let parsed = serde_json::from_slice::<ApiErrorEnvelope>(&bytes).ok();
        if status.is_success() && parsed.is_none() {
            return Ok(serde_json::from_slice(&bytes)?);
        }
        let code = parsed.as_ref().and_then(|e| e.error.code_str());
        let message = parsed.as_ref().map_or_else(
            || String::from_utf8_lossy(&bytes).into_owned(),
            |error| error.error.message.clone(),
        );
        let nested = parsed
            .as_ref()
            .and_then(|e| e.error.metadata.as_ref())
            .and_then(|m| m.raw.as_ref());
        if (status.is_success() || matches!(status.as_u16(), 400 | 413 | 422))
            && (crate::error::is_provider_context_limit_message(code, &message)
                || (backend == "openrouter" && nested.is_some_and(nested_context_limit)))
        {
            return Err(Error::ContextLimit(Box::new(
                crate::ContextLimitError::provider_reported(
                    backend,
                    model,
                    Some(context_limit),
                    format!("HTTP {}: {message}", status.as_u16()),
                ),
            )));
        }
        return Err(Error::Api {
            status: status.as_u16(),
            message,
            retry_after,
        });
    }
    Ok(serde_json::from_slice(&bytes)?)
}

fn nested_context_limit(raw: &serde_json::Value) -> bool {
    let decoded = raw
        .as_str()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok());
    let value = decoded.as_ref().unwrap_or(raw);
    let error = value.get("error").unwrap_or(value);
    let detail = error
        .get("message")
        .and_then(serde_json::Value::as_str)
        .or_else(|| error.as_str())
        .unwrap_or("");
    crate::error::is_provider_context_limit_message(
        error.get("code").and_then(serde_json::Value::as_str),
        detail,
    )
}

pub(super) struct RetryAttemptStats {
    pub(super) request_attempts: u32,
    pub(super) retry_wait_ms: u64,
}

pub(super) async fn retry_with_backoff<T, F, Fut>(
    max_attempts: u32,
    stage: &str,
    backend: &str,
    mut operation: F,
) -> Result<(T, RetryAttemptStats)>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T>>,
{
    let mut delay = Duration::from_millis(400);
    let mut retry_wait_ms = 0_u64;
    for attempt in 1..=max_attempts {
        match operation().await {
            Ok(value) => {
                return Ok((
                    value,
                    RetryAttemptStats {
                        request_attempts: attempt,
                        retry_wait_ms,
                    },
                ));
            }
            Err(error) if attempt < max_attempts && retryable_model_error(&error, false) => {
                let wait = error
                    .retry_after()
                    .unwrap_or(delay)
                    .min(Duration::from_secs(20));
                tracing::warn!(stage, backend, attempt, wait_ms = wait.as_millis(), error = %error, "retrying model request");
                retry_wait_ms = retry_wait_ms.saturating_add(duration_ms(wait));
                tokio::time::sleep(wait).await;
                delay = delay.saturating_mul(2);
            }
            Err(error) => return Err(error),
        }
    }
    unreachable!("bounded retry loop returns")
}

pub(super) fn retryable_model_error(error: &Error, retry_timeouts: bool) -> bool {
    if !retry_timeouts && matches!(error, Error::Http(http_error) if http_error.is_timeout()) {
        return false;
    }
    match error {
        Error::Http(error) => error.is_timeout() || error.is_connect() || error.is_request(),
        Error::Api { status, .. } => matches!(status, 408 | 409 | 429) || *status >= 500,
        Error::InvalidModelOutput(_) | Error::Incomplete(_) => true,
        _ => false,
    }
}

fn retry_after(value: Option<&reqwest::header::HeaderValue>) -> Option<Duration> {
    value?
        .to_str()
        .ok()?
        .parse::<u64>()
        .ok()
        .map(Duration::from_secs)
}

#[cfg(test)]
mod tests {
    use super::{http_client_with_timeout, retryable_model_error};

    #[test]
    fn explicit_network_settings_ignore_ambient_proxy_variables() {
        use std::io::{BufRead, BufReader, Write};
        const CHILD: &str = "NEKOS_NETWORK_ISOLATION_TEST";
        if let Ok(mode) = std::env::var(CHILD) {
            let address = std::env::var("NEKOS_NETWORK_TEST_ADDRESS").unwrap();
            let runtime = tokio::runtime::Runtime::new().unwrap();
            runtime.block_on(async {
                let proxy = (mode == "proxy").then_some(address.as_str());
                let client =
                    http_client_with_timeout(proxy, None, std::time::Duration::from_secs(3))
                        .unwrap();
                let target = if proxy.is_some() {
                    "http://nekos-proxy-test.invalid/request"
                } else {
                    &address
                };
                assert_eq!(
                    client
                        .get(target)
                        .send()
                        .await
                        .unwrap()
                        .text()
                        .await
                        .unwrap(),
                    "ok"
                );
            });
            return;
        }
        for mode in ["direct", "proxy"] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let address = format!("http://{}", listener.local_addr().unwrap());
            let server = std::thread::spawn(move || {
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
                let mut socket = loop {
                    match listener.accept() {
                        Ok((socket, _)) => break socket,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(
                                std::time::Instant::now() < deadline,
                                "request never arrived"
                            );
                            std::thread::sleep(std::time::Duration::from_millis(10));
                        }
                        Err(error) => panic!("{error}"),
                    }
                };
                // Winsock can inherit the listener's nonblocking mode on accept.
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(std::time::Duration::from_secs(3)))
                    .unwrap();
                let mut headers = BufReader::new(&socket).lines();
                let request_line = headers.next().expect("missing request line").unwrap();
                let expected = if mode == "proxy" {
                    "GET http://nekos-proxy-test.invalid/request HTTP/1.1"
                } else {
                    "GET / HTTP/1.1"
                };
                assert_eq!(request_line, expected);
                loop {
                    if headers
                        .next()
                        .expect("incomplete request headers")
                        .unwrap()
                        .is_empty()
                    {
                        break;
                    }
                }
                socket
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .unwrap();
            });
            // A separate process avoids unsafe environment mutation and races
            // with parallel HTTP tests. An unusable proxy must never be used.
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "backends::http::tests::explicit_network_settings_ignore_ambient_proxy_variables", "--nocapture"])
                .env(CHILD, mode)
                .env("NEKOS_NETWORK_TEST_ADDRESS", address)
                .env("HTTP_PROXY", "http://127.0.0.1:1")
                .env("HTTPS_PROXY", "http://127.0.0.1:1")
                .env("ALL_PROXY", "http://127.0.0.1:1")
                .env("http_proxy", "http://127.0.0.1:1")
                .env("https_proxy", "http://127.0.0.1:1")
                .env("all_proxy", "http://127.0.0.1:1")
                .env("NO_PROXY", "")
                .env("no_proxy", "")
                .output().unwrap();
            server.join().unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    #[test]
    fn retry_policy_distinguishes_transient_api_failures_from_terminal_responses() {
        for (status, retry) in [
            (400, false),
            (401, false),
            (403, false),
            (404, false),
            (408, true),
            (409, true),
            (429, true),
            (500, true),
            (503, true),
        ] {
            let error = crate::Error::Api {
                status,
                message: "provider diagnostic".into(),
                retry_after: None,
            };
            assert_eq!(retryable_model_error(&error, false), retry, "{status}");
        }
        for error in [
            crate::Error::Refusal("refused".into()),
            crate::Error::OutputLimit("limit".into()),
            crate::Error::ContextLimit(Box::new(crate::ContextLimitError::provider_reported(
                "openai",
                "gpt-test",
                None,
                "context length exceeded",
            ))),
            crate::Error::InvalidCallOptions("invalid".into()),
            crate::Error::Storage(nekos_storage::Error::ConcurrentTurnConflict),
        ] {
            assert!(!retryable_model_error(&error, false));
        }
        assert!(retryable_model_error(
            &crate::Error::Incomplete("incomplete".into()),
            false
        ));
    }

    #[tokio::test]
    async fn http_deadline_includes_waiting_for_response_and_is_not_retried() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (_stream, _) = listener.accept().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(100));
        });
        let client =
            http_client_with_timeout(None, None, std::time::Duration::from_millis(20)).unwrap();
        let error = client
            .get(format!("http://{address}"))
            .send()
            .await
            .unwrap_err();
        assert!(error.is_timeout());
        assert!(!retryable_model_error(&crate::Error::Http(error), false));
        server.join().unwrap();
    }
}

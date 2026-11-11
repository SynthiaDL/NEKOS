//! HTTP provider transports. Business roles and their output contracts live above this layer.
mod gemini;
mod openai_compatible;
mod schema;

pub use gemini::GeminiClient;
pub use openai_compatible::OpenAiClient;
pub(crate) use schema::{normalize_schema_for_provider, normalize_strict_schema_for_provider};

use crate::inference::{Error, Result};
use reqwest::header::RETRY_AFTER;
use serde::{Deserialize, de::DeserializeOwned};
use std::{
    net::IpAddr,
    time::{Duration, Instant},
};

pub(super) const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Deserialize)]
struct ApiErrorEnvelope {
    error: ApiError,
}

#[derive(Deserialize)]
pub(super) struct ApiError {
    pub(super) message: String,
}

pub(super) fn http_client(
    proxy: Option<&str>,
    bind_address: Option<IpAddr>,
) -> Result<reqwest::Client> {
    http_client_with_timeout(proxy, bind_address, DEFAULT_REQUEST_TIMEOUT)
}

pub(super) fn http_client_with_timeout(
    proxy: Option<&str>,
    bind_address: Option<IpAddr>,
    timeout: Duration,
) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(timeout)
        .user_agent(concat!(
            env!("CARGO_PKG_NAME"),
            "/",
            env!("CARGO_PKG_VERSION")
        ));
    if let Some(proxy) = proxy.map(str::trim).filter(|proxy| !proxy.is_empty()) {
        builder = builder.proxy(reqwest::Proxy::all(proxy)?);
    }
    if let Some(bind_address) = bind_address {
        builder = builder.local_address(bind_address);
    }
    Ok(builder.build()?)
}

pub(super) async fn decode_api_response<T: DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T> {
    let status = response.status();
    let retry_after = retry_after(response.headers().get(RETRY_AFTER));
    let bytes = response.bytes().await?;
    if !status.is_success() {
        let message = serde_json::from_slice::<ApiErrorEnvelope>(&bytes)
            .ok()
            .map_or_else(
                || String::from_utf8_lossy(&bytes).into_owned(),
                |error| error.error.message,
            );
        return Err(Error::Api {
            status: status.as_u16(),
            message,
            retry_after,
        });
    }
    Ok(serde_json::from_slice(&bytes)?)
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

pub(super) fn elapsed_ms(started_at: Instant) -> u64 {
    duration_ms(started_at.elapsed())
}

pub(super) fn duration_ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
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
            let error = crate::inference::Error::Api {
                status,
                message: "provider diagnostic".into(),
                retry_after: None,
            };
            assert_eq!(retryable_model_error(&error, false), retry, "{status}");
        }
        for error in [
            crate::inference::Error::Refusal("refused".into()),
            crate::inference::Error::OutputLimit("limit".into()),
            crate::inference::Error::InvalidCallOptions("invalid".into()),
            crate::inference::Error::Storage(crate::storage::Error::ConcurrentTurnConflict),
        ] {
            assert!(!retryable_model_error(&error, false));
        }
        assert!(retryable_model_error(
            &crate::inference::Error::Incomplete("incomplete".into()),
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
        assert!(!retryable_model_error(
            &crate::inference::Error::Http(error),
            false
        ));
        server.join().unwrap();
    }
}

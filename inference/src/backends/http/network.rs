//! Explicit proxy and trust roots; never consult process proxy or CA variables.
use crate::{Error, Result};
use std::{net::IpAddr, time::Duration};

#[derive(Clone)]
pub struct HttpPool(pub(super) reqwest::Client);

#[derive(Clone)]
pub struct NetworkSettings {
    proxy: Option<reqwest::Proxy>,
    certificates: Vec<reqwest::Certificate>,
    identity: String,
}

impl std::fmt::Debug for NetworkSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NetworkSettings")
            .field("proxy", &self.proxy.is_some())
            .finish_non_exhaustive()
    }
}

impl NetworkSettings {
    pub fn new(proxy: Option<&str>) -> Result<Self> {
        let explicit_proxy = proxy
            .map(|url| {
                if url.trim().is_empty() {
                    return Err(Error::InvalidConfiguration(
                        "proxy must not be blank".into(),
                    ));
                }
                reqwest::Proxy::all(url).map_err(|_| {
                    Error::InvalidConfiguration("invalid proxy URL (value redacted)".into())
                })
            })
            .transpose()?;
        let certificates = webpki_root_certs::TLS_SERVER_ROOT_CERTS
            .iter()
            .map(|der| reqwest::Certificate::from_der(der.as_ref()))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        // Preserve the existing fingerprint for clients using the built-in roots.
        let identity = crate::types::configuration_fingerprint(&serde_json::json!({
            "policy":"explicit-network-v1", "proxy":proxy, "ca":null,
        }));
        Ok(Self {
            proxy: explicit_proxy,
            certificates,
            identity,
        })
    }

    pub fn identity(&self) -> &str {
        &self.identity
    }
    pub fn summary(&self) -> String {
        format!(
            "代理={}；证书=内置根证书",
            if self.proxy.is_some() {
                "显式代理"
            } else {
                "直连"
            },
        )
    }
    pub fn pool(&self, bind: Option<IpAddr>, timeout: Duration) -> Result<HttpPool> {
        Ok(HttpPool(self.client(bind, timeout)?))
    }
    pub fn client(&self, bind: Option<IpAddr>, timeout: Duration) -> Result<reqwest::Client> {
        let mut builder = reqwest::Client::builder()
            .no_proxy()
            .tls_certs_only(self.certificates.clone())
            .tls_sslkeylogfile(false)
            .connect_timeout(Duration::from_secs(10))
            .timeout(timeout)
            .user_agent(concat!("nekos/", env!("CARGO_PKG_VERSION")));
        if let Some(proxy) = &self.proxy {
            builder = builder.proxy(proxy.clone());
        }
        if let Some(bind) = bind {
            builder = builder.local_address(bind);
        }
        Ok(builder.build()?)
    }
}

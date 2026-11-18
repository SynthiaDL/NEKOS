//! Explicit proxy and trust roots; never consult process proxy or CA variables.
use crate::{Error, Result};
use std::{net::IpAddr, path::Path, time::Duration};

#[derive(Clone)]
pub struct HttpPool(pub(super) reqwest::Client);

#[derive(Clone)]
pub struct NetworkSettings {
    proxy: Option<String>,
    certificates: Vec<reqwest::Certificate>,
    identity: String,
    custom_ca: bool,
}

impl std::fmt::Debug for NetworkSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NetworkSettings")
            .field("proxy", &self.proxy.is_some())
            .field("custom_ca", &self.custom_ca)
            .finish_non_exhaustive()
    }
}

pub fn validate_proxy_and_ca(
    proxy: Option<&str>,
    extra_ca: Option<&Path>,
) -> Result<Option<Vec<u8>>> {
    if let Some(proxy) = proxy {
        if proxy.trim().is_empty() {
            return Err(Error::InvalidConfiguration(
                "proxy must not be blank".into(),
            ));
        }
        reqwest::Proxy::all(proxy).map_err(|_| {
            Error::InvalidConfiguration("invalid proxy URL (value redacted)".into())
        })?;
    }
    let pem = extra_ca.map(std::fs::read).transpose()?;
    if let Some(pem) = &pem {
        let extra = reqwest::Certificate::from_pem_bundle(pem)?;
        if extra.is_empty() {
            return Err(Error::InvalidConfiguration(
                "CA file contains no certificates".into(),
            ));
        }
    }
    Ok(pem)
}

impl NetworkSettings {
    pub fn new(proxy: Option<&str>, extra_ca: Option<&Path>) -> Result<Self> {
        let pem = validate_proxy_and_ca(proxy, extra_ca)?;
        let mut certificates = webpki_root_certs::TLS_SERVER_ROOT_CERTS
            .iter()
            .map(|der| reqwest::Certificate::from_der(der.as_ref()))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        if let Some(pem) = &pem {
            certificates.extend(reqwest::Certificate::from_pem_bundle(pem)?);
        }
        let identity = crate::types::configuration_fingerprint(&serde_json::json!({
            "policy":"explicit-network-v1", "proxy":proxy, "ca":pem,
        }));
        Ok(Self {
            proxy: proxy.map(str::to_owned),
            certificates,
            identity,
            custom_ca: extra_ca.is_some(),
        })
    }

    pub fn identity(&self) -> &str {
        &self.identity
    }
    pub fn summary(&self) -> String {
        format!(
            "代理={}；证书={}",
            if self.proxy.is_some() {
                "显式代理"
            } else {
                "直连"
            },
            if self.custom_ca {
                "内置根证书与自定义 CA"
            } else {
                "内置根证书"
            }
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
            builder = builder.proxy(reqwest::Proxy::all(proxy).map_err(|_| {
                Error::InvalidConfiguration("invalid proxy URL (value redacted)".into())
            })?);
        }
        if let Some(bind) = bind {
            builder = builder.local_address(bind);
        }
        Ok(builder.build()?)
    }
}

//! Settings of this computer. Proxy, TLS exceptions and additional authorities live here and not in
//! workspaces, so a cloned repository can neither redirect traffic nor weaken TLS.

use bakuapi_core::{
    Error, Result,
    http::{Proxy, Transport},
    secrets::SecretStore,
    tls::{self, TlsSettings},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const PROXY_SECRET: &str = "app/proxy-password";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Authority {
    pub name: String,
    pub pem: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: String,
    pub font_size: u32,
    pub word_wrap: bool,
    pub timeout_ms: u64,
    pub connect_timeout_ms: u64,
    pub follow_redirects: bool,
    pub max_redirects: u32,
    pub memory_limit_mb: u64,
    pub body_limit_mb: u64,
    pub proxy: Proxy,
    pub insecure_hosts: Vec<String>,
    pub authorities: Vec<Authority>,
    pub history_limit: u32,
    pub confirm_production: bool,
    /// Command → key combination, only where it differs from the default
    pub shortcuts: BTreeMap<String, String>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            font_size: 13,
            word_wrap: true,
            timeout_ms: 30_000,
            connect_timeout_ms: 10_000,
            follow_redirects: true,
            max_redirects: 10,
            memory_limit_mb: 5,
            body_limit_mb: 1024,
            proxy: Proxy::System,
            insecure_hosts: vec![],
            authorities: vec![],
            history_limit: 1000,
            confirm_production: true,
            shortcuts: BTreeMap::new(),
        }
    }
}
impl Settings {
    pub fn check(&self) -> Result<()> {
        let bad = |m: &str| Err(Error::validation(m));
        if !["dark", "light", "system"].contains(&self.theme.as_str()) {
            return bad("Unknown theme");
        }
        if !(9..=28).contains(&self.font_size)
            || self.timeout_ms > 86_400_000
            || !(100..=600_000).contains(&self.connect_timeout_ms)
            || self.max_redirects > 50
        {
            return bad("A setting is out of range");
        }
        if !(1..=50).contains(&self.memory_limit_mb) || !(1..=20_480).contains(&self.body_limit_mb) || self.history_limit > 20_000 {
            return bad("A limit is out of range");
        }
        for h in &self.insecure_hosts {
            if h.trim().is_empty() || h.contains(['/', ' ']) || h == "*" || h == "*." {
                return bad("A TLS exception must name one host, such as localhost or *.dev.example.com");
            }
        }
        for a in &self.authorities {
            tls::certificates(&a.pem)?;
        }
        if let Proxy::Custom { url, .. } = &self.proxy
            && !["http://", "https://", "socks5://", "socks5h://"].iter().any(|s| url.trim().starts_with(s))
        {
            return bad("The proxy address must start with http://, https://, socks5:// or socks5h://");
        }
        Ok(())
    }

    pub fn transport(&self, store: &dyn SecretStore) -> Result<Transport> {
        let mut proxy = self.proxy.clone();
        if let Proxy::Custom { username, password, .. } = &mut proxy
            && !username.is_empty()
        {
            *password = store.get(PROXY_SECRET)?;
        }
        Ok(Transport {
            proxy,
            tls: TlsSettings {
                insecure_hosts: self.insecure_hosts.clone(),
                ca_certificates: self.authorities.iter().map(|a| a.pem.clone()).collect(),
                identity: None,
            },
            timeout_ms: self.timeout_ms,
            connect_timeout_ms: self.connect_timeout_ms,
            follow_redirects: self.follow_redirects,
            max_redirects: self.max_redirects,
            memory_limit: self.memory_limit_mb as usize * 1024 * 1024,
            body_limit: self.body_limit_mb * 1024 * 1024,
        })
    }
}

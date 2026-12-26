//! TLS configuration. Certificates are always checked, by the operating system's verifier. An
//! exception for a host turns a failed check into a recorded warning. It never skips the check.

use crate::error::{Error, ErrorKind, Result};
use rustls::{
    ClientConfig, DigitallySignedStruct, SignatureScheme,
    client::{
        ClientSessionMemoryCache, ClientSessionStore, Resumption, Tls12ClientSessionValue, Tls13ClientSessionValue, WebPkiServerVerifier,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    },
    crypto::CryptoProvider,
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime, pem::PemObject},
};
use serde::Serialize;
use std::{
    sync::{Arc, LazyLock, Mutex},
    time::Instant,
};

pub static PROVIDER: LazyLock<Arc<CryptoProvider>> = LazyLock::new(|| Arc::new(rustls::crypto::aws_lc_rs::default_provider()));

#[derive(Debug, Clone, Serialize)]
pub struct Certificate {
    pub subject: String,
    pub issuer: String,
    pub not_before: String,
    pub not_after: String,
    pub names: Vec<String>,
}

/// What the TLS layer observed during one request.
#[derive(Debug, Default)]
pub struct Observed {
    /// Start of each handshake
    pub starts: Mutex<Vec<Instant>>,
    pub certificate: Mutex<Option<Certificate>>,
    /// Why the certificate was not trusted
    pub untrusted: Mutex<Option<String>>,
    /// Set when that ended the connection
    pub rejected: Mutex<bool>,
}
impl Observed {
    /// Why the connection was refused, if the certificate was the reason
    pub fn refusal(&self) -> Option<String> {
        let rejected = *self.rejected.lock().unwrap_or_else(|p| p.into_inner());
        rejected.then(|| self.untrusted.lock().unwrap_or_else(|p| p.into_inner()).clone()).flatten()
    }
}

#[derive(Debug, Clone, Default)]
pub struct TlsSettings {
    /// Hosts whose certificate problems are accepted
    pub insecure_hosts: Vec<String>,
    /// Additional trusted authorities, PEM
    pub ca_certificates: Vec<String>,
    /// Client certificate chain and private key, PEM
    pub identity: Option<(String, crate::secrets::Secret)>,
}

pub fn config(s: &TlsSettings, alpn: &[&[u8]], seen: Arc<Observed>) -> Result<ClientConfig> {
    let bad = |e: rustls::Error| Error::new(ErrorKind::Tls, format!("TLS could not be set up: {e}"));
    let mut extra = rustls::RootCertStore::empty();
    for pem in &s.ca_certificates {
        for c in certificates(pem)? {
            extra.add(c).map_err(bad)?;
        }
    }
    let extra = if extra.is_empty() {
        None
    } else {
        let v = WebPkiServerVerifier::builder_with_provider(Arc::new(extra), PROVIDER.clone())
            .build()
            .map_err(|e| Error::new(ErrorKind::Tls, format!("The additional certificate authorities are not usable: {e}")))?;
        Some(v)
    };
    // A system without any root certificates can still use the additional authorities.
    let system = match rustls_platform_verifier::Verifier::new(PROVIDER.clone()) {
        Ok(v) => Some(v),
        Err(_) if extra.is_some() => None,
        Err(e) => return Err(bad(e)),
    };
    let verifier = Verifier { system, extra, insecure: s.insecure_hosts.clone(), seen: seen.clone() };
    let b = ClientConfig::builder_with_provider(PROVIDER.clone())
        .with_safe_default_protocol_versions()
        .map_err(bad)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier));
    let mut c = match &s.identity {
        Some((cert, key)) => {
            let key = PrivateKeyDer::from_pem_slice(key.as_bytes()).map_err(|_| {
                Error::new(ErrorKind::Tls, "The client private key is not valid PEM")
                    .hint("Encrypted keys are not supported. Decrypt the key first, for example with openssl pkey.")
            })?;
            b.with_client_auth_cert(certificates(cert)?, key)
                .map_err(|e| Error::new(ErrorKind::Tls, format!("The client certificate does not fit its key: {e}")))?
        }
        None => b.with_no_client_auth(),
    };
    c.resumption = Resumption::store(Arc::new(Sessions { inner: ClientSessionMemoryCache::new(8), seen }));
    c.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
    Ok(c)
}

pub fn certificates(pem: &str) -> Result<Vec<CertificateDer<'static>>> {
    let list: Vec<_> = CertificateDer::pem_slice_iter(pem.as_bytes()).collect::<Result<_, _>>().unwrap_or_default();
    if list.is_empty() {
        return Err(Error::new(ErrorKind::Tls, "The text does not contain a valid PEM certificate"));
    }
    Ok(list)
}

/// `example.com`, or `*.example.com` for its subdomains
pub fn host_matches(pattern: &str, host: &str) -> bool {
    let (p, h) = (pattern.trim().to_ascii_lowercase(), host.trim_matches(['[', ']']).to_ascii_lowercase());
    match p.strip_prefix("*.") {
        Some(rest) => h.strip_suffix(rest).is_some_and(|x| x.ends_with('.')),
        None => !p.is_empty() && p.trim_matches(['[', ']']) == h,
    }
}

fn describe(der: &[u8]) -> Option<Certificate> {
    let (_, c) = x509_parser::parse_x509_certificate(der).ok()?;
    let names = c
        .subject_alternative_name()
        .ok()
        .flatten()
        .map(|s| {
            s.value
                .general_names
                .iter()
                .take(50)
                .filter_map(|n| match n {
                    x509_parser::extensions::GeneralName::DNSName(d) => Some(d.to_string()),
                    x509_parser::extensions::GeneralName::IPAddress(b) => match b.len() {
                        4 => <[u8; 4]>::try_from(*b).ok().map(|a| std::net::Ipv4Addr::from(a).to_string()),
                        16 => <[u8; 16]>::try_from(*b).ok().map(|a| std::net::Ipv6Addr::from(a).to_string()),
                        _ => None,
                    },
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    let date =
        |t: x509_parser::time::ASN1Time| chrono::DateTime::from_timestamp(t.timestamp(), 0).map(|d| d.to_rfc3339()).unwrap_or_default();
    Some(Certificate {
        subject: c.subject().to_string(),
        issuer: c.issuer().to_string(),
        not_before: date(c.validity().not_before),
        not_after: date(c.validity().not_after),
        names,
    })
}

#[derive(Debug)]
struct Verifier {
    system: Option<rustls_platform_verifier::Verifier>,
    extra: Option<Arc<WebPkiServerVerifier>>,
    insecure: Vec<String>,
    seen: Arc<Observed>,
}
impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        *self.seen.certificate.lock().unwrap_or_else(|p| p.into_inner()) = describe(cert);
        let mut result = match &self.extra {
            Some(v) => v.verify_server_cert(cert, chain, name, ocsp, now),
            None => Err(rustls::Error::General("no additional authorities".into())),
        };
        // An additional authority that knows the certificate gives the better reason for a refusal.
        let unknown =
            matches!(result, Err(rustls::Error::General(_) | rustls::Error::InvalidCertificate(rustls::CertificateError::UnknownIssuer)));
        if unknown && let Some(v) = &self.system {
            result = v.verify_server_cert(cert, chain, name, ocsp, now);
        }
        if let Err(e) = &result {
            *self.seen.untrusted.lock().unwrap_or_else(|p| p.into_inner()) = Some(explain(e));
            if self.insecure.iter().any(|p| host_matches(p, &name.to_str())) {
                return Ok(ServerCertVerified::assertion());
            }
            *self.seen.rejected.lock().unwrap_or_else(|p| p.into_inner()) = true;
        }
        result
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(m, c, d, &PROVIDER.signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(m, c, d, &PROVIDER.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        PROVIDER.signature_verification_algorithms.supported_schemes()
    }
}

pub fn explain(e: &rustls::Error) -> String {
    use rustls::CertificateError as C;
    match e {
        rustls::Error::InvalidCertificate(c) => match c {
            C::Expired | C::ExpiredContext { .. } => "the certificate has expired".into(),
            C::NotValidYet | C::NotValidYetContext { .. } => "the certificate is not valid yet".into(),
            C::NotValidForName | C::NotValidForNameContext { .. } => "the certificate is for a different host name".into(),
            C::UnknownIssuer => "the certificate is not issued by a trusted authority".into(),
            C::Revoked => "the certificate has been revoked".into(),
            other => format!("the certificate is not trusted ({other})"),
        },
        other => other.to_string(),
    }
}

/// The store that rustls asks for a previous session as the first step of every handshake. This is the
/// only place that reveals when a handshake starts.
#[derive(Debug)]
struct Sessions {
    inner: ClientSessionMemoryCache,
    seen: Arc<Observed>,
}
impl ClientSessionStore for Sessions {
    fn set_kx_hint(&self, n: ServerName<'static>, g: rustls::NamedGroup) {
        self.inner.set_kx_hint(n, g)
    }
    fn kx_hint(&self, n: &ServerName<'_>) -> Option<rustls::NamedGroup> {
        self.inner.kx_hint(n)
    }
    fn set_tls12_session(&self, n: ServerName<'static>, v: Tls12ClientSessionValue) {
        self.inner.set_tls12_session(n, v)
    }
    fn tls12_session(&self, n: &ServerName<'_>) -> Option<Tls12ClientSessionValue> {
        self.inner.tls12_session(n)
    }
    fn remove_tls12_session(&self, n: &ServerName<'static>) {
        self.inner.remove_tls12_session(n)
    }
    fn insert_tls13_ticket(&self, n: ServerName<'static>, v: Tls13ClientSessionValue) {
        self.inner.insert_tls13_ticket(n, v)
    }
    fn take_tls13_ticket(&self, n: &ServerName<'static>) -> Option<Tls13ClientSessionValue> {
        self.seen.starts.lock().unwrap_or_else(|p| p.into_inner()).push(Instant::now());
        self.inner.take_tls13_ticket(n)
    }
}

#[cfg(test)]
mod tests {
    use super::host_matches;
    #[test]
    fn exceptions_are_narrow() {
        assert!(host_matches("Localhost", "localhost") && host_matches("*.dev.test", "a.dev.test") && host_matches("::1", "[::1]"));
        assert!(
            !host_matches("*.dev.test", "dev.test")
                && !host_matches("*.dev.test", "xdev.test")
                && !host_matches("", "")
                && !host_matches("*", "a")
        );
    }
}

//! Certificate checks with an authority that is created for each run.
mod common;
use bakuapi_core::{ErrorKind, model::*};
use common::*;
use rustls::pki_types::{PrivateKeyDer, pem::PemObject};
use std::{net::SocketAddr, sync::Arc};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

struct Ca {
    pem: String,
    issuer: rcgen::Issuer<'static, rcgen::KeyPair>,
}
fn ca() -> Ca {
    let key = rcgen::KeyPair::generate().unwrap();
    let mut p = rcgen::CertificateParams::new(vec![]).unwrap();
    p.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    p.distinguished_name.push(rcgen::DnType::CommonName, "Test CA");
    let pem = p.self_signed(&key).unwrap().pem();
    Ca { pem, issuer: rcgen::Issuer::new(p, key) }
}
impl Ca {
    fn issue(&self, name: &str, client: bool) -> (String, String) {
        let key = rcgen::KeyPair::generate().unwrap();
        let mut p = rcgen::CertificateParams::new(vec![name.to_string()]).unwrap();
        p.extended_key_usages =
            vec![if client { rcgen::ExtendedKeyUsagePurpose::ClientAuth } else { rcgen::ExtendedKeyUsagePurpose::ServerAuth }];
        (p.signed_by(&key, &self.issuer).unwrap().pem(), key.serialize_pem())
    }
}

async fn server(ca: &Ca, name: &str, client_auth: bool) -> SocketAddr {
    let (cert, key) = ca.issue(name, false);
    let provider = bakuapi_core::tls::PROVIDER.clone();
    let b = rustls::ServerConfig::builder_with_provider(provider.clone()).with_safe_default_protocol_versions().unwrap();
    let b = if client_auth {
        let mut roots = rustls::RootCertStore::empty();
        roots.add(bakuapi_core::tls::certificates(&ca.pem).unwrap().remove(0)).unwrap();
        b.with_client_cert_verifier(rustls::server::WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider).build().unwrap())
    } else {
        b.with_no_client_auth()
    };
    let c = b
        .with_single_cert(bakuapi_core::tls::certificates(&cert).unwrap(), PrivateKeyDer::from_pem_slice(key.as_bytes()).unwrap())
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(c));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let Ok(mut s) = acceptor.accept(s).await else { return };
                let mut b = [0; 4096];
                let _ = s.read(&mut b).await;
                let known = s.get_ref().1.peer_certificates().is_some();
                let t = format!("client certificate: {known}");
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n{t}", t.len()).as_bytes()).await;
                let _ = s.shutdown().await;
            });
        }
    });
    a
}

#[tokio::test]
async fn certificates_are_checked_and_exceptions_are_visible() {
    let ca = ca();
    let a = server(&ca, "localhost", false).await;
    let lab = Lab::new();
    let mut j = lab.job(Request::http("t", "GET", &format!("https://localhost:{}/", a.port())));
    let none = CancellationToken::new();
    let e = lab.engine.send(&j, &none).await.err().unwrap();
    assert!(e.kind == ErrorKind::Tls && e.message.contains("not secure"), "{e:?}");

    j.transport.tls.insecure_hosts = vec!["other.test".into()];
    assert!(lab.engine.send(&j, &none).await.is_err(), "an exception is for its host only");
    j.transport.tls.insecure_hosts = vec!["localhost".into()];
    let o = lab.engine.send(&j, &none).await.unwrap();
    let t = o.response.info.tls.as_ref().unwrap();
    assert!(t.exception.is_some() && o.response.info.warnings[0].contains("exception"), "{:?}", o.response.info.warnings);

    j.transport.tls.insecure_hosts.clear();
    j.transport.tls.ca_certificates = vec![ca.pem.clone()];
    let o = lab.engine.send(&j, &none).await.unwrap();
    let i = &o.response.info;
    assert!(i.tls.as_ref().unwrap().exception.is_none() && i.warnings.is_empty());
    assert_eq!(i.tls.as_ref().unwrap().certificate.as_ref().unwrap().names, ["localhost"]);
    assert!(i.timing.tls.is_some_and(|t| t > 0.0) && i.timing.connect.is_some(), "{:?}", i.timing);

    let wrong = server(&ca, "wrong.test", false).await;
    j.request.url = format!("https://localhost:{}/", wrong.port());
    let e = lab.engine.send(&j, &none).await.err().unwrap();
    assert!(e.message.contains("different host name"), "{e:?}");
}

#[tokio::test]
async fn mutual_tls() {
    let ca = ca();
    let a = server(&ca, "localhost", true).await;
    let (certificate, key) = ca.issue("client", true);
    let lab = Lab::new();
    let mut j = lab.job(Request::http("t", "GET", &format!("https://localhost:{}/", a.port())));
    j.transport.tls.ca_certificates = vec![ca.pem.clone()];
    let none = CancellationToken::new();
    assert!(lab.engine.send(&j, &none).await.is_err());
    j.request.auth = Auth::Mtls { certificate: certificate.clone(), private_key: SecretField::text(key) };
    assert_eq!(lab.engine.send(&j, &none).await.unwrap().response.text(), "client certificate: true");
    j.request.auth = Auth::Mtls { certificate, private_key: SecretField::text("nonsense") };
    assert!(lab.engine.send(&j, &none).await.err().unwrap().message.contains("not valid PEM"));
}

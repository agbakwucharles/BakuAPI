//! Proxies and HTTP versions, with servers written here so that every byte is known.
mod common;
use bakuapi_core::{http::Proxy, model::*, secrets::Secret};
use common::*;
use hyper_util::rt::{TokioExecutor, TokioIo};
use rustls::pki_types::{PrivateKeyDer, pem::PemObject};
use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

type Log = Arc<Mutex<Vec<String>>>;

/// An HTTP proxy that wants a sign-in. Tunnels always lead to this computer, whatever name was asked for.
async fn proxy() -> (SocketAddr, Log) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (a, log) = (l.local_addr().unwrap(), Log::default());
    let seen = log.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let seen = seen.clone();
            tokio::spawn(async move {
                let mut head = vec![];
                while !head.ends_with(b"\r\n\r\n") {
                    head.push(s.read_u8().await.unwrap());
                }
                let head = String::from_utf8(head).unwrap();
                seen.lock().unwrap().push(head.clone());
                // bob:s3cret
                if !head.contains("Basic Ym9iOnMzY3JldA==") {
                    s.write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                        .await
                        .unwrap();
                } else if let Some(to) = head.strip_prefix("CONNECT ") {
                    let port = to.split_whitespace().next().unwrap().rsplit_once(':').unwrap().1.parse::<u16>().unwrap();
                    let mut server = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
                    s.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
                    let _ = tokio::io::copy_bidirectional(&mut s, &mut server).await;
                } else {
                    s.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 9\r\nconnection: close\r\n\r\nvia proxy").await.unwrap();
                }
            });
        }
    });
    (a, log)
}
fn through(url: String, password: &str, bypass: &str) -> Proxy {
    Proxy::Custom { url, username: "bob".into(), password: Some(Secret::from(password.to_string())), bypass: bypass.into() }
}

/// Answers with the HTTP version it was asked in, over TLS with both versions on offer.
async fn versions(tls: bool) -> (SocketAddr, String) {
    let key = rcgen::generate_simple_self_signed(vec!["localhost".into(), "shop.test".into()]).unwrap();
    let pem = key.cert.pem();
    let mut c = rustls::ServerConfig::builder_with_provider(bakuapi_core::tls::PROVIDER.clone())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![key.cert.der().clone()], PrivateKeyDer::from_pem_slice(key.signing_key.serialize_pem().as_bytes()).unwrap())
        .unwrap();
    c.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(c));
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let service = hyper::service::service_fn(|r: hyper::Request<hyper::body::Incoming>| async move {
                    Ok::<_, std::convert::Infallible>(hyper::Response::new(format!("{:?}", r.version())))
                });
                let server = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new());
                if tls {
                    let Ok(s) = acceptor.accept(s).await else { return };
                    let _ = server.serve_connection(TokioIo::new(s), service).await;
                } else {
                    let _ = server.serve_connection(TokioIo::new(s), service).await;
                }
            });
        }
    });
    (a, pem)
}

#[tokio::test]
async fn http_versions_are_negotiated_or_forced() {
    let (a, pem) = versions(true).await;
    let (plain, _) = versions(false).await;
    let lab = Lab::new();
    for (url, version, expected) in [
        (format!("https://localhost:{}/", a.port()), HttpVersion::Auto, "HTTP/2.0"),
        (format!("https://localhost:{}/", a.port()), HttpVersion::Http1, "HTTP/1.1"),
        (format!("https://localhost:{}/", a.port()), HttpVersion::Http2, "HTTP/2.0"),
        (format!("http://localhost:{}/", plain.port()), HttpVersion::Auto, "HTTP/1.1"),
        (format!("http://localhost:{}/", plain.port()), HttpVersion::Http2, "HTTP/2.0"),
    ] {
        let mut j = lab.job(Request::http("t", "GET", &url));
        j.request.options.http_version = version;
        j.transport.tls.ca_certificates = vec![pem.clone()];
        let o = lab.engine.send(&j, &CancellationToken::new()).await.unwrap();
        assert_eq!(o.response.text(), expected, "{url} {version:?}");
        assert!(expected.starts_with(o.response.info.version.as_str()), "shown as {}", o.response.info.version);
    }
}

#[tokio::test]
async fn proxies_with_sign_in_tunnel_and_bypass() {
    let (p, log) = proxy().await;
    let (secure, pem) = versions(true).await;
    let direct = serve(|_| async { reply(200, &[], "direct") }).await;
    let lab = Lab::new();
    let none = CancellationToken::new();
    let address = format!("http://{p}");

    // The names do not exist, so only the proxy can have answered.
    let mut j = lab.job(Request::http("t", "GET", "http://shop.test/items?a=1"));
    j.transport.proxy = through(address.clone(), "s3cret", "");
    let o = lab.engine.send(&j, &none).await.unwrap();
    assert_eq!(o.response.text(), "via proxy");
    assert!(log.lock().unwrap()[0].starts_with("GET http://shop.test/items?a=1 HTTP/1.1"), "{:?}", log.lock().unwrap());
    assert!(!serde_json::to_string(&o.response.info).unwrap().contains("s3cret"));

    j.request.url = format!("https://shop.test:{}/", secure.port());
    j.transport.tls.ca_certificates = vec![pem];
    let o = lab.engine.send(&j, &none).await.unwrap();
    assert_eq!(o.response.text(), "HTTP/2.0");
    let tunnel = log.lock().unwrap().last().unwrap().clone();
    assert!(tunnel.starts_with(&format!("CONNECT shop.test:{}", secure.port())), "{tunnel}");

    j.transport.proxy = through(address.clone(), "wrong", "");
    let e = lab.engine.send(&j, &none).await.err().unwrap();
    assert!(!format!("{e:?}").contains("wrong"), "{e:?}");
    assert!(e.message.contains("proxy"), "{e:?}");

    let count = log.lock().unwrap().len();
    j.request.url = format!("http://{direct}/");
    j.transport.proxy = through(address, "s3cret", "127.0.0.1, other.test");
    assert_eq!(lab.engine.send(&j, &none).await.unwrap().response.text(), "direct");
    assert_eq!(log.lock().unwrap().len(), count, "a bypassed host never reaches the proxy");
}

#[tokio::test]
async fn socks_proxies() {
    let server = serve(|_| async { reply(200, &[], "behind socks") }).await;
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let p = l.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut s, _) = l.accept().await.unwrap();
        let mut methods = vec![0; 2];
        s.read_exact(&mut methods).await.unwrap();
        let mut rest = vec![0; methods[1] as usize];
        s.read_exact(&mut rest).await.unwrap();
        s.write_all(&[5, 0]).await.unwrap();
        // Version, connect, reserved, IPv4 address and port
        let mut to = [0; 10];
        s.read_exact(&mut to).await.unwrap();
        assert_eq!(to[..4], [5, 1, 0, 1]);
        let mut out = TcpStream::connect(("127.0.0.1", u16::from_be_bytes([to[8], to[9]]))).await.unwrap();
        s.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await.unwrap();
        let _ = tokio::io::copy_bidirectional(&mut s, &mut out).await;
    });
    let lab = Lab::new();
    let mut j = lab.job(Request::http("t", "GET", &format!("http://{server}/")));
    j.transport.proxy = Proxy::Custom { url: format!("socks5://{p}"), username: String::new(), password: None, bypass: String::new() };
    assert_eq!(lab.engine.send(&j, &CancellationToken::new()).await.unwrap().response.text(), "behind socks");
}

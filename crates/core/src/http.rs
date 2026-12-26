//! Sends prepared requests with reqwest. Every request uses its own connections, so the timings
//! belong to it alone and nothing is shared between workspaces.

use crate::{
    error::{Error, ErrorKind, Result},
    model::HttpVersion,
    prepare::{PartData, Payload, Prepared, Sent},
    redact,
    secrets::Secret,
    tls::{self, Certificate, Observed, TlsSettings},
};
use bytes::Bytes;
use futures::{StreamExt, TryStreamExt};
use reqwest::{
    dns::{Addrs, Name, Resolve, Resolving},
    header::{HeaderMap, HeaderName, HeaderValue},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    future::Future,
    io::Write,
    path::Path,
    pin::Pin,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    task::{Context, Poll},
    time::{Duration, Instant},
};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio_util::sync::CancellationToken;
use url::Url;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Proxy {
    #[default]
    System,
    Off,
    Custom {
        url: String,
        #[serde(default)]
        username: String,
        #[serde(skip)]
        password: Option<Secret>,
        /// Comma-separated hosts that are contacted directly
        #[serde(default)]
        bypass: String,
    },
}

/// Settings of this computer. They are never read from workspace files, so a cloned repository
/// cannot redirect traffic or weaken TLS.
#[derive(Clone)]
pub struct Transport {
    pub proxy: Proxy,
    pub tls: TlsSettings,
    pub timeout_ms: u64,
    pub connect_timeout_ms: u64,
    pub follow_redirects: bool,
    pub max_redirects: u32,
    /// Bytes kept in memory. Longer bodies go to a temporary file.
    pub memory_limit: usize,
    /// Reading stops here.
    pub body_limit: u64,
}
impl Default for Transport {
    fn default() -> Self {
        Self {
            proxy: Proxy::System,
            tls: TlsSettings::default(),
            timeout_ms: 30_000,
            connect_timeout_ms: 10_000,
            follow_redirects: true,
            max_redirects: 10,
            memory_limit: 5 * 1024 * 1024,
            body_limit: 1024 * 1024 * 1024,
        }
    }
}

// ---- Cookies

#[derive(Default)]
pub struct Jar(Mutex<cookie_store::CookieStore>);

#[derive(Debug, Clone, Serialize)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    pub expires: Option<String>,
    pub secure: bool,
    pub http_only: bool,
}
fn cookie(c: &cookie_store::Cookie<'_>) -> Cookie {
    Cookie {
        name: c.name().into(),
        value: c.value().into(),
        domain: c.domain.as_cow().map(|d| d.into_owned()).unwrap_or_default(),
        path: String::from(&c.path),
        expires: c.expires_datetime().and_then(|t| chrono::DateTime::from_timestamp(t.unix_timestamp(), 0)).map(|t| t.to_rfc3339()),
        secure: c.secure().unwrap_or(false),
        http_only: c.http_only().unwrap_or(false),
    }
}
impl Jar {
    fn store(&self, headers: &HeaderMap, url: &Url) {
        let mut s = lock(&self.0);
        for v in headers.get_all("set-cookie") {
            if let Ok(v) = v.to_str() {
                let _ = s.parse(v, url);
            }
        }
    }
    fn header(&self, url: &Url) -> Option<String> {
        let s = lock(&self.0);
        let v: Vec<String> = s.get_request_values(url).map(|(n, v)| format!("{n}={v}")).collect();
        (!v.is_empty()).then(|| v.join("; "))
    }
    pub fn list(&self) -> Vec<Cookie> {
        lock(&self.0).iter_unexpired().map(cookie).collect()
    }
    pub fn remove(&self, domain: &str, path: &str, name: &str) {
        lock(&self.0).remove(domain, path, name);
    }
    pub fn clear(&self) {
        lock(&self.0).clear();
    }
}

// ---- Timing

#[derive(Default)]
struct Trace {
    dns: Mutex<Vec<(Instant, Instant)>>,
    connections: Mutex<Vec<(Instant, Instant)>>,
    tls: Arc<Observed>,
}

#[derive(Clone)]
struct Lookup(Arc<Trace>);
#[derive(Debug, thiserror::Error)]
#[error("The host {0} could not be found")]
struct DnsError(String);
impl Resolve for Lookup {
    fn resolve(&self, name: Name) -> Resolving {
        let trace = self.0.clone();
        Box::pin(async move {
            let start = Instant::now();
            let found = tokio::net::lookup_host((name.as_str(), 0)).await.map(|a| a.collect::<Vec<_>>()).unwrap_or_default();
            lock(&trace.dns).push((start, Instant::now()));
            if found.is_empty() {
                return Err(DnsError(name.as_str().into()).into());
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

/// Measures how long each connection takes to be ready for a request.
#[derive(Clone)]
struct Timed(Arc<Trace>);
#[derive(Clone)]
struct TimedService<S>(S, Arc<Trace>);
impl<S> tower::Layer<S> for Timed {
    type Service = TimedService<S>;
    fn layer(&self, s: S) -> Self::Service {
        TimedService(s, self.0.clone())
    }
}
impl<S, R> tower::Service<R> for TimedService<S>
where
    S: tower::Service<R>,
    S::Future: Send + 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<S::Response, S::Error>> + Send>>;
    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), S::Error>> {
        self.0.poll_ready(cx)
    }
    fn call(&mut self, r: R) -> Self::Future {
        let (start, trace) = (Instant::now(), self.1.clone());
        let f = self.0.call(r);
        Box::pin(async move {
            let out = f.await;
            if out.is_ok() {
                lock(&trace.connections).push((start, Instant::now()));
            }
            out
        })
    }
}

/// Milliseconds. `None` means that the phase could not be measured or did not happen, and `notes` says why.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Timing {
    pub dns: Option<f64>,
    pub connect: Option<f64>,
    pub tls: Option<f64>,
    /// From the start of the request to the response headers
    pub first_byte: Option<f64>,
    pub download: Option<f64>,
    pub total: f64,
    pub connections: usize,
    pub notes: BTreeMap<&'static str, String>,
}

fn ms(d: Duration) -> f64 {
    (d.as_secs_f64() * 1_000_000.0).round() / 1000.0
}

impl Trace {
    fn timing(&self, https: bool, ip: bool, proxied: bool) -> Timing {
        let mut t = Timing::default();
        let connections = lock(&self.connections).clone();
        t.connections = connections.len();
        let (dns, starts) = (lock(&self.dns).clone(), lock(&self.tls.starts).clone());
        let within = |i: Instant, c: &(Instant, Instant)| i >= c.0 && i <= c.1;
        let (mut d, mut c, mut s) = (Duration::ZERO, Duration::ZERO, Duration::ZERO);
        for conn in &connections {
            let lookup: Duration = dns.iter().filter(|x| within(x.0, conn)).map(|x| x.1 - x.0).sum();
            // With several attempts, the last handshake is the one that succeeded.
            let handshake = starts.iter().rfind(|x| within(**x, conn)).map_or(Duration::ZERO, |x| conn.1 - *x);
            d += lookup;
            s += handshake;
            c += (conn.1 - conn.0).saturating_sub(lookup).saturating_sub(handshake);
        }
        if connections.is_empty() {
            t.notes.insert("connect", "The connection could not be observed".into());
            return t;
        }
        t.connect = Some(ms(c));
        if dns.is_empty() {
            t.notes.insert("dns", if ip { "The address is an IP address".into() } else { "Another component resolved the name".into() });
        } else {
            t.dns = Some(ms(d));
        }
        if starts.is_empty() {
            t.notes
                .insert("tls", if https { "The handshake could not be observed".into() } else { "The connection is not encrypted".into() });
        } else {
            t.tls = Some(ms(s));
        }
        if proxied {
            t.notes.insert("proxy", "Connection times include the proxy".into());
        }
        t
    }
}

// ---- Client

fn client(t: &Transport, version: HttpVersion, identity: Option<&(String, Secret)>, trace: &Arc<Trace>) -> Result<reqwest::Client> {
    let alpn: &[&[u8]] = match version {
        HttpVersion::Auto => &[b"h2", b"http/1.1"],
        HttpVersion::Http1 => &[b"http/1.1"],
        HttpVersion::Http2 => &[b"h2"],
    };
    let mut settings = t.tls.clone();
    if let Some(i) = identity {
        settings.identity = Some(i.clone());
    }
    let mut b = reqwest::Client::builder()
        .tls_backend_preconfigured(tls::config(&settings, alpn, trace.tls.clone())?)
        .redirect(reqwest::redirect::Policy::none())
        .referer(false)
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_millis(t.connect_timeout_ms))
        .dns_resolver(Lookup(trace.clone()))
        .connector_layer(Timed(trace.clone()));
    b = match version {
        HttpVersion::Auto => b,
        HttpVersion::Http1 => b.http1_only(),
        HttpVersion::Http2 => b.http2_prior_knowledge(),
    };
    b = match &t.proxy {
        Proxy::System => b,
        Proxy::Off => b.no_proxy(),
        Proxy::Custom { url, username, password, bypass } => {
            let mut p = reqwest::Proxy::all(url.trim()).map_err(|_| {
                Error::validation("The proxy address is not valid. Use for example http://proxy.test:8080 or socks5://127.0.0.1:1080.")
            })?;
            if !username.is_empty() {
                p = p.basic_auth(username, password.as_ref().map_or("", |s| s.as_str()));
            }
            b.no_proxy().proxy(p.no_proxy(reqwest::NoProxy::from_string(bypass)))
        }
    };
    b.build().map_err(|e| classify(&e, trace, None))
}

/// Finds the cause that a person can act on. The texts of the libraries mostly repeat each other.
fn classify(e: &(dyn std::error::Error + 'static), trace: &Trace, url: Option<&Url>) -> Error {
    let host = url
        .and_then(|u| u.host_str().map(|h| format!("{h}:{}", u.port_or_known_default().unwrap_or(0))))
        .unwrap_or_else(|| "the server".into());
    // Libraries wrap this error in several layers, so the verifier's own record is used.
    if let Some(why) = trace.tls.refusal() {
        return Error::new(ErrorKind::Tls, format!("The connection to {host} is not secure: {why}"))
            .hint("For a development server, add its certificate authority or an exception for this host in Settings → Network.");
    }
    let mut at: Option<&(dyn std::error::Error + 'static)> = Some(e);
    let mut last = e.to_string();
    let mut timeout = false;
    while let Some(x) = at {
        last = x.to_string();
        if let Some(d) = x.downcast_ref::<DnsError>() {
            return Error::new(ErrorKind::Dns, d.to_string()).hint("Check the spelling, your network connection and your VPN.");
        }
        if let Some(r) = x.downcast_ref::<reqwest::Error>() {
            timeout |= r.is_timeout();
        }
        let tls = x
            .downcast_ref::<rustls::Error>()
            .or_else(|| x.downcast_ref::<std::io::Error>().and_then(|i| i.get_ref()).and_then(|i| i.downcast_ref()));
        if let Some(t) = tls {
            return Error::new(ErrorKind::Tls, format!("The TLS handshake with {host} failed: {}", tls::explain(t)));
        }
        if let Some(i) = x.downcast_ref::<std::io::Error>() {
            use std::io::ErrorKind as K;
            match i.kind() {
                K::ConnectionRefused => {
                    return Error::new(ErrorKind::Connect, format!("{host} refused the connection"))
                        .hint("Is the server running, and is the port right?");
                }
                // Windows says "aborted" where others say "reset".
                K::ConnectionReset | K::ConnectionAborted | K::BrokenPipe => {
                    return Error::new(ErrorKind::Connect, format!("{host} closed the connection before it answered"));
                }
                K::HostUnreachable | K::NetworkUnreachable => {
                    return Error::new(ErrorKind::Connect, format!("{host} cannot be reached from this network"));
                }
                K::TimedOut => timeout = true,
                _ => {}
            }
        }
        if let Some(h) = x.downcast_ref::<hyper::Error>()
            && h.is_incomplete_message()
        {
            return Error::new(ErrorKind::Connect, format!("{host} closed the connection before it answered"));
        }
        at = x.source();
    }
    if timeout {
        return Error::new(ErrorKind::Timeout, format!("{host} did not accept a connection in time"));
    }
    Error::new(ErrorKind::Protocol, format!("The request to {host} failed: {last}"))
}

async fn payload(b: reqwest::RequestBuilder, p: &Payload) -> Result<reqwest::RequestBuilder> {
    Ok(match p {
        Payload::Empty => b,
        Payload::Bytes(x) => b.body(x.clone()),
        Payload::File(path) => {
            let f = tokio::fs::File::open(path).await?;
            let len = f.metadata().await?.len();
            b.header("content-length", len).body(reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::new(f)))
        }
        Payload::Multipart(parts) => {
            let mut form = reqwest::multipart::Form::new();
            for p in parts {
                let mut part = match &p.data {
                    PartData::Text(t) => reqwest::multipart::Part::text(t.clone()),
                    PartData::File(path) => {
                        let f = tokio::fs::File::open(path).await?;
                        let len = f.metadata().await?.len();
                        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        let kind = mime_guess::from_path(path).first_or_octet_stream().to_string();
                        reqwest::multipart::Part::stream_with_length(reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::new(f)), len)
                            .file_name(name)
                            .mime_str(&kind)
                            .map_err(|_| Error::internal("Invalid media type"))?
                    }
                };
                if !p.content_type.is_empty() {
                    part = part
                        .mime_str(&p.content_type)
                        .map_err(|_| Error::validation(format!("\"{}\" is not a valid media type", p.content_type)))?;
                }
                form = form.part(p.name.clone(), part);
            }
            b.multipart(form)
        }
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct Hop {
    pub status: u16,
    pub method: String,
    pub url: String,
    pub location: String,
}

pub struct Opened {
    pub response: reqwest::Response,
    pub hops: Vec<Hop>,
    pub sent: Sent,
    pub warnings: Vec<String>,
    trace: Arc<Trace>,
    proxied: bool,
    started: Instant,
}

/// Sends the request and returns once the final response headers have arrived.
pub async fn open(p: &Prepared, t: &Transport, jar: Option<&Jar>) -> Result<Opened> {
    let trace = Arc::new(Trace::default());
    let mut http = client(t, p.options.http_version, p.identity.as_ref(), &trace)?;
    let started = Instant::now();
    let follow = p.options.follow_redirects.unwrap_or(t.follow_redirects);
    let max = p.options.max_redirects.unwrap_or(t.max_redirects);
    let (mut method, mut url, mut headers, mut data) = (p.method.clone(), p.url.clone(), p.headers.clone(), p.payload.clone());
    let (mut hops, mut warnings) = (vec![], p.warnings.clone());
    let mut digest = p.digest.clone();
    let mut answer: Option<String> = None;
    let mut trusted = true;
    loop {
        let m = reqwest::Method::from_bytes(method.as_bytes()).map_err(|_| Error::validation("The method is not valid"))?;
        let mut map = HeaderMap::new();
        for (n, v) in &headers {
            if let (Ok(n), Ok(v)) = (HeaderName::from_bytes(n.as_bytes()), HeaderValue::from_bytes(v.as_bytes())) {
                map.append(n, v);
            }
        }
        if let Some(jar) = jar.filter(|_| !p.options.no_cookies)
            && let Some(c) = jar.header(&url)
        {
            let own = map.get("cookie").and_then(|v| v.to_str().ok()).map(|v| format!("{v}; ")).unwrap_or_default();
            if let Ok(v) = HeaderValue::from_str(&format!("{own}{c}")) {
                map.insert("cookie", v);
            }
        }
        if let Some(a) = &answer
            && let Ok(v) = HeaderValue::from_str(a)
        {
            map.insert("authorization", v);
        }
        let mut b = payload(http.request(m, url.clone()), &data).await?;
        // Multipart sets its own type with the boundary, which a type of the user would break.
        if matches!(data, Payload::Multipart(_)) {
            map.remove("content-type");
        }
        b = b.headers(map);
        let r = b.build().map_err(|e| classify(&e, &trace, Some(&url)))?;
        let mut sent = Sent { method: method.clone(), ..p.sent() };
        sent.url = redact::values(url.as_str(), &p.secrets);
        sent.headers = r
            .headers()
            .iter()
            .map(|(n, v)| (n.to_string(), redact::header(n.as_str(), &String::from_utf8_lossy(v.as_bytes()), &p.secrets)))
            .collect();
        if matches!(data, Payload::Empty) {
            sent.body = String::new();
        }
        let resp = http.execute(r).await.map_err(|e| classify(&e, &trace, Some(&url)))?;
        if let Some(jar) = jar.filter(|_| !p.options.no_cookies) {
            jar.store(resp.headers(), &url);
        }
        if resp.status() == 401
            && let Some(d) = digest.take()
            && let Some(challenge) = resp
                .headers()
                .get_all("www-authenticate")
                .iter()
                .filter_map(|v| v.to_str().ok())
                .find(|v| v.to_ascii_lowercase().starts_with("digest"))
        {
            let uri = match url.query() {
                Some(q) => format!("{}?{q}", url.path()),
                None => url.path().to_string(),
            };
            let mut prompt =
                digest_auth::parse(challenge).map_err(|e| Error::auth(format!("The server's digest challenge is not valid: {e}")))?;
            let body = match &data {
                Payload::Bytes(b) => Some(b.to_vec()),
                _ => None,
            };
            let ctx = digest_auth::AuthContext::new_with_method(
                d.username,
                d.password.to_string(),
                uri,
                body,
                digest_auth::HttpMethod::from(method.clone()),
            );
            answer = Some(prompt.respond(&ctx).map_err(|e| Error::auth(format!("Digest authentication failed: {e}")))?.to_header_string());
            continue;
        }
        let status = resp.status().as_u16();
        let location = resp.headers().get("location").map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned());
        if follow
            && [301, 302, 303, 307, 308].contains(&status)
            && let Some(location) = location
        {
            if hops.len() as u32 >= max {
                return Err(Error::protocol(format!("The server redirected more than {max} times"))
                    .hint("Turn off \"Follow redirects\" to look at the individual responses."));
            }
            let mut next = url.join(&location).map_err(|_| Error::protocol("The server redirected to an address that is not valid"))?;
            if !["http", "https"].contains(&next.scheme()) {
                return Err(Error::protocol(format!("The server redirected to the unsupported scheme {}://", next.scheme())));
            }
            if next.fragment().is_none() {
                next.set_fragment(url.fragment());
            }
            hops.push(Hop {
                status,
                method: method.clone(),
                url: redact::values(url.as_str(), &p.secrets),
                location: redact::values(next.as_str(), &p.secrets),
            });
            if url.scheme() == "https" && next.scheme() == "http" {
                warnings.push("A redirect led from an encrypted to an unencrypted connection".into());
            }
            if (status == 303 && method != "HEAD") || ([301, 302].contains(&status) && method == "POST") {
                method = "GET".into();
                data = Payload::Empty;
                headers.retain(|h| !h.0.to_ascii_lowercase().starts_with("content-"));
            }
            if next.origin() != url.origin() && trusted {
                // Credentials were meant for the first server only.
                trusted = false;
                let before = headers.len();
                headers
                    .retain(|h| !redact::is_sensitive(&h.0) && p.credential_header.as_ref().is_none_or(|c| !c.eq_ignore_ascii_case(&h.0)));
                let had = headers.len() < before || answer.take().is_some() || digest.take().is_some() || p.identity.is_some();
                if p.identity.is_some() {
                    http = client(t, p.options.http_version, None, &trace)?;
                }
                if had {
                    warnings.push("Credentials were not sent on, because a redirect led to a different server".into());
                }
            }
            url = next;
            continue;
        }
        let proxied = matches!(t.proxy, Proxy::Custom { .. });
        return Ok(Opened { response: resp, hops, sent, warnings, trace, proxied, started });
    }
}

// ---- Response

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BodyKind {
    Empty,
    Json,
    Xml,
    Html,
    Text,
    Image,
    Binary,
}

#[derive(Debug, Clone, Serialize)]
pub struct TlsInfo {
    pub certificate: Option<Certificate>,
    /// Set when the certificate failed the check and an exception let the request continue
    pub exception: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ResponseInfo {
    pub url: String,
    pub status: u16,
    pub status_text: String,
    pub version: String,
    pub headers: Vec<(String, String)>,
    pub cookies: Vec<Cookie>,
    pub hops: Vec<Hop>,
    pub timing: Timing,
    /// Bytes on the wire, before decompression
    pub transferred: u64,
    pub size: u64,
    pub header_size: usize,
    pub kind: BodyKind,
    pub content_type: String,
    /// Why the body is incomplete
    pub incomplete: Option<String>,
    pub remote: Option<String>,
    pub tls: Option<TlsInfo>,
    pub sent: Sent,
    pub warnings: Vec<String>,
}

/// The decoded body. The start is in memory, and a long body is complete in a temporary file that is
/// deleted together with this value.
#[derive(Debug, Default)]
pub struct StoredBody {
    pub memory: Vec<u8>,
    pub file: Option<tempfile::TempPath>,
    pub size: u64,
}
impl StoredBody {
    pub fn save(&self, to: &Path) -> Result<()> {
        match &self.file {
            Some(f) => {
                std::fs::copy(f, to)?;
            }
            None => std::fs::write(to, &self.memory)?,
        }
        Ok(())
    }
}

pub struct Response {
    pub info: ResponseInfo,
    pub body: Arc<StoredBody>,
}
impl Response {
    /// The part of the body that is in memory, as text
    pub fn text(&self) -> String {
        decode(&self.body.memory, &self.info.content_type)
    }
}

pub fn decode(bytes: &[u8], content_type: &str) -> String {
    let label = content_type
        .split(';')
        .skip(1)
        .find_map(|p| p.trim().to_ascii_lowercase().strip_prefix("charset=").map(|c| c.trim_matches('"').to_string()));
    let enc = label.and_then(|l| encoding_rs::Encoding::for_label(l.as_bytes())).unwrap_or(encoding_rs::UTF_8);
    enc.decode(bytes).0.into_owned()
}

fn kind_of(content_type: &str, start: &[u8]) -> BodyKind {
    if start.is_empty() {
        return BodyKind::Empty;
    }
    let t = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let binary = start.iter().take(8000).any(|b| *b == 0);
    match t.as_str() {
        _ if t.starts_with("image/") && t != "image/svg+xml" => BodyKind::Image,
        _ if t.ends_with("/json") || t.ends_with("+json") || t.contains("ndjson") => BodyKind::Json,
        "text/html" | "application/xhtml+xml" => BodyKind::Html,
        _ if t.ends_with("/xml") || t.ends_with("+xml") => BodyKind::Xml,
        _ if binary && !t.contains("charset") => BodyKind::Binary,
        _ if t.starts_with("text/") || t.contains("javascript") || t.contains("yaml") || t == "application/x-www-form-urlencoded" => {
            BodyKind::Text
        }
        // Servers often forget the type or use a generic one.
        _ => match start.iter().find(|b| !b.is_ascii_whitespace()) {
            Some(b'{' | b'[') => BodyKind::Json,
            _ if std::str::from_utf8(&start[..start.len().min(4000)]).is_ok_and(|_| true) => BodyKind::Text,
            _ if start.len() > 4000 && !binary && std::str::from_utf8(&start[..4000]).err().is_some_and(|e| e.valid_up_to() > 3990) => {
                BodyKind::Text
            }
            _ => BodyKind::Binary,
        },
    }
}

pub async fn execute(p: &Prepared, t: &Transport, jar: Option<&Jar>, cancel: &CancellationToken) -> Result<Response> {
    let limit = p.options.timeout_ms.unwrap_or(t.timeout_ms);
    // 0 switches the timeout off.
    let deadline = (limit > 0).then(|| tokio::time::Instant::now() + Duration::from_millis(limit));
    let expired = async {
        match deadline {
            Some(d) => tokio::time::sleep_until(d).await,
            None => std::future::pending().await,
        }
    };
    tokio::pin!(expired);
    let late = || {
        Error::new(ErrorKind::Timeout, format!("No complete answer within {limit} ms"))
            .hint("Raise the timeout in the request's settings if the server needs longer.")
    };
    let o = tokio::select! {
        r = open(p, t, jar) => r?,
        _ = cancel.cancelled() => return Err(Error::cancelled()),
        _ = &mut expired => return Err(late()),
    };
    let headers_at = Instant::now();
    let (url, r) = (o.response.url().clone(), &o.response);
    let headers: Vec<(String, String)> =
        r.headers().iter().map(|(n, v)| (n.to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned())).collect();
    let find = |n: &str| headers.iter().find(|h| h.0 == n).map(|h| h.1.clone()).unwrap_or_default();
    let content_type = find("content-type");
    let encodings: Vec<String> = headers
        .iter()
        .filter(|h| h.0 == "content-encoding")
        .flat_map(|h| h.1.split(','))
        .map(|e| e.trim().to_ascii_lowercase())
        .filter(|e| !e.is_empty() && e != "identity")
        .collect();
    let status = r.status();
    let version = format!("{:?}", r.version()).replace("HTTP/2.0", "HTTP/2");
    let remote = r.remote_addr().map(|a| a.to_string());
    let cookies = r
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| cookie_store::Cookie::parse(v.to_str().ok()?, &url).ok().map(|c| cookie(&c)))
        .collect();
    let mut warnings = o.warnings;

    let wire = Arc::new(AtomicU64::new(0));
    let count = wire.clone();
    let failure: Arc<Mutex<Option<String>>> = Arc::default();
    let failed = failure.clone();
    let stream = o.response.bytes_stream().map(move |c| match c {
        Ok(b) => {
            count.fetch_add(b.len() as u64, Ordering::Relaxed);
            Ok(b)
        }
        Err(e) => {
            let mut cause: &dyn std::error::Error = &e;
            while let Some(s) = cause.source() {
                cause = s;
            }
            *lock(&failed) = Some(format!("The connection broke off: {cause}"));
            Err(std::io::Error::other(e))
        }
    });
    let mut reader: Pin<Box<dyn AsyncRead + Send>> = Box::pin(tokio_util::io::StreamReader::new(stream));
    for e in encodings.iter().rev() {
        use async_compression::tokio::bufread as d;
        let b = tokio::io::BufReader::new(reader);
        reader = match e.as_str() {
            "gzip" | "x-gzip" => {
                let mut x = d::GzipDecoder::new(b);
                x.multiple_members(true);
                Box::pin(x)
            }
            "br" => Box::pin(d::BrotliDecoder::new(b)),
            "zstd" => Box::pin(d::ZstdDecoder::new(b)),
            "deflate" => Box::pin(d::ZlibDecoder::new(b)),
            other => {
                warnings.push(format!("The content encoding {other} is not supported, so the body is shown as it was sent"));
                reader = Box::pin(b);
                break;
            }
        };
    }

    let mut body = StoredBody::default();
    let mut spill: Option<tempfile::NamedTempFile> = None;
    let mut buf = vec![0u8; 64 * 1024];
    let mut incomplete = None;
    loop {
        let n = tokio::select! {
            n = reader.read(&mut buf) => n,
            _ = cancel.cancelled() => return Err(Error::cancelled()),
            _ = &mut expired => {
                incomplete = Some(format!("The body was not complete within {limit} ms"));
                break;
            }
        };
        match n {
            Ok(0) => break,
            Ok(n) => {
                body.size += n as u64;
                let room = t.memory_limit.saturating_sub(body.memory.len());
                if spill.is_none() && n > room {
                    let mut f = tempfile::Builder::new().prefix("bakuapi-response-").tempfile()?;
                    f.write_all(&body.memory)?;
                    spill = Some(f);
                }
                if let Some(f) = &mut spill {
                    f.write_all(&buf[..n])?;
                }
                body.memory.extend_from_slice(&buf[..n.min(room)]);
                if body.size >= t.body_limit {
                    incomplete = Some(format!("Reading stopped after {} MB, the limit in the settings", t.body_limit / 1024 / 1024));
                    break;
                }
            }
            Err(e) => {
                incomplete = Some(lock(&failure).take().unwrap_or_else(|| format!("The body could not be decompressed: {e}")));
                break;
            }
        }
    }
    drop(reader);
    if let Some(mut f) = spill {
        f.flush()?;
        body.file = Some(f.into_temp_path());
    }

    let ip = p.url.host().is_some_and(|h| !matches!(h, url::Host::Domain(_)));
    let https = url.scheme() == "https";
    let mut timing = o.trace.timing(https, ip, o.proxied);
    timing.first_byte = Some(ms(headers_at - o.started));
    timing.download = Some(ms(headers_at.elapsed()));
    timing.total = ms(o.started.elapsed());
    let tls =
        https.then(|| TlsInfo { certificate: lock(&o.trace.tls.certificate).clone(), exception: lock(&o.trace.tls.untrusted).clone() });
    if let Some(e) = tls.as_ref().and_then(|t| t.exception.as_ref()) {
        warnings.push(format!("The certificate was accepted because of an exception for this host, although {e}"));
    }
    let info = ResponseInfo {
        url: redact::values(url.as_str(), &p.secrets),
        status: status.as_u16(),
        status_text: status.canonical_reason().unwrap_or("").into(),
        version,
        header_size: headers.iter().map(|(n, v)| n.len() + v.len() + 4).sum(),
        headers,
        cookies,
        hops: o.hops,
        timing,
        transferred: wire.load(Ordering::Relaxed),
        size: body.size,
        kind: kind_of(&content_type, &body.memory),
        content_type,
        incomplete,
        remote,
        tls,
        sent: o.sent,
        warnings,
    };
    Ok(Response { info, body: Arc::new(body) })
}

/// The raw body as it arrives, for event streams. Errors are already understandable.
pub fn chunks(r: reqwest::Response) -> impl futures::Stream<Item = Result<Bytes, String>> + Send + Unpin {
    Box::pin(r.bytes_stream().map_err(|e| {
        let mut cause: &dyn std::error::Error = &e;
        while let Some(s) = cause.source() {
            cause = s;
        }
        cause.to_string()
    }))
}

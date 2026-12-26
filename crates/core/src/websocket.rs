//! WebSocket client on tokio-tungstenite.

use crate::{
    error::{Error, ErrorKind, Result},
    http::{Proxy, Transport},
    prepare::Prepared,
    secrets::Secret,
    stream::{Command, ItemKind, State, Streamer, text_kind},
    tls::{self, Observed, TlsSettings},
};
use futures::{SinkExt, StreamExt};
use std::{sync::Arc, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
    sync::mpsc,
};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{self, Message, client::IntoClientRequest, protocol::WebSocketConfig},
};
use tokio_util::sync::CancellationToken;
use url::Url;

pub trait Io: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Io for T {}

pub struct Target {
    pub url: Url,
    pub headers: Vec<(String, String)>,
    pub subprotocols: Vec<String>,
    pub tls: TlsSettings,
    pub timeout: Duration,
    /// Number of attempts after an unexpected end, or `None` for no reconnection
    pub reconnects: Option<u32>,
    pub secrets: Vec<Secret>,
    pub notes: Vec<String>,
}
impl Target {
    pub fn new(p: &Prepared, t: &Transport, subprotocols: Vec<String>, reconnects: Option<u32>) -> Result<Self> {
        if p.digest.is_some() {
            return Err(Error::unsupported("Digest authentication is not available for WebSocket connections"));
        }
        let mut url = p.url.clone();
        let scheme = match url.scheme() {
            "https" | "wss" => "wss",
            _ => "ws",
        };
        url.set_scheme(scheme).map_err(|_| Error::validation("The URL is not valid"))?;
        let mut tls = t.tls.clone();
        if p.identity.is_some() {
            tls.identity = p.identity.clone();
        }
        let mut notes = p.warnings.clone();
        if matches!(t.proxy, Proxy::Custom { .. }) {
            notes.push("The proxy settings do not apply to WebSocket connections. This connection is direct.".into());
        }
        const OWN: &[&str] = &[
            "accept",
            "accept-encoding",
            "content-type",
            "host",
            "connection",
            "upgrade",
            "sec-websocket-key",
            "sec-websocket-version",
            "sec-websocket-protocol",
        ];
        let headers = p.headers.iter().filter(|h| !OWN.contains(&h.0.to_ascii_lowercase().as_str())).cloned().collect();
        Ok(Self {
            url,
            headers,
            subprotocols,
            tls,
            timeout: Duration::from_millis(p.options.timeout_ms.unwrap_or(t.connect_timeout_ms).max(1)),
            reconnects,
            secrets: p.secrets.clone(),
            notes,
        })
    }
}

async fn connect(t: &Target) -> Result<(WebSocketStream<Box<dyn Io>>, String)> {
    let host = t.url.host_str().unwrap_or("").trim_matches(['[', ']']).to_string();
    let port = t.url.port_or_known_default().unwrap_or(80);
    let addrs: Vec<_> = tokio::net::lookup_host((host.as_str(), port)).await.map(|a| a.collect()).unwrap_or_default();
    if addrs.is_empty() {
        return Err(Error::new(ErrorKind::Dns, format!("The host {host} could not be found")));
    }
    let tcp = TcpStream::connect(&*addrs).await.map_err(|e| {
        let what = if e.kind() == std::io::ErrorKind::ConnectionRefused {
            "refused the connection".to_string()
        } else {
            format!("could not be reached: {e}")
        };
        Error::new(ErrorKind::Connect, format!("{host}:{port} {what}"))
    })?;
    let _ = tcp.set_nodelay(true);
    let io: Box<dyn Io> = if t.url.scheme() == "wss" {
        let seen = Arc::new(Observed::default());
        let config = tls::config(&t.tls, &[b"http/1.1"], seen.clone())?;
        let name = rustls::pki_types::ServerName::try_from(host.clone())
            .map_err(|_| Error::new(ErrorKind::Tls, "The host name is not valid for TLS"))?;
        let s = tokio_rustls::TlsConnector::from(Arc::new(config)).connect(name, tcp).await.map_err(|e| match seen.refusal() {
            Some(why) => Error::new(ErrorKind::Tls, format!("The connection to {host} is not secure: {why}")),
            None => Error::new(ErrorKind::Tls, format!("The TLS handshake with {host} failed: {e}")),
        })?;
        Box::new(s)
    } else {
        Box::new(tcp)
    };
    let mut r = t.url.as_str().into_client_request().map_err(|e| Error::validation(format!("The URL is not valid: {e}")))?;
    for (n, v) in &t.headers {
        if let (Ok(n), Ok(v)) = (http::HeaderName::from_bytes(n.as_bytes()), http::HeaderValue::from_bytes(v.as_bytes())) {
            r.headers_mut().append(n, v);
        }
    }
    if !t.subprotocols.is_empty() {
        let v =
            http::HeaderValue::from_str(&t.subprotocols.join(", ")).map_err(|_| Error::validation("A subprotocol name is not valid"))?;
        r.headers_mut().insert("sec-websocket-protocol", v);
    }
    let config = WebSocketConfig::default().max_message_size(Some(32 << 20)).max_frame_size(Some(16 << 20));
    let (ws, resp) = tokio_tungstenite::client_async_with_config(r, io, Some(config)).await.map_err(|e| match e {
        tungstenite::Error::Http(r) => {
            let body =
                r.body().as_ref().map(|b| String::from_utf8_lossy(&b[..b.len().min(300)]).into_owned()).filter(|b| !b.trim().is_empty());
            Error::protocol(format!(
                "The server refused the WebSocket with status {}{}",
                r.status(),
                body.map(|b| format!(": {b}")).unwrap_or_default()
            ))
        }
        e => Error::protocol(format!("The WebSocket handshake failed: {e}")),
    })?;
    let chosen = resp
        .headers()
        .get("sec-websocket-protocol")
        .and_then(|v| v.to_str().ok())
        .map(|p| format!(", subprotocol {p}"))
        .unwrap_or_default();
    Ok((ws, format!("Connected to {}{chosen}", crate::redact::values(t.url.as_str(), &t.secrets))))
}

enum End {
    /// The user or a normal close
    Done(String),
    Lost(String),
}

pub async fn run(t: Target, out: Streamer, mut commands: mpsc::Receiver<Command>, cancel: CancellationToken) {
    for n in &t.notes {
        out.note(n).await;
    }
    let mut attempt = 0;
    let mut state = State::Connecting;
    loop {
        out.state(state, "Connecting").await;
        let opened = tokio::select! {
            r = tokio::time::timeout(t.timeout, connect(&t)) => r.unwrap_or_else(|_| Err(Error::new(ErrorKind::Timeout, "The server did not answer in time"))),
            _ = cancel.cancelled() => return out.state(State::Closed, "Cancelled").await,
            _ = closed(&mut commands) => return out.state(State::Closed, "Disconnected").await,
        };
        let end = match opened {
            Ok((ws, detail)) => {
                attempt = 0;
                out.state(State::Open, &detail).await;
                session(ws, &out, &mut commands, &cancel).await
            }
            // The first attempt fails at once, so a wrong address is not retried in silence.
            Err(e) if state == State::Connecting => return out.state(State::Failed, &e.message).await,
            Err(e) => End::Lost(e.message),
        };
        let why = match end {
            End::Done(d) => return out.state(State::Closed, &d).await,
            End::Lost(w) => w,
        };
        attempt += 1;
        if t.reconnects.is_none_or(|max| attempt > max) {
            return out.state(State::Failed, &why).await;
        }
        let wait = Duration::from_secs(1 << (attempt - 1).min(5)).min(Duration::from_secs(30));
        out.error(&why).await;
        state = State::Reconnecting;
        out.state(state, &format!("Attempt {attempt} in {} s", wait.as_secs())).await;
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = cancel.cancelled() => return out.state(State::Closed, "Cancelled").await,
            _ = closed(&mut commands) => return out.state(State::Closed, "Disconnected").await,
        }
    }
}

/// Waits for the wish to close and drops messages, since there is no connection to send them on.
async fn closed(c: &mut mpsc::Receiver<Command>) {
    while !matches!(c.recv().await, None | Some(Command::Close)) {}
}

async fn session(
    mut ws: WebSocketStream<Box<dyn Io>>,
    out: &Streamer,
    commands: &mut mpsc::Receiver<Command>,
    cancel: &CancellationToken,
) -> End {
    let mut ping = tokio::time::interval_at(tokio::time::Instant::now() + Duration::from_secs(30), Duration::from_secs(30));
    let mut closing = false;
    let limit = tokio::time::sleep(Duration::MAX);
    tokio::pin!(limit);
    loop {
        tokio::select! {
            m = ws.next() => match m {
                Some(Ok(Message::Text(t))) => out.incoming(text_kind(&t), None, None, t.as_bytes()).await,
                Some(Ok(Message::Binary(b))) => out.incoming(ItemKind::Binary, None, None, &b).await,
                Some(Ok(Message::Close(f))) => {
                    let (code, reason) = f.map(|f| (u16::from(f.code), f.reason.to_string())).unwrap_or((1005, String::new()));
                    let text = format!("Closed with code {code}{}", if reason.is_empty() { String::new() } else { format!(": {reason}") });
                    let _ = tokio::time::timeout(Duration::from_secs(1), ws.flush()).await;
                    // 1005 is a deliberate close that names no reason.
                    return if closing || code == 1000 || code == 1005 { End::Done(text) } else { End::Lost(text) };
                }
                Some(Ok(_)) => {}
                Some(Err(_)) | None if closing => return End::Done("Disconnected".into()),
                Some(Err(e)) => return End::Lost(format!("The connection broke off: {e}")),
                None => return End::Lost("The server ended the connection".into()),
            },
            c = commands.recv(), if !closing => {
                let (kind, message) = match c {
                    Some(Command::Text(t)) => (text_kind(&t), Message::text(t)),
                    Some(Command::Binary(b)) => (ItemKind::Binary, Message::binary(b)),
                    Some(Command::Finish) => continue,
                    None | Some(Command::Close) => {
                        closing = true;
                        let frame = tungstenite::protocol::CloseFrame { code: tungstenite::protocol::frame::coding::CloseCode::Normal, reason: "".into() };
                        let _ = ws.close(Some(frame)).await;
                        // A server that never answers the close must not keep the session alive.
                        limit.as_mut().reset(tokio::time::Instant::now() + Duration::from_secs(3));
                        continue;
                    }
                };
                let data = message.clone().into_data();
                if let Err(e) = ws.send(message).await {
                    return End::Lost(format!("The message could not be sent: {e}"));
                }
                out.outgoing(kind, &data).await;
            }
            _ = ping.tick(), if !closing => {
                if ws.send(Message::Ping(Default::default())).await.is_err() {
                    return End::Lost("The connection broke off".into());
                }
            }
            _ = &mut limit => return End::Done("Disconnected".into()),
            _ = cancel.cancelled() => return End::Done("Cancelled".into()),
        }
        if out.is_closed() {
            return End::Done("Disconnected".into());
        }
    }
}

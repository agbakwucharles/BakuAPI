//! Server-Sent Events, following the WHATWG specification.

use crate::{
    error::{Error, ErrorKind, Result},
    http::{self, Jar, Transport},
    prepare::Prepared,
    stream::{Command, ItemKind, State, Streamer, text_kind},
};
use futures::StreamExt;
use std::{sync::Arc, time::Duration};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Longest event that is assembled in memory
const MAX_EVENT: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub name: String,
    pub data: String,
    pub id: Option<String>,
}

#[derive(Default)]
pub struct Parser {
    line: Vec<u8>,
    after_cr: bool,
    started: bool,
    name: String,
    data: String,
    has_data: bool,
    pub last_id: Option<String>,
    pub retry: Option<u64>,
}
impl Parser {
    /// Takes any piece of the stream. Lines and characters may be split anywhere.
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<Event>> {
        let mut out = vec![];
        for &b in bytes {
            let skip = std::mem::take(&mut self.after_cr) && b == b'\n';
            match b {
                b'\n' if skip => {}
                b'\n' | b'\r' => {
                    self.after_cr = b == b'\r';
                    out.extend(self.end_line());
                }
                _ => self.line.push(b),
            }
            if self.line.len() + self.data.len() > MAX_EVENT {
                return Err(Error::protocol("An event is larger than 8 MB"));
            }
        }
        Ok(out)
    }

    fn end_line(&mut self) -> Option<Event> {
        let raw = std::mem::take(&mut self.line);
        let mut line: &[u8] = &raw;
        if !std::mem::replace(&mut self.started, true) {
            line = line.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(line);
        }
        if line.is_empty() {
            let name = std::mem::take(&mut self.name);
            let data = std::mem::take(&mut self.data);
            return std::mem::take(&mut self.has_data).then(|| Event {
                name: if name.is_empty() { "message".into() } else { name },
                data,
                id: self.last_id.clone(),
            });
        }
        let text = String::from_utf8_lossy(line);
        let (field, value) = text.split_once(':').unwrap_or((&text, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => self.name = value.into(),
            "data" => {
                if self.has_data {
                    self.data.push('\n');
                }
                self.has_data = true;
                self.data.push_str(value);
            }
            "id" if !value.contains('\0') => self.last_id = (!value.is_empty()).then(|| value.into()),
            "retry" if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) => self.retry = value.parse().ok(),
            _ => {}
        }
        None
    }

    /// An unfinished event is dropped when the connection ends. The last id is kept.
    fn reset(&mut self) {
        *self = Self { last_id: self.last_id.take(), retry: self.retry, ..Default::default() };
    }
}

pub struct Options {
    /// `None`: do not reconnect. `Some(None)`: without a limit.
    pub reconnect: Option<Option<u32>>,
    pub last_event_id: Option<String>,
}

pub async fn run(
    p: Prepared,
    t: Transport,
    jar: Option<Arc<Jar>>,
    o: Options,
    out: Streamer,
    mut commands: mpsc::Receiver<Command>,
    cancel: CancellationToken,
) {
    let stop = async {
        tokio::select! {
            _ = cancel.cancelled() => {}
            _ = async { while !matches!(commands.recv().await, None | Some(Command::Close)) {} } => {}
        }
    };
    tokio::select! {
        r = listen(p, t, jar, o, &out) => match r {
            Ok(detail) => out.state(State::Closed, &detail).await,
            Err(e) => out.state(State::Failed, &e.message).await,
        },
        _ = stop => out.state(State::Closed, "Stopped").await,
    }
}

async fn listen(p: Prepared, t: Transport, jar: Option<Arc<Jar>>, o: Options, out: &Streamer) -> Result<String> {
    for w in &p.warnings {
        out.note(w).await;
    }
    let mut parser = Parser { last_id: o.last_event_id.filter(|i| !i.is_empty()), ..Default::default() };
    let mut attempt = 0u32;
    let mut first = true;
    loop {
        out.state(if first { State::Connecting } else { State::Reconnecting }, "Connecting").await;
        let mut p = p.clone();
        if let Some(id) = &parser.last_id {
            p.headers.retain(|h| !h.0.eq_ignore_ascii_case("last-event-id"));
            p.headers.push(("Last-Event-ID".into(), id.clone()));
        }
        let limit = Duration::from_millis(match p.options.timeout_ms.unwrap_or(t.timeout_ms) {
            0 => u64::MAX / 4,
            n => n,
        });
        let opened = match tokio::time::timeout(limit, http::open(&p, &t, jar.as_deref())).await {
            Ok(r) => r,
            Err(_) => Err(Error::new(ErrorKind::Timeout, "The server did not answer in time")),
        };
        let why = match opened {
            Err(e) if first => return Err(e),
            Err(e) => e.message,
            Ok(o) => {
                let status = o.response.status().as_u16();
                let kind = o.response.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
                if status == 204 {
                    return Ok("The server has no more events (status 204)".into());
                }
                let mut body = http::chunks(o.response);
                if status != 200 || !kind.starts_with("text/event-stream") {
                    let mut text = vec![];
                    while let Ok(Some(Ok(c))) = tokio::time::timeout(Duration::from_secs(5), body.next()).await {
                        text.extend_from_slice(&c);
                        if text.len() > 4000 {
                            break;
                        }
                    }
                    let shown = String::from_utf8_lossy(&text[..text.len().min(4000)]).into_owned();
                    if !shown.trim().is_empty() {
                        out.error(&shown).await;
                    }
                    let found = if kind.is_empty() { "no type".to_string() } else { kind };
                    return Err(Error::protocol(if status == 200 {
                        format!("This is not an event stream. The server sent {found} instead of text/event-stream.")
                    } else {
                        format!("The server answered with status {status}")
                    }));
                }
                attempt = 0;
                out.state(State::Open, &format!("Status 200, {}", o.sent.url)).await;
                loop {
                    match body.next().await {
                        Some(Ok(c)) => {
                            for e in parser.push(&c)? {
                                out.incoming(
                                    if text_kind(&e.data) == ItemKind::Json { ItemKind::Json } else { ItemKind::Event },
                                    Some(e.name),
                                    e.id,
                                    e.data.as_bytes(),
                                )
                                .await;
                            }
                        }
                        Some(Err(e)) => break format!("The connection broke off: {e}"),
                        None => break "The server ended the stream".into(),
                    }
                }
            }
        };
        first = false;
        parser.reset();
        attempt += 1;
        match o.reconnect {
            Some(max) if max.is_none_or(|m| attempt <= m) => {}
            _ if why.starts_with("The server ended") => return Ok(why),
            _ => return Err(Error::protocol(why)),
        }
        let wait = Duration::from_millis(parser.retry.unwrap_or(3000).clamp(100, 300_000)) * (1 << (attempt - 1).min(4));
        out.note(&why).await;
        out.state(State::Reconnecting, &format!("Attempt {attempt} in {:.1} s", wait.as_secs_f32())).await;
        tokio::time::sleep(wait).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(input: &[u8], size: usize) -> (Vec<Event>, Parser) {
        let mut p = Parser::default();
        let v = input.chunks(size).flat_map(|c| p.push(c).unwrap()).collect();
        (v, p)
    }

    #[test]
    fn follows_the_specification_for_any_split() {
        let text = "\u{FEFF}: comment\nevent: add\r\ndata: é one\rdata:two\ndata\nid: 7\nretry: 250\n\nid\ndata: x\n\nevent: empty\n\ndata: unfinished".as_bytes();
        for size in 1..=text.len() {
            let (v, mut p) = all(text, size);
            assert_eq!(v.len(), 2, "split at {size}");
            assert_eq!(v[0], Event { name: "add".into(), data: "é one\ntwo\n".into(), id: Some("7".into()) });
            assert_eq!(v[1], Event { name: "message".into(), data: "x".into(), id: None });
            assert_eq!(p.retry, Some(250));
            p.reset();
            assert!(p.push(b"\n\n").unwrap().is_empty());
        }
    }

    #[test]
    fn events_are_bounded() {
        let mut p = Parser::default();
        let big = vec![b'a'; MAX_EVENT + 1];
        assert!(p.push(&big).is_err());
    }
}

//! Local mock servers. They send what is configured and nothing else: request data is compared, never
//! executed or used as a template.

use crate::{
    assertions::{json_matches, text_matches},
    error::{Error, ErrorKind, Result},
    model::{Condition, Mock, MockPart, MockResponse, Op, Route},
};
use axum::{Router, body::Body, extract::State, http::Request as HttpRequest, response::Response};
use http::{HeaderName, HeaderValue, StatusCode};
use serde::Serialize;
use std::{collections::HashMap, net::SocketAddr, sync::Arc, time::Duration};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const MAX_BODY: usize = 10 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub at: String,
    pub method: String,
    pub path: String,
    pub status: u16,
    /// Route that answered
    pub route: Option<String>,
    pub ms: u64,
    pub body: String,
}

pub struct Running {
    pub address: SocketAddr,
    stop: CancellationToken,
    done: tokio::task::JoinHandle<()>,
}
impl Running {
    pub async fn stop(mut self) {
        self.stop.cancel();
        let _ = tokio::time::timeout(Duration::from_secs(3), &mut self.done).await;
    }
    pub fn is_running(&self) -> bool {
        !self.done.is_finished()
    }
}
impl Drop for Running {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

pub fn validate(m: &Mock) -> Result<()> {
    for r in &m.routes {
        let at = format!("{} {}", r.method, r.path);
        if !r.path.starts_with('/') {
            return Err(Error::validation(format!("{at}: the path must start with /")));
        }
        if r.responses.is_empty() {
            return Err(Error::validation(format!("{at}: add a response")));
        }
        for x in &r.responses {
            if !(200..=599).contains(&x.status) {
                return Err(Error::validation(format!("{at}: the status must be from 200 to 599")));
            }
            if x.delay_ms > 300_000 {
                return Err(Error::validation(format!("{at}: the delay is limited to 5 minutes")));
            }
            for h in x.headers.iter().filter(|h| h.enabled) {
                if HeaderName::from_bytes(h.name.as_bytes()).is_err() || HeaderValue::from_bytes(h.value.as_bytes()).is_err() {
                    return Err(Error::validation(format!("{at}: the header \"{}\" is not valid", h.name)));
                }
            }
        }
    }
    Ok(())
}

/// Listens on localhost. With `lan` the server is visible to the network, so the caller must have asked.
pub async fn start(m: Mock, lan_confirmed: bool, log: mpsc::Sender<Entry>) -> Result<Running> {
    validate(&m)?;
    if m.lan && !lan_confirmed {
        return Err(Error::new(ErrorKind::Approval, "This mock server would be visible to every device on your network")
            .hint("Confirm it to start the server."));
    }
    let ip = if m.lan { [0, 0, 0, 0] } else { [127, 0, 0, 1] };
    let listener = tokio::net::TcpListener::bind(SocketAddr::from((ip, m.port))).await.map_err(|e| {
        let why = if e.kind() == std::io::ErrorKind::AddrInUse { "is already in use".into() } else { format!("cannot be used: {e}") };
        Error::new(ErrorKind::Io, format!("Port {} {why}", m.port))
    })?;
    let address = listener.local_addr()?;
    let stop = CancellationToken::new();
    let app = Router::new().fallback(handle).with_state((Arc::new(m), log));
    let s = stop.clone();
    let done = tokio::spawn(async move {
        // Dropping the server on a signal also ends requests that wait for their delay.
        tokio::select! {
            r = async { axum::serve(listener, app).await } => if let Err(e) = r { log::warn!("Mock server stopped: {e}") },
            _ = s.cancelled() => {}
        }
    });
    Ok(Running { address, stop, done })
}

fn match_path(pattern: &str, path: &str) -> Option<HashMap<String, String>> {
    let (mut p, mut a) = (pattern.trim_end_matches('/').split('/'), path.trim_end_matches('/').split('/'));
    let mut out = HashMap::new();
    loop {
        match (p.next(), a.next()) {
            (None, None) => return Some(out),
            (Some("*"), rest) if p.clone().next().is_none() => return rest.map(|_| out),
            (Some(x), Some(y)) => {
                let name = x.strip_prefix(':').or_else(|| x.strip_prefix('{').and_then(|n| n.strip_suffix('}')));
                match name {
                    Some(n) if !y.is_empty() => {
                        drop(out.insert(n.to_string(), percent_encoding::percent_decode_str(y).decode_utf8_lossy().into_owned()))
                    }
                    None if x == y => {}
                    _ => return None,
                }
            }
            _ => return None,
        }
    }
}

struct Seen<'a> {
    path: HashMap<String, String>,
    query: Vec<(String, String)>,
    headers: &'a http::HeaderMap,
    body: &'a str,
}
fn holds(c: &Condition, s: &Seen) -> bool {
    match c.part {
        MockPart::Path => text_matches(c.op, s.path.get(&c.name).map(|v| v.as_str()), &c.value),
        MockPart::Query => text_matches(c.op, s.query.iter().find(|q| q.0 == c.name).map(|q| q.1.as_str()), &c.value),
        MockPart::Header => text_matches(c.op, s.headers.get(&c.name).and_then(|v| v.to_str().ok()), &c.value),
        MockPart::Body => {
            text_matches(c.op, Some(s.body).filter(|b| !b.is_empty() || !matches!(c.op, Op::Exists | Op::NotExists)), &c.value)
        }
        MockPart::Json => json_matches(c.op, s.body, &c.name, &c.value),
    }
}

async fn handle(State((m, log)): State<(Arc<Mock>, mpsc::Sender<Entry>)>, req: HttpRequest<Body>) -> Response {
    let started = std::time::Instant::now();
    let (head, body) = req.into_parts();
    let body = axum::body::to_bytes(body, MAX_BODY).await.map(|b| String::from_utf8_lossy(&b).into_owned());
    let (status, headers, text, route) = match &body {
        Err(_) => (413, vec![], "The body is larger than 10 MB".to_string(), None),
        Ok(b) => answer(&m, &head, b).await,
    };
    let mut r = Response::new(Body::from(if head.method == http::Method::HEAD { String::new() } else { text }));
    *r.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    for (n, v) in headers {
        if let (Ok(n), Ok(v)) = (HeaderName::from_bytes(n.as_bytes()), HeaderValue::from_bytes(v.as_bytes())) {
            r.headers_mut().append(n, v);
        }
    }
    if m.cors {
        let any = HeaderValue::from_static("*");
        r.headers_mut().entry("access-control-allow-origin").or_insert(any.clone());
        r.headers_mut()
            .entry("access-control-allow-methods")
            .or_insert(HeaderValue::from_static("GET, POST, PUT, PATCH, DELETE, HEAD, OPTIONS"));
        let asked = head.headers.get("access-control-request-headers").cloned().unwrap_or(any);
        r.headers_mut().entry("access-control-allow-headers").or_insert(asked);
    }
    let path = head.uri.path_and_query().map(|p| p.to_string()).unwrap_or_default();
    // A full log drops entries. It never slows down the server.
    let _ = log.try_send(Entry {
        at: crate::now(),
        method: head.method.to_string(),
        path,
        status,
        route,
        ms: started.elapsed().as_millis() as u64,
        body: body.unwrap_or_default().chars().take(4000).collect(),
    });
    r
}

type Answer = (u16, Vec<(String, String)>, String, Option<String>);
async fn answer(m: &Mock, head: &http::request::Parts, body: &str) -> Answer {
    let path = head.uri.path();
    let mut known = false;
    // An exact path is more specific than one with parameters, whatever the order in the list.
    let mut routes: Vec<&Route> = m.routes.iter().filter(|r| !r.disabled).collect();
    routes.sort_by_key(|r| r.path.split('/').filter(|s| s.starts_with([':', '{', '*'])).count());
    for r in routes {
        let Some(params) = match_path(&r.path, path) else { continue };
        known = true;
        let any = r.method.is_empty() || r.method.eq_ignore_ascii_case("ANY");
        let head_of_get = head.method == http::Method::HEAD && r.method.eq_ignore_ascii_case("GET");
        if !any && !head_of_get && !r.method.eq_ignore_ascii_case(head.method.as_str()) {
            continue;
        }
        let seen = Seen {
            path: params,
            query: url::form_urlencoded::parse(head.uri.query().unwrap_or("").as_bytes()).into_owned().collect(),
            headers: &head.headers,
            body,
        };
        if let Some(x) = r.responses.iter().find(|x| x.when.iter().all(|c| holds(c, &seen))) {
            if x.delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(x.delay_ms)).await;
            }
            return (x.status, headers(x), x.body.clone(), Some(format!("{} {}", r.method, r.path)));
        }
    }
    let json = vec![("content-type".to_string(), "application/json".to_string())];
    if m.cors && head.method == http::Method::OPTIONS {
        return (204, vec![], String::new(), Some("CORS preflight".into()));
    }
    let (status, text) =
        if known { (405, "No response is configured for this method and these conditions") } else { (404, "No route matches this path") };
    (status, json, serde_json::json!({ "mock_error": text }).to_string(), None)
}
fn headers(x: &MockResponse) -> Vec<(String, String)> {
    let mut h: Vec<_> = x
        .headers
        .iter()
        .filter(|h| h.enabled && !["content-length", "transfer-encoding", "connection"].contains(&h.name.to_ascii_lowercase().as_str()))
        .map(|h| (h.name.clone(), h.value.clone()))
        .collect();
    if !x.body.is_empty() && !h.iter().any(|h| h.0.eq_ignore_ascii_case("content-type")) {
        let json = serde_json::from_str::<serde::de::IgnoredAny>(&x.body).is_ok();
        h.push(("content-type".into(), if json { "application/json" } else { "text/plain; charset=utf-8" }.into()));
    }
    h
}

/// Routes from the saved examples of requests
pub fn from_requests(requests: &[&crate::model::Request]) -> Vec<Route> {
    let mut out: Vec<Route> = vec![];
    for r in requests {
        let after = r.url.split("://").nth(1).unwrap_or(&r.url);
        // `{{baseUrl}}/users` and `https://host/users` both become `/users`.
        let path =
            after.find('/').map_or("/", |i| &after[i..]).split(['?', '#']).next().unwrap_or("/").replace("{{", ":").replace("}}", "");
        let responses: Vec<MockResponse> = r
            .examples
            .iter()
            .map(|e| MockResponse {
                status: e.status.clamp(200, 599),
                headers: e.headers.clone(),
                body: e.body.clone(),
                ..Default::default()
            })
            .collect();
        let responses =
            if responses.is_empty() { vec![MockResponse { status: 200, body: "{}".into(), ..Default::default() }] } else { responses };
        match out.iter_mut().find(|x| x.method == r.method && x.path == path) {
            Some(x) => x.responses.extend(responses),
            None => out.push(Route { method: r.method.clone(), path, disabled: false, responses }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths() {
        assert_eq!(match_path("/users/:id", "/users/a%20b").unwrap()["id"], "a b");
        assert_eq!(match_path("/users/{id}/x", "/users/7/x").unwrap()["id"], "7");
        assert!(
            match_path("/users/:id", "/users").is_none()
                && match_path("/users", "/users/1").is_none()
                && match_path("/a/:b", "/a//").is_none()
        );
        assert!(
            match_path("/files/*", "/files/a/b").is_some() && match_path("/files/*", "/other").is_none() && match_path("/", "/").is_some()
        );
        let r = crate::model::Request::http("x", "GET", "{{base}}/users/{{id}}?q=1");
        assert_eq!(from_requests(&[&r])[0].path, "/users/:id");
    }
}

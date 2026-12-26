mod common;
use bakuapi_core::{
    model::*,
    stream::{Command, Event, Item, State, Streamer},
};
use common::*;
use futures::{SinkExt, StreamExt};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::{
    Message,
    handshake::server::{Request as WsRequest, Response as WsResponse},
};
use tokio_util::sync::CancellationToken;

struct Session {
    events: mpsc::Receiver<Event>,
    commands: mpsc::Sender<Command>,
    cancel: CancellationToken,
}
impl Session {
    fn open(lab: &Lab, r: Request) -> Self {
        let (tx, events) = mpsc::channel(1000);
        let (commands, rx) = mpsc::channel(10);
        let cancel = CancellationToken::new();
        tokio::spawn(lab.engine.clone().stream(lab.job(r), Streamer::new(tx), rx, cancel.clone()));
        Self { events, commands, cancel }
    }
    async fn next(&mut self) -> Event {
        tokio::time::timeout(Duration::from_secs(5), self.events.recv()).await.expect("an event in time").expect("an open session")
    }
    async fn until(&mut self, s: State) -> String {
        loop {
            match self.next().await {
                Event::State { state, detail } if state == s => return detail,
                Event::State { state: State::Failed, detail } => panic!("failed: {detail}"),
                _ => {}
            }
        }
    }
    async fn incoming(&mut self) -> Item {
        loop {
            match self.next().await {
                Event::Item(i) if i.incoming() => return i,
                Event::State { state: State::Failed, detail } => panic!("failed: {detail}"),
                _ => {}
            }
        }
    }
    async fn send(&self, t: &str) {
        self.commands.send(Command::Text(t.into())).await.unwrap();
    }
}
fn request(kind: RequestKind, url: String) -> Request {
    Request { kind, ..Request::http("t", "GET", &url) }
}

/// Echoes messages. `bye` closes with 1000 and `drop` cuts the line.
async fn ws_server() -> (std::net::SocketAddr, Arc<Mutex<Vec<String>>>) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (a, seen) = (l.local_addr().unwrap(), Arc::new(Mutex::new(vec![])));
    let s = seen.clone();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = l.accept().await {
            let s = s.clone();
            tokio::spawn(async move {
                #[allow(clippy::result_large_err)]
                let check = |r: &WsRequest, mut a: WsResponse| {
                    let h = |n: &str| r.headers().get(n).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                    s.lock().unwrap().push(format!("{}|{}|{}", r.uri(), h("authorization"), h("sec-websocket-protocol")));
                    if let Some(p) = h("sec-websocket-protocol").split(',').next().filter(|p| !p.is_empty()) {
                        a.headers_mut().insert("sec-websocket-protocol", p.trim().parse().unwrap());
                    }
                    if r.uri().path() == "/refuse" {
                        return Err(http::Response::builder().status(403).body(Some("no entry".into())).unwrap());
                    }
                    Ok(a)
                };
                let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(tcp, check).await else { return };
                while let Some(Ok(m)) = ws.next().await {
                    match &m {
                        Message::Text(t) if t.as_str() == "bye" => return drop(ws.close(None).await),
                        Message::Text(t) if t.as_str() == "drop" => return,
                        Message::Text(_) | Message::Binary(_) => ws.send(m).await.unwrap(),
                        _ => {}
                    }
                }
            });
        }
    });
    (a, seen)
}

#[tokio::test]
async fn websocket_messages_headers_and_close() {
    let (a, seen) = ws_server().await;
    let lab = Lab::new();
    let mut r = request(RequestKind::Websocket, format!("ws://{a}/chat?x=1"));
    r.auth = Auth::Bearer { token: SecretField::text("tok-1"), prefix: "Bearer".into() };
    r.stream.subprotocols = vec!["v2".into(), "v1".into()];
    let mut s = Session::open(&lab, r);
    assert!(s.until(State::Open).await.contains("subprotocol v2"));
    assert_eq!(seen.lock().unwrap()[0], "/chat?x=1|Bearer tok-1|v2, v1");
    s.send("{\"a\":1}").await;
    let i = s.incoming().await;
    assert_eq!((i.data.as_str(), serde_json::to_value(i.kind).unwrap()), ("{\"a\":1}", "json".into()));
    s.commands.send(Command::Binary(vec![0, 255])).await.unwrap();
    assert_eq!(s.incoming().await.data, "AP8=");
    s.commands.send(Command::Close).await.unwrap();
    assert!(s.until(State::Closed).await.contains("1000"));

    let mut s = Session::open(&lab, request(RequestKind::Websocket, format!("ws://{a}/refuse")));
    loop {
        if let Event::State { state: State::Failed, detail } = s.next().await {
            assert!(detail.contains("403") && detail.contains("no entry"), "{detail}");
            break;
        }
    }
}

#[tokio::test]
async fn websocket_reconnects_only_after_a_loss() {
    let (a, seen) = ws_server().await;
    let lab = Lab::new();
    let mut r = request(RequestKind::Websocket, format!("ws://{a}/"));
    r.stream.reconnect = true;
    let mut s = Session::open(&lab, r);
    s.until(State::Open).await;
    s.send("drop").await;
    s.until(State::Reconnecting).await;
    s.until(State::Open).await;
    s.send("again").await;
    assert_eq!(s.incoming().await.data, "again");
    s.send("bye").await;
    loop {
        if let Event::State { state, .. } = s.next().await {
            if state == State::Closed {
                break;
            }
            assert_ne!(state, State::Failed);
        }
    }
    assert_eq!(seen.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn sse_resumes_with_the_last_id() {
    let count = Arc::new(AtomicUsize::new(0));
    let c = count.clone();
    let a = serve(move |r| {
        let n = c.fetch_add(1, Ordering::SeqCst);
        async move {
            let sse = [("content-type", "text/event-stream; charset=utf-8")];
            match (r.uri().path(), n) {
                ("/json", _) => reply(200, &[("content-type", "application/json")], "{\"no\":1}"),
                ("/chat", _) => {
                    let body = text(r).await;
                    let s = futures::stream::unfold(0, move |i| {
                        let body = body.clone();
                        async move {
                            tokio::time::sleep(Duration::from_millis(5)).await;
                            (i < 3).then(|| (Ok::<_, std::io::Error>(format!("data: {{\"i\":{i},\"in\":{body}}}\n\n")), i + 1))
                        }
                    });
                    reply(200, &sse, axum::body::Body::from_stream(s))
                }
                (_, 0) => reply(200, &sse, "retry: 100\n\nid: 41\nevent: tick\ndata: one\n\n"),
                (_, 1) => reply(200, &sse, format!("data: resumed after {}\n\n", header(&r, "last-event-id"))),
                _ => reply(204, &[], ""),
            }
        }
    })
    .await;
    let lab = Lab::new();
    let mut r = request(RequestKind::Sse, format!("http://{a}/"));
    r.stream.reconnect = true;
    let mut s = Session::open(&lab, r);
    let i = s.incoming().await;
    assert_eq!((i.name.as_deref(), i.id.as_deref(), i.data.as_str()), (Some("tick"), Some("41"), "one"));
    assert_eq!(s.incoming().await.data, "resumed after 41");
    assert!(s.until(State::Closed).await.contains("204"));

    let mut r = request(RequestKind::Sse, format!("http://{a}/chat"));
    r.method = "POST".into();
    r.body = Body::Json { text: "[1]".into() };
    let mut s = Session::open(&lab, r);
    for n in 0..3 {
        assert_eq!(s.incoming().await.data, format!("{{\"i\":{n},\"in\":[1]}}"));
    }
    assert!(s.until(State::Closed).await.contains("ended"));

    let mut s = Session::open(&lab, request(RequestKind::Sse, format!("http://{a}/json")));
    loop {
        if let Event::State { state: State::Failed, detail } = s.next().await {
            assert!(detail.contains("not an event stream"), "{detail}");
            break;
        }
    }
}

#[tokio::test]
async fn sse_stops_when_asked() {
    let a = serve(|_| async {
        let s = futures::stream::once(async { Ok::<_, std::io::Error>("data: 1\n\n") }).chain(futures::stream::pending());
        reply(200, &[("content-type", "text/event-stream")], axum::body::Body::from_stream(s))
    })
    .await;
    let lab = Lab::new();
    let mut s = Session::open(&lab, request(RequestKind::Sse, format!("http://{a}/")));
    s.incoming().await;
    s.cancel.cancel();
    s.until(State::Closed).await;
}

/// Speaks both subscription protocols.
async fn graphql_server() -> std::net::SocketAddr {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = l.accept().await {
            tokio::spawn(async move {
                let mut proto = String::new();
                #[allow(clippy::result_large_err)]
                let check = |r: &WsRequest, mut a: WsResponse| {
                    let p = r.headers()["sec-websocket-protocol"].clone();
                    proto = p.to_str().unwrap().into();
                    a.headers_mut().insert("sec-websocket-protocol", p);
                    Ok(a)
                };
                let mut ws = tokio_tungstenite::accept_hdr_async(tcp, check).await.unwrap();
                let legacy = proto == "graphql-ws";
                while let Some(Ok(Message::Text(t))) = ws.next().await {
                    let v: serde_json::Value = serde_json::from_str(&t).unwrap();
                    let mut say = vec![];
                    match v["type"].as_str().unwrap() {
                        "connection_init" => say.push(r#"{"type":"connection_ack"}"#.to_string()),
                        t if t == if legacy { "start" } else { "subscribe" } => {
                            let q = &v["payload"];
                            if q["query"].as_str().unwrap().contains("bad") {
                                say.push(r#"{"id":"1","type":"error","payload":[{"message":"nope"}]}"#.into());
                            } else {
                                for i in 0..2 {
                                    say.push(serde_json::json!({ "id": "1", "type": if legacy { "data" } else { "next" }, "payload": { "data": { "n": i, "v": q["variables"]["x"] } } }).to_string());
                                }
                                say.push(r#"{"id":"1","type":"complete"}"#.into());
                            }
                        }
                        _ => {}
                    }
                    for s in say {
                        ws.send(Message::text(s)).await.unwrap();
                    }
                }
            });
        }
    });
    a
}

#[tokio::test]
async fn graphql_subscriptions() {
    let a = graphql_server().await;
    let lab = Lab::new();
    for legacy in [false, true] {
        let mut r = request(RequestKind::Graphql, format!("http://{a}/graphql"));
        r.stream.legacy_graphql = legacy;
        r.body = Body::Graphql { query: "subscription S($x: Int) { n }".into(), variables: "{\"x\": 9}".into(), operation: "".into() };
        let mut s = Session::open(&lab, r.clone());
        for n in 0..2 {
            assert_eq!(s.incoming().await.data, format!(r#"{{"data":{{"n":{n},"v":9}}}}"#));
        }
        assert!(s.until(State::Closed).await.contains("completed"));
        r.body = Body::Graphql { query: "subscription { bad }".into(), variables: "".into(), operation: "".into() };
        let mut s = Session::open(&lab, r);
        loop {
            if let Event::State { state: State::Failed, detail } = s.next().await {
                assert!(detail.contains("refused"));
                break;
            }
        }
    }
}

#[tokio::test]
async fn graphql_introspection_may_be_refused() {
    let a = serve(|r| async move {
        let open = r.uri().path() == "/open";
        let b = text(r).await;
        assert!(b.contains("IntrospectionQuery"));
        reply(
            200,
            &[],
            if open { r#"{"data":{"__schema":{"types":[]}}}"# } else { r#"{"errors":[{"message":"introspection is disabled"}]}"# },
        )
    })
    .await;
    let lab = Lab::new();
    let none = CancellationToken::new();
    let v = lab
        .engine
        .introspect(&lab.job(Request { method: "POST".into(), ..request(RequestKind::Graphql, format!("http://{a}/open")) }), &none)
        .await
        .unwrap();
    assert!(v["__schema"].is_object());
    let e = lab
        .engine
        .introspect(&lab.job(Request { method: "POST".into(), ..request(RequestKind::Graphql, format!("http://{a}/")) }), &none)
        .await
        .unwrap_err();
    assert!(e.message.contains("introspection is disabled"));
}

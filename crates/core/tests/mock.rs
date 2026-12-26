mod common;
use bakuapi_core::{ErrorKind, mock, model::*};
use common::*;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

#[tokio::test]
async fn routes_conditions_delays_and_log() {
    let when = |part, name: &str, op, value: &str| Condition { part, name: name.into(), op, value: value.into() };
    let answer = |status, body: &str, when| MockResponse { status, body: body.into(), when, ..Default::default() };
    let m = Mock {
        name: "M".into(),
        cors: true,
        routes: vec![
            Route {
                method: "GET".into(),
                path: "/users/:id".into(),
                responses: vec![
                    answer(404, r#"{"e":1}"#, vec![when(MockPart::Path, "id", Op::Equals, "0")]),
                    answer(200, r#"{"id":1}"#, vec![]),
                ],
                ..Default::default()
            },
            Route { method: "GET".into(), path: "/users/me".into(), responses: vec![answer(200, "me", vec![])], ..Default::default() },
            Route {
                method: "POST".into(),
                path: "/users".into(),
                responses: vec![
                    MockResponse {
                        headers: vec![Pair::new("X-A", "b")],
                        delay_ms: 120,
                        ..answer(
                            201,
                            "",
                            vec![when(MockPart::Json, "$.name", Op::Exists, ""), when(MockPart::Header, "x-key", Op::Equals, "k")],
                        )
                    },
                    answer(400, "{{name}}", vec![]),
                ],
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let (tx, mut log) = mpsc::channel(50);
    let s = mock::start(m.clone(), false, tx.clone()).await.unwrap();
    assert!(s.address.ip().is_loopback());
    let lab = Lab::new();
    let base = format!("http://{}", s.address);
    let get = |p: &str| Request::http("t", "GET", &format!("{base}{p}"));
    let o = lab.send(get("/users/5?a=b")).await.unwrap();
    assert_eq!((o.response.text().as_str(), o.response.info.content_type.as_str()), (r#"{"id":1}"#, "application/json"));
    assert_eq!(lab.send(get("/users/0")).await.unwrap().response.info.status, 404);
    assert_eq!(lab.send(get("/users/me")).await.unwrap().response.text(), "me", "the exact path wins");
    assert_eq!(lab.send(get("/nope")).await.unwrap().response.info.status, 404);
    let mut r = Request::http("t", "POST", &format!("{base}/users"));
    r.body = Body::Json { text: r#"{"name":"x"}"#.into() };
    assert_eq!(lab.send(r.clone()).await.unwrap().response.text(), "{{name}}", "bodies are not templates");
    r.headers = vec![Pair::new("X-Key", "k")];
    let t = Instant::now();
    let o = lab.send(r).await.unwrap();
    assert!(
        o.response.info.status == 201
            && t.elapsed() >= Duration::from_millis(120)
            && o.response.info.headers.contains(&("x-a".into(), "b".into()))
    );
    assert_eq!(lab.send(Request::http("t", "OPTIONS", &format!("{base}/users"))).await.unwrap().response.info.status, 204);
    let first = log.recv().await.unwrap();
    assert_eq!((first.path.as_str(), first.route.as_deref()), ("/users/5?a=b", Some("GET /users/:id")));

    let taken = Mock { port: s.address.port(), ..m.clone() };
    assert!(mock::start(taken, false, tx.clone()).await.err().unwrap().message.contains("already in use"));
    s.stop().await;
    assert!(lab.send(get("/users/5")).await.is_err(), "the port is free after stopping");
    assert_eq!(mock::start(Mock { lan: true, ..m.clone() }, false, tx.clone()).await.err().unwrap().kind, ErrorKind::Approval);
    let bad = Mock { routes: vec![Route { path: "x".into(), ..Default::default() }], ..m };
    assert!(mock::start(bad, false, tx).await.is_err());
}

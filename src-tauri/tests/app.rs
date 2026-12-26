//! The application behind the interface, against real local servers and real files.

use bakuapi_core::{
    ErrorKind,
    model::*,
    runner::Plan,
    secrets::{MemoryStore, SecretStore, variable_key},
    stream::Command,
};
use bakuapi_lib::{
    app::{App, Draft, Sink},
    db::{Db, Monitor},
};
use serde_json::Value;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Default)]
struct Events(Mutex<Vec<(String, Value)>>);
impl Sink for Events {
    fn emit(&self, event: &str, payload: Value) {
        self.0.lock().unwrap().push((event.into(), payload));
    }
}
impl Events {
    async fn until(&self, f: impl Fn(&str, &Value) -> bool) -> bool {
        for _ in 0..200 {
            if self.0.lock().unwrap().iter().any(|(e, p)| f(e, p)) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        false
    }
}

struct Setup {
    app: Arc<App>,
    store: Arc<MemoryStore>,
    events: Arc<Events>,
    ws: String,
    collection: String,
    server: String,
    dir: tempfile::TempDir,
}
fn route(method: &str, path: &str, status: u16, body: &str, delay_ms: u64) -> Route {
    Route {
        method: method.into(),
        path: path.into(),
        responses: vec![MockResponse { status, body: body.into(), delay_ms, ..Default::default() }],
        ..Default::default()
    }
}
/// The server is one of the application's own mocks, started through the application.
async fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let (store, events) = (Arc::new(MemoryStore::default()), Arc::new(Events::default()));
    let app = App::new(Db::memory().unwrap(), store.clone(), dir.path().join("data"), events.clone()).unwrap();
    let root = dir.path().join("ws");
    bakuapi_core::workspace::Workspace::create(&root, "Test").unwrap();
    let ws = app.open(&root).unwrap().id;
    let mock = Mock {
        name: "Server".into(),
        routes: vec![
            route("GET", "/ok", 200, "{\"a\":1}", 0),
            route("GET", "/bad", 500, "no", 0),
            route("GET", "/slow", 200, "late", 20_000),
        ],
        ..Default::default()
    };
    let id = app.change(&ws, |w| w.save_doc(mock, None)).unwrap();
    let server = format!("http://{}", app.mock_start(&ws, &id, false).await.unwrap());
    let collection = app.change(&ws, |w| w.add(None, Item::Folder(Folder { name: "All".into(), ..Default::default() }), &*store)).unwrap();
    Setup { app, store, events, ws, collection, server, dir }
}
impl Setup {
    fn draft(&self, request: Request) -> Draft {
        Draft { workspace: self.ws.clone(), request, parent: None, environment: None, skip_scripts: false }
    }
    fn get(&self, path: &str) -> Request {
        Request { name: "Test".into(), method: "GET".into(), url: format!("{}{path}", self.server), ..Default::default() }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn sends_and_records_without_credentials() {
    let s = setup().await;
    let mut r = s.get("/ok?api_key=TOPSECRET");
    r.body = Body::Json { text: "{\"password\":\"PASS-VALUE\"}".into() };
    r.auth = Auth::Bearer { token: SecretField::Text("TOKEN-VALUE".into()), prefix: String::new() };
    let sent = s.app.send("1", s.draft(r)).await.unwrap();
    assert_eq!(sent.response.status, 200);
    assert_eq!(s.app.response(&sent.id).unwrap().body.memory.as_slice(), b"{\"a\":1}");
    let h = s.app.db.history(&s.ws, "", None).unwrap();
    assert_eq!((h.len(), h[0].status), (1, Some(200)));
    let all = format!("{h:?}{}", s.app.db.history_request(h[0].id).unwrap());
    assert!(!all.contains("TOPSECRET") && !all.contains("TOKEN-VALUE") && !all.contains("PASS-VALUE"), "{all}");
    assert!(s.events.until(|e, _| e == "mock").await);

    // A missing variable is the user's unfinished input, not history.
    let mut r = s.get("/ok");
    r.url = "{{nowhere}}/x".into();
    assert_eq!(s.app.send("2", s.draft(r)).await.unwrap_err().kind, ErrorKind::Variables);
    assert_eq!(s.app.db.history(&s.ws, "", None).unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn cancels_a_running_request() {
    let s = setup().await;
    let (app, d) = (s.app.clone(), s.draft(s.get("/slow")));
    let t = tokio::spawn(async move { app.send("slow", d).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(s.app.send("slow", s.draft(s.get("/ok"))).await.unwrap_err().kind, ErrorKind::Conflict);
    s.app.cancel("slow");
    let e = tokio::time::timeout(Duration::from_secs(3), t).await.unwrap().unwrap().unwrap_err();
    assert_eq!(e.kind, ErrorKind::Cancelled);
    // The id is free again.
    s.app.send("slow", s.draft(s.get("/ok"))).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn only_scripts_written_here_run_without_a_question() {
    let s = setup().await;
    let mut r = s.get("/ok");
    r.scripts.after = "baku.test('from file', () => {})".into();
    let id = s.app.change(&s.ws, |w| w.add(Some(&s.collection), Item::Request(r), &*s.store)).unwrap();
    let saved = s.app.workspace(&s.ws).unwrap().request(&id).unwrap().clone();
    assert_eq!(s.app.send("1", s.draft(saved.clone())).await.unwrap_err().kind, ErrorKind::Approval);
    // Saving it unchanged is not an approval.
    s.app.save_item(&s.ws, Item::Request(saved.clone()), None).unwrap();
    assert_eq!(s.app.send("1", s.draft(saved.clone())).await.unwrap_err().kind, ErrorKind::Approval);
    let mut edited = saved;
    edited.scripts.after = "baku.test('typed here', () => {})".into();
    let sent = s.app.send("1", s.draft(edited)).await.unwrap();
    assert_eq!((sent.tests[0].name.as_str(), sent.tests[0].passed), ("typed here", true));
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_removes_credentials_from_the_store() {
    let s = setup().await;
    let v = Variable { name: "password".into(), value: "hunter2".into(), secret: true, enabled: true, description: String::new() };
    let id = s
        .app
        .change(&s.ws, |w| {
            w.save_environment(Environment { name: "Local".into(), variables: vec![v], ..Default::default() }, None, &*s.store)
        })
        .unwrap();
    let key = variable_key(&s.ws, &id, "password");
    assert_eq!(s.store.get(&key).unwrap().unwrap().as_str(), "hunter2");
    let files: String = walk(&s.dir.path().join("ws"));
    assert!(files.contains("password") && !files.contains("hunter2"), "{files}");
    s.app.change(&s.ws, |w| w.delete_doc::<Environment>(&id)).unwrap();
    assert!(s.store.get(&key).unwrap().is_none());
}
fn walk(p: &std::path::Path) -> String {
    std::fs::read_dir(p)
        .unwrap()
        .map(|e| e.unwrap().path())
        .map(|p| if p.is_dir() { walk(&p) } else { std::fs::read_to_string(&p).unwrap_or_default() })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_a_collection_and_keeps_the_report() {
    let s = setup().await;
    let ids: Vec<String> = ["/ok", "/bad"]
        .iter()
        .map(|p| s.app.change(&s.ws, |w| w.add(Some(&s.collection), Item::Request(s.get(p)), &*s.store)).unwrap())
        .collect();
    let plan = Plan { requests: ids, iterations: 3, parallel: 2, ..Default::default() };
    let id = s.app.run("run", s.draft(Request::default()), plan, "All").await.unwrap();
    let r = s.app.db.run(id).unwrap();
    assert_eq!((r.planned, r.passed, r.failed), (6, 3, 3));
    let streamed: usize =
        s.events.0.lock().unwrap().iter().filter(|e| e.0 == "run").map(|e| e.1["results"].as_array().unwrap().len()).sum();
    assert_eq!(streamed, 6);
}

#[tokio::test(flavor = "multi_thread")]
async fn monitors_record_success_and_failure() {
    let s = setup().await;
    for (path, ok) in [("/ok", true), ("/bad", false)] {
        let item = s.app.change(&s.ws, |w| w.add(Some(&s.collection), Item::Request(s.get(path)), &*s.store)).unwrap();
        let m = Monitor { id: path.into(), workspace: s.ws.clone(), item, environment: None, seconds: 10, enabled: true };
        s.app.db.save_monitor(&m).unwrap();
        s.app.check(m).await;
        let c = s.app.db.checks(path, 10).unwrap();
        assert_eq!((c.len(), c[0].ok), (1, ok), "{c:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_stream_ends_and_frees_its_id() {
    let s = setup().await;
    let mut r = s.get("/ok");
    (r.kind, r.url) = (RequestKind::Websocket, s.server.replace("http", "ws") + "/ok");
    s.app.stream("w".into(), s.draft(r)).await.unwrap();
    assert!(s.events.until(|e, p| e == "stream" && p["ended"] == true).await);
    assert!(s.app.stream_send("w", Command::Finish).await.is_err());
}

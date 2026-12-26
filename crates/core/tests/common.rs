#![allow(dead_code, clippy::new_without_default)]
//! Throwaway servers on loopback, and a workspace in a temporary folder.
use axum::{Router, body::Body, extract::Request as Req, response::Response};
use bakuapi_core::{
    engine::{Ask, Engine, Job},
    http::{Proxy, Transport},
    model::*,
    secrets::MemoryStore,
    workspace::Workspace,
};
use std::{collections::HashMap, future::Future, net::SocketAddr, sync::Arc};
use tokio_util::sync::CancellationToken;

pub struct Lab {
    pub dir: tempfile::TempDir,
    pub store: Arc<MemoryStore>,
    pub engine: Arc<Engine>,
    pub workspace: Workspace,
    pub collection: String,
}
impl Lab {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(MemoryStore::default());
        let mut workspace = Workspace::create(dir.path(), "Lab").unwrap();
        let collection = workspace.add(None, Item::Folder(Folder { name: "Lab".into(), ..Default::default() }), &*store).unwrap();
        Self { dir, engine: Arc::new(Engine::new(store.clone())), store, workspace, collection }
    }
    pub fn add(&mut self, r: Request) -> String {
        let c = self.collection.clone();
        self.workspace.add(Some(&c), Item::Request(r), &*self.store).unwrap()
    }
    pub fn job(&self, request: Request) -> Job {
        Job {
            workspace: Arc::new(self.workspace.clone()),
            request,
            parent: Some(self.collection.clone()),
            environment: None,
            globals: Arc::default(),
            data: HashMap::new(),
            session: "lab".into(),
            transport: Transport { proxy: Proxy::Off, timeout_ms: 5000, ..Default::default() },
            approvals: Arc::new(Ask { files: false, scripts: true }),
            skip_scripts: false,
        }
    }
    pub async fn send(&self, r: Request) -> bakuapi_core::Result<bakuapi_core::engine::Outcome> {
        self.engine.send(&self.job(r), &CancellationToken::new()).await
    }
}

pub async fn serve<F, R>(f: F) -> SocketAddr
where
    F: Fn(Req) -> R + Clone + Send + Sync + 'static,
    R: Future<Output = Response> + Send + 'static,
{
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, Router::new().fallback(f)).await.unwrap() });
    a
}
pub fn reply(status: u16, headers: &[(&str, &str)], body: impl Into<Body>) -> Response {
    let mut b = Response::builder().status(status);
    for (n, v) in headers {
        b = b.header(*n, *v);
    }
    b.body(body.into()).unwrap()
}
pub async fn text(r: Req) -> String {
    String::from_utf8_lossy(&axum::body::to_bytes(r.into_body(), 50_000_000).await.unwrap()).into_owned()
}
pub fn header(r: &Req, n: &str) -> String {
    r.headers().get(n).map(|v| v.to_str().unwrap_or("").to_string()).unwrap_or_default()
}

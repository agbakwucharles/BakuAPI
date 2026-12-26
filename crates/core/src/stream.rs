//! Shared by all long-running connections: WebSocket, SSE, GraphQL subscriptions and gRPC.
//! Events travel through a bounded channel, so a fast server is slowed down instead of filling memory.

use base64::{Engine as _, prelude::BASE64_STANDARD};
use serde::Serialize;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use tokio::sync::mpsc;

/// Longest payload that is passed on. The rest is dropped and the item is marked.
pub const MAX_ITEM: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Connecting,
    Open,
    Reconnecting,
    Closed,
    Failed,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    In,
    Out,
    Info,
    Error,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Text,
    Json,
    /// `data` is Base64
    Binary,
    Event,
    Note,
}
#[derive(Debug, Clone, Serialize)]
pub struct Item {
    pub seq: u64,
    pub at: String,
    pub direction: Direction,
    pub kind: ItemKind,
    /// Event name of an SSE event
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub data: String,
    pub size: usize,
    pub truncated: bool,
}
impl Item {
    pub fn incoming(&self) -> bool {
        self.direction == Direction::In
    }
    pub fn outgoing(&self) -> bool {
        self.direction == Direction::Out
    }
}
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Item(Item),
    State { state: State, detail: String },
}
#[derive(Debug, Clone)]
pub enum Command {
    Text(String),
    Binary(Vec<u8>),
    /// gRPC: no more messages from the client
    Finish,
    Close,
}

#[derive(Clone)]
pub struct Streamer {
    tx: mpsc::Sender<Event>,
    seq: Arc<AtomicU64>,
}
impl Streamer {
    pub fn new(tx: mpsc::Sender<Event>) -> Self {
        Self { tx, seq: Arc::default() }
    }
    async fn item(&self, direction: Direction, kind: ItemKind, name: Option<String>, id: Option<String>, data: &[u8]) {
        let cut = &data[..data.len().min(MAX_ITEM)];
        let text = if kind == ItemKind::Binary { BASE64_STANDARD.encode(cut) } else { String::from_utf8_lossy(cut).into_owned() };
        let i = Item {
            seq: self.seq.fetch_add(1, Ordering::Relaxed),
            at: crate::now(),
            direction,
            kind,
            name,
            id,
            data: text,
            size: data.len(),
            truncated: data.len() > MAX_ITEM,
        };
        let _ = self.tx.send(Event::Item(i)).await;
    }
    pub async fn incoming(&self, kind: ItemKind, name: Option<String>, id: Option<String>, data: &[u8]) {
        self.item(Direction::In, kind, name, id, data).await
    }
    pub async fn outgoing(&self, kind: ItemKind, data: &[u8]) {
        self.item(Direction::Out, kind, None, None, data).await
    }
    pub async fn note(&self, text: &str) {
        self.item(Direction::Info, ItemKind::Note, None, None, text.as_bytes()).await
    }
    pub async fn error(&self, text: &str) {
        self.item(Direction::Error, ItemKind::Note, None, None, text.as_bytes()).await
    }
    pub async fn forward(&self, mut i: Item) {
        i.seq = self.seq.fetch_add(1, Ordering::Relaxed);
        let _ = self.tx.send(Event::Item(i)).await;
    }
    pub async fn state(&self, state: State, detail: &str) {
        let _ = self.tx.send(Event::State { state, detail: detail.into() }).await;
    }
    pub fn is_closed(&self) -> bool {
        self.tx.is_closed()
    }
}

/// JSON text is labelled, so the interface can format it.
pub fn text_kind(s: &str) -> ItemKind {
    let t = s.trim_start();
    if (t.starts_with('{') || t.starts_with('[')) && serde_json::from_str::<serde::de::IgnoredAny>(s).is_ok() {
        ItemKind::Json
    } else {
        ItemKind::Text
    }
}

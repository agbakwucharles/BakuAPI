//! The application without its window: open workspaces, running requests, streams, mocks and monitors.

use crate::{
    db::{Check, Db, Entry, Monitor},
    settings::Settings,
};
use bakuapi_core::{
    Error, ErrorKind, Result,
    engine::{Approvals, Engine, Job, Outcome},
    http::{ResponseInfo, StoredBody},
    import::Import,
    mock,
    model::*,
    redact, runner, script,
    secrets::{Secret, SecretStore},
    stream::{Command, Event, Streamer},
    vars::Used,
    workspace::Workspace,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const KEEP_RESPONSES: usize = 40;

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Delivers events to the interface.
pub trait Sink: Send + Sync {
    fn emit(&self, event: &str, payload: Value);
}

struct Decisions(Arc<Db>);
impl Approvals for Decisions {
    fn file(&self, path: &Path) -> bool {
        self.0.approved("file", &path.to_string_lossy())
    }
    fn script(&self, code: &str) -> bool {
        // Comments do nothing, so imported notes need no decision.
        code.lines().all(|l| l.trim().is_empty() || l.trim().starts_with("//")) || self.0.approved("script", &script::hash(code))
    }
}

struct Stream {
    commands: mpsc::Sender<Command>,
    cancel: CancellationToken,
}
pub struct Kept {
    pub body: Arc<StoredBody>,
    pub content_type: String,
}

pub struct App {
    pub engine: Arc<Engine>,
    pub store: Arc<dyn SecretStore>,
    pub db: Arc<Db>,
    pub data_dir: PathBuf,
    sink: Arc<dyn Sink>,
    settings: Mutex<Settings>,
    workspaces: Mutex<HashMap<String, Arc<Workspace>>>,
    running: Mutex<HashMap<String, CancellationToken>>,
    streams: Mutex<HashMap<String, Stream>>,
    responses: Mutex<VecDeque<(String, Arc<Kept>)>>,
    pub mocks: tokio::sync::Mutex<HashMap<String, mock::Running>>,
    pub imports: Mutex<HashMap<String, Import>>,
    pub shutdown: CancellationToken,
}

/// A request as the editor has it, saved or not
#[derive(Debug, Clone, Deserialize)]
pub struct Draft {
    pub workspace: String,
    pub request: Request,
    pub parent: Option<String>,
    pub environment: Option<String>,
    #[serde(default)]
    pub skip_scripts: bool,
}

#[derive(Debug, Serialize)]
pub struct Sent {
    pub id: String,
    pub response: ResponseInfo,
    pub tests: Vec<bakuapi_core::assertions::TestResult>,
    pub logs: Vec<String>,
    pub script_error: Option<String>,
    pub used: Vec<Used>,
}

#[derive(Debug, Serialize)]
pub struct Snapshot {
    pub id: String,
    pub path: String,
    pub manifest: Value,
    pub nodes: Vec<Value>,
    pub environments: Vec<Value>,
    pub mocks: Vec<Value>,
    pub specs: Vec<String>,
    pub problems: Vec<bakuapi_core::workspace::Problem>,
    pub favorites: Vec<String>,
}

/// Removes its entry when the request ends, however it ends.
pub struct Guard<'a> {
    app: &'a App,
    id: String,
    pub token: CancellationToken,
}
impl Drop for Guard<'_> {
    fn drop(&mut self) {
        lock(&self.app.running).remove(&self.id);
    }
}

pub async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| Error::internal(e.to_string()))?
}

impl App {
    pub fn new(db: Db, store: Arc<dyn SecretStore>, data_dir: PathBuf, sink: Arc<dyn Sink>) -> Result<Arc<Self>> {
        let settings = db.get("settings")?;
        Ok(Arc::new(Self {
            engine: Arc::new(Engine::new(store.clone())),
            store,
            db: Arc::new(db),
            data_dir,
            sink,
            settings: Mutex::new(settings),
            workspaces: Mutex::default(),
            running: Mutex::default(),
            streams: Mutex::default(),
            responses: Mutex::default(),
            mocks: Default::default(),
            imports: Mutex::default(),
            shutdown: CancellationToken::new(),
        }))
    }

    pub fn emit(&self, event: &str, payload: Value) {
        self.sink.emit(event, payload)
    }

    pub fn settings(&self) -> Settings {
        lock(&self.settings).clone()
    }
    pub fn save_settings(&self, s: Settings) -> Result<()> {
        s.check()?;
        self.db.set("settings", &s)?;
        *lock(&self.settings) = s;
        Ok(())
    }

    // ---- Workspaces

    pub fn open(&self, path: &Path) -> Result<Snapshot> {
        let w = Workspace::open(path)?;
        let id = w.id().to_string();
        if let Some(other) = lock(&self.workspaces).get(&id)
            && other.root != w.root
            && other.root.join(bakuapi_core::workspace::MANIFEST).exists()
        {
            return Err(Error::conflict(format!("This is a copy of the workspace in {}", other.root.display()))
                .hint("Both have the same id and would share credentials. Remove the id's owner from the list first, or change the id in bakuapi.yaml."));
        }
        self.db.remember(&id, &w.root.to_string_lossy(), &w.manifest.item.name)?;
        lock(&self.workspaces).insert(id.clone(), Arc::new(w));
        self.snapshot(&id)
    }
    pub fn workspace(&self, id: &str) -> Result<Arc<Workspace>> {
        if let Some(w) = lock(&self.workspaces).get(id) {
            return Ok(w.clone());
        }
        let known = self.db.workspaces()?.into_iter().find(|k| k.id == id).ok_or_else(|| Error::not_found("This workspace is not open"))?;
        let w = Arc::new(Workspace::open(Path::new(&known.path))?);
        lock(&self.workspaces).insert(id.into(), w.clone());
        Ok(w)
    }
    pub fn close(&self, id: &str) {
        lock(&self.workspaces).remove(id);
    }
    /// Reads the files again, so changes by Git or an editor become visible.
    pub fn reload(&self, id: &str) -> Result<Snapshot> {
        self.change(id, |_| Ok(()))?;
        self.snapshot(id)
    }

    /// Changes the files of a workspace. The lock makes changes happen one after the other. Credentials
    /// that no file refers to afterwards are deleted.
    pub fn change<T>(&self, id: &str, f: impl FnOnce(&mut Workspace) -> Result<T>) -> Result<T> {
        self.workspace(id)?;
        let mut all = lock(&self.workspaces);
        let current = all.get(id).ok_or_else(|| Error::not_found("This workspace is not open"))?;
        let mut w = Workspace::clone(current);
        w.reload()?;
        let before: HashSet<String> = w.secret_keys().into_iter().map(|k| k.0).collect();
        let out = f(&mut w);
        // After a failed change the files may be partly written, so the state is read either way.
        w.reload()?;
        if out.is_ok() && w.problems.is_empty() {
            let after: HashSet<String> = w.secret_keys().into_iter().map(|k| k.0).collect();
            for k in before.difference(&after) {
                if let Err(e) = self.store.delete(k) {
                    log::warn!("A credential could not be removed: {e}");
                }
            }
        }
        all.insert(id.into(), Arc::new(w));
        out
    }

    pub fn snapshot(&self, id: &str) -> Result<Snapshot> {
        let w = self.workspace(id)?;
        let doc = |item: Value, revision: &str| json!({ "item": item, "revision": revision });
        Ok(Snapshot {
            id: id.into(),
            path: w.root.to_string_lossy().into_owned(),
            manifest: doc(serde_json::to_value(&w.manifest.item)?, &w.manifest.revision),
            nodes: w.nodes.values().map(serde_json::to_value).collect::<Result<_, _>>()?,
            environments: w.environments.iter().map(|d| Ok(doc(serde_json::to_value(&d.item)?, &d.revision))).collect::<Result<_>>()?,
            mocks: w.mocks.iter().map(|d| Ok(doc(serde_json::to_value(&d.item)?, &d.revision))).collect::<Result<_>>()?,
            specs: w.specs(),
            problems: w.problems.clone(),
            favorites: self.db.favorites(id)?,
        })
    }

    /// Saves from the interface. A script that the user changed there counts as read and approved. A
    /// script that came with an import or a pull stays blocked until the user allows it.
    pub fn save_item(&self, ws: &str, item: Item, revision: Option<&str>) -> Result<String> {
        let w = self.workspace(ws)?;
        let old = w.node(item.id())?.item.scripts().clone();
        let new = item.scripts().clone();
        let rev = self.change(ws, |w| w.save(item, revision, &*self.store))?;
        self.approve_changed(&old, &new)?;
        Ok(rev)
    }
    fn approve_changed(&self, old: &Scripts, new: &Scripts) -> Result<()> {
        for (o, n) in [(&old.before, &new.before), (&old.after, &new.after)] {
            if !n.trim().is_empty() && o != n {
                self.db.approve("script", &script::hash(n))?;
            }
        }
        Ok(())
    }

    // ---- Requests

    pub fn begin(&self, id: &str) -> Result<Guard<'_>> {
        let token = self.shutdown.child_token();
        match lock(&self.running).entry(id.into()) {
            std::collections::hash_map::Entry::Occupied(_) => return Err(Error::conflict("This is already running")),
            std::collections::hash_map::Entry::Vacant(v) => v.insert(token.clone()),
        };
        Ok(Guard { app: self, id: id.into(), token })
    }
    pub fn cancel(&self, id: &str) {
        if let Some(t) = lock(&self.running).get(id) {
            t.cancel();
        }
    }

    pub async fn job(self: &Arc<Self>, d: Draft) -> Result<Job> {
        let app = self.clone();
        blocking(move || {
            let workspace = app.workspace(&d.workspace)?;
            if let Ok(n) = workspace.node(&d.request.id) {
                app.approve_changed(n.item.scripts(), &d.request.scripts)?;
            }
            Ok(Job {
                session: format!("{}/{}", d.workspace, d.environment.as_deref().unwrap_or("")),
                workspace,
                request: d.request,
                parent: d.parent,
                environment: d.environment,
                globals: Arc::new(app.db.globals()?),
                data: HashMap::new(),
                transport: app.settings().transport(&*app.store)?,
                approvals: Arc::new(Decisions(app.db.clone())),
                skip_scripts: d.skip_scripts,
            })
        })
        .await
    }

    pub async fn send(self: &Arc<Self>, id: &str, d: Draft) -> Result<Sent> {
        let running = self.begin(id)?;
        let ws = d.workspace.clone();
        let job = self.job(d).await?;
        let result = self.engine.send(&job, &running.token).await;
        // Questions to the user and unfinished input are not history.
        if !matches!(&result, Err(e) if matches!(e.kind, ErrorKind::Approval | ErrorKind::Validation | ErrorKind::Variables | ErrorKind::Cancelled))
        {
            self.record(&ws, &job, &result).await;
        }
        let Outcome { response, tests, logs, script_error, used } = result?;
        let id = bakuapi_core::new_id();
        {
            let mut r = lock(&self.responses);
            r.push_back((id.clone(), Arc::new(Kept { body: response.body, content_type: response.info.content_type.clone() })));
            while r.len() > KEEP_RESPONSES {
                r.pop_front();
            }
        }
        Ok(Sent { id, response: response.info, tests, logs, script_error, used })
    }

    async fn record(self: &Arc<Self>, ws: &str, job: &Job, r: &Result<Outcome>) {
        let mut item = Item::Request(job.request.clone());
        redact::item(&mut item);
        let Item::Request(request) = item else { return };
        let mut e = Entry {
            item: job.workspace.node(&job.request.id).ok().map(|n| n.item.id().to_string()),
            name: request.name.clone(),
            method: request.method.clone(),
            url: redact::url_query(&request.url),
            environment: job.environment.as_deref().and_then(|e| job.workspace.environment(e).ok()).map(|e| e.name.clone()),
            ..Default::default()
        };
        match r {
            Ok(o) => {
                let i = &o.response.info;
                (e.status, e.ms, e.size) = (Some(i.status), Some(i.timing.total), Some(i.size));
                (e.method, e.url) = (i.sent.method.clone(), redact::url_query(&i.sent.url));
            }
            Err(x) => e.error = Some(x.message.clone()),
        }
        let (app, ws, limit) = (self.clone(), ws.to_string(), self.settings().history_limit);
        let saved = blocking(move || app.db.add_history(&ws, &e, &serde_json::to_value(&request)?, limit)).await;
        if let Err(e) = saved {
            log::warn!("History could not be written: {e}");
        }
    }

    pub fn response(&self, id: &str) -> Result<Arc<Kept>> {
        lock(&self.responses)
            .iter()
            .find(|r| r.0 == id)
            .map(|r| r.1.clone())
            .ok_or_else(|| Error::not_found("This response is no longer in memory").hint("Send the request again."))
    }

    // ---- Streams

    pub async fn stream(self: &Arc<Self>, id: String, d: Draft) -> Result<()> {
        let job = self.job(d).await?;
        let (tx, mut events) = mpsc::channel::<Event>(1024);
        let (commands, rx) = mpsc::channel(64);
        let cancel = self.shutdown.child_token();
        match lock(&self.streams).entry(id.clone()) {
            std::collections::hash_map::Entry::Occupied(_) => return Err(Error::conflict("This connection is already open")),
            std::collections::hash_map::Entry::Vacant(v) => v.insert(Stream { commands, cancel: cancel.clone() }),
        };
        tokio::spawn(self.engine.clone().stream(job, Streamer::new(tx), rx, cancel));
        let app = self.clone();
        tokio::spawn(async move {
            let mut batch = vec![];
            // Events are sent in groups, so a fast server does not flood the interface.
            while events.recv_many(&mut batch, 500).await > 0 {
                app.emit("stream", json!({ "id": id, "events": batch }));
                batch.clear();
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
            lock(&app.streams).remove(&id);
            app.emit("stream", json!({ "id": id, "ended": true }));
        });
        Ok(())
    }
    pub async fn stream_send(&self, id: &str, c: Command) -> Result<()> {
        let tx = lock(&self.streams).get(id).map(|s| s.commands.clone()).ok_or_else(|| Error::not_found("The connection is closed"))?;
        tx.send(c).await.map_err(|_| Error::not_found("The connection is closed"))
    }
    /// Asks for an orderly end and enforces it after a moment.
    pub fn stream_close(self: &Arc<Self>, id: &str) {
        let Some((tx, cancel)) = lock(&self.streams).get(id).map(|s| (s.commands.clone(), s.cancel.clone())) else { return };
        tokio::spawn(async move {
            let _ = tokio::time::timeout(Duration::from_secs(1), tx.send(Command::Close)).await;
            tokio::time::sleep(Duration::from_secs(4)).await;
            cancel.cancel();
        });
    }

    // ---- Runs

    pub async fn run(self: &Arc<Self>, id: &str, d: Draft, plan: runner::Plan, name: &str) -> Result<i64> {
        let running = self.begin(id)?;
        let ws = d.workspace.clone();
        let job = self.job(d).await?;
        let (tx, mut rx) = mpsc::channel(256);
        let (app, key) = (self.clone(), id.to_string());
        let feed = tokio::spawn(async move {
            let mut batch = vec![];
            while rx.recv_many(&mut batch, 200).await > 0 {
                app.emit("run", json!({ "id": key, "results": batch }));
                batch.clear();
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        });
        let report = runner::run(&self.engine, &job, &plan, name, Some(tx), &running.token).await?;
        let _ = feed.await;
        let app = self.clone();
        blocking(move || app.db.add_run(&ws, &report)).await
    }

    // ---- Mock servers

    pub async fn mock_start(self: &Arc<Self>, ws: &str, id: &str, lan_confirmed: bool) -> Result<String> {
        let w = self.workspace(ws)?;
        let m = w
            .mocks
            .iter()
            .map(|d| &d.item)
            .find(|m| m.id == id)
            .cloned()
            .ok_or_else(|| Error::not_found("This mock server no longer exists"))?;
        let mut all = self.mocks.lock().await;
        if let Some(old) = all.remove(id) {
            old.stop().await;
        }
        let (tx, mut rx) = mpsc::channel::<mock::Entry>(500);
        let s = mock::start(m, lan_confirmed, tx).await?;
        let address = s.address.to_string();
        all.insert(id.into(), s);
        let (app, id) = (self.clone(), id.to_string());
        tokio::spawn(async move {
            let mut batch = vec![];
            while rx.recv_many(&mut batch, 200).await > 0 {
                app.emit("mock", json!({ "id": id, "entries": batch }));
                batch.clear();
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        });
        Ok(address)
    }
    pub async fn mock_stop(&self, id: &str) {
        let s = self.mocks.lock().await.remove(id);
        if let Some(s) = s {
            s.stop().await;
        }
    }

    // ---- Monitors

    /// Runs until shutdown. Monitoring only happens while the application is open.
    pub async fn watch(self: Arc<Self>) {
        let mut due: HashMap<String, tokio::time::Instant> = HashMap::new();
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = tick.tick() => {}
                _ = self.shutdown.cancelled() => return,
            }
            let app = self.clone();
            let Ok(list) = blocking(move || app.db.monitors()).await else { continue };
            due.retain(|k, _| list.iter().any(|m| m.enabled && m.id == *k));
            for m in list.into_iter().filter(|m| m.enabled) {
                let now = tokio::time::Instant::now();
                if due.get(&m.id).is_some_and(|t| *t > now) {
                    continue;
                }
                due.insert(m.id.clone(), now + Duration::from_secs(m.seconds.max(10) as u64));
                let app = self.clone();
                tokio::spawn(async move { app.check(m).await });
            }
        }
    }
    pub async fn check(self: &Arc<Self>, m: Monitor) {
        // A check that takes longer than its interval is not started twice.
        let Ok(running) = self.begin(&format!("monitor-{}", m.id)) else { return };
        let result = async {
            let w = self.workspace(&m.workspace)?;
            let request = w.request(&m.item)?.clone();
            let parent = w.node(&m.item)?.parent.clone();
            let mut job = self
                .job(Draft { workspace: m.workspace.clone(), request, parent, environment: m.environment.clone(), skip_scripts: false })
                .await?;
            job.session = format!("monitor/{}", m.id);
            self.engine.send(&job, &running.token).await
        }
        .await;
        let mut c = Check { at: chrono::Utc::now().timestamp_millis(), ok: false, status: None, ms: None, error: None };
        match result {
            Ok(o) => {
                let i = &o.response.info;
                (c.status, c.ms) = (Some(i.status), Some(i.timing.total));
                c.error = o
                    .script_error
                    .or(i.incomplete.clone())
                    .or_else(|| o.tests.iter().find(|t| !t.passed).map(|t| format!("{}: {}", t.name, t.message)));
                c.ok = c.error.is_none() && (i.status < 400 || !o.tests.is_empty());
                if !c.ok && c.error.is_none() {
                    c.error = Some(format!("Status {}", i.status));
                }
            }
            Err(e) if e.kind == ErrorKind::Cancelled => return,
            Err(e) => c.error = Some(e.message),
        }
        let (app, id) = (self.clone(), m.id.clone());
        let _ = blocking(move || app.db.add_check(&id, &c)).await;
        self.emit("monitor", json!({ "id": m.id }));
    }

    pub fn secret(&self, key: &str) -> Result<Option<Secret>> {
        self.store.get(key)
    }
}

//! Ties the modules together: one call sends a request with everything that belongs to it.

use crate::{
    assertions::{self, Facts, TestResult},
    auth,
    error::{Error, ErrorKind, Result},
    graphql, grpc,
    http::{self, Jar, Response, Transport},
    model::*,
    prepare::{self, Prepared, Scope, Values},
    script::{self, ScriptRequest, ScriptResponse},
    secrets::{SecretStore, token_key},
    sse,
    stream::{Command, State, Streamer},
    vars::{Mode, Resolver, Used},
    websocket,
    workspace::Workspace,
};
use serde::Serialize;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Decisions that only the user of this computer can make.
pub trait Approvals: Send + Sync {
    fn file(&self, path: &Path) -> bool;
    fn script(&self, code: &str) -> bool;
}
/// Refuses everything. The command line starts from this.
pub struct Ask {
    pub files: bool,
    pub scripts: bool,
}
impl Approvals for Ask {
    fn file(&self, _: &Path) -> bool {
        self.files
    }
    fn script(&self, _: &str) -> bool {
        self.scripts
    }
}

#[derive(Clone)]
pub struct Job {
    pub workspace: Arc<Workspace>,
    pub request: Request,
    pub parent: Option<String>,
    pub environment: Option<String>,
    pub globals: Arc<Vec<Variable>>,
    pub data: HashMap<String, String>,
    /// Keeps cookies and script variables apart. Usually the workspace and environment.
    pub session: String,
    pub transport: Transport,
    pub approvals: Arc<dyn Approvals>,
    pub skip_scripts: bool,
}

pub struct Outcome {
    pub response: Response,
    pub tests: Vec<TestResult>,
    pub logs: Vec<String>,
    pub script_error: Option<String>,
    pub used: Vec<Used>,
}

#[derive(Default)]
struct Session {
    jar: Arc<Jar>,
    variables: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Preview {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub used: Vec<Used>,
    pub error: Option<String>,
    pub auth: String,
}

pub struct Engine {
    pub store: Arc<dyn SecretStore>,
    sessions: Mutex<HashMap<String, Session>>,
    tokens: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| Error::internal(e.to_string()))
}

impl Job {
    fn environment(&self) -> Result<Option<&Environment>> {
        self.environment.as_deref().map(|e| self.workspace.environment(e)).transpose()
    }
}

impl Engine {
    pub fn new(store: Arc<dyn SecretStore>) -> Self {
        Self { store, sessions: Mutex::default(), tokens: Mutex::default() }
    }

    pub fn jar(&self, session: &str) -> Arc<Jar> {
        lock(&self.sessions).entry(session.into()).or_default().jar.clone()
    }
    pub fn script_variables(&self, session: &str) -> HashMap<String, String> {
        lock(&self.sessions).get(session).map(|s| s.variables.clone()).unwrap_or_default()
    }
    pub fn clear_script_variables(&self, session: &str) {
        if let Some(s) = lock(&self.sessions).get_mut(session) {
            s.variables.clear();
        }
    }
    pub fn end_session(&self, session: &str) {
        lock(&self.sessions).remove(session);
    }

    fn scope(&self, j: &Job) -> Result<Scope> {
        let v =
            Values { environment: j.environment()?, globals: &j.globals, data: j.data.clone(), scripts: self.script_variables(&j.session) };
        Ok(prepare::scope(&j.workspace, &j.request, j.parent.as_deref(), &v))
    }

    /// Builds the request and adds the OAuth token, if one is needed.
    pub async fn prepare(self: &Arc<Self>, j: &Job, cancel: &CancellationToken) -> Result<Prepared> {
        let (e, job) = (self.clone(), j.clone());
        let mut p = blocking(move || {
            let s = e.scope(&job)?;
            prepare::prepare(&job.workspace, &job.request, &s, &*e.store, Mode::Send, &|f| job.approvals.file(f))
        })
        .await??;
        if let Some((config, owner)) = p.oauth.take() {
            let key = token_key(j.workspace.id(), &owner, j.environment.as_deref().unwrap_or(""));
            // Parallel requests wait for one refresh instead of each using up the refresh token.
            let gate = lock(&self.tokens).entry(key.clone()).or_default().clone();
            let _held = gate.lock().await;
            let t = auth::token(&config, &key, &self.store, &j.transport, cancel).await?;
            p.headers.retain(|h| !h.0.eq_ignore_ascii_case("authorization"));
            p.headers.push(("Authorization".into(), format!("Bearer {}", t.access_token)));
            p.credential_header = Some("Authorization".into());
            p.secrets.push(zeroize::Zeroizing::new(t.access_token.clone()));
        }
        Ok(p)
    }

    /// The OAuth settings that apply to the job, and the key of the token.
    pub async fn oauth(self: &Arc<Self>, j: &Job) -> Result<(auth::OAuthConfig, String)> {
        let (e, job) = (self.clone(), j.clone());
        let p = blocking(move || {
            let s = e.scope(&job)?;
            // Only the authentication matters here, so the rest of the request may be unfinished.
            let bare = Request { id: job.request.id.clone(), url: "http://localhost".into(), ..Default::default() };
            let s = Scope { headers: vec![], ..s };
            prepare::prepare(&job.workspace, &bare, &s, &*e.store, Mode::Send, &|_| false)
        })
        .await??;
        let (c, owner) = p.oauth.ok_or_else(|| Error::auth("This request does not use OAuth 2.0"))?;
        Ok((c, token_key(j.workspace.id(), &owner, j.environment.as_deref().unwrap_or(""))))
    }

    pub async fn preview(self: &Arc<Self>, j: &Job) -> Result<Preview> {
        let (e, job) = (self.clone(), j.clone());
        blocking(move || {
            let s = e.scope(&job)?;
            let auth = crate::redact::auth_type(&s.auth).to_string();
            Ok(match prepare::prepare(&job.workspace, &job.request, &s, &*e.store, Mode::Mask, &|_| true) {
                Ok(p) => {
                    let sent = p.sent();
                    Preview {
                        method: p.method,
                        url: decode_placeholders(p.url.as_str()),
                        headers: p.headers,
                        body: sent.body,
                        used: p.used.into_values().collect(),
                        error: None,
                        auth,
                    }
                }
                Err(x) => {
                    // The URL cannot be parsed yet. The variables are still useful.
                    let mut r = Resolver::new(&s.layers, &*e.store, Mode::Mask);
                    let url = r.text(&job.request.url);
                    Preview {
                        method: job.request.method.clone(),
                        url,
                        headers: vec![],
                        body: String::new(),
                        used: r.used.into_values().collect(),
                        error: Some(x.message),
                        auth,
                    }
                }
            })
        })
        .await?
    }

    /// Scripts that would run for this job but were not approved on this computer: label and code.
    pub fn unapproved(&self, j: &Job) -> Result<Vec<(String, String)>> {
        let s = self.scope(j)?;
        Ok(s.before.into_iter().chain(s.after).filter(|(_, c)| !j.approvals.script(c)).collect())
    }

    pub async fn send(self: &Arc<Self>, j: &Job, cancel: &CancellationToken) -> Result<Outcome> {
        match j.request.kind {
            RequestKind::Http | RequestKind::Graphql => {}
            _ => return Err(Error::unsupported("This request opens a connection and has no single response")),
        }
        let mut job = j.clone();
        let (mut tests, mut logs, mut script_error) = (vec![], vec![], None);
        let scope = self.scope(j)?;
        if !j.skip_scripts {
            let open = self.unapproved(j)?;
            if let Some((label, _)) = open.first() {
                return Err(Error::new(
                    ErrorKind::Approval,
                    format!(
                        "{} was not approved on this computer yet",
                        if open.len() == 1 {
                            format!("The script of \"{label}\"")
                        } else {
                            format!("{} scripts have not run here before, and at least one", open.len())
                        }
                    ),
                )
                .hint("Read the script and allow it, or send the request without scripts."));
            }
            for (label, code) in &scope.before {
                let (o, e) = self.script(&job, code, None).await?;
                apply(&mut job.request, &o.request);
                tests.extend(results(o.tests, label));
                logs.extend(o.logs);
                if let Some(e) = e {
                    return Err(Error::validation(format!("The script before the request ({label}) failed: {e}")));
                }
            }
        }
        let p = self.prepare(&job, cancel).await?;
        let jar = self.jar(&j.session);
        let response = http::execute(&p, &j.transport, Some(&jar), cancel).await?;

        let facts = Facts::from(&response);
        if !j.skip_scripts {
            for (label, code) in &scope.after {
                let r = ScriptResponse {
                    status: facts.status,
                    time: facts.ms,
                    size: facts.size,
                    headers: facts.headers.clone(),
                    text: facts.text.clone(),
                };
                let (o, e) = self.script(&job, code, Some(r)).await?;
                tests.extend(results(o.tests, label));
                logs.extend(o.logs);
                if let Some(e) = e {
                    script_error.get_or_insert(format!("The script after the response ({label}) failed: {e}"));
                }
            }
        }
        // The scope is built again, so tests see variables that scripts have set.
        let (e, job, list) = (self.clone(), job, scope.tests);
        tests.extend(
            blocking(move || -> Result<Vec<TestResult>> {
                let s = e.scope(&job)?;
                let mut out = vec![];
                for (label, mut a) in list {
                    let mut r = Resolver::new(&s.layers, &*e.store, Mode::Send);
                    let shown = Resolver::new(&s.layers, &*e.store, Mode::Mask).text(&a.expected);
                    a.expected = r.text(&a.expected);
                    a.path = r.text(&a.path);
                    let mut t = match r.check() {
                        Ok(()) => assertions::check(&a, &label, &facts),
                        Err(x) => TestResult { name: assertions::title(&a), source: label, passed: false, message: x.message },
                    };
                    t.name = assertions::title(&Assertion { expected: shown, ..a });
                    t.message = crate::redact::values(&t.message, &r.secrets);
                    out.push(t);
                }
                Ok(out)
            })
            .await??,
        );
        for l in &mut logs {
            *l = crate::redact::values(l, &p.secrets);
        }
        Ok(Outcome { response, tests, logs, script_error, used: p.used.into_values().collect() })
    }

    async fn script(self: &Arc<Self>, j: &Job, code: &str, response: Option<ScriptResponse>) -> Result<(script::Output, Option<String>)> {
        let (e, job, code) = (self.clone(), j.clone(), code.to_string());
        let (o, error) = blocking(move || -> Result<_> {
            let s = e.scope(&job)?;
            let names: std::collections::BTreeSet<String> = s.layers.iter().flat_map(|l| l.values.keys().cloned()).collect();
            let (mut variables, mut secrets) = (HashMap::new(), vec![]);
            for n in names {
                let mut r = Resolver::new(&s.layers, &*e.store, Mode::Mask);
                let v = r.text(&format!("{{{{{n}}}}}"));
                if r.used.values().any(|u| u.secret) {
                    secrets.push(n);
                } else {
                    variables.insert(n, v);
                }
            }
            let input = script::Input { request: view(&job.request), response, variables, secrets };
            Ok(script::run(&code, &input, script::TIME_LIMIT))
        })
        .await??;
        let mut g = lock(&self.sessions);
        let vars = &mut g.entry(j.session.clone()).or_default().variables;
        for (n, v) in &o.set {
            match v {
                Some(v) => vars.insert(n.clone(), v.clone()),
                None => vars.remove(n),
            };
        }
        Ok((o, error))
    }

    /// Opens a WebSocket, an event stream, a gRPC call or a GraphQL subscription and stays until it ends.
    pub async fn stream(self: Arc<Self>, j: Job, out: Streamer, commands: mpsc::Receiver<Command>, cancel: CancellationToken) {
        if let Err(e) = self.open(j, &out, commands, cancel).await {
            let text = match &e.hint {
                Some(h) => format!("{e}. {h}"),
                None => e.message.clone(),
            };
            out.state(State::Failed, &text).await;
        }
    }

    async fn open(self: &Arc<Self>, j: Job, out: &Streamer, commands: mpsc::Receiver<Command>, cancel: CancellationToken) -> Result<()> {
        let o = &j.request.stream;
        let reconnects = o.reconnect.then(|| o.max_reconnects.unwrap_or(u32::MAX));
        match j.request.kind {
            RequestKind::Websocket => {
                let p = self.prepare(&j, &cancel).await?;
                websocket::run(
                    websocket::Target::new(&p, &j.transport, o.subprotocols.clone(), reconnects)?,
                    out.clone(),
                    commands,
                    cancel,
                )
                .await;
            }
            RequestKind::Sse => {
                let p = self.prepare(&j, &cancel).await?;
                let options =
                    sse::Options { reconnect: o.reconnect.then_some(o.max_reconnects), last_event_id: Some(o.last_event_id.clone()) };
                sse::run(p, j.transport.clone(), Some(self.jar(&j.session)), options, out.clone(), commands, cancel).await;
            }
            RequestKind::Graphql => {
                let mut job = j.clone();
                if !o.subscription_url.is_empty() {
                    job.request.url = o.subscription_url.clone();
                    job.request.params.clear();
                }
                let p = self.prepare(&job, &cancel).await?;
                let prepare::Payload::Bytes(b) = &p.payload else { return Err(Error::validation("Enter a GraphQL subscription")) };
                let body = serde_json::from_slice(b)?;
                graphql::subscribe(
                    websocket::Target::new(&p, &j.transport, vec![], None)?,
                    body,
                    o.legacy_graphql,
                    out.clone(),
                    commands,
                    cancel,
                )
                .await?;
            }
            RequestKind::Grpc => {
                let pool = self.grpc_pool(&j, &cancel).await?;
                let method = grpc::method(&pool, &j.request.grpc.method)?;
                let (e, job) = (self.clone(), j.clone());
                let text = blocking(move || -> Result<String> {
                    let s = e.scope(&job)?;
                    let mut r = Resolver::new(&s.layers, &*e.store, Mode::Send);
                    let t = r.text(&job.request.grpc.message);
                    r.check().map(|_| t)
                })
                .await??;
                // An empty editor starts a client stream without a first message.
                let first = (!(method.is_client_streaming() && text.trim().is_empty())).then_some(text);
                let p = self.prepare(&j, &cancel).await?;
                grpc::call(p, j.transport.clone(), method, first, out.clone(), commands, cancel).await;
            }
            RequestKind::Http => return Err(Error::unsupported("This request does not open a stream")),
        }
        Ok(())
    }

    pub async fn grpc_pool(self: &Arc<Self>, j: &Job, cancel: &CancellationToken) -> Result<prost_reflect::DescriptorPool> {
        let g = j.request.grpc.clone();
        if g.protos.is_empty() {
            let p = self.prepare(j, cancel).await?;
            return grpc::reflect(&p, &j.transport).await;
        }
        let w = j.workspace.clone();
        blocking(move || {
            let paths = |l: &[String]| l.iter().map(|p| w.resolve_file(p).map(|f| f.0)).collect::<Result<Vec<PathBuf>>>();
            grpc::from_files(&paths(&g.protos)?, &paths(&g.includes)?)
        })
        .await?
    }

    /// Asks a GraphQL server for its schema. Many production servers refuse.
    pub async fn introspect(self: &Arc<Self>, j: &Job, cancel: &CancellationToken) -> Result<serde_json::Value> {
        let mut job = j.clone();
        job.request.body = Body::Graphql { query: graphql::INTROSPECTION.into(), variables: String::new(), operation: String::new() };
        let p = self.prepare(&job, cancel).await?;
        let r = http::execute(&p, &j.transport, Some(&self.jar(&j.session)), cancel).await?;
        if r.body.file.is_some() {
            return Err(Error::unsupported("The schema is too large"));
        }
        let v: serde_json::Value = serde_json::from_slice(&r.body.memory).unwrap_or_default();
        if v["data"]["__schema"].is_object() {
            return Ok(v["data"].clone());
        }
        let why = v["errors"][0]["message"].as_str().map_or(format!("status {}", r.info.status), Into::into);
        Err(Error::unsupported(format!("The server does not share its schema ({why})"))
            .hint("Queries still work, without completion and validation."))
    }
}

/// Placeholders such as `<token>` and `{{name}}` are percent-encoded by the URL parser. People should see them plainly.
fn decode_placeholders(u: &str) -> String {
    u.replace("%7B%7B", "{{").replace("%7D%7D", "}}").replace("%3C", "<").replace("%3E", ">")
}

fn results(list: Vec<(String, bool, String)>, source: &str) -> impl Iterator<Item = TestResult> {
    list.into_iter().map(move |(name, passed, message)| TestResult { name, source: source.into(), passed, message })
}

fn body_text(b: &Body) -> Option<&String> {
    match b {
        Body::Json { text } | Body::Xml { text } | Body::Text { text } | Body::Html { text } | Body::Raw { text, .. } => Some(text),
        _ => None,
    }
}
fn view(r: &Request) -> ScriptRequest {
    ScriptRequest {
        method: r.method.clone(),
        url: r.url.clone(),
        headers: r.headers.iter().filter(|h| h.enabled).map(|h| (h.name.clone(), h.value.clone())).collect(),
        body: body_text(&r.body).cloned().unwrap_or_default(),
    }
}
fn apply(r: &mut Request, s: &ScriptRequest) {
    let before = view(r);
    r.method = s.method.clone();
    r.url = s.url.clone();
    if s.headers != before.headers {
        r.headers = s.headers.iter().map(|(n, v)| Pair::new(n, v)).collect();
    }
    if s.body != before.body {
        match &mut r.body {
            Body::Json { text } | Body::Xml { text } | Body::Text { text } | Body::Html { text } | Body::Raw { text, .. } => {
                *text = s.body.clone()
            }
            b => *b = Body::Raw { text: s.body.clone(), content_type: "application/json".into() },
        }
    }
}

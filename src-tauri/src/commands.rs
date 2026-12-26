//! What the interface may ask for. Every command checks its input. File dialogs are opened here, so
//! the interface never names a path that the user did not choose.

use crate::{
    app::{App, Draft, Sent, Snapshot, blocking, lock},
    db::{Check, Entry, Known, Monitor, RunSummary},
    settings::{PROXY_SECRET, Settings},
};
use bakuapi_core::{
    Error, Result, auth, codegen,
    engine::Preview,
    grpc,
    http::{self, Cookie},
    import::{self, ImportNode, Level, Note},
    mock,
    model::*,
    openapi, prepare, redact, report, runner, script,
    secrets::GLOBAL,
    stream::Command,
    vars::{self, Mode},
    workspace::{self, Workspace, extract_variables},
};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tauri::{AppHandle, Runtime, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

type S<'a> = State<'a, Arc<App>>;

/// Runs file and database work away from the interface thread.
async fn work<T: Send + 'static>(app: &S<'_>, f: impl FnOnce(&App) -> Result<T> + Send + 'static) -> Result<T> {
    let app = app.inner().clone();
    blocking(move || f(&app)).await
}
fn text_id(s: &str) -> Result<()> {
    if s.is_empty() || s.len() > 100 { Err(Error::validation("Invalid id")) } else { Ok(()) }
}

// ---- Dialogs

async fn choose<R: Runtime>(
    h: &AppHandle<R>,
    f: impl FnOnce(tauri_plugin_dialog::FileDialogBuilder<R>, tokio::sync::oneshot::Sender<Option<PathBuf>>),
) -> Option<PathBuf> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    f(h.dialog().file(), tx);
    rx.await.ok().flatten()
}
fn path_of(p: Option<tauri_plugin_dialog::FilePath>) -> Option<PathBuf> {
    p.and_then(|p| p.into_path().ok())
}
async fn save_as<R: Runtime>(h: &AppHandle<R>, name: &str) -> Option<PathBuf> {
    let name: String = name.chars().map(|c| if c.is_alphanumeric() || "-_. ".contains(c) { c } else { '-' }).take(100).collect();
    choose(h, |d, tx| d.set_file_name(name).save_file(move |p| drop(tx.send(path_of(p))))).await
}
async fn save_text<R: Runtime>(h: &AppHandle<R>, name: &str, text: String) -> Result<Option<String>> {
    let Some(p) = save_as(h, name).await else { return Ok(None) };
    blocking(move || workspace::write_atomic(&p, text.as_bytes()).map(|_| Some(p.to_string_lossy().into_owned()))).await
}

#[tauri::command]
pub async fn pick_folder<R: Runtime>(h: AppHandle<R>) -> Result<Option<String>> {
    Ok(choose(&h, |d, tx| d.pick_folder(move |p| drop(tx.send(path_of(p))))).await.map(|p| p.to_string_lossy().into_owned()))
}
/// Choosing a file in the dialog also allows requests to upload it.
#[tauri::command]
pub async fn pick_file<R: Runtime>(h: AppHandle<R>, app: S<'_>, workspace: String) -> Result<Option<String>> {
    let Some(p) = choose(&h, |d, tx| d.pick_file(move |p| drop(tx.send(path_of(p))))).await else { return Ok(None) };
    work(&app, move |a| approve_file(a, &workspace, &p).map(Some)).await
}
fn approve_file(a: &App, ws: &str, p: &Path) -> Result<String> {
    let full = p.canonicalize()?;
    let w = a.workspace(ws)?;
    // Files inside the workspace get a relative path, which also works on other computers.
    if let Ok(rel) = full.strip_prefix(&w.root) {
        return Ok(rel.to_string_lossy().replace('\\', "/"));
    }
    a.db.approve("file", &full.to_string_lossy())?;
    Ok(full.to_string_lossy().into_owned())
}

// ---- Application

#[derive(Serialize)]
pub struct Info {
    version: &'static str,
    os: &'static str,
    data_dir: String,
    settings: Settings,
    layout: Value,
    workspaces: Vec<Known>,
    dynamic: Vec<(&'static str, &'static str)>,
    languages: Value,
}
#[tauri::command]
pub async fn app_state(app: S<'_>) -> Result<Info> {
    work(&app, |a| {
        Ok(Info {
            version: bakuapi_core::VERSION,
            os: std::env::consts::OS,
            data_dir: a.data_dir.to_string_lossy().into_owned(),
            settings: a.settings(),
            layout: a.db.get("layout")?,
            workspaces: a.db.workspaces()?,
            dynamic: vars::DYNAMIC.to_vec(),
            languages: codegen::targets(),
        })
    })
    .await
}
#[tauri::command]
pub async fn settings_save(app: S<'_>, settings: Settings, proxy_password: Option<String>) -> Result<()> {
    work(&app, move |a| {
        a.save_settings(settings)?;
        match proxy_password.as_deref() {
            None => Ok(()),
            Some("") => a.store.delete(PROXY_SECRET),
            Some(p) => a.store.set(PROXY_SECRET, p),
        }
    })
    .await
}
/// Open tabs, panel sizes and similar. The interface decides about the content.
#[tauri::command]
pub async fn layout_save(app: S<'_>, mut layout: Value) -> Result<()> {
    clean_layout(&mut layout);
    if layout.to_string().len() > 8 * 1024 * 1024 {
        return Err(Error::validation("The layout is too large to be saved"));
    }
    work(&app, move |a| a.db.set("layout", &layout)).await
}
/// Unsaved tabs may hold typed credentials. They belong in the credential store and not in the database,
/// so they are gone after a restart.
pub fn clean_layout(layout: &mut Value) {
    let Some(open) = layout["open"].as_object_mut() else { return };
    for tab in open.values_mut().filter_map(|w| w["tabs"].as_array_mut()).flatten() {
        let kind = tab["type"].as_str().unwrap_or("").to_string();
        let Some(draft) = tab.get_mut("draft") else { continue };
        if kind != "request" && kind != "folder" {
            clean_variables(draft);
            continue;
        }
        draft["node"] = json!(kind);
        let clean = serde_json::from_value::<Item>(draft.take()).ok().map(|mut i| {
            // The marker for a stored credential is no credential, and losing it would remove the real one.
            let stored: Vec<bool> = i.auth_mut().secrets_mut().iter().map(|f| matches!(f.1, SecretField::Stored { .. })).collect();
            redact::item(&mut i);
            for ((_, f), _) in i.auth_mut().secrets_mut().into_iter().zip(stored).filter(|x| x.1) {
                *f = SecretField::Stored { stored: true };
            }
            serde_json::to_value(i).unwrap_or_default()
        });
        *draft = clean.unwrap_or_default();
    }
}
fn clean_variables(v: &mut Value) {
    match v {
        Value::Object(o) => {
            if o.get("secret") == Some(&json!(true)) {
                o.insert("value".into(), json!(""));
            }
            o.values_mut().for_each(clean_variables);
        }
        Value::Array(a) => a.iter_mut().for_each(clean_variables),
        _ => {}
    }
}
#[tauri::command]
pub async fn globals_get(app: S<'_>) -> Result<Vec<Variable>> {
    work(&app, |a| a.db.globals()).await
}
#[tauri::command]
pub async fn globals_save(app: S<'_>, mut variables: Vec<Variable>) -> Result<()> {
    work(&app, move |a| {
        let key = |n: &str| bakuapi_core::secrets::variable_key(GLOBAL, GLOBAL, n);
        for old in a.db.globals()?.iter().filter(|v| v.secret && !variables.iter().any(|n| n.secret && n.name == v.name)) {
            a.store.delete(&key(&old.name))?;
        }
        extract_variables(GLOBAL, GLOBAL, &mut variables, &*a.store)?;
        a.db.set("globals", &variables)
    })
    .await
}

// ---- Workspaces

#[tauri::command]
pub async fn workspace_create(app: S<'_>, name: String, folder: Option<String>) -> Result<Snapshot> {
    work(&app, move |a| {
        let root = match folder {
            Some(f) => PathBuf::from(f),
            None => {
                let base = a.data_dir.join("workspaces");
                let slug = workspace::slug(&name);
                (1..)
                    .map(|n| base.join(if n == 1 { slug.clone() } else { format!("{slug}-{n}") }))
                    .find(|p| !p.exists())
                    .expect("an unused name")
            }
        };
        let w = Workspace::create(&root, &name)?;
        a.open(&w.root)
    })
    .await
}
#[tauri::command]
pub async fn workspace_open(app: S<'_>, folder: String) -> Result<Snapshot> {
    work(&app, move |a| a.open(Path::new(&folder))).await
}
/// Loads a known workspace, or reads its files again.
#[tauri::command]
pub async fn workspace_load(app: S<'_>, id: String) -> Result<Snapshot> {
    work(&app, move |a| {
        let w = a.workspace(&id)?;
        a.db.remember(&id, &w.root.to_string_lossy(), &w.manifest.item.name)?;
        a.reload(&id)
    })
    .await
}
#[tauri::command]
pub async fn workspaces_list(app: S<'_>) -> Result<Vec<Known>> {
    work(&app, |a| a.db.workspaces()).await
}
#[tauri::command]
pub async fn workspace_save(app: S<'_>, id: String, manifest: Manifest, revision: Option<String>) -> Result<Snapshot> {
    work(&app, move |a| {
        a.change(&id, |w| w.save_manifest(manifest, revision.as_deref(), &*a.store))?;
        let w = a.workspace(&id)?;
        a.db.remember(&id, &w.root.to_string_lossy(), &w.manifest.item.name)?;
        a.snapshot(&id)
    })
    .await
}
/// Without `delete` the files stay and the workspace only leaves the list.
#[tauri::command]
pub async fn workspace_remove(app: S<'_>, id: String, delete: bool) -> Result<()> {
    if delete && let Ok(w) = app.workspace(&id) {
        for m in &w.mocks {
            app.mock_stop(&m.item.id).await;
        }
    }
    work(&app, move |a| {
        if delete {
            let w = a.workspace(&id)?;
            let keys = w.secret_keys();
            Workspace::clone(&w).delete_all()?;
            for (k, _) in keys {
                a.store.delete(&k)?;
            }
        }
        a.close(&id);
        a.db.forget(&id, delete)
    })
    .await
}
/// Credentials that files mention but this computer does not have
#[tauri::command]
pub async fn secrets_missing(app: S<'_>, id: String) -> Result<Vec<String>> {
    work(&app, move |a| {
        let mut out = vec![];
        for (k, label) in a.workspace(&id)?.secret_keys() {
            if a.secret(&k)?.is_none() {
                out.push(label);
            }
        }
        Ok(out)
    })
    .await
}

// ---- Items

#[derive(Serialize)]
pub struct Changed {
    id: String,
    workspace: Snapshot,
}
async fn changed(app: &S<'_>, ws: String, f: impl FnOnce(&App) -> Result<String> + Send + 'static) -> Result<Changed> {
    work(app, move |a| {
        let id = f(a)?;
        Ok(Changed { id, workspace: a.snapshot(&ws)? })
    })
    .await
}
#[tauri::command]
pub async fn item_add(app: S<'_>, workspace: String, parent: Option<String>, item: Item) -> Result<Changed> {
    let ws = workspace.clone();
    changed(&app, ws, move |a| a.change(&workspace, |w| w.add(parent.as_deref(), item, &*a.store))).await
}
#[tauri::command]
pub async fn item_save(app: S<'_>, workspace: String, item: Item, revision: Option<String>) -> Result<Changed> {
    let ws = workspace.clone();
    changed(&app, ws, move |a| {
        let id = item.id().to_string();
        a.save_item(&workspace, item, revision.as_deref())?;
        Ok(id)
    })
    .await
}
#[tauri::command]
pub async fn item_move(app: S<'_>, workspace: String, id: String, parent: Option<String>, before: Option<String>) -> Result<Changed> {
    let ws = workspace.clone();
    changed(&app, ws, move |a| a.change(&workspace, |w| w.move_to(&id, parent.as_deref(), before.as_deref()).map(|_| id))).await
}
#[tauri::command]
pub async fn item_duplicate(app: S<'_>, workspace: String, id: String) -> Result<Changed> {
    let ws = workspace.clone();
    changed(&app, ws, move |a| a.change(&workspace, |w| w.duplicate(&id, &*a.store))).await
}
#[tauri::command]
pub async fn item_delete(app: S<'_>, workspace: String, id: String) -> Result<Changed> {
    let ws = workspace.clone();
    changed(&app, ws, move |a| a.change(&workspace, |w| w.delete(&id).map(|_| id))).await
}
#[tauri::command]
pub async fn favorite_set(app: S<'_>, workspace: String, id: String, on: bool) -> Result<()> {
    work(&app, move |a| a.db.set_favorite(&workspace, &id, on)).await
}
#[tauri::command]
pub async fn environment_save(app: S<'_>, workspace: String, environment: Environment, revision: Option<String>) -> Result<Changed> {
    let ws = workspace.clone();
    changed(&app, ws, move |a| a.change(&workspace, |w| w.save_environment(environment, revision.as_deref(), &*a.store))).await
}
#[tauri::command]
pub async fn environment_delete(app: S<'_>, workspace: String, id: String) -> Result<Changed> {
    let ws = workspace.clone();
    changed(&app, ws, move |a| a.change(&workspace, |w| w.delete_doc::<Environment>(&id).map(|_| id))).await
}

// ---- Sending

#[tauri::command]
pub async fn send(app: S<'_>, id: String, draft: Draft) -> Result<Sent> {
    text_id(&id)?;
    app.send(&id, draft).await
}
/// Ends a request, run, schema query or sign-in that was started with this id.
#[tauri::command]
pub fn cancel(app: S<'_>, id: String) {
    app.cancel(&id)
}
#[tauri::command]
pub async fn preview(app: S<'_>, draft: Draft) -> Result<Preview> {
    let j = app.job(draft).await?;
    app.engine.preview(&j).await
}
#[tauri::command]
pub async fn scripts_pending(app: S<'_>, draft: Draft) -> Result<Vec<(String, String)>> {
    let j = app.job(draft).await?;
    app.engine.unapproved(&j)
}
#[tauri::command]
pub async fn scripts_approve(app: S<'_>, codes: Vec<String>) -> Result<()> {
    work(&app, move |a| codes.iter().try_for_each(|c| a.db.approve("script", &script::hash(c)))).await
}

#[derive(Serialize)]
pub struct BodyText {
    text: String,
    truncated: bool,
}
#[tauri::command]
pub async fn body_text(app: S<'_>, id: String, limit: usize) -> Result<BodyText> {
    let r = app.response(&id)?;
    let end = r.body.memory.len().min(limit.clamp(1, 50_000_000));
    Ok(BodyText { text: http::decode(&r.body.memory[..end], &r.content_type), truncated: r.body.size > end as u64 })
}
#[tauri::command]
pub async fn body_base64(app: S<'_>, id: String) -> Result<String> {
    let r = app.response(&id)?;
    if r.body.file.is_some() || r.body.size > 20_000_000 {
        return Err(Error::unsupported("The file is too large for a preview. Save it instead."));
    }
    Ok(BASE64_STANDARD.encode(&r.body.memory))
}
#[tauri::command]
pub async fn body_save<R: Runtime>(h: AppHandle<R>, app: S<'_>, id: String, name: String) -> Result<Option<String>> {
    let r = app.response(&id)?;
    let Some(p) = save_as(&h, &name).await else { return Ok(None) };
    blocking(move || r.body.save(&p).map(|_| Some(p.to_string_lossy().into_owned()))).await
}

#[tauri::command]
pub async fn stream_open(app: S<'_>, id: String, draft: Draft) -> Result<()> {
    text_id(&id)?;
    app.stream(id, draft).await
}
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Message {
    Text {
        text: String,
    },
    /// Base64
    Binary {
        data: String,
    },
    Finish,
}
#[tauri::command]
pub async fn stream_send(app: S<'_>, id: String, message: Message, draft: Option<Draft>) -> Result<()> {
    let c = match message {
        // Variables work in messages as well.
        Message::Text { text } => match draft {
            Some(d) if text.contains("{{") => {
                let mut j = app.job(d).await?;
                j.request = Request {
                    id: j.request.id.clone(),
                    variables: j.request.variables.clone(),
                    kind: RequestKind::Http,
                    method: "POST".into(),
                    url: "http://localhost".into(),
                    body: Body::Text { text },
                    auth: Auth::None,
                    ..Default::default()
                };
                let p = app.engine.prepare(&j, &app.shutdown).await?;
                let prepare::Payload::Bytes(b) = p.payload else { return Err(Error::internal("Unexpected payload")) };
                Command::Text(String::from_utf8_lossy(&b).into_owned())
            }
            _ => Command::Text(text),
        },
        Message::Binary { data } => {
            Command::Binary(BASE64_STANDARD.decode(data.trim()).map_err(|_| Error::validation("Binary messages are entered as Base64"))?)
        }
        Message::Finish => Command::Finish,
    };
    app.stream_send(&id, c).await
}
#[tauri::command]
pub async fn stream_close(app: S<'_>, id: String) -> Result<()> {
    app.stream_close(&id);
    Ok(())
}
#[tauri::command]
pub async fn graphql_schema(app: S<'_>, id: String, draft: Draft) -> Result<Value> {
    let running = app.begin(&id)?;
    let j = app.job(draft).await?;
    app.engine.introspect(&j, &running.token).await
}
#[tauri::command]
pub async fn grpc_describe(app: S<'_>, id: String, draft: Draft) -> Result<Vec<grpc::Service>> {
    let running = app.begin(&id)?;
    let j = app.job(draft).await?;
    Ok(grpc::describe(&app.engine.grpc_pool(&j, &running.token).await?))
}

// ---- OAuth

#[tauri::command]
pub async fn oauth_authorize<R: Runtime>(h: AppHandle<R>, app: S<'_>, id: String, draft: Draft) -> Result<auth::TokenStatus> {
    let running = app.begin(&id)?;
    let j = app.job(draft).await?;
    let (c, key) = app.engine.oauth(&j).await?;
    let browse =
        |u: &str| h.opener().open_url(u, None::<&str>).map_err(|e| Error::internal(format!("The browser could not be opened: {e}")));
    auth::authorize(&c, &key, &app.store, &j.transport, browse, &running.token).await?;
    work(&app, move |a| auth::status(&*a.store, &key)).await
}
#[tauri::command]
pub async fn oauth_status(app: S<'_>, draft: Draft, clear: bool) -> Result<auth::TokenStatus> {
    let j = app.job(draft).await?;
    let (_, key) = app.engine.oauth(&j).await?;
    work(&app, move |a| {
        if clear {
            a.store.delete(&key)?;
        }
        auth::status(&*a.store, &key)
    })
    .await
}

// ---- Session: cookies and script variables

fn session(ws: &str, env: Option<&str>) -> String {
    format!("{ws}/{}", env.unwrap_or(""))
}
#[tauri::command]
pub fn session_get(app: S<'_>, workspace: String, environment: Option<String>) -> Value {
    let s = session(&workspace, environment.as_deref());
    json!({ "cookies": app.engine.jar(&s).list(), "variables": app.engine.script_variables(&s) })
}
#[tauri::command]
pub fn session_clear(
    app: S<'_>,
    workspace: String,
    environment: Option<String>,
    cookie: Option<(String, String, String)>,
    variables: bool,
) -> Vec<Cookie> {
    let s = session(&workspace, environment.as_deref());
    let jar = app.engine.jar(&s);
    match (cookie, variables) {
        (Some((domain, path, name)), _) => jar.remove(&domain, &path, &name),
        (None, true) => app.engine.clear_script_variables(&s),
        (None, false) => jar.clear(),
    }
    jar.list()
}

// ---- History

#[tauri::command]
pub async fn history_list(app: S<'_>, workspace: String, search: String, before: Option<i64>) -> Result<Vec<Entry>> {
    work(&app, move |a| a.db.history(&workspace, &search, before)).await
}
#[tauri::command]
pub async fn history_request(app: S<'_>, id: i64) -> Result<Value> {
    work(&app, move |a| a.db.history_request(id)).await
}
#[tauri::command]
pub async fn history_delete(app: S<'_>, workspace: String, id: Option<i64>) -> Result<()> {
    work(&app, move |a| a.db.delete_history(&workspace, id)).await
}

// ---- Runs

#[derive(Serialize)]
pub struct Target {
    id: String,
    label: String,
    method: String,
    /// With its variables filled in and credentials hidden
    url: String,
    runnable: bool,
    problem: Option<String>,
}
/// What a run would do, before it does anything
#[tauri::command]
pub async fn run_preview(app: S<'_>, workspace: String, root: String, environment: Option<String>) -> Result<Vec<Target>> {
    let w = app.workspace(&workspace)?;
    let mut out = vec![];
    for id in w.requests_below(&root).into_iter().take(2000) {
        let request = w.request(&id)?.clone();
        let kind = request.kind;
        let runnable = matches!(kind, RequestKind::Http | RequestKind::Graphql);
        let parent = w.node(&id)?.parent.clone();
        let j =
            app.job(Draft { workspace: workspace.clone(), request, parent, environment: environment.clone(), skip_scripts: false }).await?;
        let p = app.engine.preview(&j).await?;
        let missing = p.used.iter().find_map(|u| u.error.as_ref().map(|e| format!("{{{{{}}}}} {e}", u.name)));
        let blocked = (!app.engine.unapproved(&j)?.is_empty()).then(|| "Has a script that is not approved yet".to_string());
        let method = match kind {
            RequestKind::Websocket => "WS".into(),
            RequestKind::Sse => "SSE".into(),
            RequestKind::Grpc => "gRPC".into(),
            _ => p.method,
        };
        out.push(Target { label: w.label(&id), method, url: p.url, runnable, problem: missing.or(p.error).or(blocked), id });
    }
    Ok(out)
}
#[tauri::command]
pub async fn data_file<R: Runtime>(h: AppHandle<R>) -> Result<Option<Value>> {
    let Some(p) = choose(&h, |d, tx| d.add_filter("CSV or JSON", &["csv", "json"]).pick_file(move |p| drop(tx.send(path_of(p))))).await
    else {
        return Ok(None);
    };
    blocking(move || {
        if std::fs::metadata(&p)?.len() > 20_000_000 {
            return Err(Error::validation("The data file is larger than 20 MB"));
        }
        let rows = runner::parse_data(&std::fs::read_to_string(&p)?)?;
        Ok(Some(json!({ "name": p.file_name().map(|n| n.to_string_lossy()), "rows": rows })))
    })
    .await
}
#[tauri::command]
pub async fn run_start(
    app: S<'_>,
    id: String,
    workspace: String,
    root: String,
    environment: Option<String>,
    plan: runner::Plan,
) -> Result<i64> {
    text_id(&id)?;
    let name = app.workspace(&workspace)?.label(&root);
    app.run(&id, Draft { workspace, request: Request::default(), parent: None, environment, skip_scripts: plan.skip_scripts }, plan, &name)
        .await
}
#[tauri::command]
pub async fn runs_list(app: S<'_>, workspace: String) -> Result<Vec<RunSummary>> {
    work(&app, move |a| a.db.runs(&workspace)).await
}
#[tauri::command]
pub async fn run_get(app: S<'_>, id: i64) -> Result<runner::Report> {
    work(&app, move |a| a.db.run(id)).await
}
#[tauri::command]
pub async fn run_export<R: Runtime>(h: AppHandle<R>, app: S<'_>, id: i64, junit: bool) -> Result<Option<String>> {
    let r = work(&app, move |a| a.db.run(id)).await?;
    if junit {
        save_text(&h, "report.xml", report::junit(&r)).await
    } else {
        save_text(&h, "report.json", serde_json::to_string_pretty(&r)?).await
    }
}

// ---- Mock servers

#[tauri::command]
pub async fn mock_save(app: S<'_>, workspace: String, mock: Mock, revision: Option<String>) -> Result<Changed> {
    mock::validate(&mock)?;
    let ws = workspace.clone();
    changed(&app, ws, move |a| a.change(&workspace, |w| w.save_doc(mock, revision.as_deref()))).await
}
#[tauri::command]
pub async fn mock_delete(app: S<'_>, workspace: String, id: String) -> Result<Changed> {
    app.mock_stop(&id).await;
    let ws = workspace.clone();
    changed(&app, ws, move |a| a.change(&workspace, |w| w.delete_doc::<Mock>(&id).map(|_| id))).await
}
/// Routes made from the saved examples below a folder
#[tauri::command]
pub async fn mock_routes(app: S<'_>, workspace: String, root: String) -> Result<Vec<Route>> {
    let w = app.workspace(&workspace)?;
    let list = w.requests_below(&root).iter().map(|i| w.request(i)).collect::<Result<Vec<_>>>()?;
    Ok(mock::from_requests(&list.into_iter().filter(|r| r.kind == RequestKind::Http).collect::<Vec<_>>()))
}
#[tauri::command]
pub async fn mock_start(app: S<'_>, workspace: String, id: String, lan_confirmed: bool) -> Result<String> {
    app.mock_start(&workspace, &id, lan_confirmed).await
}
#[tauri::command]
pub async fn mock_stop(app: S<'_>, id: String) -> Result<()> {
    app.mock_stop(&id).await;
    Ok(())
}
#[tauri::command]
pub async fn mocks_running(app: S<'_>) -> Result<Vec<(String, String)>> {
    Ok(app.mocks.lock().await.iter().filter(|m| m.1.is_running()).map(|(k, m)| (k.clone(), m.address.to_string())).collect())
}

// ---- Import and export

#[derive(Serialize)]
pub struct Found {
    id: String,
    format: String,
    collections: Vec<String>,
    requests: usize,
    scripts: usize,
    environments: Vec<String>,
    mocks: usize,
    variables: usize,
    has_spec: bool,
    notes: Vec<Note>,
}
/// Reads text or a chosen file and reports what is in it. Nothing is written yet.
#[tauri::command]
pub async fn import_read<R: Runtime>(h: AppHandle<R>, app: S<'_>, text: Option<String>) -> Result<Option<Found>> {
    let text = match text {
        Some(t) => t,
        None => {
            let Some(p) = choose(&h, |d, tx| d.pick_file(move |p| drop(tx.send(path_of(p))))).await else { return Ok(None) };
            blocking(move || {
                if std::fs::metadata(&p)?.len() > import::MAX_INPUT as u64 {
                    return Err(Error::validation("The file is larger than 64 MB"));
                }
                String::from_utf8(std::fs::read(&p)?).map_err(|_| Error::validation("The file is not text"))
            })
            .await?
        }
    };
    work(&app, move |a| {
        let i = import::detect(&text)?;
        let id = bakuapi_core::new_id();
        let found = Found {
            id: id.clone(),
            format: i.format.clone(),
            collections: i.collections.iter().map(|c| c.folder.name.clone()).collect(),
            requests: i.requests(),
            scripts: i.scripts(),
            environments: i.environments.iter().map(|e| e.name.clone()).collect(),
            mocks: i.mocks.len(),
            variables: i.variables.len(),
            has_spec: i.spec.is_some(),
            notes: i.notes.clone(),
        };
        let mut all = lock(&a.imports);
        // Only the latest import can be confirmed.
        all.clear();
        all.insert(id, i);
        Ok(Some(found))
    })
    .await
}
#[tauri::command]
pub async fn import_apply(app: S<'_>, workspace: String, id: String, keep_spec: bool) -> Result<Changed> {
    let ws = workspace.clone();
    changed(&app, ws, move |a| {
        let i = lock(&a.imports).remove(&id).ok_or_else(|| Error::not_found("Read the file again"))?;
        a.change(&workspace, |w| {
            let mut first = String::new();
            for c in i.collections {
                let id = w.import(None, ImportNode::Folder(c), &*a.store)?;
                if first.is_empty() {
                    first = id;
                }
            }
            for e in i.environments {
                w.save_environment(e, None, &*a.store)?;
            }
            for m in i.mocks {
                w.save_doc(m, None)?;
            }
            if !i.variables.is_empty() {
                let mut m = w.manifest.item.clone();
                let new: Vec<_> = i.variables.into_iter().filter(|v| !m.variables.iter().any(|o| o.name == v.name)).collect();
                m.variables.extend(new);
                w.save_manifest(m, None, &*a.store)?;
            }
            if let Some((name, text)) = i.spec.filter(|_| keep_spec) {
                w.add_spec(&name, &text)?;
            }
            Ok(first)
        })
    })
    .await
}
/// A cURL command as a request that can be opened without saving it
#[tauri::command]
pub fn curl_parse(text: String) -> Result<Value> {
    let (r, notes) = import::curl(&text)?;
    Ok(json!({ "request": r, "notes": notes.into_iter().filter(|n| n.level == Level::Unsupported).collect::<Vec<_>>() }))
}
/// Returns the path and how many literal credentials were left out.
#[tauri::command]
pub async fn export_bundle<R: Runtime>(
    h: AppHandle<R>,
    app: S<'_>,
    workspace: String,
    item: Option<String>,
) -> Result<Option<(String, usize)>> {
    let w = app.workspace(&workspace)?;
    let (b, removed) = import::export_bundle(&w, item.as_deref())?;
    let name = item.map_or_else(|| w.manifest.item.name.clone(), |i| w.label(&i));
    let p = save_text(&h, &format!("{}.bakuapi.json", workspace::slug(&name)), serde_json::to_string_pretty(&b)?).await?;
    Ok(p.map(|p| (p, removed)))
}
#[tauri::command]
pub async fn export_openapi<R: Runtime>(h: AppHandle<R>, app: S<'_>, workspace: String, item: String) -> Result<Option<String>> {
    let w = app.workspace(&workspace)?;
    let doc = openapi::export(&w, &item)?;
    save_text(&h, &format!("{}.openapi.json", workspace::slug(&w.label(&item))), serde_json::to_string_pretty(&doc)?).await
}
#[tauri::command]
pub async fn codegen_make(app: S<'_>, draft: Draft, target: String, real: bool) -> Result<codegen::Snippet> {
    let j = app.job(draft).await?;
    let p = if real {
        app.engine.prepare(&j, &app.shutdown).await?
    } else {
        let app = app.inner().clone();
        blocking(move || {
            let globals = j.globals.clone();
            let env = j.environment.as_deref().map(|e| j.workspace.environment(e)).transpose()?;
            let v = prepare::Values {
                environment: env,
                globals: &globals,
                scripts: app.engine.script_variables(&j.session),
                ..Default::default()
            };
            let s = prepare::scope(&j.workspace, &j.request, j.parent.as_deref(), &v);
            prepare::prepare(&j.workspace, &j.request, &s, &*app.store, Mode::Mask, &|_| true)
        })
        .await?
    };
    let url = p.url.as_str().replace("%7B%7B", "{{").replace("%7D%7D", "}}").replace("%3C", "<").replace("%3E", ">");
    codegen::generate(&target, &p, &url).ok_or_else(|| Error::validation("Unknown language"))
}

/// Saves what the interface shows, such as messages of a connection, where the user chooses.
#[tauri::command]
pub async fn text_save<R: Runtime>(h: AppHandle<R>, name: String, text: String) -> Result<Option<String>> {
    save_text(&h, &name, text).await
}

// ---- API documentation

#[tauri::command]
pub async fn spec_read(app: S<'_>, workspace: String, name: String) -> Result<openapi::Overview> {
    work(&app, move |a| Ok(openapi::overview(&openapi::parse(&a.workspace(&workspace)?.read_spec(&name)?)?))).await
}
/// Documentation of saved requests, marked as observed
#[tauri::command]
pub async fn spec_from_collection(app: S<'_>, workspace: String, item: String) -> Result<openapi::Overview> {
    work(&app, move |a| Ok(openapi::overview(&openapi::export(&*a.workspace(&workspace)?, &item)?))).await
}
#[tauri::command]
pub async fn spec_delete(app: S<'_>, workspace: String, name: String) -> Result<Snapshot> {
    work(&app, move |a| {
        a.change(&workspace, |w| w.delete_spec(&name))?;
        a.snapshot(&workspace)
    })
    .await
}
/// Creates a collection from a specification that is already in the workspace.
#[tauri::command]
pub async fn spec_generate(app: S<'_>, workspace: String, name: String) -> Result<Changed> {
    let ws = workspace.clone();
    changed(&app, ws, move |a| {
        let i = import::detect(&a.workspace(&workspace)?.read_spec(&name)?)?;
        let c = i.collections.into_iter().next().ok_or_else(|| Error::validation("The specification describes no requests"))?;
        a.change(&workspace, |w| w.import(None, ImportNode::Folder(c), &*a.store))
    })
    .await
}

// ---- Monitors

#[tauri::command]
pub async fn monitors_list(app: S<'_>, workspace: String) -> Result<Vec<(Monitor, Vec<Check>)>> {
    work(&app, move |a| {
        a.db.monitors()?.into_iter().filter(|m| m.workspace == workspace).map(|m| a.db.checks(&m.id, 200).map(|c| (m, c))).collect()
    })
    .await
}
#[tauri::command]
pub async fn monitor_save(app: S<'_>, mut monitor: Monitor) -> Result<()> {
    work(&app, move |a| {
        if !(10..=86_400).contains(&monitor.seconds) {
            return Err(Error::validation("The interval must be from 10 seconds to 24 hours"));
        }
        let kind = a.workspace(&monitor.workspace)?.request(&monitor.item)?.kind;
        if !matches!(kind, RequestKind::Http | RequestKind::Graphql) {
            return Err(Error::validation("Only HTTP and GraphQL requests can be monitored"));
        }
        if monitor.id.is_empty() {
            monitor.id = bakuapi_core::new_id();
        }
        a.db.save_monitor(&monitor)
    })
    .await
}
#[tauri::command]
pub async fn monitor_delete(app: S<'_>, id: String) -> Result<()> {
    work(&app, move |a| a.db.delete_monitor(&id)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsaved_tabs_are_stored_without_credentials() {
        let mut l = json!({ "open": { "w": { "tabs": [
            { "type": "request", "draft": { "name": "a", "url": "https://h/?token=AAA1", "auth": { "type": "bearer", "token": "AAA2" } } },
            { "type": "request", "draft": { "name": "b", "auth": { "type": "basic", "username": "me", "password": { "stored": true } } } },
            { "type": "environment", "draft": { "variables": [{ "name": "k", "value": "AAA3", "secret": true }, { "name": "v", "value": "kept" }] } },
            { "type": "settings", "item": "" }
        ] } } });
        clean_layout(&mut l);
        let text = l.to_string();
        assert!(!text.contains("AAA") && text.contains("kept"), "{text}");
        assert_eq!(l["open"]["w"]["tabs"][1]["draft"]["auth"]["password"], json!({ "stored": true }));
    }

    #[test]
    fn every_command_is_registered_and_allowed() {
        let list: &[&str] = include!("command_list.rs");
        let source = include_str!("commands.rs");
        let defined: Vec<&str> = source
            .split("#[tauri::command]\n")
            .skip(1)
            .map(|s| s.split("fn ").nth(1).unwrap().split(['(', '<']).next().unwrap())
            .filter(|n| !n.contains('"'))
            .collect();
        for c in &defined {
            assert!(list.contains(c), "{c} is missing in command_list.rs");
            assert!(include_str!("lib.rs").contains(&format!("commands::{c},")), "{c} is not registered");
            let permission = format!("\"allow-{}\"", c.replace('_', "-"));
            assert!(include_str!("../capabilities/main.json").contains(&permission), "{permission} is missing");
        }
        assert_eq!(list.len(), defined.len());
    }
}

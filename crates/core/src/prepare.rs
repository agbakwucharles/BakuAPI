//! Turns a saved request into the exact bytes to send: inheritance, variables, encoding, authentication.

use crate::{
    error::{Error, ErrorKind, Result},
    model::*,
    redact,
    secrets::{Secret, SecretStore, auth_key},
    vars::{Layer, Mode, Resolver, Used},
    workspace::Workspace,
};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use bytes::Bytes;
use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::LazyLock,
};
use url::Url;
use zeroize::Zeroizing;

/// Everything a request inherits from its place in the workspace.
pub struct Scope {
    pub layers: Vec<Layer>,
    pub auth: Auth,
    /// The item that `auth` was set on. Its stored credentials are kept under this id.
    pub auth_owner: String,
    pub headers: Vec<Pair>,
    /// Label and code, collection first
    pub before: Vec<(String, String)>,
    pub after: Vec<(String, String)>,
    pub tests: Vec<(String, Assertion)>,
    pub options: RequestOptions,
}

#[derive(Default, Clone)]
pub struct Values<'a> {
    pub environment: Option<&'a Environment>,
    pub globals: &'a [Variable],
    pub data: HashMap<String, String>,
    pub scripts: HashMap<String, String>,
}

pub fn scope(w: &Workspace, request: &Request, parent: Option<&str>, v: &Values) -> Scope {
    let ws = w.id();
    let folders = parent.map(|p| w.folders(p)).unwrap_or_default();
    let mut layers = vec![
        Layer::plain("Script", v.scripts.clone()),
        Layer::plain("Data file", v.data.clone()),
        Layer::new("Request", ws, &request.id, &request.variables),
    ];
    for f in folders.iter().skip(1).rev() {
        layers.push(Layer::new(format!("Folder {}", f.name), ws, &f.id, &f.variables));
    }
    if let Some(e) = v.environment {
        layers.push(Layer::new(format!("Environment {}", e.name), ws, &e.id, &e.variables));
    }
    if let Some(c) = folders.first() {
        layers.push(Layer::new(format!("Collection {}", c.name), ws, &c.id, &c.variables));
    }
    layers.push(Layer::new("Workspace", ws, "workspace", &w.manifest.item.variables));
    layers.push(Layer::new("Global", crate::secrets::GLOBAL, crate::secrets::GLOBAL, v.globals));

    let (auth, auth_owner) = std::iter::once((&request.auth, &request.id))
        .chain(folders.iter().rev().map(|f| (&f.auth, &f.id)))
        .find(|(a, _)| **a != Auth::Inherit)
        .map_or((Auth::None, String::new()), |(a, id)| (a.clone(), id.clone()));

    let mut headers: Vec<Pair> = vec![];
    for level in folders.iter().map(|f| &f.headers).chain([&request.headers]) {
        let level: Vec<&Pair> = level.iter().filter(|h| h.enabled && !h.name.trim().is_empty()).collect();
        headers.retain(|h| !level.iter().any(|l| l.name.trim().eq_ignore_ascii_case(h.name.trim())));
        headers.extend(level.into_iter().cloned());
    }

    let mut s = Scope { layers, auth, auth_owner, headers, before: vec![], after: vec![], tests: vec![], options: request.options.clone() };
    let levels =
        folders.iter().map(|f| (f.name.clone(), &f.scripts, &f.tests)).chain([("Request".into(), &request.scripts, &request.tests)]);
    for (label, scripts, tests) in levels {
        for (code, list) in [(&scripts.before, &mut s.before), (&scripts.after, &mut s.after)] {
            if !code.trim().is_empty() {
                list.push((label.clone(), code.clone()));
            }
        }
        s.tests.extend(tests.iter().filter(|t| t.enabled).map(|t| (label.clone(), t.clone())));
    }
    let d = &w.manifest.item.options;
    let o = &mut s.options;
    o.timeout_ms = o.timeout_ms.or(d.timeout_ms);
    o.follow_redirects = o.follow_redirects.or(d.follow_redirects);
    o.max_redirects = o.max_redirects.or(d.max_redirects);
    if o.http_version == HttpVersion::Auto {
        o.http_version = d.http_version;
    }
    s
}

#[derive(Clone, Debug)]
pub enum Payload {
    Empty,
    Bytes(Bytes),
    File(PathBuf),
    Multipart(Vec<PreparedPart>),
}
#[derive(Clone, Debug)]
pub struct PreparedPart {
    pub name: String,
    pub content_type: String,
    pub data: PartData,
}
#[derive(Clone, Debug)]
pub enum PartData {
    Text(String),
    File(PathBuf),
}

#[derive(Clone)]
pub struct Digest {
    pub username: String,
    pub password: Secret,
}

#[derive(Clone)]
pub struct Prepared {
    pub method: String,
    pub url: Url,
    pub headers: Vec<(String, String)>,
    pub payload: Payload,
    pub digest: Option<Digest>,
    pub identity: Option<(String, Secret)>,
    /// OAuth 2.0 needs the network, so the engine finishes this part.
    pub oauth: Option<(crate::auth::OAuthConfig, String)>,
    /// Header that carries a credential and must not follow a redirect to another origin
    pub credential_header: Option<String>,
    pub options: RequestOptions,
    pub used: BTreeMap<String, Used>,
    pub secrets: Vec<Secret>,
    pub warnings: Vec<String>,
}

/// The request as it was sent, with credentials hidden.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Sent {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

/// Decides whether a file outside the workspace may be uploaded.
pub type FileApproval<'a> = &'a dyn Fn(&Path) -> bool;

const QUERY: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'<')
    .add(b'>')
    .add(b'&')
    .add(b'+')
    .add(b'\'')
    .add(b'\\')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');
const NAME: &AsciiSet = &QUERY.add(b'=');
const SEGMENT: &AsciiSet = &QUERY.add(b'/').add(b'?').add(b'%');
static PATH_PARAM: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"/:([A-Za-z_][\w-]*)").expect("valid"));
static ESCAPE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"%([0-9A-Fa-f]{2})?").expect("valid"));

/// Percent-encodes, but leaves text that is already encoded.
fn encode(s: &str, set: &'static AsciiSet) -> String {
    ESCAPE
        .replace_all(
            &utf8_percent_encode(s, set).to_string(),
            |c: &regex::Captures| if c.get(1).is_some() { c[0].to_string() } else { "%25".into() },
        )
        .into()
}

pub fn path_param_names(url: &str) -> Vec<String> {
    let path = url.split(['?', '#']).next().unwrap_or("");
    let mut out: Vec<String> = vec![];
    for c in PATH_PARAM.captures_iter(path) {
        if !out.contains(&c[1].to_string()) {
            out.push(c[1].into());
        }
    }
    out
}

fn build_url(req: &Request, r: &mut Resolver) -> Result<Url> {
    let raw = req.url.trim();
    if raw.is_empty() {
        return Err(Error::validation("Enter a URL"));
    }
    let cut = raw.find(['?', '#']).unwrap_or(raw.len());
    let mut missing = vec![];
    let path =
        PATH_PARAM.replace_all(&raw[..cut], |c: &regex::Captures| match req.path_params.iter().find(|p| p.enabled && p.name == c[1]) {
            Some(p) => {
                let v = r.text(&p.value);
                if v.is_empty() {
                    missing.push(format!(":{}", &c[1]));
                }
                format!("/{}", utf8_percent_encode(&v, SEGMENT))
            }
            None => c[0].to_string(),
        });
    if !missing.is_empty() && r.mode == Mode::Send {
        return Err(Error::validation(format!("Path parameter {} has no value", missing.join(", "))));
    }
    let mut text = format!("{}{}", r.text(&path), r.text(&raw[cut..]));
    let socket = req.kind == RequestKind::Websocket;
    if !text.contains("://") {
        let host = text.split(['/', ':', '?']).next().unwrap_or("");
        let local = host == "localhost" || host.ends_with(".localhost") || host.starts_with("127.") || text.starts_with("[::1]");
        text = format!(
            "{}://{text}",
            match (socket, local) {
                (true, true) => "ws",
                (true, false) => "wss",
                (false, true) => "http",
                (false, false) => "https",
            }
        );
    }
    let (base, fragment) = text.split_once('#').map_or((text.as_str(), None), |(a, b)| (a, Some(b)));
    let mut full = base.to_string();
    for p in req.params.iter().filter(|p| p.enabled && !(p.name.is_empty() && p.value.is_empty())) {
        full.push(if !full.contains('?') {
            '?'
        } else if full.ends_with(['?', '&']) {
            '\0'
        } else {
            '&'
        });
        if full.ends_with('\0') {
            full.pop();
        }
        full.push_str(&encode(&r.text(&p.name), NAME));
        full.push('=');
        full.push_str(&encode(&r.text(&p.value), QUERY));
    }
    if let Some(f) = fragment {
        full = format!("{full}#{f}");
    }
    // Unknown variables remain in masked text. They are reported by the caller.
    let url = Url::parse(&full).map_err(|e| Error::validation(format!("The URL is not valid: {e}")))?;
    let ok: &[&str] = if socket { &["ws", "wss"] } else { &["http", "https"] };
    let grpc = req.kind == RequestKind::Grpc && ["grpc", "grpcs"].contains(&url.scheme());
    if !ok.contains(&url.scheme()) && !grpc {
        return Err(Error::validation(format!("The scheme {}:// is not supported here. Use {}://.", url.scheme(), ok.join(":// or "))));
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err(Error::validation("The URL has no host"));
    }
    Ok(url)
}

pub fn prepare(w: &Workspace, req: &Request, s: &Scope, store: &dyn SecretStore, mode: Mode, approve: FileApproval) -> Result<Prepared> {
    let mut r = Resolver::new(&s.layers, store, mode);
    let mut warnings = vec![];
    let url = build_url(req, &mut r);
    let mut headers: Vec<(String, String)> = vec![];
    for h in &s.headers {
        headers.push((r.text(h.name.trim()), r.text(&h.value)));
    }
    let has = |headers: &[(String, String)], n: &str| headers.iter().any(|h| h.0.eq_ignore_ascii_case(n));

    let (payload, content_type) = body(w, req, &mut r, approve)?;
    if let Some(t) = content_type.filter(|t| !t.is_empty() && !has(&headers, "content-type")) {
        headers.push(("Content-Type".into(), t));
    }
    if !s.options.no_default_headers && mode == Mode::Send {
        let accept = if req.kind == RequestKind::Sse { "text/event-stream" } else { "*/*" };
        let encodings = if req.kind == RequestKind::Sse { "identity" } else { "gzip, deflate, br, zstd" };
        for (n, v) in
            [("User-Agent", format!("BakuAPI/{}", crate::VERSION)), ("Accept", accept.into()), ("Accept-Encoding", encodings.into())]
        {
            if !has(&headers, n) {
                headers.push((n.into(), v));
            }
        }
    } else if req.kind == RequestKind::Sse && !has(&headers, "accept") {
        headers.push(("Accept".into(), "text/event-stream".into()));
    }

    let mut out = Prepared {
        method: if req.method.trim().is_empty() {
            if req.kind == RequestKind::Graphql { "POST".into() } else { "GET".into() }
        } else {
            req.method.trim().to_string()
        },
        url: Url::parse("http://invalid/").expect("valid"),
        headers,
        payload,
        digest: None,
        identity: None,
        oauth: None,
        credential_header: None,
        options: s.options.clone(),
        used: BTreeMap::new(),
        secrets: vec![],
        warnings: vec![],
    };
    let mut query_key = None;
    {
        let secret = |field: &SecretField, name: &str, r: &mut Resolver| -> Result<Secret> {
            if r.mode == Mode::Mask {
                return Ok(Zeroizing::new(match field {
                    SecretField::Text(t) if t.contains("{{") => r.text(t),
                    f if f.is_empty() => String::new(),
                    _ => format!("<{name}>"),
                }));
            }
            match field {
                SecretField::Text(t) => Ok(r.secret_text(t)),
                SecretField::Stored { .. } => match store.get(&auth_key(w.id(), &s.auth_owner, name))? {
                    Some(v) => Ok(r.secret_text(&v)),
                    None => {
                        Err(Error::new(ErrorKind::Credentials, format!("The {} is not stored on this computer", name.replace('_', " ")))
                            .hint("Credentials are never part of workspace files. Enter it again in the authentication settings."))
                    }
                },
            }
        };
        let mut set = |name: &str, value: String, out: &mut Prepared| {
            if has(&out.headers, name) {
                warnings.push(format!("The authentication settings replaced your {name} header"));
                out.headers.retain(|h| !h.0.eq_ignore_ascii_case(name));
            }
            out.headers.push((name.into(), value));
            out.credential_header = Some(name.to_string());
        };
        match &s.auth {
            Auth::Inherit | Auth::None => {}
            Auth::Basic { username, password } => {
                let user = r.text(username);
                let pass = secret(password, "password", &mut r)?;
                if mode == Mode::Mask {
                    set("Authorization", "Basic <base64 of username:password>".into(), &mut out);
                } else {
                    let v = Zeroizing::new(BASE64_STANDARD.encode(Zeroizing::new(format!("{user}:{}", *pass)).as_bytes()));
                    set("Authorization", format!("Basic {}", *v), &mut out);
                    r.secrets.push(v);
                }
            }
            Auth::Bearer { token, prefix } => {
                let t = secret(token, "token", &mut r)?;
                if t.is_empty() && mode == Mode::Send {
                    return Err(Error::auth("The bearer token is empty"));
                }
                set("Authorization", format!("{} {}", prefix.trim(), *t).trim().into(), &mut out);
            }
            Auth::ApiKey { name, value, location } => {
                let (n, v) = (r.text(name), secret(value, "api_key", &mut r)?);
                if n.trim().is_empty() {
                    return Err(Error::auth("The API key has no header or parameter name"));
                }
                match location {
                    KeyLocation::Header => set(n.trim(), v.to_string(), &mut out),
                    KeyLocation::Query => query_key = Some((n, v)),
                }
            }
            Auth::Digest { username, password } => {
                out.digest = Some(Digest { username: r.text(username), password: secret(password, "password", &mut r)? });
            }
            Auth::Oauth2(o) => {
                let c = crate::auth::OAuthConfig {
                    grant: o.grant,
                    auth_url: r.text(&o.auth_url),
                    token_url: r.text(&o.token_url),
                    client_id: r.text(&o.client_id),
                    client_secret: secret(&o.client_secret, "client_secret", &mut r)?,
                    scope: r.text(&o.scope),
                    audience: r.text(&o.audience),
                    redirect_port: o.redirect_port,
                    client_auth: o.client_auth,
                };
                if mode == Mode::Mask {
                    set("Authorization", "Bearer <access_token>".into(), &mut out);
                } else {
                    out.oauth = Some((c, s.auth_owner.clone()));
                }
            }
            Auth::Mtls { certificate, private_key } => {
                if mode == Mode::Send {
                    out.identity = Some((r.text(certificate), secret(private_key, "private_key", &mut r)?));
                }
            }
        }
    }
    if mode == Mode::Send {
        r.check()?;
    }
    out.url = url?;
    if let Some((n, v)) = query_key {
        let pair = format!("{}={}", encode(&n, NAME), encode(&v, QUERY));
        let q = out.url.query().filter(|q| !q.is_empty()).map_or(pair.clone(), |q| format!("{q}&{pair}"));
        out.url.set_query(Some(&q));
        r.secrets.push(Zeroizing::new(encode(&v, QUERY)));
    }
    if mode == Mode::Send {
        // `user:password@` in the URL becomes basic authentication, as in every other client.
        if !out.url.username().is_empty() || out.url.password().is_some() {
            let dec = |s: &str| percent_encoding::percent_decode_str(s).decode_utf8_lossy().to_string();
            let v =
                Zeroizing::new(BASE64_STANDARD.encode(format!("{}:{}", dec(out.url.username()), dec(out.url.password().unwrap_or("")))));
            if !has(&out.headers, "authorization") {
                out.headers.push(("Authorization".into(), format!("Basic {}", *v)));
                out.credential_header = Some("Authorization".into());
            }
            r.secrets.push(v);
            let _ = out.url.set_username("");
            let _ = out.url.set_password(None);
        }
        for (n, v) in &out.headers {
            http::HeaderName::from_bytes(n.as_bytes()).map_err(|_| Error::validation(format!("\"{n}\" is not a valid header name")))?;
            http::HeaderValue::from_bytes(v.as_bytes()).map_err(|_| {
                Error::validation(format!("The value of the header {n} contains characters that are not allowed, such as a line break"))
            })?;
        }
        http::Method::from_bytes(out.method.as_bytes())
            .map_err(|_| Error::validation(format!("\"{}\" is not a valid method", out.method)))?;
    }
    out.used = r.used;
    out.secrets = r.secrets;
    out.warnings = warnings;
    Ok(out)
}

fn body(w: &Workspace, req: &Request, r: &mut Resolver, approve: FileApproval) -> Result<(Payload, Option<String>)> {
    let text = |t: String, kind: &str| Ok((Payload::Bytes(t.into()), Some(kind.to_string())));
    let file = |path: &str, r: &mut Resolver| -> Result<PathBuf> {
        let path = r.text(path);
        if path.trim().is_empty() {
            return Err(Error::validation("Choose a file to upload"));
        }
        if r.mode == Mode::Mask {
            return Ok(path.into());
        }
        let (full, inside) = w.resolve_file(&path)?;
        if !full.is_file() {
            return Err(Error::validation(format!("{path} is not a file")));
        }
        if !inside && !approve(&full) {
            return Err(Error::new(
                ErrorKind::Approval,
                format!("This request wants to upload {}, which is outside the workspace", full.display()),
            )
            .hint("Choose the file yourself to allow it. This protects you from imported requests that read private files."));
        }
        Ok(full)
    };
    match &req.body {
        Body::None => Ok((Payload::Empty, None)),
        Body::Json { text: t } => text(r.text(t), "application/json"),
        Body::Xml { text: t } => text(r.text(t), "application/xml"),
        Body::Text { text: t } => text(r.text(t), "text/plain; charset=utf-8"),
        Body::Html { text: t } => text(r.text(t), "text/html; charset=utf-8"),
        Body::Raw { text: t, content_type } => {
            let kind = r.text(content_type);
            text(r.text(t), &kind)
        }
        Body::Graphql { query, variables, operation } => {
            let (q, v, o) = (r.text(query), r.text(variables), r.text(operation));
            text(crate::graphql::payload(&q, &v, &o, r.mode == Mode::Mask)?.to_string(), "application/json")
        }
        Body::Form { fields } => {
            let mut s = url::form_urlencoded::Serializer::new(String::new());
            for f in fields.iter().filter(|f| f.enabled && !f.name.is_empty()) {
                s.append_pair(&r.text(&f.name), &r.text(&f.value));
            }
            text(s.finish(), "application/x-www-form-urlencoded")
        }
        Body::Multipart { parts } => {
            let mut out = vec![];
            for p in parts.iter().filter(|p| p.enabled && !p.name.is_empty()) {
                let data = if p.file.is_empty() { PartData::Text(r.text(&p.value)) } else { PartData::File(file(&p.file, r)?) };
                out.push(PreparedPart { name: r.text(&p.name), content_type: r.text(&p.content_type), data });
            }
            Ok((Payload::Multipart(out), None))
        }
        Body::Binary { path, content_type } => {
            let p = file(path, r)?;
            let kind = r.text(content_type);
            let kind = if kind.is_empty() { mime_guess::from_path(&p).first_or_octet_stream().to_string() } else { kind };
            Ok((Payload::File(p), Some(kind)))
        }
    }
}

impl Prepared {
    pub fn sent(&self) -> Sent {
        const LIMIT: usize = 256 * 1024;
        let hide = |s: &str| redact::values(s, &self.secrets);
        let body = match &self.payload {
            Payload::Empty => String::new(),
            Payload::Bytes(b) => {
                let cut = &b[..b.len().min(LIMIT)];
                let mut t = hide(&String::from_utf8_lossy(cut));
                if b.len() > LIMIT {
                    t.push_str(&format!("\n… {} more bytes", b.len() - LIMIT));
                }
                t
            }
            Payload::File(p) => format!("[file {}]", p.display()),
            Payload::Multipart(parts) => parts
                .iter()
                .map(|p| match &p.data {
                    PartData::Text(t) => {
                        format!("{} = {}", p.name, if redact::is_sensitive(&p.name) { redact::MASK.into() } else { hide(t) })
                    }
                    PartData::File(f) => format!("{} = [file {}]", p.name, f.display()),
                })
                .collect::<Vec<_>>()
                .join("\n"),
        };
        Sent {
            method: self.method.clone(),
            url: hide(self.url.as_str()),
            headers: self.headers.iter().map(|(n, v)| (n.clone(), redact::header(n, v, &self.secrets))).collect(),
            body,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemoryStore;

    struct Fixture {
        _dir: tempfile::TempDir,
        w: Workspace,
        s: MemoryStore,
        folder: String,
    }
    fn setup() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let mut w = Workspace::create(dir.path(), "W").unwrap();
        let s = MemoryStore::default();
        let c = Folder {
            name: "C".into(),
            headers: vec![Pair::new("X-Team", "core"), Pair::new("X-Over", "outer")],
            auth: Auth::Bearer { token: SecretField::text("top-secret"), prefix: "Bearer".into() },
            variables: vec![Variable::new("base", "https://api.test"), Variable::new("who", "collection")],
            tests: vec![Assertion { subject: Subject::Status, path: "".into(), op: Op::Equals, expected: "200".into(), enabled: true }],
            ..Default::default()
        };
        let c = w.add(None, Item::Folder(c), &s).unwrap();
        let f = Folder { name: "F".into(), variables: vec![Variable::new("who", "folder")], ..Default::default() };
        let folder = w.add(Some(&c), Item::Folder(f), &s).unwrap();
        Fixture { _dir: dir, w, s, folder }
    }
    fn run(f: &Fixture, r: &Request, v: &Values) -> Result<Prepared> {
        prepare(&f.w, r, &scope(&f.w, r, Some(&f.folder), v), &f.s, Mode::Send, &|_| false)
    }

    #[test]
    fn inherits_and_encodes() {
        let f = setup();
        let mut r = Request::http("R", "GET", "{{base}}/users/:id/a:b?x=1#top");
        r.path_params = vec![Pair::new("id", "a/b c")];
        r.params = vec![Pair::new("q", "a&b=c +100% %20{{who}}"), Pair { enabled: false, ..Pair::new("off", "1") }];
        r.headers = vec![Pair::new("x-over", "inner")];
        let env =
            Environment { id: "e".into(), name: "E".into(), variables: vec![Variable::new("who", "environment")], ..Default::default() };
        let p = run(&f, &r, &Values { environment: Some(&env), ..Default::default() }).unwrap();
        assert_eq!(p.url.as_str(), "https://api.test/users/a%2Fb%20c/a:b?x=1&q=a%26b=c%20%2B100%25%20%20folder#top");
        let get = |n: &str| p.headers.iter().filter(|h| h.0.eq_ignore_ascii_case(n)).map(|h| h.1.as_str()).collect::<Vec<_>>();
        assert_eq!(get("X-Team"), ["core"]);
        assert_eq!(get("X-Over"), ["inner"]);
        assert_eq!(get("Authorization"), ["Bearer top-secret"]);
        assert!(!format!("{:?}", p.sent()).contains("top-secret"));
        assert_eq!(scope(&f.w, &r, Some(&f.folder), &Values::default()).tests.len(), 1);
    }

    #[test]
    fn collection_variables_are_weaker_than_the_environment() {
        let f = setup();
        let env = Environment {
            id: "e".into(),
            name: "Staging".into(),
            variables: vec![Variable::new("base", "https://staging.test")],
            ..Default::default()
        };
        let r = Request::http("R", "GET", "{{base}}/");
        assert_eq!(run(&f, &r, &Values { environment: Some(&env), ..Default::default() }).unwrap().url.host_str(), Some("staging.test"));
        assert_eq!(run(&f, &r, &Values::default()).unwrap().url.host_str(), Some("api.test"));
    }

    #[test]
    fn schemes_and_bad_input() {
        let f = setup();
        let url = |u: &str| run(&f, &Request::http("R", "GET", u), &Values::default());
        assert_eq!(url("localhost:3000/a").unwrap().url.as_str(), "http://localhost:3000/a");
        assert_eq!(url("example.test").unwrap().url.as_str(), "https://example.test/");
        assert!(url("file:///etc/passwd").is_err() && url("").is_err());
        assert_eq!(url("{{missing}}/x").err().unwrap().kind, ErrorKind::Variables);
        let mut r = Request::http("R", "GET", "a.test");
        r.headers = vec![Pair::new("X", "a\r\nInjected: 1")];
        assert!(run(&f, &r, &Values::default()).err().unwrap().message.contains("not allowed"));
        r.headers.clear();
        r.method = "BAD METHOD".into();
        assert!(run(&f, &r, &Values::default()).is_err());
        r.method = "PURGE".into();
        assert_eq!(run(&f, &r, &Values::default()).unwrap().method, "PURGE");
    }

    #[test]
    fn bodies() {
        let f = setup();
        let mut r = Request::http("R", "POST", "a.test");
        let mut go = |b: Body| {
            r.body = b;
            let p = run(&f, &r, &Values::default())?;
            let t = p.headers.iter().find(|h| h.0 == "Content-Type").map(|h| h.1.clone()).unwrap_or_default();
            Ok::<_, Error>((
                match p.payload {
                    Payload::Bytes(b) => String::from_utf8(b.to_vec()).unwrap(),
                    _ => String::new(),
                },
                t,
            ))
        };
        assert_eq!(go(Body::Json { text: r#"{"a":"{{who}}"}"#.into() }).unwrap(), (r#"{"a":"folder"}"#.into(), "application/json".into()));
        assert_eq!(go(Body::Form { fields: vec![Pair::new("a b", "c&d")] }).unwrap().0, "a+b=c%26d");
        let g = go(Body::Graphql { query: "query Q { a }".into(), variables: r#"{"x":1}"#.into(), operation: "Q".into() }).unwrap().0;
        assert_eq!(g, r#"{"query":"query Q { a }","variables":{"x":1},"operationName":"Q"}"#);
        assert!(go(Body::Graphql { query: "{a}".into(), variables: "{".into(), operation: "".into() }).is_err());
        let outside = tempfile::NamedTempFile::new().unwrap();
        let e = go(Body::Binary { path: outside.path().to_str().unwrap().into(), content_type: "".into() }).unwrap_err();
        assert_eq!(e.kind, ErrorKind::Approval, "files outside the workspace need approval");
    }

    #[test]
    fn api_key_in_query_and_userinfo() {
        let f = setup();
        let mut r = Request::http("R", "GET", "a.test/?x=1");
        r.auth = Auth::ApiKey { name: "key".into(), value: SecretField::text("k+secret"), location: KeyLocation::Query };
        let p = run(&f, &r, &Values::default()).unwrap();
        assert_eq!(p.url.query(), Some("x=1&key=k%2Bsecret"));
        assert!(!p.sent().url.contains("secret"));
        r.auth = Auth::None;
        r.url = "https://u:p%40ss@a.test/".into();
        let p = run(&f, &r, &Values::default()).unwrap();
        assert_eq!(p.url.as_str(), "https://a.test/");
        assert!(p.headers.contains(&("Authorization".into(), format!("Basic {}", BASE64_STANDARD.encode("u:p@ss")))));
    }
}

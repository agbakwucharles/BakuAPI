//! OpenAPI 3.0 and 3.1, and Swagger 2.0: reading, checking, examples and export.

use crate::{
    error::{Error, Result},
    import::{Import, ImportNode, ImportTree, Level},
    model::*,
    workspace::Workspace,
};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};

const METHODS: &[&str] = &["get", "put", "post", "delete", "options", "head", "patch", "trace"];

/// YAML or JSON. The YAML reader limits aliases, so small files cannot expand without end.
pub fn parse(text: &str) -> Result<Value> {
    if text.trim_start().starts_with(['{', '[']) {
        return Ok(serde_json::from_str(text)?);
    }
    let v: serde_norway::Value = serde_norway::from_str(text).map_err(|e| Error::validation(format!("Invalid YAML: {e}")))?;
    let mut budget = 2_000_000usize;
    to_json(v, &mut budget)
}
/// Status codes and similar keys are numbers in YAML and texts in JSON.
fn to_json(v: serde_norway::Value, budget: &mut usize) -> Result<Value> {
    use serde_norway::Value as Y;
    *budget = budget.checked_sub(1).ok_or_else(|| Error::validation("The document is too large"))?;
    Ok(match v {
        Y::Null => Value::Null,
        Y::Bool(b) => Value::Bool(b),
        Y::Number(n) => n
            .as_i64()
            .map(Value::from)
            .or_else(|| n.as_u64().map(Value::from))
            .or_else(|| n.as_f64().map(Value::from))
            .unwrap_or(Value::Null),
        Y::String(s) => Value::String(s),
        Y::Sequence(l) => Value::Array(l.into_iter().map(|x| to_json(x, budget)).collect::<Result<_>>()?),
        Y::Mapping(m) => {
            let mut o = Map::new();
            for (k, x) in m {
                let k = match k {
                    Y::String(s) => s,
                    Y::Number(n) => n.to_string(),
                    Y::Bool(b) => b.to_string(),
                    Y::Null => "null".into(),
                    _ => return Err(Error::validation("The document has a key that is not a text")),
                };
                o.insert(k, to_json(x, budget)?);
            }
            Value::Object(o)
        }
        Y::Tagged(t) => to_json(t.value, budget)?,
    })
}

/// Follows a local reference. Other files and addresses are never loaded.
fn deref<'a>(doc: &'a Value, v: &'a Value) -> &'a Value {
    let mut v = v;
    for _ in 0..32 {
        let Some(r) = v["$ref"].as_str() else { return v };
        match r.strip_prefix('#').and_then(|p| doc.pointer(&percent_encoding::percent_decode_str(p).decode_utf8_lossy())) {
            Some(t) => v = t,
            None => return &Value::Null,
        }
    }
    &Value::Null
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Issue {
    pub error: bool,
    /// Where, as a JSON pointer
    pub at: String,
    pub message: String,
}

/// Structural checks: required parts, types, references, unique operation ids and path parameters.
/// This is not a check against the complete official schema.
pub fn validate(doc: &Value) -> Vec<Issue> {
    let mut out: Vec<Issue> = vec![];
    let mut add = |error: bool, at: String, m: String| {
        if out.len() < 500 {
            out.push(Issue { error, at, message: m })
        }
    };
    let v2 = doc["swagger"].is_string();
    match doc["openapi"].as_str().or(doc["swagger"].as_str()) {
        Some(v) if v.starts_with("3.0") || v.starts_with("3.1") || v == "2.0" => {}
        Some(v) if v.starts_with("3.") => {
            add(false, "/openapi".into(), format!("Version {v} is newer than what BakuAPI knows. Some parts may be ignored."))
        }
        Some(v) => add(true, "/openapi".into(), format!("Version {v} is not supported")),
        None => add(true, "".into(), "The field openapi is missing".into()),
    }
    for f in ["title", "version"] {
        if doc["info"][f].as_str().is_none_or(str::is_empty) {
            add(true, format!("/info/{f}"), format!("The {f} is missing"));
        }
    }
    if !doc["paths"].is_object() && !doc["webhooks"].is_object() && !doc["components"].is_object() {
        add(true, "/paths".into(), "The document describes no paths".into());
    }
    if !v2 && doc["servers"].as_array().is_none_or(|s| s.is_empty()) {
        add(false, "/servers".into(), "No server is named, so requests need a base URL".into());
    }
    let mut ids = HashSet::new();
    let esc = |s: &str| s.replace('~', "~0").replace('/', "~1");
    for (path, item) in doc["paths"].as_object().into_iter().flatten() {
        let at = format!("/paths/{}", esc(path));
        if !path.starts_with('/') && !path.starts_with("x-") {
            add(true, at.clone(), format!("The path {path} must start with /"));
        }
        let item = deref(doc, item);
        for m in METHODS.iter().filter(|m| item[**m].is_object()) {
            let (op, at) = (&item[*m], format!("{at}/{m}"));
            if let Some(id) = op["operationId"].as_str()
                && !ids.insert(id.to_string())
            {
                add(true, format!("{at}/operationId"), format!("The operation id {id} is used more than once"));
            }
            match op["responses"].as_object() {
                None if doc["openapi"].as_str().is_some_and(|v| v.starts_with("3.1")) => {}
                None => add(true, format!("{at}/responses"), "The responses are missing".into()),
                Some(r) if r.is_empty() => add(true, format!("{at}/responses"), "There must be at least one response".into()),
                Some(r) => {
                    for (code, resp) in r {
                        let ok = code == "default"
                            || code.starts_with("x-")
                            || (code.len() == 3
                                && code.starts_with(|c: char| ('1'..='5').contains(&c))
                                && (code[1..].eq_ignore_ascii_case("xx") || code[1..].bytes().all(|b| b.is_ascii_digit())));
                        if !ok {
                            add(true, format!("{at}/responses/{code}"), format!("{code} is not a status code"));
                        }
                        if deref(doc, resp)["description"].as_str().is_none() && !code.starts_with("x-") {
                            add(true, format!("{at}/responses/{code}"), "The description is missing".into());
                        }
                    }
                }
            }
            let params = parameters(doc, item, op);
            for (i, p) in params.iter().enumerate() {
                let (name, place) = (p["name"].as_str().unwrap_or(""), p["in"].as_str().unwrap_or(""));
                if name.is_empty() && place != "body" {
                    add(true, format!("{at}/parameters"), "A parameter has no name".into());
                }
                let known: &[&str] =
                    if v2 { &["path", "query", "header", "formData", "body"] } else { &["path", "query", "header", "cookie"] };
                if !known.contains(&place) {
                    add(true, format!("{at}/parameters"), format!("The parameter {name} has no valid location"));
                }
                if place == "path" && p["required"].as_bool() != Some(true) {
                    add(true, format!("{at}/parameters"), format!("The path parameter {name} must be marked as required"));
                }
                if place == "path" && !path.contains(&format!("{{{name}}}")) {
                    add(true, format!("{at}/parameters"), format!("The parameter {name} does not occur in the path"));
                }
                if params[..i].iter().any(|o| o["name"] == p["name"] && o["in"] == p["in"]) {
                    add(true, format!("{at}/parameters"), format!("The parameter {name} is defined twice"));
                }
            }
            for name in path.split('{').skip(1).filter_map(|s| s.split_once('}').map(|x| x.0)) {
                if !params.iter().any(|p| p["in"] == "path" && p["name"] == name) {
                    add(true, at.clone(), format!("The path parameter {name} is not described"));
                }
            }
        }
    }
    refs(doc, &mut String::new(), &mut |at, r| {
        if !r.starts_with('#') {
            add(false, at.into(), format!("{r} refers to another document, which is not loaded"));
        } else if deref(doc, &json!({ "$ref": r })).is_null() {
            add(true, at.into(), format!("The reference {r} leads nowhere"));
        }
    });
    out.sort_by_key(|i| !i.error);
    out
}
fn refs(v: &Value, at: &mut String, f: &mut impl FnMut(&str, &str)) {
    let len = at.len();
    match v {
        Value::Object(o) => {
            for (k, x) in o {
                at.push('/');
                at.push_str(&k.replace('~', "~0").replace('/', "~1"));
                match x.as_str().filter(|_| k == "$ref") {
                    Some(r) => f(at, r),
                    // Examples may contain anything.
                    None if k == "example" || k == "examples" => {}
                    None => refs(x, at, f),
                }
                at.truncate(len);
            }
        }
        Value::Array(l) => {
            for (i, x) in l.iter().enumerate() {
                at.push_str(&format!("/{i}"));
                refs(x, at, f);
                at.truncate(len);
            }
        }
        _ => {}
    }
}

/// Parameters of the path and the operation. The operation wins.
fn parameters<'a>(doc: &'a Value, item: &'a Value, op: &'a Value) -> Vec<&'a Value> {
    let get = |v: &'a Value| {
        v["parameters"].as_array().into_iter().flatten().map(|p| deref(doc, p)).filter(|p| p.is_object()).collect::<Vec<_>>()
    };
    let own = get(op);
    let mut out: Vec<&Value> =
        get(item).into_iter().filter(|p| !own.iter().any(|o| o["name"] == p["name"] && o["in"] == p["in"])).collect();
    out.extend(own);
    out
}

/// A value that fits a schema
pub fn example(doc: &Value, schema: &Value) -> Value {
    sample(doc, schema, &mut vec![], &mut 5000)
}
fn sample(doc: &Value, schema: &Value, stack: &mut Vec<String>, budget: &mut usize) -> Value {
    *budget = budget.saturating_sub(1);
    if *budget == 0 || stack.len() > 12 {
        return Value::Null;
    }
    if let Some(r) = schema["$ref"].as_str() {
        if stack.iter().any(|s| s == r) {
            return Value::Null;
        }
        stack.push(r.into());
        let v = sample(doc, deref(doc, schema), stack, budget);
        stack.pop();
        return v;
    }
    for k in ["example", "default", "const"] {
        if !schema[k].is_null() {
            return schema[k].clone();
        }
    }
    if let Some(e) = schema["examples"].get(0).or(schema["enum"].get(0)) {
        return e.clone();
    }
    if let Some(all) = schema["allOf"].as_array() {
        let mut out = Map::new();
        let mut last = Value::Null;
        let rest = json!({ "properties": schema["properties"] });
        for s in all.iter().chain(schema["properties"].is_object().then_some(&rest)) {
            match sample(doc, s, stack, budget) {
                Value::Object(o) => out.extend(o),
                v => last = v,
            }
        }
        return if out.is_empty() { last } else { Value::Object(out) };
    }
    for k in ["oneOf", "anyOf"] {
        if let Some(s) = schema[k].as_array().and_then(|a| a.iter().find(|s| s["type"] != "null")) {
            return sample(doc, s, stack, budget);
        }
    }
    let kind = schema["type"]
        .as_str()
        .or_else(|| schema["type"].as_array().and_then(|t| t.iter().filter_map(Value::as_str).find(|t| *t != "null")));
    match kind {
        Some("object") | None if schema["properties"].is_object() => {
            let mut o = Map::new();
            for (k, s) in schema["properties"].as_object().into_iter().flatten() {
                if deref(doc, s)["readOnly"].as_bool() != Some(true) {
                    o.insert(k.clone(), sample(doc, s, stack, budget));
                }
            }
            Value::Object(o)
        }
        Some("object") if schema["additionalProperties"].is_object() => {
            json!({ "key": sample(doc, &schema["additionalProperties"], stack, budget) })
        }
        Some("object") => json!({}),
        Some("array") => match sample(doc, &schema["items"], stack, budget) {
            Value::Null => json!([]),
            v => json!([v]),
        },
        Some("integer") => schema["minimum"].as_i64().unwrap_or(0).into(),
        Some("number") => schema["minimum"].as_f64().map_or(json!(0), |m| json!(m)),
        Some("boolean") => true.into(),
        Some("string") => match schema["format"].as_str() {
            Some("date-time") => "2025-01-01T00:00:00Z",
            Some("date") => "2025-01-01",
            Some("time") => "12:00:00",
            Some("email") => "user@example.com",
            Some("uuid") => "00000000-0000-4000-8000-000000000000",
            Some("uri" | "url") => "https://example.com",
            Some("ipv4") => "192.0.2.1",
            Some("byte" | "binary") => "",
            _ => "string",
        }
        .into(),
        _ => Value::Null,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Operation {
    pub method: String,
    pub path: String,
    pub id: String,
    pub summary: String,
    pub description: String,
    pub deprecated: bool,
    pub tag: String,
    pub parameters: Vec<Parameter>,
    pub body: Vec<Media>,
    pub responses: Vec<Answer>,
    pub security: Vec<String>,
}
#[derive(Debug, Clone, Serialize)]
pub struct Parameter {
    pub name: String,
    pub place: String,
    pub required: bool,
    pub kind: String,
    pub description: String,
    pub example: Value,
}
#[derive(Debug, Clone, Serialize)]
pub struct Media {
    pub content_type: String,
    pub schema: Value,
    pub example: Value,
}
#[derive(Debug, Clone, Serialize)]
pub struct Answer {
    pub status: String,
    pub description: String,
    pub content: Vec<Media>,
}
#[derive(Debug, Clone, Serialize)]
pub struct Overview {
    pub title: String,
    pub version: String,
    pub description: String,
    pub format: String,
    pub servers: Vec<String>,
    pub security: Vec<(String, String)>,
    pub operations: Vec<Operation>,
    pub schemas: Map<String, Value>,
    pub issues: Vec<Issue>,
    /// Written by BakuAPI from saved requests, so it only covers what those show
    pub observed: bool,
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or("").into()
}
fn type_name(doc: &Value, v: &Value) -> String {
    let d = deref(doc, v);
    let base = match &d["type"] {
        Value::String(t) => t.clone(),
        Value::Array(a) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" | "),
        _ => v["$ref"].as_str().and_then(|r| r.rsplit('/').next()).unwrap_or("any").into(),
    };
    match (base.as_str(), d["format"].as_str()) {
        ("array", _) => format!("{}[]", type_name(doc, &d["items"])),
        (_, Some(f)) => format!("{base} ({f})"),
        _ => base,
    }
}
fn media(doc: &Value, content: &Value) -> Vec<Media> {
    content
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, m)| {
            let named = m["examples"].as_object().and_then(|e| e.values().next()).map(|e| deref(doc, e)["value"].clone());
            let e = Some(m["example"].clone()).filter(|e| !e.is_null()).or(named).unwrap_or_else(|| example(doc, &m["schema"]));
            Media { content_type: k.clone(), schema: m["schema"].clone(), example: e }
        })
        .collect()
}

pub fn servers(doc: &Value) -> Vec<String> {
    if doc["swagger"].is_string() {
        let Some(host) = doc["host"].as_str() else { return vec![] };
        let base = doc["basePath"].as_str().unwrap_or("").trim_end_matches('/');
        let schemes: Vec<&str> = doc["schemes"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        return if schemes.is_empty() { vec!["https"] } else { schemes }.iter().map(|x| format!("{x}://{host}{base}")).collect();
    }
    let fill = |v: &Value| {
        let mut u = s(&v["url"]);
        for (k, x) in v["variables"].as_object().into_iter().flatten() {
            u = u.replace(&format!("{{{k}}}"), x["default"].as_str().unwrap_or(""));
        }
        u.trim_end_matches('/').to_string()
    };
    doc["servers"].as_array().into_iter().flatten().map(fill).filter(|u| !u.is_empty()).collect()
}
fn schemes(doc: &Value) -> &Value {
    if doc["swagger"].is_string() { &doc["securityDefinitions"] } else { &doc["components"]["securitySchemes"] }
}

pub fn overview(doc: &Value) -> Overview {
    let v2 = doc["swagger"].is_string();
    let mut operations = vec![];
    for (path, item) in doc["paths"].as_object().into_iter().flatten() {
        let item = deref(doc, item);
        for m in METHODS.iter().filter(|m| item[**m].is_object()) {
            let op = &item[*m];
            let mut body = media(doc, &deref(doc, &op["requestBody"])["content"]);
            let mut params = vec![];
            let mut form = Map::new();
            for p in parameters(doc, item, op) {
                if v2 && p["in"] == "body" {
                    body.push(Media {
                        content_type: v2_type(doc, op, "consumes"),
                        schema: p["schema"].clone(),
                        example: example(doc, &p["schema"]),
                    });
                    continue;
                }
                let schema = if v2 {
                    p
                } else if p["schema"].is_object() {
                    &p["schema"]
                } else {
                    p["content"].as_object().and_then(|c| c.values().next()).map_or(&Value::Null, |c| &c["schema"])
                };
                let e = if p["example"].is_null() { example(doc, schema) } else { p["example"].clone() };
                if v2 && p["in"] == "formData" {
                    form.insert(s(&p["name"]), if p["type"] == "file" { json!("<file>") } else { e });
                    continue;
                }
                params.push(Parameter {
                    name: s(&p["name"]),
                    place: s(&p["in"]),
                    required: p["required"].as_bool().unwrap_or(false),
                    kind: type_name(doc, schema),
                    description: s(&p["description"]),
                    example: e,
                });
            }
            if !form.is_empty() {
                let file = form.values().any(|v| v == "<file>");
                body.push(Media {
                    content_type: if file { "multipart/form-data" } else { "application/x-www-form-urlencoded" }.into(),
                    schema: Value::Null,
                    example: Value::Object(form),
                });
            }
            let responses = op["responses"].as_object().into_iter().flatten().filter(|(k, _)| !k.starts_with("x-")).map(|(code, r)| {
                let r = deref(doc, r);
                let content = if v2 && !r["schema"].is_null() {
                    vec![Media {
                        content_type: v2_type(doc, op, "produces"),
                        schema: r["schema"].clone(),
                        example: example(doc, &r["schema"]),
                    }]
                } else {
                    media(doc, &r["content"])
                };
                Answer { status: code.clone(), description: s(&r["description"]), content }
            });
            let required = if op["security"].is_array() { &op["security"] } else { &doc["security"] };
            operations.push(Operation {
                method: m.to_uppercase(),
                path: path.clone(),
                id: s(&op["operationId"]),
                summary: s(&op["summary"]),
                description: s(&op["description"]),
                deprecated: op["deprecated"].as_bool().unwrap_or(false),
                tag: s(&op["tags"][0]),
                parameters: params,
                body,
                responses: responses.collect(),
                security: required.as_array().into_iter().flatten().filter_map(Value::as_object).flat_map(|o| o.keys().cloned()).collect(),
            });
        }
    }
    let kind = |x: &Value| [s(&x["type"]), s(&x["scheme"])].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ");
    Overview {
        title: s(&doc["info"]["title"]),
        version: s(&doc["info"]["version"]),
        description: s(&doc["info"]["description"]),
        format: if v2 { "Swagger 2.0".into() } else { format!("OpenAPI {}", s(&doc["openapi"])) },
        servers: servers(doc),
        security: schemes(doc).as_object().into_iter().flatten().map(|(k, v)| (k.clone(), kind(deref(doc, v)))).collect(),
        operations,
        schemas: if v2 { &doc["definitions"] } else { &doc["components"]["schemas"] }.as_object().cloned().unwrap_or_default(),
        issues: validate(doc),
        observed: doc["info"]["x-bakuapi-observed"].as_bool().unwrap_or(false),
    }
}
fn v2_type(doc: &Value, op: &Value, key: &str) -> String {
    let list = if op[key].is_array() { &op[key] } else { &doc[key] };
    list.as_array()
        .and_then(|l| l.iter().filter_map(Value::as_str).find(|t| t.contains("json")).or(l.first().and_then(Value::as_str)))
        .unwrap_or("application/json")
        .into()
}

fn plain(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        v => v.to_string(),
    }
}

fn auth_for(doc: &Value, names: &[String], out: &mut Import, item: &str) -> Auth {
    let Some(name) = names.first() else { return Auth::None };
    if names.len() > 1 {
        out.note(Level::Changed, item, format!("Several authentication types are possible. {name} was chosen."));
    }
    let d = deref(doc, &schemes(doc)[name.as_str()]);
    // Credentials are variables, so they can be entered once as secrets.
    let var = |suffix: &str| {
        SecretField::text(format!(
            "{{{{{}}}}}",
            format!("{name}{suffix}").chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect::<String>()
        ))
    };
    let basic = || Auth::Basic { username: "{{username}}".into(), password: SecretField::text("{{password}}") };
    match (s(&d["type"]).as_str(), s(&d["scheme"]).to_lowercase().as_str()) {
        ("http", "bearer") | ("openIdConnect", _) => Auth::Bearer { token: var("_token"), prefix: "Bearer".into() },
        ("http", "basic") | ("basic", _) => basic(),
        ("http", "digest") => Auth::Digest { username: "{{username}}".into(), password: SecretField::text("{{password}}") },
        ("apiKey", _) if d["in"] == "cookie" => {
            out.note(Level::Unsupported, item, "API keys in cookies. Add a Cookie header instead.");
            Auth::None
        }
        ("apiKey", _) => Auth::ApiKey {
            name: s(&d["name"]),
            value: var("_key"),
            location: if d["in"] == "query" { KeyLocation::Query } else { KeyLocation::Header },
        },
        ("oauth2", _) => {
            // Version 2 has one flow, version 3 several.
            let (code, client) = (&d["flows"]["authorizationCode"], &d["flows"]["clientCredentials"]);
            let v2 = s(&d["flow"]);
            let (grant, flow) = if code.is_object() || v2 == "accessCode" {
                (Grant::AuthorizationCode, if code.is_object() { code } else { d })
            } else if client.is_object() || v2 == "application" {
                (Grant::ClientCredentials, if client.is_object() { client } else { d })
            } else {
                out.note(Level::Unsupported, item, "The OAuth flow. BakuAPI supports the authorization code flow and client credentials.");
                return Auth::None;
            };
            let scope = flow["scopes"].as_object().map(|o| o.keys().cloned().collect::<Vec<_>>().join(" ")).unwrap_or_default();
            Auth::Oauth2(OAuth2 {
                grant,
                auth_url: s(&flow["authorizationUrl"]),
                token_url: s(&flow["tokenUrl"]),
                client_id: "{{client_id}}".into(),
                client_secret: if grant == Grant::ClientCredentials {
                    SecretField::text("{{client_secret}}")
                } else {
                    SecretField::default()
                },
                scope,
                ..Default::default()
            })
        }
        (t, x) => {
            out.note(Level::Unsupported, item, format!("The authentication type {t} {x}"));
            Auth::None
        }
    }
}

pub fn import(doc: &Value, text: &str) -> Result<Import> {
    let o = overview(doc);
    let mut out = Import { format: o.format.clone(), ..Default::default() };
    if o.operations.is_empty() {
        out.note(Level::Unsupported, &o.title, "The document describes no operations");
    }
    let mut t = ImportTree::named(if o.title.is_empty() { "Imported API".into() } else { o.title.clone() });
    t.folder.description = o.description.clone();
    let base = o.servers.first().cloned().unwrap_or_default();
    if base.is_empty() || base.starts_with('/') {
        out.note(Level::Changed, &o.title, "The document names no complete server address. Set the variable baseUrl.");
    }
    t.folder.variables.push(Variable::new("baseUrl", base));
    let default: Vec<String> =
        doc["security"].as_array().into_iter().flatten().filter_map(Value::as_object).flat_map(|o| o.keys().cloned()).collect();
    t.folder.auth = auth_for(doc, &default, &mut out, "Collection");
    let mut folders: BTreeMap<String, ImportTree> = BTreeMap::new();
    for op in &o.operations {
        let r = request(doc, op, &default, &mut out);
        if op.tag.is_empty() {
            t.children.push(ImportNode::Request(r))
        } else {
            folders.entry(op.tag.clone()).or_insert_with(|| ImportTree::named(&op.tag)).children.push(ImportNode::Request(r))
        }
    }
    t.children.extend(folders.into_values().map(ImportNode::Folder));
    for i in o.issues.iter().filter(|i| i.error).take(50) {
        out.note(Level::Changed, "Specification", format!("{} ({})", i.message, i.at));
    }
    // The variables that the authentication needs exist from the start, so only their values are missing.
    let text_of = serde_json::to_string(&t)?;
    let mut names: Vec<String> = text_of.split("{{").skip(1).filter_map(|p| p.split_once("}}").map(|x| x.0.to_string())).collect();
    names.sort();
    names.dedup();
    for n in names.into_iter().filter(|n| n != "baseUrl") {
        let secret = !["username", "client_id"].contains(&n.as_str());
        t.folder.variables.push(Variable { secret, ..Variable::new(n, "") });
    }
    out.spec = Some((o.title, text.into()));
    out.collections.push(t);
    Ok(out)
}

fn request(doc: &Value, op: &Operation, default: &[String], out: &mut Import) -> Request {
    let name = [&op.summary, &op.id].into_iter().find(|n| !n.is_empty()).cloned().unwrap_or_else(|| format!("{} {}", op.method, op.path));
    let mut url = op.path.clone();
    let mut r = Request::default();
    for p in &op.parameters {
        let pair =
            Pair { enabled: p.required || p.place == "path", description: p.description.clone(), ..Pair::new(&p.name, plain(&p.example)) };
        match p.place.as_str() {
            "path" => {
                url = url.replace(&format!("{{{}}}", p.name), &format!(":{}", p.name));
                r.path_params.push(pair);
            }
            "query" => r.params.push(pair),
            "header" if !["accept", "content-type", "authorization"].contains(&p.name.to_lowercase().as_str()) => r.headers.push(pair),
            "cookie" => out.note(Level::Unsupported, &name, format!("The cookie parameter {}", p.name)),
            _ => {}
        }
    }
    r.url = format!("{{{{baseUrl}}}}{url}");
    r.method = op.method.clone();
    let best = op.body.iter().find(|m| m.content_type.contains("json")).or(op.body.first());
    if let Some(m) = best {
        let fields = || m.example.as_object().into_iter().flatten();
        r.body = match m.content_type.as_str() {
            "application/x-www-form-urlencoded" => Body::Form { fields: fields().map(|(k, v)| Pair::new(k, plain(v))).collect() },
            "multipart/form-data" => Body::Multipart {
                parts: fields()
                    .map(|(k, v)| Part {
                        name: k.clone(),
                        value: if v == "<file>" { String::new() } else { plain(v) },
                        file: String::new(),
                        content_type: String::new(),
                        enabled: true,
                    })
                    .collect(),
            },
            t if t.contains("json") => Body::Json { text: serde_json::to_string_pretty(&m.example).unwrap_or_default() },
            t if t.contains("xml") => {
                out.note(Level::Changed, &name, "No example is generated for XML bodies");
                Body::Xml { text: m.example.as_str().unwrap_or("").into() }
            }
            t => Body::Raw { text: plain(&m.example), content_type: t.into() },
        };
        if let (Body::Json { .. }, false) = (&r.body, m.content_type == "application/json" || m.content_type == "*/*") {
            r.headers.push(Pair::new("Content-Type", &m.content_type));
        }
    }
    r.auth = if op.security == default { Auth::Inherit } else { auth_for(doc, &op.security, out, &name) };
    for a in &op.responses {
        let Ok(status) = a.status.parse::<u16>() else { continue };
        let (headers, body) = match a.content.first() {
            Some(m) => (
                vec![Pair::new("Content-Type", &m.content_type)],
                if m.example.is_string() { plain(&m.example) } else { serde_json::to_string_pretty(&m.example).unwrap_or_default() },
            ),
            None => (vec![], String::new()),
        };
        r.examples.push(Example {
            name: if a.description.is_empty() { a.status.clone() } else { a.description.clone() },
            status,
            headers,
            body,
        });
    }
    r.description = op.description.clone();
    r.name = name;
    r
}

fn infer(v: &Value) -> Value {
    match v {
        Value::Null => json!({}),
        Value::Bool(_) => json!({ "type": "boolean" }),
        Value::Number(n) => json!({ "type": if n.is_f64() { "number" } else { "integer" } }),
        Value::String(_) => json!({ "type": "string" }),
        Value::Array(a) => json!({ "type": "array", "items": a.first().map_or(json!({}), infer) }),
        Value::Object(o) => json!({ "type": "object", "properties": o.iter().map(|(k, v)| (k.clone(), infer(v))).collect::<Map<_, _>>() }),
    }
}

/// Describes the saved requests of a collection. It can only know what the requests and their examples
/// show, and the document says so.
pub fn export(w: &Workspace, root: &str) -> Result<Value> {
    let folder = match &w.node(root)?.item {
        Item::Folder(f) => f.clone(),
        Item::Request(_) => return Err(Error::validation("Choose a collection or folder")),
    };
    let mut paths: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
    let (mut security, mut servers) = (Map::new(), vec![]);
    let vars: std::collections::HashMap<String, String> =
        w.folders(root).iter().flat_map(|f| &f.variables).filter(|v| !v.secret).map(|v| (v.name.clone(), v.value.clone())).collect();
    for id in w.requests_below(root) {
        let r = w.request(&id)?;
        if !matches!(r.kind, RequestKind::Http) || !METHODS.contains(&r.method.to_lowercase().as_str()) {
            continue;
        }
        let (server, path) = split_url(&r.url);
        let server = server
            .strip_prefix("{{")
            .and_then(|x| x.strip_suffix("}}"))
            .map_or(server.clone(), |n| vars.get(n).cloned().unwrap_or_default());
        if !server.is_empty() && !servers.contains(&server) {
            servers.push(server);
        }
        let mut path = path.replace("{{", "{").replace("}}", "}");
        for n in crate::prepare::path_param_names(&path) {
            path = path.replace(&format!("/:{n}"), &format!("/{{{n}}}"));
        }
        let names: Vec<String> = path.split('{').skip(1).filter_map(|x| x.split_once('}').map(|y| y.0.to_string())).collect();
        let mut params: Vec<Value> =
            names.iter().map(|n| json!({ "name": n, "in": "path", "required": true, "schema": { "type": "string" } })).collect();
        let mut seen = HashSet::new();
        for (list, place) in [(&r.params, "query"), (&r.headers, "header")] {
            for p in list.iter().filter(|p| {
                !p.name.is_empty() && !["authorization", "content-type", "accept", "cookie"].contains(&p.name.to_lowercase().as_str())
            }) {
                if !seen.insert((place, p.name.clone())) {
                    continue;
                }
                let mut o = json!({ "name": p.name, "in": place, "required": false, "schema": { "type": "string" } });
                if !p.description.is_empty() {
                    o["description"] = p.description.clone().into();
                }
                if !p.value.is_empty() && !p.value.contains("{{") && !crate::redact::is_sensitive(&p.name) {
                    o["example"] = p.value.clone().into();
                }
                params.push(o);
            }
        }
        let mut op = json!({ "summary": r.name, "responses": {} });
        if !params.is_empty() {
            op["parameters"] = params.into();
        }
        if !r.description.is_empty() {
            op["description"] = r.description.clone().into();
        }
        if let Some(t) = w.folders(&id).iter().rev().find(|f| f.id != folder.id && w.folders(&f.id).iter().any(|x| x.id == folder.id)) {
            op["tags"] = json!([t.name]);
        }
        let content = match &r.body {
            Body::Json { text } => serde_json::from_str::<Value>(text)
                .ok()
                .map(|v| json!({ "application/json": { "schema": infer(&v), "example": v } }))
                .or(Some(json!({ "application/json": {} }))),
            Body::Form { fields } => Some(
                json!({ "application/x-www-form-urlencoded": { "schema": { "type": "object", "properties": fields.iter().map(|f| (f.name.clone(), json!({ "type": "string" }))).collect::<Map<_, _>>() } } }),
            ),
            Body::Multipart { parts } => Some(
                json!({ "multipart/form-data": { "schema": { "type": "object", "properties": parts.iter().map(|f| (f.name.clone(), if f.file.is_empty() { json!({ "type": "string" }) } else { json!({ "type": "string", "format": "binary" }) })).collect::<Map<_, _>>() } } }),
            ),
            Body::Xml { .. } => Some(json!({ "application/xml": {} })),
            Body::Text { .. } => Some(json!({ "text/plain": {} })),
            Body::Html { .. } => Some(json!({ "text/html": {} })),
            Body::Raw { content_type, .. } | Body::Binary { content_type, .. } => {
                Some(json!({ if content_type.is_empty() { "application/octet-stream" } else { content_type }: {} }))
            }
            Body::Graphql { .. } => Some(json!({ "application/json": {} })),
            Body::None => None,
        };
        if let Some(c) = content {
            op["requestBody"] = json!({ "content": c });
        }
        for e in &r.examples {
            let kind = e
                .headers
                .iter()
                .find(|h| h.name.eq_ignore_ascii_case("content-type"))
                .map_or("application/json", |h| h.value.split(';').next().unwrap_or("").trim());
            let mut x = json!({ "description": if e.name.is_empty() { "Saved example" } else { &e.name } });
            if !e.body.is_empty() {
                x["content"] = match serde_json::from_str::<Value>(&e.body) {
                    Ok(v) => json!({ kind: { "schema": infer(&v), "example": v } }),
                    Err(_) => json!({ kind: { "example": e.body } }),
                };
            }
            op["responses"][e.status.to_string()] = x;
        }
        if r.examples.is_empty() {
            op["responses"]["default"] = json!({ "description": "No response was saved" });
        }
        let auth = std::iter::once(&r.auth)
            .chain(w.folders(&id).iter().rev().map(|f| &f.auth).collect::<Vec<_>>())
            .find(|a| **a != Auth::Inherit)
            .cloned()
            .unwrap_or(Auth::None);
        if let Some((n, d)) = scheme(&auth) {
            op["security"] = json!([{ n: [] }]);
            security.insert(n.into(), d);
        }
        paths.entry(path).or_default().entry(r.method.to_lowercase()).or_insert(op);
    }
    if paths.is_empty() {
        return Err(Error::validation("There are no HTTP requests to describe"));
    }
    let note = "Generated by BakuAPI from saved requests and examples. It describes what was observed and is not a complete specification.";
    let mut doc = json!({
        "openapi": "3.1.0",
        "info": { "title": folder.name, "version": "0.0.0", "description": if folder.description.is_empty() { note.to_string() } else { format!("{}\n\n{note}", folder.description) }, "x-bakuapi-observed": true },
        "servers": servers.iter().map(|s| json!({ "url": s })).collect::<Vec<_>>(),
        "paths": paths,
    });
    if !security.is_empty() {
        doc["components"] = json!({ "securitySchemes": security });
    }
    Ok(doc)
}
fn split_url(url: &str) -> (String, String) {
    let url = url.split(['?', '#']).next().unwrap_or("");
    let from = url.find("://").map_or(0, |i| i + 3);
    match url[from..].find('/') {
        Some(i) => (url[..from + i].into(), url[from + i..].into()),
        None => (url.into(), "/".into()),
    }
}
fn scheme(a: &Auth) -> Option<(&'static str, Value)> {
    Some(match a {
        Auth::Inherit | Auth::None => return None,
        Auth::Basic { .. } => ("basic", json!({ "type": "http", "scheme": "basic" })),
        Auth::Digest { .. } => ("digest", json!({ "type": "http", "scheme": "digest" })),
        Auth::Bearer { .. } => ("bearer", json!({ "type": "http", "scheme": "bearer" })),
        Auth::ApiKey { name, location, .. } => {
            ("apiKey", json!({ "type": "apiKey", "name": name, "in": if *location == KeyLocation::Query { "query" } else { "header" } }))
        }
        Auth::Mtls { .. } => ("mutualTLS", json!({ "type": "mutualTLS" })),
        Auth::Oauth2(o) => {
            let mut f = json!({ "tokenUrl": o.token_url, "scopes": o.scope.split_whitespace().map(|s| (s.to_string(), json!(""))).collect::<Map<_, _>>() });
            let k = if o.grant == Grant::AuthorizationCode {
                f["authorizationUrl"] = o.auth_url.clone().into();
                "authorizationCode"
            } else {
                "clientCredentials"
            };
            ("oauth2", json!({ "type": "oauth2", "flows": { k: f } }))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemoryStore;

    const SPEC: &str = r##"
openapi: 3.0.3
info: { title: Pets, version: "1" }
servers: [{ url: "https://{env}.pets.test/v1/", variables: { env: { default: api } } }]
security: [{ key: [] }]
paths:
  /pets/{id}:
    parameters: [{ name: id, in: path, required: true, schema: { type: integer, example: 7 } }]
    get:
      operationId: getPet
      summary: Get a pet
      tags: [Pets]
      parameters: [{ name: verbose, in: query, schema: { type: boolean } }]
      responses:
        200: { description: The pet, content: { application/json: { schema: { $ref: "#/components/schemas/Pet" } } } }
    put:
      operationId: putPet
      security: [{ login: [] }]
      requestBody: { content: { application/json: { schema: { $ref: "#/components/schemas/Pet" } } } }
      responses: { "204": { description: Done } }
components:
  securitySchemes:
    key: { type: apiKey, in: header, name: X-Key }
    login: { type: http, scheme: bearer }
  schemas:
    Pet: { type: object, properties: { id: { type: integer, readOnly: true }, name: { type: string }, kind: { enum: [cat, dog] }, born: { type: string, format: date }, parent: { $ref: "#/components/schemas/Pet" } } }
"##;

    #[test]
    fn imports_openapi_3() {
        let i = crate::import::detect(SPEC).unwrap();
        assert_eq!((i.format.as_str(), i.requests()), ("OpenAPI 3.0.3", 2));
        let c = &i.collections[0];
        assert_eq!(c.folder.variables[0], Variable::new("baseUrl", "https://api.pets.test/v1"));
        assert!(c.folder.variables.iter().any(|v| v.name == "key_key" && v.secret), "{:?}", c.folder.variables);
        let ImportNode::Request(put) = &c.children[0] else { panic!("untagged operations stay at the top") };
        let Body::Json { text } = &put.body else { panic!() };
        assert_eq!(
            serde_json::from_str::<Value>(text).unwrap(),
            json!({ "name": "string", "kind": "cat", "born": "2025-01-01", "parent": null })
        );
        assert!(matches!(&put.auth, Auth::Bearer { .. }));
        let ImportNode::Folder(f) = &c.children[1] else { panic!() };
        let ImportNode::Request(get) = &f.children[0] else { panic!() };
        assert_eq!(
            (get.url.as_str(), get.path_params[0].value.as_str(), get.params[0].enabled, &get.auth),
            ("{{baseUrl}}/pets/:id", "7", false, &Auth::Inherit)
        );
        assert_eq!(get.examples[0].status, 200);
        assert!(i.spec.is_some() && validate(&parse(SPEC).unwrap()).is_empty());
    }

    #[test]
    fn imports_swagger_2() {
        let t = r##"{"swagger":"2.0","info":{"title":"T","version":"1"},"host":"a.test","basePath":"/v2","schemes":["https"],
            "paths":{"/x":{"post":{"parameters":[{"in":"body","name":"b","schema":{"$ref":"#/definitions/X"}}],"responses":{"200":{"description":"ok","schema":{"$ref":"#/definitions/X"}}}}},
                     "/f":{"post":{"parameters":[{"in":"formData","name":"n","type":"string"},{"in":"formData","name":"u","type":"file"}],"responses":{"200":{"description":"ok"}}}}},
            "definitions":{"X":{"type":"object","properties":{"n":{"type":"integer"}}}}}"##;
        let i = crate::import::detect(t).unwrap();
        let reqs: Vec<&Request> = i.collections[0]
            .children
            .iter()
            .map(|c| match c {
                ImportNode::Request(r) => r,
                _ => panic!(),
            })
            .collect();
        assert_eq!(reqs[0].body, Body::Json { text: "{\n  \"n\": 0\n}".into() });
        assert!(matches!(&reqs[1].body, Body::Multipart { parts } if parts.len() == 2));
        assert_eq!(i.collections[0].folder.variables[0].value, "https://a.test/v2");
    }

    #[test]
    fn finds_mistakes() {
        let doc = parse("openapi: 3.0.0\ninfo: { title: X }\npaths:\n  /a/{id}:\n    get: { operationId: a, responses: {} }\n    post: { operationId: a, responses: { \"999\": { description: x }, \"200\": { $ref: \"#/nope\" } } }\n").unwrap();
        let text = validate(&doc).iter().map(|i| i.message.clone()).collect::<Vec<_>>().join("\n");
        for m in [
            "version is missing",
            "at least one response",
            "used more than once",
            "999 is not a status code",
            "id is not described",
            "#/nope leads nowhere",
        ] {
            assert!(text.contains(m), "{m}\n---\n{text}");
        }
    }

    #[test]
    fn export_is_valid_and_labelled() {
        let (d, s) = (tempfile::tempdir().unwrap(), MemoryStore::default());
        let mut w = Workspace::create(d.path(), "W").unwrap();
        let i = crate::import::detect(SPEC).unwrap();
        let id = w.import(None, ImportNode::Folder(i.collections[0].clone()), &s).unwrap();
        let doc = export(&w, &id).unwrap();
        assert_eq!(validate(&doc), [], "{doc:#}");
        let o = overview(&doc);
        assert!(o.observed && o.description.contains("not a complete specification"));
        assert_eq!(
            (o.servers[0].as_str(), o.operations.len(), o.operations[0].path.as_str()),
            ("https://api.pets.test/v1", 2, "/pets/{id}")
        );
    }
}

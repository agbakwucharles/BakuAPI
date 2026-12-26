//! Postman collections 2.0 and 2.1, and environments.

use super::{Import, ImportNode, ImportTree, Level, split_query};
use crate::{
    error::{Error, Result},
    model::*,
};
use serde_json::Value;

/// Texts are strings, but numbers and booleans occur as well.
fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    }
}
fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}
fn describe(v: &Value) -> String {
    if v.is_object() { text(&v["content"]) } else { text(v) }
}
fn pairs(v: &Value) -> Vec<Pair> {
    list(v)
        .filter(|p| p.is_object())
        .map(|p| Pair {
            name: text(&p["key"]),
            value: text(&p["value"]),
            enabled: p["disabled"].as_bool() != Some(true),
            description: describe(&p["description"]),
        })
        .collect()
}
fn variables(v: &Value) -> Vec<Variable> {
    let mut seen = std::collections::HashSet::new();
    list(v)
        .map(|x| {
            let name = if x["key"].is_null() { text(&x["id"]) } else { text(&x["key"]) };
            let on = x["enabled"].as_bool().unwrap_or(true) && x["disabled"].as_bool() != Some(true);
            Variable {
                secret: x["type"] == "secret",
                enabled: on && seen.insert(name.clone()),
                description: describe(&x["description"]),
                ..Variable::new(name, text(&x["value"]))
            }
        })
        .filter(|v| !v.name.is_empty())
        .collect()
}

pub fn environment(v: &Value) -> Result<Import> {
    let name = v["name"].as_str().unwrap_or("Imported environment").to_string();
    let l = name.to_lowercase();
    let kind = match () {
        _ if l.contains("prod") || l == "live" => EnvironmentKind::Production,
        _ if l.contains("stag") => EnvironmentKind::Staging,
        _ if l.contains("local") || l.contains("dev") => EnvironmentKind::Local,
        _ if l.contains("test") || l.contains("qa") => EnvironmentKind::Testing,
        _ => EnvironmentKind::Custom,
    };
    let vars = variables(&v["values"]);
    if v["_postman_variable_scope"] == "globals" {
        return Ok(Import { format: "Postman globals".into(), variables: vars, ..Default::default() });
    }
    Ok(Import {
        format: "Postman environment".into(),
        environments: vec![Environment { id: String::new(), name, kind, variables: vars }],
        ..Default::default()
    })
}

pub fn collection(v: &Value) -> Result<Import> {
    let schema = v["info"]["schema"].as_str().unwrap_or("");
    if schema.contains("v1") {
        return Err(
            Error::unsupported("Postman collections of version 1 are not supported").hint("Export the collection again as version 2.1.")
        );
    }
    let mut out =
        Import { format: format!("Postman collection {}", if schema.contains("v2.0") { "2.0" } else { "2.1" }), ..Default::default() };
    let mut t = ImportTree::named(text(&v["info"]["name"]));
    let name = t.folder.name.clone();
    t.folder.description = describe(&v["info"]["description"]);
    t.folder.variables = variables(&v["variable"]);
    t.folder.auth = auth(&v["auth"], &name, &mut out, Auth::None);
    t.folder.scripts = scripts(&v["event"], &name, &mut out);
    t.children = items(&v["item"], &mut out, 0);
    out.collections.push(t);
    Ok(out)
}

fn items(v: &Value, out: &mut Import, depth: usize) -> Vec<ImportNode> {
    if depth > 20 {
        out.note(Level::Unsupported, "Collection", "Folders nested deeper than 20 levels");
        return vec![];
    }
    list(v)
        .map(|i| {
            let name = text(&i["name"]);
            if i["item"].is_array() {
                let mut t = ImportTree::named(name.clone());
                t.folder.description = describe(&i["description"]);
                t.folder.auth = auth(&i["auth"], &name, out, Auth::Inherit);
                t.folder.scripts = scripts(&i["event"], &name, out);
                t.children = items(&i["item"], out, depth + 1);
                ImportNode::Folder(t)
            } else {
                ImportNode::Request(request(i, &name, out))
            }
        })
        .collect()
}

fn request(i: &Value, name: &str, out: &mut Import) -> Request {
    let q = &i["request"];
    let mut r = Request::http(name, "GET", "");
    if let Some(u) = q.as_str() {
        (r.url, r.params) = split_query(u);
        return r;
    }
    r.method = q["method"].as_str().unwrap_or("GET").into();
    r.description = describe(&q["description"]);
    let u = &q["url"];
    (r.url, r.params) = split_query(&u.as_str().map(Into::into).unwrap_or_else(|| address(u)));
    if u["query"].is_array() {
        r.params = pairs(&u["query"]);
    }
    r.path_params = pairs(&u["variable"]);
    r.headers = pairs(&q["header"]);
    r.auth = auth(&q["auth"], name, out, Auth::Inherit);
    r.body = body(&q["body"], &mut r.headers, name, out);
    if matches!(r.body, Body::Graphql { .. }) {
        r.kind = RequestKind::Graphql;
    }
    r.scripts = scripts(&i["event"], name, out);
    if i["protocolProfileBehavior"]["followRedirects"].as_bool() == Some(false) {
        r.options.follow_redirects = Some(false);
    }
    for e in list(&i["response"]).take(20) {
        let Some(status) = e["code"].as_u64().filter(|c| (100..600).contains(c)) else { continue };
        r.examples.push(Example { name: text(&e["name"]), status: status as u16, headers: pairs(&e["header"]), body: text(&e["body"]) });
    }
    r
}
fn address(u: &Value) -> String {
    if let Some(r) = u["raw"].as_str().filter(|r| !r.is_empty()) {
        return r.into();
    }
    let join = |v: &Value, by: &str| {
        v.as_str()
            .map(Into::into)
            .unwrap_or_else(|| list(v).map(|x| if x.is_object() { text(&x["value"]) } else { text(x) }).collect::<Vec<_>>().join(by))
    };
    let (host, path) = (join(&u["host"], "."), join(&u["path"], "/"));
    let protocol = u["protocol"].as_str().map(|p| format!("{p}://")).unwrap_or_default();
    let port = Some(text(&u["port"])).filter(|p| !p.is_empty()).map(|p| format!(":{p}")).unwrap_or_default();
    format!("{protocol}{host}{port}/{path}")
}

fn body(b: &Value, headers: &mut Vec<Pair>, name: &str, out: &mut Import) -> Body {
    if b["disabled"].as_bool() == Some(true) {
        return Body::None;
    }
    match b["mode"].as_str() {
        None => Body::None,
        Some("raw") => {
            let t = text(&b["raw"]);
            let kind = headers.iter().find(|h| h.enabled && h.name.eq_ignore_ascii_case("content-type")).map(|h| h.value.clone());
            let language = b["options"]["raw"]["language"].as_str().unwrap_or("");
            let looks_json = t.trim_start().starts_with(['{', '[']);
            match language {
                "json" => Body::Json { text: t },
                "xml" => Body::Xml { text: t },
                "html" => Body::Html { text: t },
                _ if kind.as_deref().is_some_and(|k| k.contains("json")) || (kind.is_none() && looks_json && language.is_empty()) => {
                    Body::Json { text: t }
                }
                _ if kind.as_deref().is_some_and(|k| k.contains("xml")) => Body::Xml { text: t },
                _ if t.is_empty() => Body::None,
                _ => Body::Text { text: t },
            }
        }
        Some("urlencoded") => Body::Form { fields: pairs(&b["urlencoded"]) },
        Some("graphql") => Body::Graphql {
            query: text(&b["graphql"]["query"]),
            variables: text(&b["graphql"]["variables"]),
            operation: text(&b["graphql"]["operationName"]),
        },
        Some("formdata") => {
            headers.retain(|h| !h.name.eq_ignore_ascii_case("content-type"));
            let parts = list(&b["formdata"])
                .map(|p| {
                    let is_file = p["type"] == "file";
                    let file = p["src"].as_str().or_else(|| p["src"][0].as_str()).unwrap_or("");
                    if is_file {
                        out.note(
                            Level::Changed,
                            name,
                            "Choose the files to upload again. BakuAPI does not read files that an import names.",
                        );
                    }
                    Part {
                        name: text(&p["key"]),
                        value: if is_file { String::new() } else { text(&p["value"]) },
                        file: file.into(),
                        content_type: text(&p["contentType"]),
                        enabled: p["disabled"].as_bool() != Some(true),
                    }
                })
                .collect();
            Body::Multipart { parts }
        }
        Some("file") => {
            out.note(Level::Changed, name, "Choose the file to upload again");
            Body::Binary { path: text(&b["file"]["src"]), content_type: String::new() }
        }
        Some(m) => {
            out.note(Level::Unsupported, name, format!("The body type {m}"));
            Body::None
        }
    }
}

fn auth(a: &Value, name: &str, out: &mut Import, missing: Auth) -> Auth {
    let Some(kind) = a["type"].as_str() else { return missing };
    // Version 2.1 has a list of keys and values, version 2.0 an object.
    let get = |k: &str| -> String {
        let s = &a[kind];
        text(if s.is_array() { list(s).find(|e| e["key"] == k).map_or(&Value::Null, |e| &e["value"]) } else { &s[k] })
    };
    match kind {
        "noauth" => Auth::None,
        "basic" => Auth::Basic { username: get("username"), password: SecretField::text(get("password")) },
        "digest" => Auth::Digest { username: get("username"), password: SecretField::text(get("password")) },
        "bearer" => Auth::Bearer { token: SecretField::text(get("token")), prefix: "Bearer".into() },
        "apikey" => Auth::ApiKey {
            name: get("key"),
            value: SecretField::text(get("value")),
            location: if get("in") == "query" { KeyLocation::Query } else { KeyLocation::Header },
        },
        "oauth2" => {
            let grant = match get("grant_type").as_str() {
                "client_credentials" => Grant::ClientCredentials,
                "" | "authorization_code" | "authorization_code_with_pkce" => Grant::AuthorizationCode,
                g => {
                    out.note(
                        Level::Changed,
                        name,
                        format!("The OAuth grant {g} is not supported. The authorization code grant with PKCE is used instead."),
                    );
                    Grant::AuthorizationCode
                }
            };
            out.note(Level::Changed, name, "OAuth tokens are not imported. Get a new token in the authentication settings.");
            Auth::Oauth2(OAuth2 {
                grant,
                auth_url: get("authUrl"),
                token_url: get("accessTokenUrl"),
                client_id: get("clientId"),
                client_secret: SecretField::text(get("clientSecret")),
                scope: get("scope"),
                client_auth: if get("client_authentication") == "body" { ClientAuth::Body } else { ClientAuth::Basic },
                ..Default::default()
            })
        }
        k => {
            out.note(Level::Unsupported, name, format!("The authentication type {k}"));
            Auth::None
        }
    }
}

/// Scripts for Postman's interface do not run here. They are kept as comments, so nothing is lost,
/// and the most common test becomes a declarative one.
fn scripts(e: &Value, name: &str, out: &mut Import) -> Scripts {
    let mut s = Scripts::default();
    for ev in list(e) {
        let code = ev["script"]["exec"]
            .as_str()
            .map(Into::into)
            .unwrap_or_else(|| list(&ev["script"]["exec"]).map(text).collect::<Vec<_>>().join("\n"));
        if code.trim().is_empty() {
            continue;
        }
        let kept = format!(
            "// Imported from Postman. Rewrite it with the baku.* functions to use it.\n{}",
            code.lines().map(|l| format!("// {l}")).collect::<Vec<_>>().join("\n")
        );
        if ev["listen"] == "prerequest" {
            s.before = kept
        } else {
            s.after = kept
        }
        out.note(Level::Unsupported, name, "Postman scripts do not run in BakuAPI. The script was kept as a comment.");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collection_2_1() {
        let v = serde_json::json!({
            "info": { "name": "Shop", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json" },
            "auth": { "type": "bearer", "bearer": [{ "key": "token", "value": "{{token}}" }] },
            "variable": [{ "key": "base", "value": "https://a.test" }],
            "item": [
                { "name": "Users", "item": [{
                    "name": "Create",
                    "event": [{ "listen": "test", "script": { "exec": ["pm.test('x', () => {})", "2"] } }],
                    "request": {
                        "method": "POST", "header": [{ "key": "X-A", "value": "1", "disabled": true }],
                        "url": { "raw": "{{base}}/users/:id?x=1", "query": [{ "key": "x", "value": "1" }, { "key": "y", "value": null, "disabled": true }], "variable": [{ "key": "id", "value": "7" }] },
                        "body": { "mode": "raw", "raw": "{\"a\": 1}", "options": { "raw": { "language": "json" } } }
                    },
                    "response": [{ "name": "OK", "code": 201, "header": [], "body": "{}" }]
                }] },
                { "name": "Plain", "request": "https://b.test/x?a=b" },
                { "name": "Signed", "request": { "method": "GET", "url": "https://c.test", "auth": { "type": "awsv4", "awsv4": [] } } }
            ]
        });
        let i = super::super::detect(&v.to_string()).unwrap();
        assert_eq!((i.format.as_str(), i.requests()), ("Postman collection 2.1", 3));
        let c = &i.collections[0];
        assert_eq!(c.folder.auth, Auth::Bearer { token: SecretField::text("{{token}}"), prefix: "Bearer".into() });
        let ImportNode::Folder(f) = &c.children[0] else { panic!() };
        let ImportNode::Request(r) = &f.children[0] else { panic!() };
        assert_eq!(
            (r.url.as_str(), r.params.len(), r.params[1].enabled, r.path_params[0].value.as_str()),
            ("{{base}}/users/:id", 2, false, "7")
        );
        assert_eq!(r.body, Body::Json { text: "{\"a\": 1}".into() });
        assert!(r.scripts.after.lines().all(|l| l.starts_with("//")), "imported scripts are inert");
        assert_eq!(r.examples[0].status, 201);
        assert!(i.notes.iter().any(|n| n.message.contains("awsv4")) && i.notes.iter().any(|n| n.message.contains("scripts do not run")));
    }

    #[test]
    fn environments() {
        let i = super::super::detect(r#"{"name":"Production EU","values":[{"key":"a","value":"1","enabled":true},{"key":"k","value":"s","type":"secret"}],"_postman_variable_scope":"environment"}"#).unwrap();
        let e = &i.environments[0];
        assert_eq!((e.kind, e.variables[1].secret, e.variables.len()), (EnvironmentKind::Production, true, 2));
    }
}

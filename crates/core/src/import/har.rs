use super::{Import, ImportNode, ImportTree, Level, body_for, curl::name_for, lift_auth, split_query};
use crate::{error::Result, model::*, redact};
use serde_json::Value;
use std::collections::HashSet;

/// Browser recordings. Repeated requests are imported once, and headers that browsers add are left out.
pub fn parse(v: &Value) -> Result<Import> {
    let mut out = Import { format: format!("HAR {}", v["log"]["version"].as_str().unwrap_or("")).trim().into(), ..Default::default() };
    let mut t = ImportTree::named("Imported from HAR");
    let (mut seen, mut repeated, mut cookies) = (HashSet::new(), 0, 0);
    for e in v["log"]["entries"].as_array().into_iter().flatten() {
        let q = &e["request"];
        let (Some(method), Some(url)) = (q["method"].as_str(), q["url"].as_str()) else { continue };
        let body = q["postData"]["text"].as_str().unwrap_or("");
        if !seen.insert((method, url, body)) {
            repeated += 1;
            continue;
        }
        let (base, params) = split_query(url);
        let mut r = Request { params, ..Request::http(&name_for(method, &base), method, &base) };
        if !["http://", "https://"].iter().any(|s| url.starts_with(s)) {
            out.note(
                Level::Unsupported,
                &r.name,
                format!("Addresses such as {} are not imported", url.chars().take(20).collect::<String>()),
            );
            continue;
        }
        for h in q["headers"].as_array().into_iter().flatten() {
            let (n, x) = (h["name"].as_str().unwrap_or(""), h["value"].as_str().unwrap_or(""));
            let l = n.to_ascii_lowercase();
            const BROWSER: &[&str] = &[
                "host",
                "connection",
                "content-length",
                "accept-encoding",
                "user-agent",
                "origin",
                "referer",
                "dnt",
                "priority",
                "pragma",
                "cache-control",
                "te",
                "upgrade-insecure-requests",
                "accept-language",
            ];
            if n.is_empty() || l.starts_with(':') || l.starts_with("sec-") || BROWSER.contains(&l.as_str()) {
                continue;
            }
            if l == "cookie" {
                cookies += 1;
                continue;
            }
            r.headers.push(Pair::new(n, x));
        }
        if let Some(p) = q["postData"].as_object() {
            let kind = p.get("mimeType").and_then(Value::as_str).unwrap_or("");
            if kind.starts_with("multipart/") {
                let parts = p.get("params").and_then(Value::as_array).into_iter().flatten().map(|x| Part {
                    name: x["name"].as_str().unwrap_or("").into(),
                    value: x["value"].as_str().unwrap_or("").into(),
                    file: String::new(),
                    content_type: x["contentType"].as_str().unwrap_or("").into(),
                    enabled: true,
                });
                r.body = Body::Multipart { parts: parts.collect() };
                out.note(Level::Changed, &r.name, "Recordings do not contain uploaded files. Choose them again.");
                r.headers.retain(|h| !h.name.eq_ignore_ascii_case("content-type"));
            } else {
                r.body = body_for(kind, body.into());
                if !matches!(r.body, Body::Raw { .. }) {
                    r.headers.retain(|h| !h.name.eq_ignore_ascii_case("content-type"));
                }
            }
        }
        lift_auth(&mut r);
        let a = &e["response"];
        let text = a["content"]["text"].as_str().unwrap_or("");
        if let Some(status) = a["status"].as_u64().filter(|s| {
            (100..600).contains(s) && !text.is_empty() && text.len() < 200_000 && a["content"]["encoding"].as_str() != Some("base64")
        }) {
            let kind = a["content"]["mimeType"].as_str().unwrap_or("");
            r.examples.push(Example {
                name: "Recorded response".into(),
                status: status as u16,
                headers: vec![Pair::new("Content-Type", kind)],
                body: text.into(),
            });
        }
        t.children.push(ImportNode::Request(r));
    }
    if repeated > 0 {
        out.note(Level::Changed, "Recording", format!("{repeated} repeated requests were imported once"));
    }
    if cookies > 0 {
        out.note(Level::Unsupported, "Recording", format!("The cookies of {cookies} requests were left out, because they are credentials"));
    }
    let hidden = t
        .children
        .iter()
        .filter(|c| matches!(c, ImportNode::Request(r) if r.headers.iter().chain(&r.params).any(|h| redact::is_sensitive(&h.name))))
        .count();
    if hidden > 0 {
        out.note(Level::Changed, "Recording", format!("{hidden} requests have headers or parameters that look like credentials. Move them to secret variables before you share the workspace."));
    }
    out.collections.push(t);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recording() {
        let entry = r#"{"request":{"method":"POST","url":"https://a.test/x?y=1","headers":[{"name":":authority","value":"a.test"},{"name":"Cookie","value":"sid=secret"},{"name":"X-A","value":"1"},{"name":"Content-Type","value":"application/json"}],"postData":{"mimeType":"application/json","text":"{\"a\":1}"}},"response":{"status":200,"content":{"mimeType":"application/json","text":"{}"}}}"#;
        let v = serde_json::from_str(&format!(r#"{{"log":{{"version":"1.2","entries":[{entry},{entry}]}}}}"#)).unwrap();
        let i = parse(&v).unwrap();
        assert_eq!(i.requests(), 1);
        let ImportNode::Request(r) = &i.collections[0].children[0] else { panic!() };
        assert_eq!((r.name.as_str(), r.headers.clone(), r.examples.len()), ("POST /x", vec![Pair::new("X-A", "1")], 1));
        assert!(!serde_json::to_string(&i).unwrap().contains("sid=secret"));
        assert_eq!(i.notes.len(), 2);
    }
}

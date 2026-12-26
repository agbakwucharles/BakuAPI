//! Reads the formats of other tools. Importing only produces documents. Nothing is sent, no shell is
//! involved and scripts stay blocked until the user has approved them.

mod bundle;
mod curl;
mod har;
mod postman;

pub use bundle::{Bundle, export_bundle};
pub use curl::parse as curl;

use crate::{
    error::{Error, Result},
    model::*,
};
use serde::{Deserialize, Serialize};

pub const MAX_INPUT: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "node", rename_all = "snake_case")]
pub enum ImportNode {
    Folder(ImportTree),
    Request(Request),
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ImportTree {
    pub folder: Folder,
    #[serde(default)]
    pub children: Vec<ImportNode>,
}
impl ImportTree {
    pub fn named(name: impl Into<String>) -> Self {
        Self { folder: Folder { name: name.into(), ..Default::default() }, children: vec![] }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Works, but differs from the original
    Changed,
    /// Left out
    Unsupported,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub level: Level,
    /// The item it is about
    pub item: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Import {
    /// For people, such as "Postman collection 2.1"
    pub format: String,
    pub collections: Vec<ImportTree>,
    pub environments: Vec<Environment>,
    pub mocks: Vec<Mock>,
    pub variables: Vec<Variable>,
    pub notes: Vec<Note>,
    /// The document itself, when it should be kept in the workspace: name and text
    pub spec: Option<(String, String)>,
}
impl Import {
    pub fn note(&mut self, level: Level, item: &str, message: impl Into<String>) {
        let n = Note { level, item: item.into(), message: message.into() };
        if self.notes.len() < 2000 && !self.notes.contains(&n) {
            self.notes.push(n);
        }
    }
    pub fn requests(&self) -> usize {
        fn count(n: &ImportNode) -> usize {
            match n {
                ImportNode::Request(_) => 1,
                ImportNode::Folder(t) => t.children.iter().map(count).sum(),
            }
        }
        self.collections.iter().flat_map(|c| &c.children).map(count).sum()
    }
    pub fn scripts(&self) -> usize {
        fn own(s: &Scripts) -> usize {
            (!s.before.is_empty()) as usize + (!s.after.is_empty()) as usize
        }
        fn count(t: &ImportTree) -> usize {
            own(&t.folder.scripts)
                + t.children
                    .iter()
                    .map(|c| match c {
                        ImportNode::Request(r) => own(&r.scripts),
                        ImportNode::Folder(t) => count(t),
                    })
                    .sum::<usize>()
        }
        self.collections.iter().map(count).sum()
    }
}

/// Recognizes the format from the content. File names are not trusted.
pub fn detect(text: &str) -> Result<Import> {
    if text.len() > MAX_INPUT {
        return Err(Error::validation("The file is larger than 64 MB"));
    }
    let text = text.trim_start_matches('\u{FEFF}').trim();
    if text.is_empty() {
        return Err(Error::validation("There is nothing to import"));
    }
    if text.starts_with("curl ") || text.starts_with("curl.exe ") || text.starts_with("$ curl ") {
        let (r, notes) = curl::parse(text)?;
        let mut t = ImportTree::named("Imported from cURL");
        t.children.push(ImportNode::Request(r));
        return Ok(Import { format: "cURL command".into(), collections: vec![t], notes, ..Default::default() });
    }
    let v = crate::openapi::parse(text)?;
    if v["bakuapi_bundle"].is_number() {
        return bundle::parse(text);
    }
    if v["openapi"].is_string() || v["swagger"].is_string() {
        return crate::openapi::import(&v, text);
    }
    if v["log"]["entries"].is_array() {
        return har::parse(&v);
    }
    if v["info"]["schema"].as_str().is_some_and(|s| s.contains("postman")) || v["info"]["_postman_id"].is_string() {
        return postman::collection(&v);
    }
    if v["values"].is_array() && (v["_postman_variable_scope"].is_string() || v["name"].is_string()) {
        return postman::environment(&v);
    }
    Err(Error::unsupported("The format is not recognized").hint("Supported are Postman collections (2.0 and 2.1) and environments, OpenAPI 3 and Swagger 2 documents, HAR files, cURL commands and BakuAPI exports."))
}

/// Splits a query off the URL into editable parameters.
pub(crate) fn split_query(url: &str) -> (String, Vec<Pair>) {
    let (base, fragment) = url.split_once('#').map_or((url, String::new()), |(a, f)| (a, format!("#{f}")));
    let Some((path, query)) = base.split_once('?') else { return (url.into(), vec![]) };
    let params = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| p.split_once('=').map_or_else(|| Pair::new(p, ""), |(n, v)| Pair::new(n, v)))
        .collect();
    (format!("{path}{fragment}"), params)
}

/// A body text with its media type as the matching editor
pub(crate) fn body_for(content_type: &str, text: String) -> Body {
    let t = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let looks_json = || serde_json::from_str::<serde::de::IgnoredAny>(&text).is_ok() && text.trim_start().starts_with(['{', '[']);
    match t.as_str() {
        _ if t.ends_with("/json") || t.ends_with("+json") => Body::Json { text },
        "application/x-www-form-urlencoded" => {
            Body::Form { fields: url::form_urlencoded::parse(text.as_bytes()).map(|(n, v)| Pair::new(n, v)).collect() }
        }
        "text/html" => Body::Html { text },
        _ if t.ends_with("/xml") || t.ends_with("+xml") => Body::Xml { text },
        "text/plain" => Body::Text { text },
        "" if looks_json() => Body::Json { text },
        "" => Body::Text { text },
        _ => Body::Raw { text, content_type: content_type.into() },
    }
}

/// Moves an Authorization header into the authentication settings, where the credential is stored safely.
pub(crate) fn lift_auth(r: &mut Request) {
    let Some(i) = r.headers.iter().position(|h| h.enabled && h.name.eq_ignore_ascii_case("authorization")) else { return };
    let v = r.headers[i].value.clone();
    let Some((scheme, rest)) = v.split_once(' ') else { return };
    let auth = if scheme.eq_ignore_ascii_case("bearer") {
        Auth::Bearer { token: SecretField::text(rest.trim()), prefix: "Bearer".into() }
    } else if scheme.eq_ignore_ascii_case("basic") {
        use base64::Engine as _;
        let Some(plain) = base64::prelude::BASE64_STANDARD.decode(rest.trim()).ok().and_then(|b| String::from_utf8(b).ok()) else { return };
        let (u, p) = plain.split_once(':').unwrap_or((&plain, ""));
        Auth::Basic { username: u.into(), password: SecretField::text(p) }
    } else {
        return;
    };
    r.auth = auth;
    r.headers.remove(i);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_input_is_refused() {
        for t in ["", "hello", "{}", "[1,2]", "{\"a\":", "wget https://x"] {
            assert!(detect(t).is_err(), "{t}");
        }
    }
    #[test]
    fn yaml_bombs_are_refused() {
        let mut t = "a: &a [x,x,x,x,x,x,x,x,x]\n".to_string();
        for (p, n) in "abcdefghij".chars().zip("bcdefghijk".chars()) {
            t.push_str(&format!("{n}: &{n} [*{p},*{p},*{p},*{p},*{p},*{p},*{p},*{p},*{p}]\n"));
        }
        assert!(detect(&t).is_err());
    }
}

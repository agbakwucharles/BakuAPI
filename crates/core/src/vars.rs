//! `{{variable}}` resolution.
//!
//! The first layer that has a name wins. From strongest to weakest: values set by scripts, the row of
//! a data file, request, folders from the inside out, environment, collection, workspace, global.
//! `\{{name}}` is sent as `{{name}}`.

use crate::{
    error::{Error, ErrorKind, Result},
    secrets::{Secret, SecretStore, variable_key},
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashMap},
    sync::LazyLock,
};
use zeroize::Zeroizing;

static TOKEN: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(\\?)\{\{\s*([$\w][\w.\-]*)\s*\}\}").expect("valid"));
const MAX_DEPTH: usize = 16;
const MAX_LEN: usize = 64 * 1024 * 1024;

/// Whether the text is nothing but one reference, so it is safe to keep in a file.
pub fn is_reference(s: &str) -> bool {
    TOKEN.find(s).is_some_and(|m| m.start() == 0 && m.end() == s.len() && !s.starts_with('\\'))
}

#[derive(Debug, Clone)]
pub enum Value {
    Plain(String),
    /// Key in the credential store
    Secret(String),
}
#[derive(Debug, Clone, Default)]
pub struct Layer {
    pub label: String,
    pub values: HashMap<String, Value>,
}
impl Layer {
    pub fn new(label: impl Into<String>, workspace: &str, scope: &str, vars: &[crate::model::Variable]) -> Self {
        let values = vars
            .iter()
            .filter(|v| v.enabled && !v.name.is_empty())
            .map(|v| {
                // A secret with a value was typed but not saved yet.
                let value = if v.secret && v.value.is_empty() {
                    Value::Secret(variable_key(workspace, scope, &v.name))
                } else {
                    Value::Plain(v.value.clone())
                };
                (v.name.clone(), value)
            })
            .collect();
        Self { label: label.into(), values }
    }
    pub fn plain(label: impl Into<String>, values: impl IntoIterator<Item = (String, String)>) -> Self {
        Self { label: label.into(), values: values.into_iter().map(|(k, v)| (k, Value::Plain(v))).collect() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Used {
    pub name: String,
    pub source: String,
    /// `None` for secrets, which are never shown.
    pub value: Option<String>,
    pub secret: bool,
    pub error: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Send,
    /// Secrets become `<name>` and unknown names stay as they are. For previews and generated code.
    Mask,
}

pub struct Resolver<'a> {
    layers: &'a [Layer],
    store: &'a dyn SecretStore,
    pub mode: Mode,
    pub used: BTreeMap<String, Used>,
    /// Every secret value that was inserted, for redaction.
    pub secrets: Vec<Secret>,
}

impl<'a> Resolver<'a> {
    pub fn new(layers: &'a [Layer], store: &'a dyn SecretStore, mode: Mode) -> Self {
        Self { layers, store, mode, used: BTreeMap::new(), secrets: vec![] }
    }

    pub fn text(&mut self, input: &str) -> String {
        self.expand(input, &mut vec![])
    }

    fn expand(&mut self, input: &str, stack: &mut Vec<String>) -> String {
        if !input.contains("{{") {
            return input.into();
        }
        let mut out = String::with_capacity(input.len());
        let mut at = 0;
        for m in TOKEN.captures_iter(input) {
            let all = m.get(0).expect("whole match");
            out.push_str(&input[at..all.start()]);
            at = all.end();
            if !m[1].is_empty() {
                out.push_str(&all.as_str()[1..]);
            } else {
                out.push_str(&self.lookup(&m[2], stack).unwrap_or_else(|| all.as_str().into()));
            }
            if out.len() > MAX_LEN {
                self.fail(&m[2], "expands to more than 64 MB");
                return String::new();
            }
        }
        out.push_str(&input[at..]);
        out
    }

    fn fail(&mut self, name: &str, why: &str) {
        self.used
            .insert(name.into(), Used { name: name.into(), source: String::new(), value: None, secret: false, error: Some(why.into()) });
    }

    fn lookup(&mut self, name: &str, stack: &mut Vec<String>) -> Option<String> {
        if let Some(d) = name.strip_prefix('$') {
            let v = dynamic(d);
            match &v {
                Some(v) => {
                    let u = Used { name: name.into(), source: "Dynamic".into(), value: Some(v.clone()), secret: false, error: None };
                    self.used.insert(name.into(), u);
                }
                None => self.fail(name, "is not a known dynamic variable"),
            }
            return v;
        }
        if stack.iter().any(|s| s == name) || stack.len() >= MAX_DEPTH {
            self.fail(name, "refers to itself");
            return None;
        }
        let Some((label, value)) = self.layers.iter().find_map(|l| l.values.get(name).map(|v| (l.label.clone(), v.clone()))) else {
            self.fail(name, "is not defined in this scope");
            return None;
        };
        match value {
            Value::Secret(_) if self.mode == Mode::Mask => {
                self.used.insert(name.into(), Used { name: name.into(), source: label, value: None, secret: true, error: None });
                Some(format!("<{name}>"))
            }
            Value::Secret(key) => match self.store.get(&key) {
                Ok(Some(v)) => {
                    self.secrets.push(v.clone());
                    self.used.insert(name.into(), Used { name: name.into(), source: label, value: None, secret: true, error: None });
                    Some(v.to_string())
                }
                Ok(None) => {
                    self.fail(name, "is a secret without a value on this computer");
                    None
                }
                Err(e) => {
                    self.fail(name, &format!("could not be read: {e}"));
                    None
                }
            },
            Value::Plain(raw) => {
                stack.push(name.into());
                let v = self.expand(&raw, stack);
                stack.pop();
                let leaks = self.secrets.iter().any(|s| s.len() > 3 && v.contains(s.as_str()));
                self.used.entry(name.into()).or_insert(Used {
                    name: name.into(),
                    source: label,
                    value: (!leaks).then(|| v.clone()),
                    secret: leaks,
                    error: None,
                });
                Some(v)
            }
        }
    }

    pub fn secret_text(&mut self, input: &str) -> Secret {
        let v = Zeroizing::new(self.text(input));
        if self.mode == Mode::Send && !v.is_empty() {
            self.secrets.push(v.clone());
        }
        v
    }

    /// Fails with every problem at once, so the user can fix them in one go.
    pub fn check(&self) -> Result<()> {
        let bad: Vec<String> = self.used.values().filter_map(|u| u.error.as_ref().map(|e| format!("{{{{{}}}}} {e}", u.name))).collect();
        if bad.is_empty() {
            return Ok(());
        }
        Err(Error::new(ErrorKind::Variables, bad.join("; "))
            .hint("Define it in the active environment, the collection or the workspace. Write \\{{name}} to send the braces themselves."))
    }
}

pub const DYNAMIC: &[(&str, &str)] = &[
    ("$uuid", "Random UUID"),
    ("$timestamp", "Unix time in seconds"),
    ("$timestampMs", "Unix time in milliseconds"),
    ("$isoTimestamp", "Current time, ISO 8601"),
    ("$date", "Current date, YYYY-MM-DD"),
    ("$randomInt", "Whole number from 0 to 999999"),
    ("$randomHex", "16 random hexadecimal characters"),
    ("$randomString", "12 random letters and digits"),
    ("$randomEmail", "Address at example.com"),
    ("$randomBoolean", "true or false"),
];

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    getrandom::fill(&mut b).expect("system random source");
    b
}
fn dynamic(name: &str) -> Option<String> {
    let now = chrono::Utc::now();
    let word = |n: usize| -> String {
        const SET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
        random::<16>().iter().take(n).map(|b| SET[*b as usize % SET.len()] as char).collect()
    };
    Some(match name {
        "uuid" | "guid" => crate::new_id(),
        "timestamp" => now.timestamp().to_string(),
        "timestampMs" => now.timestamp_millis().to_string(),
        "isoTimestamp" => crate::now(),
        "date" => now.format("%Y-%m-%d").to_string(),
        "randomInt" => (u32::from_le_bytes(random()) % 1_000_000).to_string(),
        "randomHex" => random::<8>().iter().map(|b| format!("{b:02x}")).collect(),
        "randomString" => word(12),
        "randomEmail" => format!("{}@example.com", word(10)),
        "randomBoolean" => (random::<1>()[0] & 1 == 0).to_string(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemoryStore;

    fn layers() -> Vec<Layer> {
        let l = |label: &str, v: &[(&str, &str)]| Layer::plain(label, v.iter().map(|(a, b)| (a.to_string(), b.to_string())));
        vec![
            l("Request", &[("id", "7")]),
            l("Environment", &[("host", "api.test"), ("base", "https://{{host}}/v1")]),
            l("Global", &[("host", "global.test"), ("id", "1"), ("a", "{{b}}"), ("b", "{{a}}")]),
        ]
    }

    #[test]
    fn strongest_layer_wins_and_values_nest() {
        let (l, s) = (layers(), MemoryStore::default());
        let mut r = Resolver::new(&l, &s, Mode::Send);
        assert_eq!(r.text("{{base}}/users/{{ id }}"), "https://api.test/v1/users/7");
        assert_eq!(r.used["host"].source, "Environment");
        assert_eq!(r.text(r"\{{id}} {{ not a var }}"), "{{id}} {{ not a var }}");
        r.check().unwrap();
    }

    #[test]
    fn reports_every_problem() {
        let (l, s) = (layers(), MemoryStore::default());
        let mut r = Resolver::new(&l, &s, Mode::Send);
        r.text("{{nope}} {{a}} {{$what}}");
        let e = r.check().unwrap_err();
        assert_eq!(e.kind, ErrorKind::Variables);
        for part in ["{{nope}} is not defined", "refers to itself", "{{$what}} is not a known"] {
            assert!(e.message.contains(part), "{}", e.message);
        }
    }

    #[test]
    fn secrets_are_tracked_masked_and_reported_when_missing() {
        let s = MemoryStore::default();
        s.set("w/var/env/token", "s3cret-value").unwrap();
        let mut token = crate::model::Variable::new("token", "");
        token.secret = true;
        let mut gone = token.clone();
        gone.name = "gone".into();
        let l = vec![Layer::new("Environment", "w", "env", &[token, gone, crate::model::Variable::new("header", "Bearer {{token}}")])];
        let mut r = Resolver::new(&l, &s, Mode::Send);
        assert_eq!(r.text("{{header}}"), "Bearer s3cret-value");
        assert!(r.used.values().all(|u| u.value.is_none() && u.secret), "a value that contains a secret is not shown either");
        r.text("{{gone}}");
        assert!(r.check().unwrap_err().message.contains("without a value on this computer"));
        assert_eq!(Resolver::new(&l, &s, Mode::Mask).text("{{header}} {{x}}"), "Bearer <token> {{x}}");
    }

    #[test]
    fn dynamic_values() {
        for (n, _) in DYNAMIC {
            assert!(dynamic(&n[1..]).is_some_and(|v| !v.is_empty()), "{n}");
        }
        assert!(is_reference("{{ a }}") && !is_reference("x{{a}}") && !is_reference("{{a}}{{b}}") && !is_reference(r"\{{a}}"));
    }
}

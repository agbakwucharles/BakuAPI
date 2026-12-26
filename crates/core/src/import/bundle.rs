//! A whole workspace in one JSON file. Credentials are never part of it.

use super::{Import, ImportNode, ImportTree, Level};
use crate::{
    error::{Error, Result},
    model::*,
    redact,
    workspace::Workspace,
};
use serde::{Deserialize, Serialize};

const VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bundle {
    pub bakuapi_bundle: u32,
    pub name: String,
    pub exported: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<Variable>,
    #[serde(default)]
    pub collections: Vec<ImportTree>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub environments: Vec<Environment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mocks: Vec<Mock>,
}

/// Everything, or only one collection or folder. Returns how many literal credentials were removed.
pub fn export_bundle(w: &Workspace, only: Option<&str>) -> Result<(Bundle, usize)> {
    let mut removed = 0;
    let mut collections = vec![];
    let roots = match only {
        Some(id) => vec![id.to_string()],
        None => w.children(None).iter().map(|n| n.item.id().to_string()).collect(),
    };
    for id in roots {
        let mut t = match w.export_node(&id, None)? {
            ImportNode::Folder(t) => t,
            ImportNode::Request(r) => ImportTree { children: vec![ImportNode::Request(r.clone())], ..ImportTree::named(r.name) },
        };
        clean(&mut t, &mut removed);
        collections.push(t);
    }
    let mut strip = |vars: &[Variable]| -> Vec<Variable> {
        let mut vars = vars.to_vec();
        for v in &mut vars {
            // A credential in an ordinary variable is recognized by its name.
            if !v.value.is_empty() && (v.secret || (redact::is_sensitive(&v.name) && !v.value.contains("{{"))) {
                v.value = String::new();
                v.secret = true;
                removed += 1;
            }
        }
        vars
    };
    let all = only.is_none();
    let b = Bundle {
        bakuapi_bundle: VERSION,
        name: w.manifest.item.name.clone(),
        exported: crate::now(),
        variables: if all { strip(&w.manifest.item.variables) } else { vec![] },
        environments: if all {
            w.environments.iter().map(|e| Environment { variables: strip(&e.item.variables), ..e.item.clone() }).collect()
        } else {
            vec![]
        },
        mocks: if all { w.mocks.iter().map(|m| m.item.clone()).collect() } else { vec![] },
        collections,
    };
    Ok((b, removed))
}

fn clean(t: &mut ImportTree, removed: &mut usize) {
    let mut i = Item::Folder(std::mem::take(&mut t.folder));
    *removed += redact::item(&mut i);
    if let Item::Folder(f) = i {
        t.folder = f;
    }
    for c in &mut t.children {
        match c {
            ImportNode::Folder(t) => clean(t, removed),
            ImportNode::Request(r) => {
                let mut i = Item::Request(std::mem::take(r));
                *removed += redact::item(&mut i);
                if let Item::Request(x) = i {
                    *r = x;
                }
            }
        }
    }
}

pub fn parse(text: &str) -> Result<Import> {
    let b: Bundle = serde_json::from_str(text).map_err(|e| Error::validation(format!("The BakuAPI export is damaged: {e}")))?;
    if b.bakuapi_bundle != VERSION {
        return Err(Error::unsupported(format!(
            "This export has version {}. This version of BakuAPI reads version {VERSION}.",
            b.bakuapi_bundle
        )));
    }
    let mut out = Import {
        format: "BakuAPI export".into(),
        collections: b.collections,
        environments: b.environments,
        mocks: b.mocks,
        variables: b.variables,
        ..Default::default()
    };
    // New ids, so the import never replaces something that exists.
    out.environments.iter_mut().for_each(|e| e.id.clear());
    out.mocks.iter_mut().for_each(|m| m.id.clear());
    let secrets = out.environments.iter().flat_map(|e| &e.variables).chain(&out.variables).filter(|v| v.secret).count();
    if secrets > 0 {
        out.note(
            Level::Changed,
            "Export",
            format!("{secrets} secret variables have no value. Exports never contain them, so enter them again."),
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemoryStore;

    #[test]
    fn exports_without_credentials_and_imports_again() {
        let (d, s) = (tempfile::tempdir().unwrap(), MemoryStore::default());
        let mut w = Workspace::create(d.path(), "W").unwrap();
        let mut f = Folder { name: "C".into(), ..Default::default() };
        f.auth = Auth::Basic { username: "u".into(), password: SecretField::text("sekret-1") };
        let c = w.add(None, Item::Folder(f), &s).unwrap();
        let mut r = Request::http("R", "GET", "https://a.test");
        r.headers = vec![Pair::new("X-Api-Key", "sekret-2"), Pair::new("X-Token", "{{t}}")];
        w.add(Some(&c), Item::Request(r), &s).unwrap();
        let e = Environment {
            name: "E".into(),
            variables: vec![Variable::new("api_token", "sekret-3"), Variable::new("url", "x")],
            ..Default::default()
        };
        w.save_environment(e, None, &s).unwrap();
        let (b, removed) = export_bundle(&w, None).unwrap();
        let text = serde_json::to_string_pretty(&b).unwrap();
        assert!(!text.contains("sekret"), "{text}");
        assert!(removed >= 2 && text.contains("{{t}}"));
        let i = super::super::detect(&text).unwrap();
        assert_eq!((i.requests(), i.environments.len(), i.environments[0].id.as_str()), (1, 1, ""));
    }
}

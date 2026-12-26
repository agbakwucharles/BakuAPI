//! File-backed workspaces. The files are the only source of truth: nothing in here is copied to a
//! database, so there is nothing to synchronize.
//!
//! ```text
//! bakuapi.yaml                       workspace: name, variables, defaults
//! environments/<name>.yaml
//! mocks/<name>.yaml
//! specs/<name>.yaml|json             imported OpenAPI documents, unchanged
//! collections/<collection>/folder.yaml
//! collections/<collection>/<folder>/folder.yaml
//! collections/<collection>/<folder>/<request>.request.yaml
//! ```
//!
//! Every document has a revision, a hash of its file. A write names the revision it is based on and is
//! refused if the file changed in the meantime, for example through a Git checkout.

use crate::{
    error::{Error, Result},
    import::{ImportNode, ImportTree},
    model::*,
    secrets::{SecretStore, auth_key, variable_key},
};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
};

pub const MANIFEST: &str = "bakuapi.yaml";
const FOLDER: &str = "folder.yaml";
const REQUEST: &str = ".request.yaml";
const MAX_FILE: u64 = 32 * 1024 * 1024;
const MAX_DEPTH: usize = 24;

#[derive(Debug, Clone, Serialize)]
pub struct Node {
    pub item: Item,
    pub parent: Option<String>,
    /// The folder of a folder, the file of a request
    #[serde(skip)]
    pub path: PathBuf,
    pub revision: String,
}
#[derive(Debug, Clone, Serialize)]
pub struct Document<T> {
    pub item: T,
    #[serde(skip)]
    pub path: PathBuf,
    pub revision: String,
}
/// A file that could not be read. It is left alone.
#[derive(Debug, Clone, Serialize)]
pub struct Problem {
    pub file: String,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct Workspace {
    pub root: PathBuf,
    pub manifest: Document<Manifest>,
    pub nodes: BTreeMap<String, Node>,
    pub environments: Vec<Document<Environment>>,
    pub mocks: Vec<Document<Mock>>,
    pub problems: Vec<Problem>,
}

pub trait Doc: Serialize + DeserializeOwned + Clone {
    const DIR: &'static str;
    fn id(&mut self) -> &mut String;
    fn name(&self) -> &str;
    fn list(w: &Workspace) -> &Vec<Document<Self>>;
}
impl Doc for Environment {
    const DIR: &'static str = "environments";
    fn id(&mut self) -> &mut String {
        &mut self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn list(w: &Workspace) -> &Vec<Document<Self>> {
        &w.environments
    }
}
impl Doc for Mock {
    const DIR: &'static str = "mocks";
    fn id(&mut self) -> &mut String {
        &mut self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn list(w: &Workspace) -> &Vec<Document<Self>> {
        &w.mocks
    }
}

fn revision(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().take(8).map(|b| format!("{b:02x}")).collect()
}

fn read<T: DeserializeOwned>(path: &Path) -> Result<(T, String)> {
    if std::fs::metadata(path)?.len() > MAX_FILE {
        return Err(Error::validation("The file is larger than 32 MB"));
    }
    let bytes = std::fs::read(path)?;
    // A misspelled field must not be ignored, because the next save would drop it.
    let mut unknown = None;
    let value = serde_ignored::deserialize(serde_norway::Deserializer::from_slice(&bytes), |p| {
        unknown.get_or_insert_with(|| p.to_string());
    })
    .map_err(|e| Error::validation(format!("Invalid YAML: {e}")))?;
    if let Some(field) = unknown {
        return Err(Error::validation(format!("Unknown field {field}. It is misspelled or comes from a newer version of BakuAPI")));
    }
    Ok((value, revision(&bytes)))
}

/// Writes next to the target and renames, so a crash never leaves half a file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().ok_or_else(|| Error::internal("A file needs a folder"))?;
    std::fs::create_dir_all(dir)?;
    let mut tmp = tempfile::Builder::new().prefix(".bakuapi-").tempfile_in(dir)?;
    std::io::Write::write_all(&mut tmp, bytes)?;
    tmp.as_file().sync_all()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Temporary files are private. Workspace files follow the usual default, or what the file had.
        let mode = std::fs::metadata(path).map_or(0o644, |m| m.permissions().mode());
        std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(mode))?;
    }
    tmp.persist(path).map_err(|e| Error::from(e.error))?;
    Ok(())
}
fn write<T: Serialize>(path: &Path, value: &T) -> Result<String> {
    let text = serde_norway::to_string(value).map_err(|e| Error::internal(e.to_string()))?;
    write_atomic(path, text.as_bytes())?;
    Ok(revision(text.as_bytes()))
}

/// A file name that is valid on Linux, macOS and Windows.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
        if out.len() > 60 {
            break;
        }
    }
    let s = out.trim_matches('-').to_string();
    let reserved = ["con", "prn", "aux", "nul", "folder"].contains(&s.as_str())
        || (s.len() == 4 && (s.starts_with("com") || s.starts_with("lpt")) && s.ends_with(|c: char| c.is_ascii_digit()));
    match s.as_str() {
        "" => "item".into(),
        _ if reserved => format!("{s}-1"),
        _ => s,
    }
}
fn free(dir: &Path, name: &str, suffix: &str, own: Option<&Path>) -> PathBuf {
    let base = slug(name);
    (1..)
        .map(|n| dir.join(if n == 1 { format!("{base}{suffix}") } else { format!("{base}-{n}{suffix}") }))
        .find(|p| Some(p.as_path()) == own || std::fs::symlink_metadata(p).is_err())
        .expect("an unused name")
}
fn entries(dir: &Path) -> Vec<(PathBuf, std::fs::FileType)> {
    let mut v: Vec<_> =
        std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| Some((e.path(), e.file_type().ok()?))).collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}
fn named(p: &Path) -> &str {
    p.file_name().and_then(|n| n.to_str()).unwrap_or("")
}

impl Workspace {
    pub fn create(root: &Path, name: &str) -> Result<Self> {
        if name.trim().is_empty() {
            return Err(Error::validation("A workspace needs a name"));
        }
        let file = root.join(MANIFEST);
        if file.exists() {
            return Err(Error::conflict("This folder already contains a workspace. Open it instead."));
        }
        let m = Manifest { format: FORMAT.into(), id: crate::new_id(), name: name.trim().into(), ..Default::default() };
        write(&file, &m)?;
        Self::open(root)
    }

    pub fn open(root: &Path) -> Result<Self> {
        let root = root.canonicalize().map_err(|_| Error::not_found(format!("There is no folder at {}", root.display())))?;
        let path = root.join(MANIFEST);
        if !path.is_file() {
            return Err(Error::not_found(format!("{} is not a BakuAPI workspace: it has no {MANIFEST}", root.display())));
        }
        let (manifest, rev) = read::<Manifest>(&path)?;
        if manifest.format != FORMAT {
            return Err(Error::unsupported(format!(
                "This workspace uses the format \"{}\". This version supports \"{FORMAT}\".",
                manifest.format
            ))
            .hint("Update BakuAPI to open it."));
        }
        if manifest.id.is_empty() {
            return Err(Error::validation(format!("{MANIFEST} has no id")));
        }
        let mut w = Self {
            manifest: Document { item: manifest, path, revision: rev },
            root,
            nodes: BTreeMap::new(),
            environments: vec![],
            mocks: vec![],
            problems: vec![],
        };
        w.environments = w.load_docs();
        w.mocks = w.load_docs();
        w.load_dir(&w.root.join("collections"), None, 0);
        Ok(w)
    }

    pub fn reload(&mut self) -> Result<()> {
        *self = Self::open(&self.root)?;
        Ok(())
    }

    pub fn id(&self) -> &str {
        &self.manifest.item.id
    }

    fn relative(&self, p: &Path) -> String {
        p.strip_prefix(&self.root).unwrap_or(p).to_string_lossy().replace('\\', "/")
    }
    fn problem(&mut self, p: &Path, message: impl Into<String>) {
        let file = self.relative(p);
        self.problems.push(Problem { file, message: message.into() });
    }

    fn load_docs<T: Doc>(&mut self) -> Vec<Document<T>> {
        let mut out: Vec<Document<T>> = vec![];
        let mut seen = HashSet::new();
        for (path, kind) in entries(&self.root.join(T::DIR)) {
            if !kind.is_file() || !named(&path).ends_with(".yaml") || named(&path).starts_with('.') {
                continue;
            }
            match read::<T>(&path) {
                Ok((mut item, revision)) => {
                    if item.id().is_empty() || !seen.insert(item.id().clone()) {
                        *item.id() = self.derived_id(&path);
                    }
                    out.push(Document { item, path, revision });
                }
                Err(e) => self.problem(&path, e.message),
            }
        }
        out.sort_by_key(|d| d.item.name().to_lowercase());
        out
    }

    /// Copying a file by hand duplicates its id. The copy gets a stable id from its path instead.
    fn derived_id(&self, path: &Path) -> String {
        format!("path-{}", revision(self.relative(path).as_bytes()))
    }

    fn load_dir(&mut self, dir: &Path, parent: Option<&str>, depth: usize) {
        if depth > MAX_DEPTH {
            return self.problem(dir, "Folders are nested too deeply");
        }
        for (path, kind) in entries(dir) {
            // Symbolic links are skipped, so a workspace cannot reach outside its folder.
            if named(&path).starts_with('.') || kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                let file = path.join(FOLDER);
                let (mut f, rev) = match file.is_file().then(|| read::<Folder>(&file)) {
                    Some(Ok(v)) => v,
                    Some(Err(e)) => {
                        self.problem(&file, e.message);
                        (Folder { name: named(&path).into(), ..Default::default() }, String::new())
                    }
                    None => (Folder { name: named(&path).into(), ..Default::default() }, String::new()),
                };
                if f.id.is_empty() || self.nodes.contains_key(&f.id) {
                    f.id = self.derived_id(&path);
                }
                let id = f.id.clone();
                let node = Node { item: Item::Folder(f), parent: parent.map(Into::into), path: path.clone(), revision: rev };
                self.nodes.insert(id.clone(), node);
                self.load_dir(&path, Some(&id), depth + 1);
            } else if parent.is_some() && named(&path).ends_with(REQUEST) {
                match read::<Request>(&path) {
                    Ok((mut r, revision)) => {
                        if r.id.is_empty() || self.nodes.contains_key(&r.id) {
                            r.id = self.derived_id(&path);
                        }
                        self.nodes.insert(r.id.clone(), Node { item: Item::Request(r), parent: parent.map(Into::into), path, revision });
                    }
                    Err(e) => self.problem(&path, e.message),
                }
            }
        }
    }

    pub fn node(&self, id: &str) -> Result<&Node> {
        self.nodes.get(id).ok_or_else(|| Error::not_found("This item no longer exists"))
    }
    pub fn request(&self, id: &str) -> Result<&Request> {
        match &self.node(id)?.item {
            Item::Request(r) => Ok(r),
            Item::Folder(_) => Err(Error::validation("This is a folder, not a request")),
        }
    }
    pub fn children(&self, parent: Option<&str>) -> Vec<&Node> {
        let mut v: Vec<&Node> = self.nodes.values().filter(|n| n.parent.as_deref() == parent).collect();
        v.sort_by(|a, b| a.item.order().total_cmp(&b.item.order()).then_with(|| a.item.name().cmp(b.item.name())));
        v
    }
    /// The folders around an item, outermost first. For a folder, the folder itself is the last one.
    pub fn folders(&self, id: &str) -> Vec<&Folder> {
        let mut out = vec![];
        let mut at = self.nodes.get(id);
        while let Some(n) = at {
            if let Item::Folder(f) = &n.item {
                out.push(f);
            }
            at = n.parent.as_deref().and_then(|p| self.nodes.get(p));
        }
        out.reverse();
        out
    }
    /// Requests below a folder in display order, or the request itself.
    pub fn requests_below(&self, id: &str) -> Vec<String> {
        match self.nodes.get(id).map(|n| &n.item) {
            Some(Item::Request(_)) => vec![id.into()],
            Some(Item::Folder(_)) => self.children(Some(id)).iter().flat_map(|n| self.requests_below(n.item.id())).collect(),
            None => vec![],
        }
    }
    /// `Collection / Folder / Request`
    pub fn label(&self, id: &str) -> String {
        let mut names: Vec<&str> = self.folders(id).iter().map(|f| f.name.as_str()).collect();
        if let Some(Item::Request(r)) = self.nodes.get(id).map(|n| &n.item) {
            names.push(&r.name);
        }
        names.join(" / ")
    }
    pub fn environment(&self, id: &str) -> Result<&Environment> {
        self.environments.iter().map(|d| &d.item).find(|e| e.id == id).ok_or_else(|| Error::not_found("This environment no longer exists"))
    }

    fn unchanged(path: &Path, expected: Option<&str>) -> Result<()> {
        let Some(expected) = expected else { return Ok(()) };
        let actual = std::fs::read(path).map(|b| revision(&b)).unwrap_or_default();
        if actual == expected {
            return Ok(());
        }
        Err(Error::conflict("The file was changed outside BakuAPI since you opened it")
            .hint("Reload to see the new version, or save again to overwrite it."))
    }

    fn next_order(&self, parent: Option<&str>) -> f64 {
        self.children(parent).last().map_or(0.0, |n| n.item.order()).floor() + 1.0
    }
    fn dir_of(&self, parent: Option<&str>) -> Result<PathBuf> {
        match parent {
            None => Ok(self.root.join("collections")),
            Some(p) => match self.node(p)? {
                Node { item: Item::Folder(_), path, .. } => Ok(path.clone()),
                _ => Err(Error::validation("Requests cannot contain other items")),
            },
        }
    }

    /// Adds an item and returns its id. Literal credentials go to the credential store.
    pub fn add(&mut self, parent: Option<&str>, item: Item, store: &dyn SecretStore) -> Result<String> {
        let id = self.add_quietly(parent, item, store)?;
        self.reload()?;
        Ok(id)
    }
    fn add_quietly(&mut self, parent: Option<&str>, mut item: Item, store: &dyn SecretStore) -> Result<String> {
        if item.name().trim().is_empty() {
            return Err(Error::validation("A name is required"));
        }
        if parent.is_none() && matches!(item, Item::Request(_)) {
            return Err(Error::validation("A request must be in a collection"));
        }
        let dir = self.dir_of(parent)?;
        *item.id_mut() = crate::new_id();
        *item.order_mut() = self.next_order(parent);
        self.extract(&mut item, store)?;
        let (path, rev) = match &item {
            Item::Folder(f) => {
                let path = free(&dir, &f.name, "", None);
                let rev = write(&path.join(FOLDER), f)?;
                (path, rev)
            }
            Item::Request(r) => {
                let path = free(&dir, &r.name, REQUEST, None);
                let rev = write(&path, r)?;
                (path, rev)
            }
        };
        let id = item.id().to_string();
        self.nodes.insert(id.clone(), Node { item, parent: parent.map(Into::into), path, revision: rev });
        Ok(id)
    }

    /// Moves literal credentials from the item into the credential store.
    fn extract(&self, item: &mut Item, store: &dyn SecretStore) -> Result<()> {
        let (ws, id) = (self.id().to_string(), item.id().to_string());
        for (name, field) in item.auth_mut().secrets_mut() {
            if let Some(v) = field.literal() {
                store.set(&auth_key(&ws, &id, name), v)?;
                *field = SecretField::Stored { stored: true };
            }
        }
        extract_variables(&ws, &id, item.variables_mut(), store)
    }

    /// Saves an item. Its file follows its name. Returns the new revision.
    pub fn save(&mut self, mut item: Item, expected: Option<&str>, store: &dyn SecretStore) -> Result<String> {
        let old = self.node(item.id())?.clone();
        if std::mem::discriminant(&old.item) != std::mem::discriminant(&item) {
            return Err(Error::validation("A folder cannot become a request"));
        }
        if item.name().trim().is_empty() {
            return Err(Error::validation("A name is required"));
        }
        *item.order_mut() = old.item.order();
        let dir = old.path.parent().ok_or_else(|| Error::internal("Invalid path"))?.to_path_buf();
        let rev = match &item {
            Item::Folder(_) => {
                Self::unchanged(&old.path.join(FOLDER), expected)?;
                self.extract(&mut item, store)?;
                let Item::Folder(f) = &item else { unreachable!() };
                let mut path = old.path.clone();
                if f.name != old.item.name() {
                    path = free(&dir, &f.name, "", Some(&old.path));
                    if path != old.path {
                        std::fs::rename(&old.path, &path)?;
                    }
                }
                write(&path.join(FOLDER), f)?
            }
            Item::Request(_) => {
                Self::unchanged(&old.path, expected)?;
                self.extract(&mut item, store)?;
                let Item::Request(r) = &item else { unreachable!() };
                let mut path = old.path.clone();
                if r.name != old.item.name() {
                    path = free(&dir, &r.name, REQUEST, Some(&old.path));
                    if path != old.path && old.path.exists() {
                        std::fs::rename(&old.path, &path)?;
                    }
                }
                write(&path, r)?
            }
        };
        self.reload()?;
        Ok(rev)
    }

    fn set_order(&self, id: &str, order: f64) -> Result<()> {
        let mut n = self.node(id)?.clone();
        *n.item.order_mut() = order;
        match &n.item {
            Item::Folder(f) => write(&n.path.join(FOLDER), f)?,
            Item::Request(r) => write(&n.path, r)?,
        };
        Ok(())
    }

    /// Puts an item into `parent`, in front of `before` or at the end.
    pub fn move_to(&mut self, id: &str, parent: Option<&str>, before: Option<&str>) -> Result<()> {
        let node = self.node(id)?.clone();
        if before == Some(id) {
            return Ok(());
        }
        if parent.is_none() && matches!(node.item, Item::Request(_)) {
            return Err(Error::validation("A request must be in a collection"));
        }
        let mut at = parent;
        while let Some(p) = at {
            if p == id {
                return Err(Error::validation("A folder cannot be moved into itself"));
            }
            at = self.node(p)?.parent.as_deref();
        }
        if node.parent.as_deref() != parent {
            let dir = self.dir_of(parent)?;
            let suffix = if matches!(node.item, Item::Folder(_)) { "" } else { REQUEST };
            std::fs::rename(&node.path, free(&dir, node.item.name(), suffix, None))?;
            self.reload()?;
        }
        let siblings: Vec<(String, f64)> =
            self.children(parent).iter().filter(|n| n.item.id() != id).map(|n| (n.item.id().to_string(), n.item.order())).collect();
        let at = before.and_then(|b| siblings.iter().position(|s| s.0 == b)).unwrap_or(siblings.len());
        let low = if at == 0 { None } else { siblings.get(at - 1).map(|s| s.1) };
        let high = siblings.get(at).map(|s| s.1);
        // Usually one file changes. Siblings are only renumbered when there is no number in between.
        let order = match (low, high) {
            (None, None) => 1.0,
            (Some(l), None) => l.floor() + 1.0,
            (None, Some(h)) => h - 1.0,
            (Some(l), Some(h)) => (l + h) / 2.0,
        };
        if low.is_some_and(|l| order <= l) || high.is_some_and(|h| order >= h) {
            for (i, (s, _)) in siblings.iter().enumerate() {
                self.set_order(s, (if i < at { i + 1 } else { i + 2 }) as f64)?;
            }
            self.set_order(id, (at + 1) as f64)?;
        } else {
            self.set_order(id, order)?;
        }
        self.reload()
    }

    /// Removes the item's own files. Anything else in the folders stays.
    pub fn delete(&mut self, id: &str) -> Result<()> {
        self.delete_files(id)?;
        self.reload()
    }
    fn delete_files(&self, id: &str) -> Result<()> {
        let node = self.node(id)?;
        if matches!(node.item, Item::Request(_)) {
            return Ok(std::fs::remove_file(&node.path)?);
        }
        for c in self.children(Some(id)) {
            self.delete_files(c.item.id())?;
        }
        let file = node.path.join(FOLDER);
        if file.exists() {
            std::fs::remove_file(file)?;
        }
        // Fails when something else is in there, which is intended.
        let _ = std::fs::remove_dir(&node.path);
        Ok(())
    }

    /// Copies an item next to the original, with its stored credentials.
    pub fn duplicate(&mut self, id: &str, store: &dyn SecretStore) -> Result<String> {
        let node = self.node(id)?.clone();
        let tree = self.export_node(id, Some(store))?;
        let tree = match tree {
            ImportNode::Request(mut r) => {
                r.name = format!("{} copy", r.name);
                ImportNode::Request(r)
            }
            ImportNode::Folder(mut t) => {
                t.folder.name = format!("{} copy", t.folder.name);
                ImportNode::Folder(t)
            }
        };
        let new = self.import(node.parent.as_deref(), tree, store)?;
        let next = {
            let list = self.children(node.parent.as_deref());
            let at = list.iter().position(|n| n.item.id() == id).unwrap_or(0);
            list.get(at + 1).map(|n| n.item.id().to_string())
        };
        if next.as_deref() != Some(new.as_str()) {
            self.move_to(&new, node.parent.as_deref(), next.as_deref())?;
        }
        Ok(new)
    }

    /// An item with everything below it. With `store`, credentials are filled in.
    pub fn export_node(&self, id: &str, store: Option<&dyn SecretStore>) -> Result<ImportNode> {
        let mut item = self.node(id)?.item.clone();
        if let Some(store) = store {
            for (name, field) in item.auth_mut().secrets_mut() {
                if matches!(field, SecretField::Stored { .. }) {
                    *field = store.get(&auth_key(self.id(), id, name))?.map(|v| SecretField::text(v.as_str())).unwrap_or_default();
                }
            }
            for v in item.variables_mut().iter_mut().filter(|v| v.secret) {
                v.value = store.get(&variable_key(self.id(), id, &v.name))?.map(|s| s.to_string()).unwrap_or_default();
            }
        }
        Ok(match item {
            Item::Request(r) => ImportNode::Request(r),
            Item::Folder(folder) => {
                let children = self.children(Some(id)).iter().map(|n| self.export_node(n.item.id(), store)).collect::<Result<_>>()?;
                ImportNode::Folder(ImportTree { folder, children })
            }
        })
    }

    pub fn import(&mut self, parent: Option<&str>, node: ImportNode, store: &dyn SecretStore) -> Result<String> {
        let id = self.import_quietly(parent, node, store, 0)?;
        self.reload()?;
        Ok(id)
    }
    fn import_quietly(&mut self, parent: Option<&str>, node: ImportNode, store: &dyn SecretStore, depth: usize) -> Result<String> {
        if depth > MAX_DEPTH {
            return Err(Error::validation("Folders are nested too deeply"));
        }
        let unnamed = |n: &mut String, d: &str| {
            if n.trim().is_empty() {
                *n = d.into()
            }
        };
        match node {
            ImportNode::Request(mut r) => {
                unnamed(&mut r.name, "Untitled request");
                self.add_quietly(parent, Item::Request(r), store)
            }
            ImportNode::Folder(mut t) => {
                unnamed(&mut t.folder.name, "Untitled folder");
                let id = self.add_quietly(parent, Item::Folder(t.folder), store)?;
                for c in t.children {
                    self.import_quietly(Some(&id), c, store, depth + 1)?;
                }
                Ok(id)
            }
        }
    }

    pub fn save_manifest(&mut self, mut m: Manifest, expected: Option<&str>, store: &dyn SecretStore) -> Result<String> {
        if m.name.trim().is_empty() {
            return Err(Error::validation("A workspace needs a name"));
        }
        Self::unchanged(&self.manifest.path, expected)?;
        m.id = self.id().into();
        m.format = FORMAT.into();
        extract_variables(&m.id, "workspace", &mut m.variables, store)?;
        let rev = write(&self.manifest.path, &m)?;
        self.reload()?;
        Ok(rev)
    }

    /// Creates (empty id) or saves an environment or mock server, and returns its id.
    pub fn save_doc<T: Doc>(&mut self, mut doc: T, expected: Option<&str>) -> Result<String> {
        if doc.name().trim().is_empty() {
            return Err(Error::validation("A name is required"));
        }
        let dir = self.root.join(T::DIR);
        let id = doc.id().clone();
        if id.is_empty() {
            *doc.id() = crate::new_id();
            write(&free(&dir, doc.name(), ".yaml", None), &doc)?;
        } else {
            let mut own = doc.clone();
            let old = T::list(self)
                .iter()
                .find(|d| d.item.clone().id() == own.id())
                .ok_or_else(|| Error::not_found("This item no longer exists"))?;
            Self::unchanged(&old.path, expected)?;
            let mut path = old.path.clone();
            if old.item.name() != doc.name() {
                path = free(&dir, doc.name(), ".yaml", Some(&old.path));
                if path != old.path {
                    std::fs::rename(&old.path, &path)?;
                }
            }
            write(&path, &doc)?;
        }
        self.reload()?;
        Ok(doc.id().clone())
    }
    pub fn save_environment(&mut self, mut e: Environment, expected: Option<&str>, store: &dyn SecretStore) -> Result<String> {
        if e.id.is_empty() {
            // The credential store needs the id, so the file is created first, without values.
            let mut bare = e.clone();
            bare.variables.iter_mut().filter(|v| v.secret).for_each(|v| v.value.clear());
            e.id = self.save_doc(bare, None)?;
            extract_variables(self.id(), &e.id, &mut e.variables, store)?;
            return Ok(e.id);
        }
        extract_variables(self.id(), &e.id, &mut e.variables, store)?;
        self.save_doc(e, expected)
    }
    pub fn delete_doc<T: Doc>(&mut self, id: &str) -> Result<()> {
        let path = T::list(self)
            .iter()
            .find(|d| d.item.clone().id() == id)
            .map(|d| d.path.clone())
            .ok_or_else(|| Error::not_found("This item no longer exists"))?;
        std::fs::remove_file(path)?;
        self.reload()
    }

    /// Every credential that files say is stored: key, and a label for people.
    pub fn secret_keys(&self) -> Vec<(String, String)> {
        let mut out = vec![];
        let ws = self.id();
        let vars = |scope: &str, label: &str, list: &[Variable], out: &mut Vec<(String, String)>| {
            out.extend(list.iter().filter(|v| v.secret).map(|v| (variable_key(ws, scope, &v.name), format!("{label}: {}", v.name))));
        };
        vars("workspace", "Workspace", &self.manifest.item.variables, &mut out);
        for e in &self.environments {
            vars(&e.item.id, &e.item.name, &e.item.variables, &mut out);
        }
        for (id, n) in &self.nodes {
            let mut item = n.item.clone();
            vars(id, &self.label(id), item.variables_mut(), &mut out);
            for (name, f) in item.auth_mut().secrets_mut() {
                if matches!(f, SecretField::Stored { .. }) {
                    out.push((auth_key(ws, id, name), format!("{}: {}", self.label(id), name.replace('_', " "))));
                }
            }
        }
        out
    }

    /// A path from a document, relative to the workspace or absolute. The flag tells whether the file
    /// is inside the workspace after following links. Files outside need the user's approval.
    pub fn resolve_file(&self, path: &str) -> Result<(PathBuf, bool)> {
        let p = Path::new(path);
        let full = if p.is_absolute() { p.to_path_buf() } else { self.root.join(p) };
        let full = full.canonicalize().map_err(|_| Error::not_found(format!("There is no file at {path}")))?;
        let inside = full.starts_with(&self.root);
        Ok((full, inside))
    }

    pub fn specs(&self) -> Vec<String> {
        entries(&self.root.join("specs"))
            .into_iter()
            .filter(|(p, k)| k.is_file() && [".yaml", ".yml", ".json"].iter().any(|e| named(p).ends_with(e)) && !named(p).starts_with('.'))
            .map(|(p, _)| named(&p).to_string())
            .collect()
    }
    fn spec_path(&self, name: &str) -> Result<PathBuf> {
        if self.specs().iter().any(|s| s == name) {
            Ok(self.root.join("specs").join(name))
        } else {
            Err(Error::not_found("This specification no longer exists"))
        }
    }
    pub fn read_spec(&self, name: &str) -> Result<String> {
        let p = self.spec_path(name)?;
        if std::fs::metadata(&p)?.len() > MAX_FILE {
            return Err(Error::validation("The specification is larger than 32 MB"));
        }
        Ok(std::fs::read_to_string(p)?)
    }
    pub fn add_spec(&self, name: &str, text: &str) -> Result<String> {
        let suffix = if text.trim_start().starts_with('{') { ".json" } else { ".yaml" };
        let path = free(&self.root.join("specs"), name, suffix, None);
        write_atomic(&path, text.as_bytes())?;
        Ok(named(&path).into())
    }
    pub fn delete_spec(&self, name: &str) -> Result<()> {
        Ok(std::fs::remove_file(self.spec_path(name)?)?)
    }

    /// Removes the files that BakuAPI wrote, and the folders that are empty afterwards.
    pub fn delete_all(mut self) -> Result<()> {
        for id in self.children(None).iter().map(|n| n.item.id().to_string()).collect::<Vec<_>>() {
            self.delete(&id)?;
        }
        let docs = self.environments.iter().map(|d| &d.path).chain(self.mocks.iter().map(|d| &d.path));
        for p in docs {
            std::fs::remove_file(p)?;
        }
        for s in self.specs() {
            self.delete_spec(&s)?;
        }
        std::fs::remove_file(&self.manifest.path)?;
        for d in ["collections", "environments", "mocks", "specs", ""] {
            let _ = std::fs::remove_dir(self.root.join(d));
        }
        Ok(())
    }
}

pub fn extract_variables(ws: &str, scope: &str, vars: &mut [Variable], store: &dyn SecretStore) -> Result<()> {
    let mut seen = HashSet::new();
    for v in vars.iter_mut() {
        if v.enabled && !v.name.is_empty() && !seen.insert(v.name.clone()) {
            return Err(Error::validation(format!("The variable {} is defined twice", v.name)));
        }
        if v.secret && !v.value.is_empty() {
            store.set(&variable_key(ws, scope, &v.name), &v.value)?;
            v.value = String::new();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ErrorKind, secrets::MemoryStore};

    fn setup() -> (tempfile::TempDir, Workspace, MemoryStore) {
        let d = tempfile::tempdir().unwrap();
        let w = Workspace::create(d.path(), "Shop").unwrap();
        (d, w, MemoryStore::default())
    }
    fn folder(n: &str) -> Item {
        Item::Folder(Folder { name: n.into(), ..Default::default() })
    }
    fn req(n: &str) -> Item {
        Item::Request(Request::http(n, "GET", "https://x.test"))
    }
    fn names(w: &Workspace, p: Option<&str>) -> Vec<String> {
        w.children(p).iter().map(|n| n.item.name().to_string()).collect()
    }
    fn all_text(dir: &Path) -> String {
        entries(dir)
            .into_iter()
            .map(|(p, k)| if k.is_dir() { all_text(&p) } else { std::fs::read_to_string(p).unwrap_or_default() })
            .collect()
    }

    #[test]
    fn files_are_readable_and_survive_a_reload() {
        let (d, mut w, s) = setup();
        let c = w.add(None, folder("User API"), &s).unwrap();
        let mut r = Request::http("Create user", "POST", "{{baseUrl}}/users");
        r.body = Body::Json { text: "{\n  \"name\": \"Ada\"\n}".into() };
        w.add(Some(&c), Item::Request(r.clone()), &s).unwrap();
        let file = d.path().join("collections/user-api/create-user.request.yaml");
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("text: |-") && text.contains("    \"name\": \"Ada\""), "bodies stay readable:\n{text}");
        let w = Workspace::open(d.path()).unwrap();
        let id = w.requests_below(&c)[0].clone();
        assert_eq!(w.request(&id).unwrap().body, r.body);
        assert_eq!(w.label(&id), "User API / Create user");
    }

    #[test]
    fn credentials_never_reach_a_file() {
        let (d, mut w, s) = setup();
        let mut f = Folder { name: "C".into(), ..Default::default() };
        f.auth = Auth::Bearer { token: SecretField::text("tok-literal-123"), prefix: "Bearer".into() };
        let mut v = Variable::new("pw", "var-literal-456");
        v.secret = true;
        f.variables = vec![v.clone()];
        let id = w.add(None, Item::Folder(f), &s).unwrap();
        w.save_environment(Environment { name: "Prod".into(), variables: vec![v], ..Default::default() }, None, &s).unwrap();
        let text = all_text(d.path());
        assert!(!text.contains("literal"), "{text}");
        assert_eq!(s.get(&auth_key(w.id(), &id, "token")).unwrap().unwrap().as_str(), "tok-literal-123");
        assert_eq!(w.secret_keys().len(), 3);
        let copy = w.duplicate(&id, &s).unwrap();
        assert_eq!(s.get(&auth_key(w.id(), &copy, "token")).unwrap().unwrap().as_str(), "tok-literal-123");
        assert!(!all_text(d.path()).contains("literal"));
    }

    #[test]
    fn refuses_to_overwrite_outside_changes() {
        let (_d, mut w, s) = setup();
        let c = w.add(None, folder("C"), &s).unwrap();
        let id = w.add(Some(&c), req("A"), &s).unwrap();
        let n = w.node(&id).unwrap().clone();
        std::fs::write(&n.path, "name: Changed by git\nmethod: GET\nurl: x\n").unwrap();
        let e = w.save(n.item.clone(), Some(&n.revision), &s).unwrap_err();
        assert_eq!(e.kind, ErrorKind::Conflict);
        assert!(std::fs::read_to_string(&n.path).unwrap().contains("Changed by git"));
        w.save(n.item, None, &s).unwrap();
    }

    #[test]
    fn rename_move_order_and_delete() {
        let (d, mut w, s) = setup();
        let c = w.add(None, folder("C"), &s).unwrap();
        let sub = w.add(Some(&c), folder("Sub"), &s).unwrap();
        let ids: Vec<String> = ["A", "B", "D"].iter().map(|n| w.add(Some(&c), req(n), &s).unwrap()).collect();
        w.move_to(&ids[2], Some(&c), Some(&ids[0])).unwrap();
        assert_eq!(names(&w, Some(&c)), ["Sub", "D", "A", "B"]);
        for _ in 0..70 {
            w.move_to(&ids[1], Some(&c), Some(&ids[0])).unwrap();
            w.move_to(&ids[0], Some(&c), Some(&ids[1])).unwrap();
        }
        assert_eq!(names(&w, Some(&c)), ["Sub", "D", "A", "B"], "still exact after the gaps are used up");
        w.move_to(&ids[0], Some(&sub), None).unwrap();
        assert_eq!(names(&w, Some(&sub)), ["A"]);
        assert!(w.move_to(&c, Some(&sub), None).is_err());
        assert!(w.move_to(&ids[0], None, None).is_err());

        let mut item = w.node(&ids[0]).unwrap().item.clone();
        *item.name_mut() = "Zed: v2?".into();
        w.save(item, None, &s).unwrap();
        assert!(d.path().join("collections/c/sub/zed-v2.request.yaml").exists());

        std::fs::write(d.path().join("collections/c/sub/notes.md"), "mine").unwrap();
        w.delete(&c).unwrap();
        assert!(w.nodes.keys().all(|k| k.starts_with("path-")), "only the folder with the foreign file is left");
        assert!(d.path().join("collections/c/sub/notes.md").exists());
    }

    #[test]
    fn copes_with_broken_and_copied_files() {
        let (d, mut w, s) = setup();
        let c = w.add(None, folder("C"), &s).unwrap();
        let id = w.add(Some(&c), req("A"), &s).unwrap();
        let p = w.node(&id).unwrap().path.clone();
        std::fs::copy(&p, p.with_file_name("b.request.yaml")).unwrap();
        std::fs::write(p.with_file_name("bad.request.yaml"), "name: [").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("/", d.path().join("collections/c/link")).unwrap();
        w.reload().unwrap();
        assert_eq!(w.requests_below(&c).len(), 2);
        assert_eq!(w.problems.len(), 1);
        std::fs::write(p.with_file_name("bad.request.yaml"), "name: Typo\ntests:\n- subject: status\n  value: '200'\n").unwrap();
        w.reload().unwrap();
        assert!(w.problems[0].message.contains("Unknown field tests.0.value"), "{}", w.problems[0].message);
        let first = w.nodes.keys().cloned().collect::<Vec<_>>();
        w.reload().unwrap();
        assert_eq!(first, w.nodes.keys().cloned().collect::<Vec<_>>(), "ids of copies are stable");
        std::fs::write(d.path().join(MANIFEST), "format: bakuapi/9\nid: x\n").unwrap();
        assert_eq!(Workspace::open(d.path()).unwrap_err().kind, ErrorKind::Unsupported);
    }

    #[test]
    fn names_are_safe_on_every_system() {
        assert_eq!(slug("../../etc/passwd"), "etc-passwd");
        assert_eq!(slug("CON"), "con-1");
        assert_eq!(slug("???"), "item");
        assert_eq!(slug("Größe & Maß"), "größe-maß");
    }

    #[test]
    fn files_outside_are_recognized() {
        let (d, w, _) = setup();
        std::fs::write(d.path().join("a.bin"), "x").unwrap();
        assert!(w.resolve_file("a.bin").unwrap().1);
        let other = tempfile::NamedTempFile::new().unwrap();
        assert!(!w.resolve_file(other.path().to_str().unwrap()).unwrap().1);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(other.path(), d.path().join("link")).unwrap();
            assert!(!w.resolve_file("link").unwrap().1);
        }
    }
}

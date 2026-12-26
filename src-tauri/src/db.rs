//! SQLite holds what belongs to this computer: known workspaces, history, approvals, favorites, runs,
//! monitors and settings. The content of workspaces is never copied here.

use bakuapi_core::{Error, ErrorKind, Result, model::Variable, runner::Report};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{path::Path, sync::Mutex};

/// Each entry moves the database one version forward. Entries are never changed after a release.
const MIGRATIONS: &[&str] = &["
CREATE TABLE kv (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE workspaces (id TEXT PRIMARY KEY, path TEXT NOT NULL UNIQUE, name TEXT NOT NULL, opened TEXT NOT NULL);
CREATE TABLE approvals (kind TEXT NOT NULL, value TEXT NOT NULL, at TEXT NOT NULL, PRIMARY KEY (kind, value)) WITHOUT ROWID;
CREATE TABLE favorites (workspace TEXT NOT NULL, item TEXT NOT NULL, PRIMARY KEY (workspace, item)) WITHOUT ROWID;
CREATE TABLE history (
  id INTEGER PRIMARY KEY, workspace TEXT NOT NULL, at TEXT NOT NULL, item TEXT, name TEXT NOT NULL, method TEXT NOT NULL,
  url TEXT NOT NULL, status INTEGER, ms REAL, size INTEGER, error TEXT, environment TEXT, request TEXT NOT NULL
);
CREATE INDEX history_by_workspace ON history (workspace, id DESC);
CREATE TABLE runs (id INTEGER PRIMARY KEY, workspace TEXT NOT NULL, at TEXT NOT NULL, name TEXT NOT NULL, report TEXT NOT NULL);
CREATE INDEX runs_by_workspace ON runs (workspace, id DESC);
CREATE TABLE monitors (
  id TEXT PRIMARY KEY, workspace TEXT NOT NULL, item TEXT NOT NULL, environment TEXT, seconds INTEGER NOT NULL, enabled INTEGER NOT NULL
);
CREATE TABLE checks (
  monitor TEXT NOT NULL REFERENCES monitors (id) ON DELETE CASCADE, at INTEGER NOT NULL, ok INTEGER NOT NULL, status INTEGER, ms REAL, error TEXT
);
CREATE INDEX checks_by_monitor ON checks (monitor, at DESC);
"];
const KEEP_RUNS: u32 = 100;
const KEEP_CHECKS: u32 = 5000;

pub struct Db(Mutex<Connection>);

fn db(e: rusqlite::Error) -> Error {
    Error::new(ErrorKind::Database, format!("Database error: {e}"))
}

#[derive(Debug, Clone, Serialize)]
pub struct Known {
    pub id: String,
    pub path: String,
    pub name: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub id: i64,
    pub at: String,
    pub item: Option<String>,
    pub name: String,
    pub method: String,
    pub url: String,
    pub status: Option<u16>,
    pub ms: Option<f64>,
    pub size: Option<u64>,
    pub error: Option<String>,
    pub environment: Option<String>,
}
#[derive(Debug, Clone, Serialize)]
pub struct RunSummary {
    pub id: i64,
    pub at: String,
    pub name: String,
    pub environment: Option<String>,
    pub passed: usize,
    pub failed: usize,
    pub tests_failed: usize,
    pub duration_ms: u64,
    pub stopped: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Monitor {
    #[serde(default)]
    pub id: String,
    pub workspace: String,
    pub item: String,
    pub environment: Option<String>,
    pub seconds: u32,
    pub enabled: bool,
}
#[derive(Debug, Clone, Serialize)]
pub struct Check {
    /// Unix milliseconds
    pub at: i64,
    pub ok: bool,
    pub status: Option<u16>,
    pub ms: Option<f64>,
    pub error: Option<String>,
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        Self::setup(Connection::open(path).map_err(db)?)
    }
    pub fn memory() -> Result<Self> {
        Self::setup(Connection::open_in_memory().map_err(db)?)
    }
    fn setup(mut c: Connection) -> Result<Self> {
        c.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000; PRAGMA secure_delete = ON;")
            .map_err(db)?;
        let version = c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).map_err(db)? as usize;
        if version > MIGRATIONS.len() {
            return Err(Error::unsupported("The local database was written by a newer version of BakuAPI"));
        }
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version) {
            let t = c.transaction().map_err(db)?;
            t.execute_batch(sql).map_err(db)?;
            t.pragma_update(None, "user_version", i as i64 + 1).map_err(db)?;
            t.commit().map_err(db)?;
        }
        Ok(Self(Mutex::new(c)))
    }
    fn with<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T> {
        f(&self.0.lock().unwrap_or_else(|p| p.into_inner())).map_err(db)
    }

    pub fn get<T: DeserializeOwned + Default>(&self, key: &str) -> Result<T> {
        let v: Option<String> = self.with(|c| c.query_row("SELECT value FROM kv WHERE key = ?1", [key], |r| r.get(0)).optional())?;
        Ok(v.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default())
    }
    pub fn set<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let v = serde_json::to_string(value)?;
        self.with(|c| c.execute("INSERT INTO kv VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value", params![key, v]))?;
        Ok(())
    }
    pub fn globals(&self) -> Result<Vec<Variable>> {
        self.get("globals")
    }

    pub fn workspaces(&self) -> Result<Vec<Known>> {
        self.with(|c| {
            c.prepare("SELECT id, path, name FROM workspaces ORDER BY opened DESC")?
                .query_map([], |r| Ok(Known { id: r.get(0)?, path: r.get(1)?, name: r.get(2)? }))?
                .collect()
        })
    }
    pub fn remember(&self, id: &str, path: &str, name: &str) -> Result<()> {
        self.with(|c| {
            c.execute("DELETE FROM workspaces WHERE path = ?1 AND id <> ?2", params![path, id])?;
            c.execute(
                "INSERT INTO workspaces VALUES (?1, ?2, ?3, ?4) ON CONFLICT (id) DO UPDATE SET path = excluded.path, name = excluded.name, opened = excluded.opened",
                params![id, path, name, bakuapi_core::now()],
            )
        })?;
        Ok(())
    }
    /// `all` also removes everything that was recorded for the workspace.
    pub fn forget(&self, id: &str, all: bool) -> Result<()> {
        self.with(|c| {
            c.execute("DELETE FROM workspaces WHERE id = ?1", [id])?;
            if all {
                for t in ["history", "runs", "monitors", "favorites"] {
                    c.execute(&format!("DELETE FROM {t} WHERE workspace = ?1"), [id])?;
                }
            }
            Ok(())
        })
    }

    pub fn approve(&self, kind: &str, value: &str) -> Result<()> {
        self.with(|c| c.execute("INSERT OR IGNORE INTO approvals VALUES (?1, ?2, ?3)", params![kind, value, bakuapi_core::now()]))?;
        Ok(())
    }
    pub fn approved(&self, kind: &str, value: &str) -> bool {
        self.with(|c| c.query_row("SELECT 1 FROM approvals WHERE kind = ?1 AND value = ?2", [kind, value], |_| Ok(())).optional())
            .ok()
            .flatten()
            .is_some()
    }

    pub fn favorites(&self, workspace: &str) -> Result<Vec<String>> {
        self.with(|c| c.prepare("SELECT item FROM favorites WHERE workspace = ?1")?.query_map([workspace], |r| r.get(0))?.collect())
    }
    pub fn set_favorite(&self, workspace: &str, item: &str, on: bool) -> Result<()> {
        let sql =
            if on { "INSERT OR IGNORE INTO favorites VALUES (?1, ?2)" } else { "DELETE FROM favorites WHERE workspace = ?1 AND item = ?2" };
        self.with(|c| c.execute(sql, [workspace, item]))?;
        Ok(())
    }

    pub fn add_history(&self, workspace: &str, e: &Entry, request: &Value, limit: u32) -> Result<()> {
        if limit == 0 {
            return Ok(());
        }
        self.with(|c| {
            c.execute(
                "INSERT INTO history (workspace, at, item, name, method, url, status, ms, size, error, environment, request) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![workspace, bakuapi_core::now(), e.item, e.name, e.method, e.url, e.status, e.ms, e.size.map(|s| s as i64), e.error, e.environment, request.to_string()],
            )?;
            c.execute("DELETE FROM history WHERE workspace = ?1 AND id <= (SELECT id FROM history WHERE workspace = ?1 ORDER BY id DESC LIMIT 1 OFFSET ?2)", params![workspace, limit])
        })?;
        Ok(())
    }
    pub fn history(&self, workspace: &str, search: &str, before: Option<i64>) -> Result<Vec<Entry>> {
        let like = format!("%{}%", search.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        self.with(|c| {
            c.prepare("SELECT id, at, item, name, method, url, status, ms, size, error, environment FROM history WHERE workspace = ?1 AND id < ?2 AND (url LIKE ?3 ESCAPE '\\' OR name LIKE ?3 ESCAPE '\\' OR method LIKE ?3 ESCAPE '\\') ORDER BY id DESC LIMIT 200")?
                .query_map(params![workspace, before.unwrap_or(i64::MAX), like], |r| {
                    Ok(Entry { id: r.get(0)?, at: r.get(1)?, item: r.get(2)?, name: r.get(3)?, method: r.get(4)?, url: r.get(5)?, status: r.get(6)?, ms: r.get(7)?, size: r.get::<_, Option<i64>>(8)?.map(|s| s as u64), error: r.get(9)?, environment: r.get(10)? })
                })?
                .collect()
        })
    }
    pub fn history_request(&self, id: i64) -> Result<Value> {
        let t: Option<String> = self.with(|c| c.query_row("SELECT request FROM history WHERE id = ?1", [id], |r| r.get(0)).optional())?;
        Ok(serde_json::from_str(&t.ok_or_else(|| Error::not_found("This entry no longer exists"))?)?)
    }
    pub fn delete_history(&self, workspace: &str, id: Option<i64>) -> Result<()> {
        self.with(|c| match id {
            Some(i) => c.execute("DELETE FROM history WHERE workspace = ?1 AND id = ?2", params![workspace, i]),
            None => c.execute("DELETE FROM history WHERE workspace = ?1", [workspace]),
        })?;
        Ok(())
    }

    pub fn add_run(&self, workspace: &str, r: &Report) -> Result<i64> {
        let text = serde_json::to_string(r)?;
        self.with(|c| {
            c.execute("INSERT INTO runs (workspace, at, name, report) VALUES (?1, ?2, ?3, ?4)", params![workspace, r.started, r.name, text])?;
            let id = c.last_insert_rowid();
            c.execute("DELETE FROM runs WHERE workspace = ?1 AND id <= (SELECT id FROM runs WHERE workspace = ?1 ORDER BY id DESC LIMIT 1 OFFSET ?2)", params![workspace, KEEP_RUNS])?;
            Ok(id)
        })
    }
    pub fn runs(&self, workspace: &str) -> Result<Vec<RunSummary>> {
        self.with(|c| {
            c.prepare("SELECT id, at, name, report ->> 'environment', report ->> 'passed', report ->> 'failed', report ->> 'tests_failed', report ->> 'duration_ms', report ->> 'stopped' FROM runs WHERE workspace = ?1 ORDER BY id DESC")?
                .query_map([workspace], |r| {
                    let n = |i: usize| r.get::<_, i64>(i).map(|v| v as usize);
                    Ok(RunSummary { id: r.get(0)?, at: r.get(1)?, name: r.get(2)?, environment: r.get(3)?, passed: n(4)?, failed: n(5)?, tests_failed: n(6)?, duration_ms: n(7)? as u64, stopped: r.get(8)? })
                })?
                .collect()
        })
    }
    pub fn run(&self, id: i64) -> Result<Report> {
        let t: Option<String> = self.with(|c| c.query_row("SELECT report FROM runs WHERE id = ?1", [id], |r| r.get(0)).optional())?;
        Ok(serde_json::from_str(&t.ok_or_else(|| Error::not_found("This run no longer exists"))?)?)
    }

    pub fn monitors(&self) -> Result<Vec<Monitor>> {
        self.with(|c| {
            c.prepare("SELECT id, workspace, item, environment, seconds, enabled FROM monitors ORDER BY rowid")?
                .query_map([], |r| {
                    Ok(Monitor {
                        id: r.get(0)?,
                        workspace: r.get(1)?,
                        item: r.get(2)?,
                        environment: r.get(3)?,
                        seconds: r.get(4)?,
                        enabled: r.get(5)?,
                    })
                })?
                .collect()
        })
    }
    pub fn save_monitor(&self, m: &Monitor) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO monitors VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT (id) DO UPDATE SET item = excluded.item, environment = excluded.environment, seconds = excluded.seconds, enabled = excluded.enabled",
                params![m.id, m.workspace, m.item, m.environment, m.seconds, m.enabled],
            )
        })?;
        Ok(())
    }
    pub fn delete_monitor(&self, id: &str) -> Result<()> {
        self.with(|c| c.execute("DELETE FROM monitors WHERE id = ?1", [id]))?;
        Ok(())
    }
    pub fn add_check(&self, monitor: &str, k: &Check) -> Result<()> {
        self.with(|c| {
            // The monitor may have been deleted while its request was under way.
            c.execute("INSERT INTO checks SELECT ?1, ?2, ?3, ?4, ?5, ?6 WHERE EXISTS (SELECT 1 FROM monitors WHERE id = ?1)", params![monitor, k.at, k.ok, k.status, k.ms, k.error])?;
            c.execute("DELETE FROM checks WHERE monitor = ?1 AND at <= (SELECT at FROM checks WHERE monitor = ?1 ORDER BY at DESC LIMIT 1 OFFSET ?2)", params![monitor, KEEP_CHECKS])
        })?;
        Ok(())
    }
    /// The newest checks, oldest first
    pub fn checks(&self, monitor: &str, limit: u32) -> Result<Vec<Check>> {
        let mut v: Vec<Check> = self.with(|c| {
            c.prepare("SELECT at, ok, status, ms, error FROM checks WHERE monitor = ?1 ORDER BY at DESC LIMIT ?2")?
                .query_map(params![monitor, limit.min(KEEP_CHECKS)], |r| {
                    Ok(Check { at: r.get(0)?, ok: r.get(1)?, status: r.get(2)?, ms: r.get(3)?, error: r.get(4)? })
                })?
                .collect()
        })?;
        v.reverse();
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_and_refuses_newer_files() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.sqlite");
        Db::open(&p).unwrap().set("x", &5).unwrap();
        assert_eq!(Db::open(&p).unwrap().get::<i32>("x").unwrap(), 5, "opening again keeps the data");
        Connection::open(&p).unwrap().pragma_update(None, "user_version", 99).unwrap();
        assert_eq!(Db::open(&p).err().unwrap().kind, ErrorKind::Unsupported);
    }

    #[test]
    fn history_is_limited_and_searchable() {
        let d = Db::memory().unwrap();
        for i in 0..15 {
            let e = Entry { name: format!("n{i}"), method: "GET".into(), url: format!("https://a.test/{i}_x"), ..Default::default() };
            d.add_history("w", &e, &Value::Null, 10).unwrap();
        }
        let all = d.history("w", "", None).unwrap();
        assert_eq!((all.len(), all[0].name.as_str()), (10, "n14"));
        assert_eq!(d.history("w", "14_X", None).unwrap().len(), 1, "wildcards are taken literally");
        assert_eq!(d.history("w", "", Some(all[8].id)).unwrap().len(), 1);
        assert!(d.history("other", "", None).unwrap().is_empty());
        d.delete_history("w", None).unwrap();
        assert!(d.history("w", "", None).unwrap().is_empty());
    }

    #[test]
    fn monitors_and_checks() {
        let d = Db::memory().unwrap();
        let m = Monitor { id: "m".into(), workspace: "w".into(), item: "i".into(), environment: None, seconds: 60, enabled: true };
        d.save_monitor(&m).unwrap();
        for at in 0..5 {
            d.add_check("m", &Check { at, ok: true, status: Some(200), ms: Some(1.0), error: None }).unwrap();
            d.add_check("gone", &Check { at, ok: true, status: None, ms: None, error: None }).unwrap();
        }
        assert_eq!(d.checks("m", 3).unwrap().iter().map(|c| c.at).collect::<Vec<_>>(), [2, 3, 4]);
        d.forget("w", true).unwrap();
        assert!(d.monitors().unwrap().is_empty() && d.checks("m", 10).unwrap().is_empty() && d.checks("gone", 10).unwrap().is_empty());
    }
}

//! Runs many requests: one after the other, or in parallel with explicit limits.

use crate::{
    assertions::TestResult,
    engine::{Engine, Job},
    error::{Error, Result},
    model::RequestKind,
};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{Mutex, mpsc};
use tokio_util::sync::CancellationToken;

pub const MAX_PARALLEL: usize = 50;
const MAX_REQUESTS: usize = 100_000;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Plan {
    /// Request ids in the order of execution
    pub requests: Vec<String>,
    pub iterations: u32,
    /// One iteration per row. The rows repeat if there are more iterations.
    pub data: Vec<HashMap<String, String>>,
    /// 0 and 1 mean one after the other.
    pub parallel: usize,
    pub delay_ms: u64,
    /// Highest number of requests started per second, 0 for no limit
    pub per_second: f64,
    pub stop_on_failure: bool,
    pub skip_scripts: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunResult {
    pub index: usize,
    pub iteration: u32,
    pub id: String,
    pub name: String,
    pub method: String,
    pub url: String,
    pub status: Option<u16>,
    pub ms: f64,
    pub size: u64,
    pub passed: bool,
    pub error: Option<String>,
    pub tests: Vec<TestResult>,
    pub logs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    pub name: String,
    pub environment: Option<String>,
    pub started: String,
    pub duration_ms: u64,
    /// Requests that were planned
    pub planned: usize,
    pub passed: usize,
    pub failed: usize,
    pub tests_passed: usize,
    pub tests_failed: usize,
    /// Why the run ended early
    pub stopped: Option<String>,
    pub results: Vec<RunResult>,
}
impl Report {
    pub fn success(&self) -> bool {
        self.failed == 0 && self.stopped.is_none()
    }
}

/// CSV with a header line, or a JSON array of objects.
pub fn parse_data(text: &str) -> Result<Vec<HashMap<String, String>>> {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let rows = if text.trim_start().starts_with('[') {
        let list: Vec<serde_json::Map<String, serde_json::Value>> =
            serde_json::from_str(text).map_err(|e| Error::validation(format!("The data file must be a JSON array of objects: {e}")))?;
        list.into_iter()
            .map(|o| {
                o.into_iter()
                    .map(|(k, v)| {
                        let v = match v {
                            serde_json::Value::String(s) => s,
                            v => v.to_string(),
                        };
                        (k, v)
                    })
                    .collect()
            })
            .collect::<Vec<_>>()
    } else {
        let mut r = csv::ReaderBuilder::new().trim(csv::Trim::Headers).from_reader(text.as_bytes());
        r.deserialize().collect::<Result<_, _>>().map_err(|e| Error::validation(format!("The data file is not valid CSV: {e}")))?
    };
    if rows.is_empty() {
        return Err(Error::validation("The data file has no rows"));
    }
    if rows.len() > MAX_REQUESTS {
        return Err(Error::validation("The data file has too many rows"));
    }
    Ok(rows)
}

/// `base` provides everything but the request. `progress` receives every result as it arrives.
pub async fn run(
    engine: &Arc<Engine>,
    base: &Job,
    plan: &Plan,
    name: &str,
    progress: Option<mpsc::Sender<RunResult>>,
    cancel: &CancellationToken,
) -> Result<Report> {
    if plan.requests.is_empty() {
        return Err(Error::validation("There are no requests to run"));
    }
    let iterations = plan.iterations.max(if plan.data.is_empty() { 1 } else { plan.data.len() as u32 });
    let planned = plan.requests.len().saturating_mul(iterations as usize);
    if planned > MAX_REQUESTS {
        return Err(Error::validation(format!("A run is limited to {MAX_REQUESTS} requests, and this one has {planned}")));
    }
    let run = crate::new_id();
    let (started, clock) = (crate::now(), Instant::now());
    let parallel = plan.parallel.clamp(1, MAX_PARALLEL);
    let stop = cancel.child_token();
    let slot = Arc::new(Mutex::new(tokio::time::Instant::now()));
    let gap = if plan.per_second > 0.0 { Duration::from_secs_f64(1.0 / plan.per_second.min(10_000.0)) } else { Duration::ZERO };
    let gap = if parallel == 1 { gap } else { gap.max(Duration::from_millis(plan.delay_ms)) };

    let mut stream = std::pin::pin!(
        futures::stream::iter(0..planned)
            .map(|index| {
                let (stop, slot, run) = (stop.clone(), slot.clone(), &run);
                async move {
                    if stop.is_cancelled() {
                        return None;
                    }
                    let (iteration, id) = ((index / plan.requests.len()) as u32, &plan.requests[index % plan.requests.len()]);
                    let pause = if parallel == 1 && index > 0 { Duration::from_millis(plan.delay_ms) } else { Duration::ZERO };
                    let at = {
                        let mut next = slot.lock().await;
                        let at = (*next).max(tokio::time::Instant::now() + pause);
                        *next = at + gap;
                        at
                    };
                    tokio::select! {
                        _ = tokio::time::sleep_until(at) => {}
                        _ = stop.cancelled() => return None,
                    }
                    let data = if plan.data.is_empty() { HashMap::new() } else { plan.data[iteration as usize % plan.data.len()].clone() };
                    one(engine, base, plan, index, iteration, id, data, format!("run-{run}-{iteration}"), &stop).await
                }
            })
            // With one slot this is strictly sequential.
            .buffer_unordered(parallel)
    );
    let mut results: Vec<RunResult> = vec![];
    let mut stopped = None;
    while let Some(r) = stream.next().await {
        let Some(r) = r else { continue };
        if let Some(p) = &progress {
            let _ = p.send(r.clone()).await;
        }
        if !r.passed && plan.stop_on_failure && stopped.is_none() && !cancel.is_cancelled() {
            stopped = Some(format!("Stopped after \"{}\" failed", r.name));
            stop.cancel();
        }
        results.push(r);
    }
    for i in 0..iterations {
        engine.end_session(&format!("run-{run}-{i}"));
    }
    if cancel.is_cancelled() {
        stopped = Some("Cancelled".into());
    }
    results.sort_by_key(|r| r.index);
    let count = |f: &dyn Fn(&RunResult) -> usize| results.iter().map(f).sum();
    Ok(Report {
        name: name.into(),
        environment: base.environment.as_deref().and_then(|e| base.workspace.environment(e).ok()).map(|e| e.name.clone()),
        started,
        duration_ms: clock.elapsed().as_millis() as u64,
        planned,
        passed: count(&|r| r.passed as usize),
        failed: count(&|r| !r.passed as usize),
        tests_passed: count(&|r| r.tests.iter().filter(|t| t.passed).count()),
        tests_failed: count(&|r| r.tests.iter().filter(|t| !t.passed).count()),
        stopped,
        results,
    })
}

#[allow(clippy::too_many_arguments)]
async fn one(
    engine: &Arc<Engine>,
    base: &Job,
    plan: &Plan,
    index: usize,
    iteration: u32,
    id: &str,
    data: HashMap<String, String>,
    session: String,
    stop: &CancellationToken,
) -> Option<RunResult> {
    let mut out = RunResult {
        index,
        iteration,
        id: id.into(),
        name: String::new(),
        method: String::new(),
        url: String::new(),
        status: None,
        ms: 0.0,
        size: 0,
        passed: false,
        error: None,
        tests: vec![],
        logs: vec![],
    };
    let node = match base.workspace.node(id).and_then(|n| base.workspace.request(id).map(|r| (n, r))) {
        Ok(n) => n,
        Err(e) => {
            out.error = Some(e.message);
            return Some(out);
        }
    };
    let request = node.1.clone();
    out.name = request.name.clone();
    out.method = request.method.clone();
    out.url = request.url.clone();
    if !matches!(request.kind, RequestKind::Http | RequestKind::Graphql) {
        out.error = Some("Only HTTP and GraphQL requests can be part of a run".into());
        return Some(out);
    }
    let job = Job { request, parent: node.0.parent.clone(), data, session, skip_scripts: plan.skip_scripts, ..base.clone() };
    match engine.send(&job, stop).await {
        Ok(o) => {
            let i = &o.response.info;
            (out.status, out.ms, out.size, out.url) = (Some(i.status), i.timing.total, i.size, i.sent.url.clone());
            out.method = i.sent.method.clone();
            out.error = o.script_error.or(i.incomplete.clone());
            // Without any test, an error status counts as a failure.
            out.passed = out.error.is_none() && if o.tests.is_empty() { i.status < 400 } else { o.tests.iter().all(|t| t.passed) };
            if o.tests.is_empty() && i.status >= 400 {
                out.error.get_or_insert(format!("The server answered with status {}", i.status));
            }
            out.tests = o.tests;
            out.logs = o.logs;
        }
        // The run is over. This request has no result.
        Err(e) if e.kind == crate::ErrorKind::Cancelled => return None,
        Err(e) => out.error = Some(e.message),
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::parse_data;
    #[test]
    fn data_files() {
        let r = parse_data("\u{FEFF}id, name\n1,\"a, b\"\n2,ü\n").unwrap();
        assert_eq!((r.len(), r[0]["name"].as_str(), r[1]["id"].as_str()), (2, "a, b", "2"));
        let r = parse_data(r#"[{"id": 1, "ok": true, "s": "x"}]"#).unwrap();
        assert_eq!((r[0]["id"].as_str(), r[0]["ok"].as_str(), r[0]["s"].as_str()), ("1", "true", "x"));
        assert!(parse_data("a,b\n1\n").is_err() && parse_data("").is_err() && parse_data("[1]").is_err());
    }
}

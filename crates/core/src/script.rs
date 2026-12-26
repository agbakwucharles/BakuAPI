//! Runs scripts in QuickJS. The engine is embedded without its operating system modules, so a script
//! has no files, processes, network or timers. It sees the objects in `prelude.js` and nothing else.
//! Time, memory and stack are limited.

use base64::{Engine as _, prelude::BASE64_STANDARD};
use rquickjs::{CatchResultExt, CaughtError, Context, Function, Runtime, context::EvalOptions};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

pub const TIME_LIMIT: Duration = Duration::from_secs(3);
pub const MEMORY_LIMIT: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ScriptRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}
#[derive(Debug, Clone, Serialize)]
pub struct ScriptResponse {
    pub status: u16,
    pub time: f64,
    pub size: u64,
    pub headers: Vec<(String, String)>,
    pub text: String,
}
#[derive(Debug, Clone, Serialize)]
pub struct Input {
    pub request: ScriptRequest,
    pub response: Option<ScriptResponse>,
    pub variables: HashMap<String, String>,
    /// Names only. The values never enter the sandbox.
    pub secrets: Vec<String>,
}
#[derive(Debug, Default, Deserialize)]
pub struct Output {
    pub request: ScriptRequest,
    /// `None` removes the variable
    pub set: BTreeMap<String, Option<String>>,
    /// Name, passed, message
    pub tests: Vec<(String, bool, String)>,
    pub logs: Vec<String>,
}

/// The identity of a script for approvals
pub fn hash(code: &str) -> String {
    Sha256::digest(code.trim().as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// Blocks for up to `limit`, so async code uses `spawn_blocking`. Whatever the script did before an
/// error is returned as well.
pub fn run(code: &str, input: &Input, limit: Duration) -> (Output, Option<String>) {
    match execute(code, input, limit) {
        Ok(r) => r,
        Err(e) => (Output { request: input.request.clone(), ..Default::default() }, Some(e)),
    }
}

fn execute(code: &str, input: &Input, limit: Duration) -> Result<(Output, Option<String>), String> {
    let internal = |e: rquickjs::Error| format!("The script engine failed: {e}");
    let rt = Runtime::new().map_err(internal)?;
    rt.set_memory_limit(MEMORY_LIMIT);
    rt.set_max_stack_size(512 * 1024);
    let late = Arc::new(AtomicBool::new(false));
    let finishing = Arc::new(AtomicBool::new(false));
    let (flag, last, end) = (late.clone(), finishing.clone(), Instant::now() + limit);
    rt.set_interrupt_handler(Some(Box::new(move || {
        let over = Instant::now() > end && !last.load(Ordering::Relaxed);
        flag.fetch_or(over, Ordering::Relaxed);
        over
    })));
    let cx = Context::full(&rt).map_err(internal)?;
    let json = serde_json::to_string(input).map_err(|e| e.to_string())?;
    cx.with(|ctx| {
        let prelude: Function = ctx.eval(include_str!("prelude.js")).catch(&ctx).map_err(|e| describe(e, &late, limit))?;
        let sha = Function::new(ctx.clone(), |t: String| hash_text(&t)).map_err(internal)?;
        let enc = Function::new(ctx.clone(), |t: String| BASE64_STANDARD.encode(t)).map_err(internal)?;
        let dec =
            Function::new(ctx.clone(), |t: String| BASE64_STANDARD.decode(t.trim()).ok().map(|b| String::from_utf8_lossy(&b).into_owned()))
                .map_err(internal)?;
        let finish: Function = prelude.call((json, sha, enc, dec)).catch(&ctx).map_err(|e| describe(e, &late, limit))?;
        let mut o = EvalOptions::default();
        o.strict = true;
        o.filename = Some("script".into());
        let mut error = ctx.eval_with_options::<rquickjs::Value, _>(code, o).catch(&ctx).err().map(|e| describe(e, &late, limit));
        // Callbacks of promises run here. There are no timers, so this ends or hits the time limit.
        // A drain stops at a failed callback, and the next one goes on with the rest.
        while error.is_none() && ctx.drain_jobs().is_err() {
            if late.load(Ordering::Relaxed) {
                error = Some(too_long(limit));
            }
        }
        // Collecting the results is quick, and must work after the time is up.
        finishing.store(true, Ordering::Relaxed);
        let text: String = finish.call(()).catch(&ctx).map_err(|e| error.clone().unwrap_or_else(|| describe(e, &late, limit)))?;
        Ok((serde_json::from_str(&text).map_err(|_| "The script left the request in an unusable state".to_string())?, error))
    })
}
fn hash_text(t: &str) -> String {
    Sha256::digest(t.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}
fn too_long(limit: Duration) -> String {
    format!("The script was stopped after {} s", limit.as_secs_f32())
}
fn describe(e: CaughtError, late: &AtomicBool, limit: Duration) -> String {
    if late.load(Ordering::Relaxed) {
        return too_long(limit);
    }
    match e {
        CaughtError::Exception(x) => {
            let m = x.message().unwrap_or_else(|| "Unknown error".into());
            if m.contains("out of memory") {
                return format!("The script used more than {} MB of memory", MEMORY_LIMIT / 1024 / 1024);
            }
            let line = x.stack().and_then(|s| {
                s.lines().find_map(|l| l.split("script:").nth(1).map(|r| r.split([':', ')']).next().unwrap_or("").to_string()))
            });
            match line {
                Some(l) if !l.is_empty() => format!("{m} (line {l})"),
                _ => m,
            }
        }
        CaughtError::Value(v) => v.as_string().and_then(|s| s.to_string().ok()).unwrap_or_else(|| "The script threw a value".into()),
        CaughtError::Error(_) => format!("The script used more than {} MB of memory", MEMORY_LIMIT / 1024 / 1024),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(response: bool) -> Input {
        Input {
            request: ScriptRequest {
                method: "GET".into(),
                url: "{{base}}/a".into(),
                headers: vec![("X-A".into(), "1".into())],
                body: String::new(),
            },
            response: response.then(|| ScriptResponse {
                status: 200,
                time: 12.5,
                size: 9,
                headers: vec![("content-type".into(), "application/json".into())],
                text: r#"{"id":42}"#.into(),
            }),
            variables: HashMap::from([("user".into(), "ada".into())]),
            secrets: vec!["token".into()],
        }
    }
    fn go(code: &str, response: bool) -> (Output, Option<String>) {
        run(code, &input(response), Duration::from_millis(300))
    }

    #[test]
    fn changes_the_request_and_variables() {
        let (o, e) = go(
            "baku.request.method = 'POST'; baku.request.headers.set('x-a', 2); baku.request.body = JSON.stringify({u: baku.variables.get('user')}); baku.variables.set('n', 5); baku.variables.unset('user'); console.log('hi', {a: 1})",
            false,
        );
        assert_eq!(e, None);
        assert_eq!((o.request.method.as_str(), o.request.body.as_str()), ("POST", r#"{"u":"ada"}"#));
        assert_eq!(o.request.headers, [("X-A".to_string(), "2".to_string())]);
        assert_eq!(o.set, BTreeMap::from([("n".into(), Some("5".into())), ("user".into(), None)]));
        assert_eq!(o.logs, [r#"hi {"a":1}"#]);
    }

    #[test]
    fn tests_a_response() {
        let (o, e) = go(
            "const j = baku.response.json(); baku.test('id', () => baku.expect(j.id).toBe(42)); baku.test('bad', () => baku.expect(j).not.toEqual({id: 42})); baku.variables.set('id', j.id); baku.request.url = 'x'",
            true,
        );
        assert!(e.unwrap().contains("already sent"));
        assert_eq!(o.tests[0], ("id".into(), true, "".into()));
        assert_eq!(o.tests[1], ("bad".into(), false, r#"Expected {"id":42} not to equal {"id":42}"#.into()));
        assert_eq!(o.set["id"].as_deref(), Some("42"), "work before the error is kept");
    }

    #[test]
    fn helpers() {
        let (o, e) = go(
            "console.log(baku.sha256('abc'), baku.base64.decode(baku.base64.encode('é')), /^[0-9a-f-]{36}$/.test(baku.uuid())); Promise.resolve().then(() => console.log('later'))",
            false,
        );
        assert_eq!(e, None);
        assert_eq!(o.logs, ["ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad é true", "later"]);
    }

    #[test]
    fn has_no_way_out() {
        let names = [
            "require",
            "process",
            "std",
            "os",
            "fetch",
            "XMLHttpRequest",
            "WebSocket",
            "setTimeout",
            "Deno",
            "Bun",
            "scriptArgs",
            "print",
            "Worker",
        ];
        let (o, e) = go(&format!("console.log({:?}.filter((n) => n in globalThis).join())", names), false);
        assert_eq!((o.logs[0].as_str(), e), ("", None));
        for code in ["import('fs')", "import('./x.js').then(() => console.log('loaded'))"] {
            let (o, _) = go(code, false);
            assert!(o.logs.is_empty(), "modules cannot be loaded");
        }
        assert!(go("import x from 'os'", false).1.is_some());
        let (o, e) = go("console.log(String(baku.variables.get('token'))); baku.variables.set('token', 'x')", false);
        assert!(o.logs[0].contains("not readable") && o.logs[1] == "undefined" && e.unwrap().contains("cannot be changed"));
        assert!(go("'use strict'; baku.test = 1", false).1.is_some(), "the interface cannot be replaced");
    }

    #[test]
    fn limits_hold() {
        let started = Instant::now();
        for code in [
            "for(;;){}",
            "try { for(;;){} } catch (e) { for(;;){} }",
            "(function f(){ Promise.resolve().then(f) })()",
            "/(a+)+$/.test('a'.repeat(40) + 'b')",
        ] {
            let e = go(code, false).1;
            assert!(e.as_deref().is_some_and(|e| e.contains("stopped after")), "{code}: {e:?}");
        }
        assert!(started.elapsed() < Duration::from_secs(5));
        let e = go("const a = []; for(;;) a.push(new Array(100000).fill(1))", false).1.unwrap();
        assert!(e.contains("memory") || e.contains("stopped"), "{e}");
        assert!(go("(function f(){ f() })()", false).1.is_some());
        assert!(go("syntax error here", false).1.is_some());
        assert_eq!(go("null.x", false).1.map(|e| e.contains("line 1")), Some(true));
    }
}

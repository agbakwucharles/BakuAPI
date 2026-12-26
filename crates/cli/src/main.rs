//! `bakuapi-cli`: the engine of the desktop application for terminals and CI jobs.

use bakuapi_core::{
    Error, Result,
    engine::{Ask, Engine, Job},
    http::{Proxy, Transport},
    mock,
    model::{Request, RequestKind},
    report,
    runner::{self, Plan, Report, RunResult},
    secrets::{MemoryStore, Secret, SecretStore},
    workspace::{Workspace, write_atomic},
};
use clap::{Args, Parser, Subcommand};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const FAILED: u8 = 1;
const UNUSABLE: u8 = 2;
const CANCELLED: u8 = 130;

#[derive(Parser)]
#[command(
    name = "bakuapi-cli",
    version,
    about = "Runs BakuAPI collections from a terminal or a CI job",
    after_help = "Exit codes: 0 all passed, 1 a request or test failed, 2 the run could not start, 130 cancelled"
)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}
#[derive(Subcommand)]
enum Cmd {
    /// Send the requests of a workspace and check their tests
    Run(Box<Run>),
    /// Show collections, environments, mock servers and the secrets a workspace needs
    List { workspace: PathBuf },
    /// Serve a mock server of a workspace until Ctrl+C
    Mock {
        workspace: PathBuf,
        /// Name or id
        name: String,
        /// Confirm that a mock server configured for the local network may be reachable from it
        #[arg(long)]
        allow_lan: bool,
    },
}
#[derive(Args)]
struct Run {
    /// Folder with bakuapi.yaml
    workspace: PathBuf,
    /// Collection, "Collection/Folder", "Collection/Request" or an id. Repeatable, default: everything
    #[arg(short, long = "collection", value_name = "PATH")]
    collections: Vec<String>,
    /// Name or id
    #[arg(short, long)]
    environment: Option<String>,
    /// CSV with a header line or a JSON array of objects: one iteration per row
    #[arg(short, long, value_name = "FILE")]
    data: Option<PathBuf>,
    /// Set a variable, stronger than all others. Not for secrets: arguments are visible to other programs
    #[arg(long = "var", value_name = "NAME=VALUE")]
    variables: Vec<String>,
    /// Fill the secret variable NAME from the environment variable ENV. BAKUAPI_SECRET_<NAME> works without this option
    #[arg(long = "secret-env", value_name = "NAME=ENV")]
    secret_env: Vec<String>,
    /// Read other secrets from the credential store of this computer
    #[arg(long)]
    keychain: bool,
    #[arg(short = 'n', long, default_value_t = 1)]
    iterations: u32,
    /// Requests at the same time
    #[arg(short, long, default_value_t = 1, value_parser = clap::value_parser!(u16).range(1..=50))]
    parallel: u16,
    /// Pause between requests in milliseconds
    #[arg(long, default_value_t = 0, value_name = "MS")]
    delay: u64,
    /// Highest number of requests started per second
    #[arg(long, default_value_t = 0.0, value_name = "PER_SECOND")]
    rate: f64,
    /// Stop after the first failure
    #[arg(long)]
    bail: bool,
    /// Run the scripts of the workspace. Read them first: they decide what is sent
    #[arg(long, conflicts_with = "skip_scripts")]
    allow_scripts: bool,
    #[arg(long)]
    skip_scripts: bool,
    /// Allow uploads of files outside the workspace
    #[arg(long)]
    allow_files: bool,
    #[arg(long, value_name = "MS", default_value_t = 30_000)]
    timeout: u64,
    /// http://, https:// or socks5:// address, or "off". Default: the usual proxy environment variables
    #[arg(long)]
    proxy: Option<String>,
    /// Additional trusted authority, PEM. Repeatable
    #[arg(long = "ca-cert", value_name = "FILE")]
    authorities: Vec<PathBuf>,
    /// Accept an invalid certificate from this host only. Repeatable
    #[arg(long = "insecure-host", value_name = "HOST")]
    insecure_hosts: Vec<String>,
    #[arg(long, value_name = "FILE")]
    report_json: Option<PathBuf>,
    #[arg(long, value_name = "FILE")]
    report_junit: Option<PathBuf>,
    /// Show what would be sent and stop
    #[arg(long)]
    dry_run: bool,
    /// Only print failures and the summary
    #[arg(short, long)]
    quiet: bool,
}

/// Injected secrets first, then the credential store if it was asked for. Nothing is ever written to it.
struct Injected {
    own: MemoryStore,
    keychain: Option<Box<dyn SecretStore>>,
}
impl SecretStore for Injected {
    fn get(&self, key: &str) -> Result<Option<Secret>> {
        match (self.own.get(key)?, &self.keychain) {
            (None, Some(k)) => k.get(key),
            (v, _) => Ok(v),
        }
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.own.set(key, value)
    }
    fn delete(&self, key: &str) -> Result<()> {
        self.own.delete(key)
    }
}

/// How a secret is called on the command line: a variable by its name, a credential by `auth/<id>/<field>`.
fn secret_name(key: &str) -> &str {
    let rest = key.split_once('/').map_or(key, |k| k.1);
    match rest.strip_prefix("var/") {
        Some(v) => v.split_once('/').map_or(v, |v| v.1),
        None => rest,
    }
}
fn env_name(name: &str) -> String {
    format!(
        "BAKUAPI_SECRET_{}",
        name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' }).collect::<String>()
    )
}
fn pairs(list: &[String], what: &str) -> Result<Vec<(String, String)>> {
    list.iter()
        .map(|p| {
            p.split_once('=')
                .filter(|p| !p.0.is_empty())
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .ok_or_else(|| Error::validation(format!("{what} must look like NAME=VALUE")))
        })
        .collect()
}

fn store(w: &Workspace, r: &Run) -> Result<Injected> {
    let own = MemoryStore::default();
    let mut explicit: BTreeMap<String, String> = pairs(&r.secret_env, "--secret-env")?.into_iter().collect();
    let mut known = BTreeSet::new();
    for (key, _) in w.secret_keys() {
        let name = secret_name(&key).to_string();
        let value = match explicit.get(&name) {
            Some(env) => Some(
                std::env::var(env)
                    .map_err(|_| Error::validation(format!("The environment variable {env} for the secret {name} is not set")))?,
            ),
            None => std::env::var(env_name(&name)).ok(),
        };
        if let Some(v) = value.filter(|v| !v.is_empty()) {
            own.set(&key, &v)?;
        }
        known.insert(name);
    }
    explicit.retain(|n, _| !known.contains(n));
    if let Some(n) = explicit.keys().next() {
        return Err(
            Error::not_found(format!("The workspace has no secret called {n}")).hint("bakuapi-cli list shows the secrets of a workspace.")
        );
    }
    Ok(Injected { own, keychain: if r.keychain { Some(keychain()?) } else { None } })
}
#[cfg(feature = "keychain")]
fn keychain() -> Result<Box<dyn SecretStore>> {
    Ok(Box::new(bakuapi_core::secrets::keychain::Keychain::open()))
}
#[cfg(not(feature = "keychain"))]
fn keychain() -> Result<Box<dyn SecretStore>> {
    Err(Error::unsupported("This build has no support for the credential store"))
}

/// Finds an item by id or by its path of names.
fn find(w: &Workspace, path: &str) -> Result<String> {
    if w.node(path).is_ok() {
        return Ok(path.into());
    }
    let mut hits: Vec<Option<String>> = vec![None];
    let mut rest = path.trim_matches('/');
    // Names may contain slashes, so the longest matching name wins at every level.
    while !rest.is_empty() {
        let mut next: Vec<(usize, String)> = vec![];
        for parent in &hits {
            for n in w.children(parent.as_deref()) {
                let name = n.item.name();
                if rest == name || (rest.starts_with(name) && rest[name.len()..].starts_with('/')) {
                    next.push((name.len(), n.item.id().into()));
                }
            }
        }
        let longest =
            next.iter().map(|n| n.0).max().ok_or_else(|| Error::not_found(format!("There is no \"{path}\" in this workspace")))?;
        hits = next.into_iter().filter(|n| n.0 == longest).map(|n| Some(n.1)).collect();
        rest = rest[longest..].trim_start_matches('/');
    }
    match hits.as_slice() {
        [Some(id)] => Ok(id.clone()),
        [] | [None] => Err(Error::validation("The path is empty")),
        _ => Err(Error::conflict(format!("\"{path}\" exists more than once")).hint("Use the id from bakuapi-cli list.")),
    }
}

fn read(p: &Path) -> Result<String> {
    std::fs::read_to_string(p).map_err(|e| Error::validation(format!("{} could not be read: {e}", p.display())))
}

fn open(p: &Path) -> Result<Workspace> {
    let w = Workspace::open(p)?;
    for x in &w.problems {
        eprintln!("warning: {}: {}", x.file, x.message);
    }
    Ok(w)
}

async fn run(r: &Run, cancel: &CancellationToken) -> Result<u8> {
    let w = open(&r.workspace)?;
    if !w.problems.is_empty() {
        return Err(Error::validation("The workspace has files that cannot be used, so the run would be incomplete"));
    }
    let roots = if r.collections.is_empty() {
        w.children(None).iter().map(|n| n.item.id().to_string()).collect()
    } else {
        r.collections.iter().map(|c| find(&w, c)).collect::<Result<Vec<_>>>()?
    };
    let environment = match &r.environment {
        None => None,
        Some(e) => Some(
            w.environments
                .iter()
                .map(|d| &d.item)
                .find(|x| x.id == *e || x.name == *e)
                .ok_or_else(|| {
                    let names: Vec<&str> = w.environments.iter().map(|d| d.item.name.as_str()).collect();
                    Error::not_found(format!("There is no environment \"{e}\""))
                        .hint(format!("Available: {}", if names.is_empty() { "none".into() } else { names.join(", ") }))
                })?
                .id
                .clone(),
        ),
    };
    let mut requests = vec![];
    for id in roots.iter().flat_map(|root| w.requests_below(root)) {
        if matches!(w.request(&id)?.kind, RequestKind::Http | RequestKind::Graphql) {
            if !requests.contains(&id) {
                requests.push(id);
            }
        } else if !r.quiet {
            eprintln!("note: {} opens a connection and is not part of runs", w.label(&id));
        }
    }

    let mut data = r.data.as_deref().map(|p| runner::parse_data(&read(p)?)).transpose()?.unwrap_or_default();
    let variables: HashMap<String, String> = pairs(&r.variables, "--var")?.into_iter().collect();
    if !variables.is_empty() {
        if data.is_empty() {
            data.push(HashMap::new());
        }
        data.iter_mut().for_each(|row| row.extend(variables.clone()));
    }
    let proxy = match r.proxy.as_deref() {
        None => Proxy::System,
        Some("off") => Proxy::Off,
        Some(p) => {
            let mut u = url::Url::parse(p).map_err(|_| Error::validation("The proxy address is not valid"))?;
            let (username, password) = (u.username().to_string(), u.password().map(|p| Secret::new(p.to_string())));
            let _ = (u.set_username(""), u.set_password(None));
            Proxy::Custom { url: u.to_string(), username, password, bypass: String::new() }
        }
    };
    if !r.insecure_hosts.is_empty() {
        eprintln!("warning: certificates are not verified for {}", r.insecure_hosts.join(", "));
    }
    let mut transport = Transport { proxy, timeout_ms: r.timeout, ..Default::default() };
    transport.tls.insecure_hosts = r.insecure_hosts.clone();
    transport.tls.ca_certificates = r.authorities.iter().map(|p| read(p)).collect::<Result<_>>()?;

    let engine = Arc::new(Engine::new(Arc::new(store(&w, r)?)));
    let name = if r.collections.is_empty() { w.manifest.item.name.clone() } else { r.collections.join(", ") };
    let job = Job {
        workspace: Arc::new(w),
        request: Request::default(),
        parent: None,
        environment,
        globals: Arc::default(),
        data: data.first().cloned().unwrap_or_default(),
        session: "cli".into(),
        transport,
        approvals: Arc::new(Ask { files: r.allow_files, scripts: r.allow_scripts }),
        skip_scripts: r.skip_scripts,
    };
    if r.dry_run {
        let mut problems = 0;
        for id in &requests {
            let j = Job { request: job.workspace.request(id)?.clone(), parent: job.workspace.node(id)?.parent.clone(), ..job.clone() };
            let p = engine.preview(&j).await?;
            println!("{:7} {}  ({})", p.method, p.url, job.workspace.label(id));
            for u in p.used.iter().filter(|u| u.error.is_some()) {
                problems += 1;
                println!("        {{{{{}}}}} {}", u.name, u.error.as_deref().unwrap_or(""));
            }
        }
        return Ok(if problems == 0 { 0 } else { UNUSABLE });
    }

    let plan = Plan {
        requests,
        iterations: r.iterations,
        data,
        parallel: r.parallel.into(),
        delay_ms: r.delay,
        per_second: r.rate.max(0.0),
        stop_on_failure: r.bail,
        skip_scripts: r.skip_scripts,
    };
    let (tx, mut rx) = mpsc::channel::<RunResult>(100);
    let quiet = r.quiet;
    let printer = tokio::spawn(async move {
        while let Some(x) = rx.recv().await {
            if !quiet || !x.passed {
                print(&x);
            }
        }
    });
    let report = runner::run(&engine, &job, &plan, &name, Some(tx), cancel).await?;
    let _ = printer.await;
    summary(&report);
    if let Some(p) = &r.report_json {
        write_atomic(p, serde_json::to_string_pretty(&report)?.as_bytes())?;
    }
    if let Some(p) = &r.report_junit {
        write_atomic(p, report::junit(&report).as_bytes())?;
    }
    Ok(if cancel.is_cancelled() {
        CANCELLED
    } else if report.success() {
        0
    } else {
        FAILED
    })
}

/// Names and messages can come from servers, so control characters must not reach the terminal.
fn clean(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}
fn print(x: &RunResult) {
    let status = x.status.map_or("---".into(), |s| s.to_string());
    println!("{} {} {:7} {} ({:.0} ms)", if x.passed { "ok  " } else { "FAIL" }, status, clean(&x.method), clean(&x.name), x.ms);
    if !x.passed {
        println!("       {}", clean(&x.url));
    }
    if let Some(e) = &x.error {
        println!("       {}", clean(e));
    }
    for t in x.tests.iter().filter(|t| !t.passed) {
        println!("       - {}: {}", clean(&t.name), clean(&t.message));
    }
}
fn summary(r: &Report) {
    println!(
        "\n{} of {} requests passed, {} failed. Tests: {} passed, {} failed. {:.1} s",
        r.passed,
        r.planned,
        r.failed,
        r.tests_passed,
        r.tests_failed,
        r.duration_ms as f64 / 1000.0
    );
    if let Some(s) = &r.stopped {
        println!("{}", clean(s));
    }
}

fn list(p: &Path) -> Result<u8> {
    fn tree(w: &Workspace, parent: Option<&str>, depth: usize) {
        for n in w.children(parent) {
            println!("{}{}  [{}]", "  ".repeat(depth + 1), clean(n.item.name()), n.item.id());
            tree(w, Some(n.item.id()), depth + 1);
        }
    }
    let w = open(p)?;
    println!("{}\n\nCollections", clean(&w.manifest.item.name));
    tree(&w, None, 0);
    println!("\nEnvironments");
    w.environments.iter().for_each(|e| println!("  {}", clean(&e.item.name)));
    println!("\nMock servers");
    w.mocks.iter().for_each(|m| println!("  {}", clean(&m.item.name)));
    println!("\nSecrets (name, environment variable, where)");
    for (key, label) in w.secret_keys() {
        let n = secret_name(&key);
        println!("  {n}  {}  {}", env_name(n), clean(&label));
    }
    Ok(0)
}

async fn serve(p: &Path, name: &str, lan: bool, cancel: &CancellationToken) -> Result<u8> {
    let w = open(p)?;
    let m = w
        .mocks
        .iter()
        .map(|d| &d.item)
        .find(|m| m.id == name || m.name == name)
        .cloned()
        .ok_or_else(|| Error::not_found(format!("There is no mock server \"{name}\"")))?;
    let (tx, mut rx) = mpsc::channel(500);
    let s = mock::start(m, lan, tx).await?;
    println!("Serving on http://{}", s.address);
    loop {
        tokio::select! {
            Some(e) = rx.recv() => println!("{} {} {}", e.status, clean(&e.method), clean(&e.path)),
            _ = cancel.cancelled() => break,
        }
    }
    s.stop().await;
    Ok(0)
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let cancel = CancellationToken::new();
    let c = cancel.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            c.cancel();
        }
        // A second Ctrl+C does not wait for anything.
        if tokio::signal::ctrl_c().await.is_ok() {
            std::process::exit(CANCELLED.into());
        }
    });
    let result = match &cli.command {
        Cmd::Run(r) => run(r, &cancel).await,
        Cmd::List { workspace } => list(workspace),
        Cmd::Mock { workspace, name, allow_lan } => serve(workspace, name, *allow_lan, &cancel).await,
    };
    match result {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("error: {}", clean(&e.message));
            if let Some(h) = &e.hint {
                eprintln!("       {}", clean(h));
            }
            ExitCode::from(UNUSABLE)
        }
    }
}

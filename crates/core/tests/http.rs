mod common;
use bakuapi_core::{ErrorKind, http::*, model::*, runner, script};
use common::*;
use std::{
    io::Write,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

fn get(u: impl std::fmt::Display) -> Request {
    Request::http("t", "GET", &u.to_string())
}

#[tokio::test]
async fn status_headers_body_and_timing_are_preserved() {
    let a = serve(|r| async move {
        let m = r.method().to_string();
        let ua = header(&r, "user-agent");
        let b = text(r).await;
        reply(
            418,
            &[("X-Twice", "1"), ("X-Twice", "2"), ("Content-Type", "application/json"), ("Set-Cookie", "a=b; HttpOnly; Path=/")],
            format!(r#"{{"m":"{m}","ua":"{ua}","b":{b}}}"#),
        )
    })
    .await;
    let mut r = Request::http("t", "PURGE", &format!("http://localhost:{}/x", a.port()));
    r.body = Body::Json { text: "[1]".into() };
    let o = Lab::new().send(r).await.unwrap();
    let i = &o.response.info;
    assert_eq!((i.status, i.status_text.as_str(), i.version.as_str(), i.kind), (418, "I'm a teapot", "HTTP/1.1", BodyKind::Json));
    assert_eq!(o.response.text(), format!(r#"{{"m":"PURGE","ua":"BakuAPI/{}","b":[1]}}"#, bakuapi_core::VERSION));
    assert_eq!(i.headers.iter().filter(|h| h.0 == "x-twice").count(), 2);
    assert!(i.cookies[0].http_only && i.cookies[0].name == "a");
    let t = &i.timing;
    assert!(t.dns.is_some() && t.connect.is_some() && t.tls.is_none() && t.notes["tls"].contains("not encrypted"), "{t:?}");
    assert!(t.first_byte.unwrap() <= t.total && t.connections == 1);
    assert!(i.sent.headers.iter().any(|h| h.0 == "content-type"));
}

#[tokio::test]
async fn compressed_bodies_are_decoded_and_wire_headers_kept() {
    let a = serve(|r| async move {
        use async_compression::tokio::write as w;
        use tokio::io::AsyncWriteExt;
        let plain = "hello ".repeat(2000);
        macro_rules! pack {
            ($t:ident) => {{
                let mut e = w::$t::new(vec![]);
                e.write_all(plain.as_bytes()).await.unwrap();
                e.shutdown().await.unwrap();
                e.into_inner()
            }};
        }
        let (n, b) = match r.uri().path() {
            "/gzip" => ("gzip", pack!(GzipEncoder)),
            "/br" => ("br", pack!(BrotliEncoder)),
            "/zstd" => ("zstd", pack!(ZstdEncoder)),
            "/deflate" => ("deflate", pack!(ZlibEncoder)),
            _ => ("gzip", b"not gzip at all".to_vec()),
        };
        reply(200, &[("content-encoding", n), ("content-type", "text/plain")], b)
    })
    .await;
    let lab = Lab::new();
    for n in ["gzip", "br", "zstd", "deflate"] {
        let o = lab.send(get(format!("http://{a}/{n}"))).await.unwrap();
        let i = &o.response.info;
        assert_eq!((i.size, o.response.text().len()), (12000, 12000), "{n}");
        assert!(i.transferred < 1000 && i.headers.iter().any(|h| h.0 == "content-encoding"));
    }
    let o = lab.send(get(format!("http://{a}/broken"))).await.unwrap();
    assert!(o.response.info.incomplete.as_ref().unwrap().contains("decompressed"));
}

#[tokio::test]
async fn large_bodies_go_to_a_file_and_stay_bounded() {
    let a = serve(|_| async {
        let s = futures::stream::iter((0..300).map(|_| Ok::<_, std::io::Error>(vec![b'x'; 10_000])));
        reply(200, &[("content-type", "text/plain")], axum::body::Body::from_stream(s))
    })
    .await;
    let lab = Lab::new();
    let mut j = lab.job(get(format!("http://{a}/")));
    j.transport.memory_limit = 100_000;
    let o = lab.engine.send(&j, &CancellationToken::new()).await.unwrap();
    assert_eq!((o.response.info.size, o.response.body.memory.len()), (3_000_000, 100_000));
    let path = o.response.body.file.as_ref().unwrap().to_path_buf();
    let out = lab.dir.path().join("saved");
    o.response.body.save(&out).unwrap();
    assert_eq!(std::fs::metadata(&out).unwrap().len(), 3_000_000);
    drop(o);
    assert!(!path.exists(), "the temporary file is gone with the response");
    j.transport.body_limit = 500_000;
    let o = lab.engine.send(&j, &CancellationToken::new()).await.unwrap();
    assert!(o.response.info.incomplete.is_some() && o.response.info.size < 600_000);
}

#[tokio::test]
async fn redirects_keep_methods_right_and_credentials_home() {
    let other = serve(|r| async move {
        reply(200, &[], format!("{}|{}|{}|{}", r.method(), header(&r, "authorization"), header(&r, "x-api-key"), header(&r, "x-plain")))
    })
    .await;
    let a = serve(move |r| async move {
        match r.uri().path() {
            "/303" => reply(303, &[("location", "/end")], ""),
            "/307" => reply(307, &[("location", "end")], ""),
            "/loop" => reply(302, &[("location", "/loop")], ""),
            "/away" => reply(302, &[("location", &format!("http://localhost:{}/", other.port()))], ""),
            "/file" => reply(302, &[("location", "file:///etc/passwd")], ""),
            _ => {
                let h = header(&r, "authorization");
                reply(200, &[], format!("{} {} {}", r.method().clone(), h, text(r).await))
            }
        }
    })
    .await;
    let lab = Lab::new();
    let mk = |p: &str| {
        let mut r = Request::http("t", "POST", &format!("http://{a}{p}"));
        r.body = Body::Text { text: "body".into() };
        r.auth = Auth::Bearer { token: SecretField::text("secret-token"), prefix: "Bearer".into() };
        r.headers = vec![Pair::new("X-Api-Key", "k"), Pair::new("X-Plain", "p")];
        r
    };
    let o = lab.send(mk("/303")).await.unwrap();
    assert_eq!((o.response.text().as_str(), o.response.info.hops.len()), ("GET Bearer secret-token ", 1));
    assert_eq!(lab.send(mk("/307")).await.unwrap().response.text(), "POST Bearer secret-token body");
    let o = lab.send(mk("/away")).await.unwrap();
    assert_eq!(o.response.text(), "GET|||p");
    assert!(o.response.info.warnings[0].contains("Credentials were not sent on"));
    assert!(lab.send(mk("/loop")).await.err().unwrap().message.contains("more than 10 times"));
    assert!(lab.send(mk("/file")).await.err().unwrap().message.contains("file://"));
    let mut r = mk("/303");
    r.options.follow_redirects = Some(false);
    assert_eq!(lab.send(r).await.unwrap().response.info.status, 303);
}

#[tokio::test]
async fn failures_are_explained() {
    let lab = Lab::new();
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let e = lab.send(get(format!("http://{closed}/"))).await.err().unwrap();
    assert_eq!((e.kind, e.message.contains("refused")), (ErrorKind::Connect, true), "{e:?}");
    let e = lab.send(get("http://does-not-exist.invalid/")).await.err().unwrap();
    assert_eq!(e.kind, ErrorKind::Dns, "{e:?}");

    let slow = serve(|r| async move {
        if r.uri().path() == "/body" {
            let s = futures::StreamExt::chain(futures::stream::iter([Ok::<_, std::io::Error>("start")]), futures::stream::pending());
            return reply(200, &[], axum::body::Body::from_stream(s));
        }
        tokio::time::sleep(Duration::from_secs(30)).await;
        reply(200, &[], "")
    })
    .await;
    let mut r = get(format!("http://{slow}/"));
    r.options.timeout_ms = Some(200);
    let e = lab.send(r).await.err().unwrap();
    assert_eq!(e.kind, ErrorKind::Timeout);
    let mut r = get(format!("http://{slow}/body"));
    r.options.timeout_ms = Some(200);
    let o = lab.send(r).await.unwrap();
    assert_eq!((o.response.text().as_str(), o.response.info.incomplete.is_some()), ("start", true), "what arrived is kept");

    let (cancel, t) = (CancellationToken::new(), Instant::now());
    let c = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        c.cancel();
    });
    let e = lab.engine.send(&lab.job(get(format!("http://{slow}/"))), &cancel).await.err().unwrap();
    assert!(e.kind == ErrorKind::Cancelled && t.elapsed() < Duration::from_secs(2));

    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            drop(s)
        }
    });
    let e = lab.send(get(format!("http://{a}/"))).await.err().unwrap();
    assert!(e.message.contains("closed the connection"), "{e:?}");
}

#[tokio::test]
async fn cookies_belong_to_their_session() {
    let a = serve(|r| async move {
        if r.uri().path() == "/set" { reply(200, &[("set-cookie", "sid=1; Path=/")], "") } else { reply(200, &[], header(&r, "cookie")) }
    })
    .await;
    let lab = Lab::new();
    lab.send(get(format!("http://{a}/set"))).await.unwrap();
    assert_eq!(lab.send(get(format!("http://{a}/"))).await.unwrap().response.text(), "sid=1");
    let mut j = lab.job(get(format!("http://{a}/")));
    j.session = "other workspace".into();
    assert_eq!(lab.engine.send(&j, &CancellationToken::new()).await.unwrap().response.text(), "");
    let mut r = get(format!("http://{a}/"));
    r.options.no_cookies = true;
    assert_eq!(lab.send(r).await.unwrap().response.text(), "");
    assert_eq!(lab.engine.jar("lab").list().len(), 1);
    lab.engine.jar("lab").clear();
    assert_eq!(lab.send(get(format!("http://{a}/"))).await.unwrap().response.text(), "");
}

#[tokio::test]
async fn digest_authentication() {
    let a = serve(|r| async move {
        let h = header(&r, "authorization");
        if h.is_empty() {
            return reply(401, &[("www-authenticate", r#"Digest realm="r", qop="auth", algorithm=SHA-256, nonce="abc", opaque="o""#)], "");
        }
        // The server does its own calculation, with the same library in the other direction.
        let given = digest_auth::AuthorizationHeader::parse(&h).unwrap();
        let mut again = given.clone();
        again.digest(&digest_auth::AuthContext::new("ada", "pw", "/x?y=1"));
        reply(if given.response == again.response { 200 } else { 403 }, &[], "")
    })
    .await;
    let lab = Lab::new();
    let mut r = get(format!("http://{a}/x?y=1"));
    r.auth = Auth::Digest { username: "ada".into(), password: SecretField::text("pw") };
    assert_eq!(lab.send(r.clone()).await.unwrap().response.info.status, 200);
    r.auth = Auth::Digest { username: "ada".into(), password: SecretField::text("wrong") };
    assert_eq!(lab.send(r).await.unwrap().response.info.status, 403);
}

#[tokio::test]
async fn uploads() {
    let a = serve(|r| async move {
        let t = header(&r, "content-type");
        let l = header(&r, "content-length");
        reply(200, &[], format!("{t}\n{l}\n{}", text(r).await))
    })
    .await;
    let lab = Lab::new();
    std::fs::write(lab.dir.path().join("a.json"), "{\"f\":1}").unwrap();
    let mut r = Request::http("t", "POST", &format!("http://{a}/"));
    r.body = Body::Binary { path: "a.json".into(), content_type: "".into() };
    assert_eq!(lab.send(r.clone()).await.unwrap().response.text(), "application/json\n7\n{\"f\":1}");
    let part = |n: &str, v: &str, f: &str| Part { name: n.into(), value: v.into(), file: f.into(), content_type: "".into(), enabled: true };
    r.body = Body::Multipart { parts: vec![part("n", "é", ""), part("doc", "", "a.json")] };
    r.headers = vec![Pair::new("Content-Type", "multipart/form-data")];
    let t = lab.send(r.clone()).await.unwrap().response.text();
    assert!(t.starts_with("multipart/form-data; boundary="), "{t}");
    assert!(
        t.contains("name=\"n\"") && t.contains("é") && t.contains("filename=\"a.json\"") && t.contains("Content-Type: application/json"),
        "{t}"
    );
    let mut f = tempfile::NamedTempFile::new().unwrap();
    f.write_all(b"private").unwrap();
    r.body = Body::Binary { path: f.path().to_str().unwrap().into(), content_type: "".into() };
    assert_eq!(lab.send(r).await.err().unwrap().kind, ErrorKind::Approval);
}

#[tokio::test]
async fn scripts_and_tests_work_together() {
    let a = serve(|r| async move {
        let h = header(&r, "x-sign");
        let b = text(r).await;
        reply(200, &[("content-type", "application/json")], format!(r#"{{"sign":"{h}","body":{b},"id":5}}"#))
    })
    .await;
    let mut lab = Lab::new();
    let id = lab.collection.clone();
    let mut item = lab.workspace.node(&id).unwrap().item.clone();
    let Item::Folder(f) = &mut item else { panic!() };
    f.scripts.before = "baku.request.headers.set('X-Sign', baku.sha256(baku.request.body)); baku.variables.set('from', 'script')".into();
    f.tests = vec![Assertion { subject: Subject::Status, path: "".into(), op: Op::Equals, expected: "{{ok}}".into(), enabled: true }];
    f.variables = vec![Variable::new("ok", "200")];
    lab.workspace.save(item, None, &*lab.store).unwrap();
    let mut r = Request::http("t", "POST", &format!("http://{a}/"));
    r.body = Body::Json { text: r#"{"v":"{{from}}"}"#.into() };
    r.scripts.after =
        "baku.test('id', () => baku.expect(baku.response.json().id).toBe(5)); baku.variables.set('id', baku.response.json().id)".into();
    r.tests = vec![
        Assertion { subject: Subject::Json, path: "$.id".into(), op: Op::Equals, expected: "{{id}}".into(), enabled: true },
        Assertion { subject: Subject::Json, path: "$.body.v".into(), op: Op::Equals, expected: "nope".into(), enabled: true },
    ];
    let o = lab.send(r.clone()).await.unwrap();
    assert!(o.response.text().contains(&script::hash(r#"{"v":"{{from}}"}"#)), "{}", o.response.text());
    assert_eq!(o.tests.iter().map(|t| t.passed).collect::<Vec<_>>(), [true, true, true, false], "{:?}", o.tests);
    assert!(o.tests[3].message.contains("\"script\"") && o.tests[1].source == "Lab");

    let mut j = lab.job(r);
    j.approvals = Arc::new(bakuapi_core::engine::Ask { files: false, scripts: false });
    let e = lab.engine.send(&j, &CancellationToken::new()).await.err().unwrap();
    assert_eq!(e.kind, ErrorKind::Approval, "nothing runs without approval");
    assert_eq!(lab.engine.unapproved(&j).unwrap().len(), 2);
    j.skip_scripts = true;
    assert_eq!(lab.engine.send(&j, &CancellationToken::new()).await.unwrap().response.info.status, 200);
}

#[tokio::test]
async fn collection_runs() {
    let (now, peak, times) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(Mutex::new(vec![])));
    let (n, p, t) = (now.clone(), peak.clone(), times.clone());
    let a = serve(move |r| {
        let (n, p, t) = (n.clone(), p.clone(), t.clone());
        async move {
            p.fetch_max(n.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            t.lock().unwrap().push(Instant::now());
            tokio::time::sleep(Duration::from_millis(30)).await;
            n.fetch_sub(1, Ordering::SeqCst);
            let q = r.uri().query().unwrap_or("").to_string();
            reply(if q.contains("bad") { 500 } else { 200 }, &[], q)
        }
    })
    .await;
    let mut lab = Lab::new();
    let one = lab.add(Request { params: vec![Pair::new("v", "{{v}}")], ..get(format!("http://{a}/")) });
    let two = lab.add(Request { name: "u".into(), ..get(format!("http://{a}/")) });
    let base = lab.job(Request::default());
    let row = |v: &str| std::collections::HashMap::from([("v".to_string(), v.to_string())]);
    let plan = runner::Plan { requests: vec![one.clone(), two.clone()], data: vec![row("a"), row("bad"), row("c")], ..Default::default() };
    let cancel = CancellationToken::new();
    let r = runner::run(&lab.engine, &base, &plan, "Lab", None, &cancel).await.unwrap();
    assert_eq!((r.planned, r.passed, r.failed, r.success()), (6, 5, 1, false));
    assert_eq!(r.results[2].url, format!("http://{a}/?v=bad"));
    assert_eq!(peak.swap(0, Ordering::SeqCst), 1, "sequential by default");

    let r = runner::run(&lab.engine, &base, &runner::Plan { stop_on_failure: true, ..plan.clone() }, "Lab", None, &cancel).await.unwrap();
    assert_eq!((r.results.len(), r.stopped.is_some()), (3, true));

    let plan = runner::Plan { requests: vec![two; 1], iterations: 12, parallel: 3, ..Default::default() };
    let r = runner::run(&lab.engine, &base, &plan, "Lab", None, &cancel).await.unwrap();
    assert_eq!((r.passed, peak.swap(0, Ordering::SeqCst)), (12, 3), "parallel runs use the limit and never exceed it");

    times.lock().unwrap().clear();
    runner::run(&lab.engine, &base, &runner::Plan { iterations: 6, per_second: 20.0, parallel: 6, ..plan.clone() }, "Lab", None, &cancel)
        .await
        .unwrap();
    let t = times.lock().unwrap().clone();
    assert!(*t.iter().max().unwrap() - *t.iter().min().unwrap() >= Duration::from_millis(230), "the rate limit holds");

    let c = CancellationToken::new();
    let c2 = c.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        c2.cancel();
    });
    let r = runner::run(&lab.engine, &base, &runner::Plan { iterations: 1000, parallel: 1, ..plan }, "Lab", None, &c).await.unwrap();
    assert!(r.stopped.as_deref() == Some("Cancelled") && r.results.len() < 20);
}

/// The generated command is run for real, which proves quoting and structure.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn generated_curl_sends_the_same_request() {
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let s = seen.clone();
    let a = serve(move |r| {
        let s = s.clone();
        async move {
            let line = format!("{} {} {} {}", r.method(), r.uri(), header(&r, "content-type"), header(&r, "x-odd"));
            let all = format!("{line}\n{}", text(r).await);
            s.lock().unwrap().push(all);
            reply(200, &[], "ok")
        }
    })
    .await;
    let lab = Lab::new();
    let mut r = Request::http("t", "PATCH", &format!("http://{a}/a'b"));
    r.params = vec![Pair::new("q", "x y&z")];
    r.headers = vec![Pair::new("X-Odd", "it's \"$HOME\" `id`")];
    r.auth = Auth::Bearer { token: SecretField::text("never-in-code"), prefix: "Bearer".into() };
    r.body = Body::Raw { text: "line1\n'q' \"d\" \\ $x é".into(), content_type: "text/plain".into() };
    lab.send(r.clone()).await.unwrap();
    let j = lab.job(r.clone());
    let code = |t: &str| {
        let s = bakuapi_core::prepare::scope(&j.workspace, &r, j.parent.as_deref(), &Default::default());
        let p = bakuapi_core::prepare::prepare(&j.workspace, &r, &s, &*lab.store, bakuapi_core::vars::Mode::Mask, &|_| true).unwrap();
        bakuapi_core::codegen::generate(t, &p, p.url.as_str()).unwrap().code
    };
    for (t, ..) in bakuapi_core::codegen::TARGETS {
        let c = code(t);
        assert!(!c.contains("never-in-code") && c.contains("<token>"), "{t}:\n{c}");
    }
    let run = |program: &str, args: &[&str]| {
        let o = std::process::Command::new(program).args(args).env("NO_PROXY", "*").output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    };
    let curl = code("curl").replace("curl ", "curl -s ");
    tokio::task::block_in_place(|| run("sh", &["-c", &curl]));
    let s = seen.lock().unwrap().clone();
    assert_eq!(s[0], s[1], "curl:\n{curl}");
}

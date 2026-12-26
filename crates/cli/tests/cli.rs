//! The real program against a mock server in this process.

use bakuapi_core::{
    mock,
    model::*,
    secrets::{MemoryStore, SecretStore},
    workspace::Workspace,
};
use std::{path::Path, process::Output};

struct Lab {
    dir: tempfile::TempDir,
    _server: mock::Running,
}
async fn lab(script: &str) -> Lab {
    let dir = tempfile::tempdir().unwrap();
    let on = |part: MockPart, name: &str, value: &str| Condition { part, name: name.into(), op: Op::Equals, value: value.into() };
    let reply = |when: Vec<Condition>, status: u16| MockResponse { when, status, body: "{}".into(), ..Default::default() };
    let routes = vec![
        Route {
            method: "GET".into(),
            path: "/me".into(),
            responses: vec![reply(vec![on(MockPart::Header, "authorization", "Bearer s3cret-value")], 200), reply(vec![], 401)],
            ..Default::default()
        },
        Route {
            method: "GET".into(),
            path: "/items/{id}".into(),
            responses: vec![reply(vec![on(MockPart::Path, "id", "3")], 404), reply(vec![], 200)],
            ..Default::default()
        },
    ];
    let (tx, mut rx) = tokio::sync::mpsc::channel(100);
    tokio::spawn(async move { while rx.recv().await.is_some() {} });
    let server = mock::start(Mock { name: "m".into(), routes, ..Default::default() }, false, tx).await.unwrap();

    let store = MemoryStore::default();
    let mut w = Workspace::create(dir.path(), "CI").unwrap();
    let c = w.add(None, Item::Folder(Folder { name: "Shop".into(), ..Default::default() }), &store).unwrap();
    let mut me = Request { name: "Me".into(), method: "GET".into(), url: "{{base}}/me".into(), ..Default::default() };
    me.auth = Auth::Bearer { token: SecretField::Text("{{token}}".into()), prefix: "Bearer".into() };
    me.scripts.after = script.into();
    w.add(Some(&c), Item::Request(me), &store).unwrap();
    let item = Request { name: "Item".into(), method: "GET".into(), url: "{{base}}/items/{{id}}".into(), ..Default::default() };
    w.add(Some(&c), Item::Request(item), &store).unwrap();
    let var = |name: &str, value: String, secret| Variable { name: name.into(), value, secret, enabled: true, description: String::new() };
    let e = Environment {
        name: "Local".into(),
        variables: vec![
            var("base", format!("http://{}", server.address), false),
            var("token", "only-on-the-authors-computer".into(), true),
            var("id", "1".into(), false),
        ],
        ..Default::default()
    };
    w.save_environment(e, None, &store as &dyn SecretStore).unwrap();
    Lab { dir, _server: server }
}
async fn cli(dir: &Path, env: &[(&str, &str)], args: &[&str]) -> (i32, String) {
    let mut c = tokio::process::Command::new(env!("CARGO_BIN_EXE_bakuapi-cli"));
    let o: Output = c.arg(args[0]).arg(dir).args(&args[1..]).envs(env.iter().copied()).output().await.unwrap();
    (o.status.code().unwrap(), String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).into_owned())
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_with_injected_secrets_and_reports() {
    let l = lab("").await;
    let d = l.dir.path();
    let (code, out) = cli(
        d,
        &[("CI_TOKEN", "s3cret-value")],
        &[
            "run",
            "-e",
            "Local",
            "--secret-env",
            "token=CI_TOKEN",
            "--report-json",
            d.join("r.json").to_str().unwrap(),
            "--report-junit",
            d.join("r.xml").to_str().unwrap(),
        ],
    )
    .await;
    assert_eq!(code, 0, "{out}");
    let (json, xml) = (std::fs::read_to_string(d.join("r.json")).unwrap(), std::fs::read_to_string(d.join("r.xml")).unwrap());
    assert!(json.contains("\"passed\": 2") && xml.contains("tests=\"2\""), "{json}{xml}");
    assert!(![out, json, xml].concat().contains("s3cret-value"));

    let (code, out) = cli(d, &[("BAKUAPI_SECRET_TOKEN", "s3cret-value")], &["run", "-e", "Local", "-c", "Shop/Me"]).await;
    assert!(code == 0 && out.contains("1 of 1"), "{out}");
    let (code, out) = cli(d, &[("BAKUAPI_SECRET_TOKEN", "wrong")], &["run", "-e", "Local"]).await;
    assert!(code == 1 && out.contains("FAIL 401"), "{out}");
    let (code, out) = cli(d, &[], &["run", "-e", "Local", "--secret-env", "token=NOT_SET_ANYWHERE"]).await;
    assert!(code == 2 && out.contains("NOT_SET_ANYWHERE"), "{out}");
    let (code, out) = cli(d, &[], &["run", "-e", "Moon"]).await;
    assert!(code == 2 && out.contains("Available: Local"), "{out}");
    let (code, out) = cli(d, &[], &["list"]).await;
    assert!(code == 0 && out.contains("BAKUAPI_SECRET_TOKEN") && out.contains("Item"), "{out}");
}

#[tokio::test(flavor = "multi_thread")]
async fn data_rows_variables_and_bail() {
    let l = lab("").await;
    let d = l.dir.path();
    std::fs::write(d.join("rows.csv"), "id\n1\n3\n2\n").unwrap();
    let rows = d.join("rows.csv");
    let base = ["run", "-e", "Local", "-c", "Shop/Item", "--data", rows.to_str().unwrap()];
    let (code, out) = cli(d, &[], &base).await;
    assert!(code == 1 && out.contains("2 of 3 requests passed, 1 failed"), "{out}");
    let (code, out) = cli(d, &[], &[&base[..], &["--bail"]].concat()).await;
    assert!(code == 1 && out.contains("1 of 3 requests passed, 1 failed"), "{out}");
    let (code, out) = cli(d, &[], &["run", "-e", "Local", "-c", "Shop/Item", "--var", "id=3"]).await;
    assert!(code == 1 && out.contains("404"), "{out}");
    let (code, out) = cli(d, &[], &["run", "-e", "Local", "-c", "Shop/Item", "--dry-run"]).await;
    assert!(code == 0 && out.contains("/items/1"), "{out}");
}

#[tokio::test(flavor = "multi_thread")]
async fn scripts_need_an_explicit_option() {
    let l = lab("baku.test('checked', () => baku.expect(baku.response.status).toBe(200))").await;
    let d = l.dir.path();
    let env = [("BAKUAPI_SECRET_TOKEN", "s3cret-value")];
    let base = ["run", "-e", "Local", "-c", "Shop/Me"];
    let (code, out) = cli(d, &env, &base).await;
    assert!(code == 1 && out.contains("not approved"), "{out}");
    let (code, out) = cli(d, &env, &[&base[..], &["--allow-scripts"]].concat()).await;
    assert!(code == 0 && out.contains("Tests: 1 passed"), "{out}");
    let (code, out) = cli(d, &env, &[&base[..], &["--skip-scripts"]].concat()).await;
    assert!(code == 0 && out.contains("Tests: 0 passed"), "{out}");
}

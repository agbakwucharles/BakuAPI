mod common;
use bakuapi_core::{ErrorKind, auth, model::*, secrets::SecretStore};
use base64::{Engine as _, prelude::*};
use common::*;
use sha2::Digest;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio_util::sync::CancellationToken;

fn form(s: &str) -> HashMap<String, String> {
    url::form_urlencoded::parse(s.as_bytes()).into_owned().collect()
}

/// A small authorization server that checks what the standards ask for.
async fn idp(lifetime: i64) -> (std::net::SocketAddr, Arc<AtomicUsize>, Arc<Mutex<Option<String>>>) {
    let (count, challenge) = (Arc::new(AtomicUsize::new(0)), Arc::new(Mutex::new(None)));
    let (n, c) = (count.clone(), challenge.clone());
    let a = serve(move |r| {
        let (n, c) = (n.clone(), c.clone());
        async move {
            if r.uri().path() == "/api" {
                return reply(200, &[], header(&r, "authorization"));
            }
            let basic = header(&r, "authorization");
            let f = form(&text(r).await);
            tokio::time::sleep(Duration::from_millis(30)).await;
            let k = n.fetch_add(1, Ordering::SeqCst) + 1;
            let bad = |e: &str| reply(400, &[], format!(r#"{{"error":"{e}"}}"#));
            match f["grant_type"].as_str() {
                "client_credentials" if basic != format!("Basic {}", BASE64_STANDARD.encode("id:s%2Bcret")) => bad("invalid_client"),
                "client_credentials" => {
                    reply(200, &[], format!(r#"{{"access_token":"cc-{k}","expires_in":{lifetime},"scope":"{}"}}"#, f["scope"]))
                }
                "authorization_code" => {
                    let proof = BASE64_URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(f["code_verifier"].as_bytes()));
                    if c.lock().unwrap().as_deref() != Some(proof.as_str())
                        || f["code"] != "the-code"
                        || !f["redirect_uri"].starts_with("http://127.0.0.1:")
                    {
                        return bad("invalid_grant");
                    }
                    reply(200, &[], format!(r#"{{"access_token":"ac-{k}","refresh_token":"rt-{k}","expires_in":{lifetime}}}"#))
                }
                "refresh_token" if f["refresh_token"] == "rt-1" => {
                    reply(200, &[], format!(r#"{{"access_token":"fresh-{k}","refresh_token":"rt-1","expires_in":3600}}"#))
                }
                _ => bad("invalid_grant"),
            }
        }
    })
    .await;
    (a, count, challenge)
}
fn request(a: std::net::SocketAddr, grant: Grant) -> Request {
    let mut r = Request::http("t", "GET", &format!("http://{a}/api"));
    r.id = "node".into();
    r.auth = Auth::Oauth2(OAuth2 {
        grant,
        auth_url: format!("http://{a}/authorize"),
        token_url: format!("http://{a}/token"),
        client_id: "id".into(),
        client_secret: if grant == Grant::ClientCredentials { SecretField::text("s+cret") } else { SecretField::default() },
        scope: "read".into(),
        ..Default::default()
    });
    r
}

#[tokio::test]
async fn client_credentials_are_cached_and_shared() {
    let (a, count, _) = idp(3600).await;
    let lab = Lab::new();
    let r = request(a, Grant::ClientCredentials);
    let all = futures::future::join_all((0..8).map(|_| lab.send(r.clone()))).await;
    for o in all {
        let o = o.unwrap();
        assert_eq!(o.response.text(), "Bearer cc-1");
        assert!(!serde_json::to_string(&o.response.info.sent).unwrap().contains("cc-1"));
    }
    assert_eq!(count.load(Ordering::SeqCst), 1, "eight parallel requests use one token");
    let mut other = r.clone();
    let Auth::Oauth2(o) = &mut other.auth else { panic!() };
    o.scope = "write".into();
    assert_eq!(lab.send(other).await.unwrap().response.text(), "Bearer cc-2", "a token is only used with its own settings");
    let mut wrong = r;
    let Auth::Oauth2(o) = &mut wrong.auth else { panic!() };
    (o.client_secret, o.scope) = (SecretField::text("no"), "x".into());
    let e = lab.send(wrong).await.err().unwrap();
    assert!(e.kind == ErrorKind::Auth && e.message.contains("invalid_client"), "{e:?}");
}

#[tokio::test]
async fn authorization_code_with_pkce_and_refresh() {
    let (a, count, challenge) = idp(1).await;
    let lab = Lab::new();
    let j = lab.job(request(a, Grant::AuthorizationCode));
    let none = CancellationToken::new();
    let e = lab.engine.send(&j, &none).await.err().unwrap();
    assert!(e.message.contains("no valid access token"));
    let (c, key) = lab.engine.oauth(&j).await.unwrap();
    let store: Arc<dyn SecretStore> = lab.store.clone();
    let browse = |url: &str| {
        let q: HashMap<String, String> = url::Url::parse(url).unwrap().query_pairs().into_owned().collect();
        assert_eq!((q["response_type"].as_str(), q["code_challenge_method"].as_str(), q["scope"].as_str()), ("code", "S256", "read"));
        assert!(q["state"].len() > 40);
        *challenge.lock().unwrap() = Some(q["code_challenge"].clone());
        tokio::spawn(async move {
            let get = |u: String| async move {
                reqwest::Client::builder().no_proxy().build().unwrap().get(u).send().await.unwrap().status().as_u16()
            };
            let base = q["redirect_uri"].clone();
            assert_eq!(get(format!("{base}?code=evil&state=guess")).await, 404, "a foreign answer is ignored");
            assert_eq!(get(format!("{base}?code=the-code&state={}", q["state"])).await, 200);
        });
        Ok(())
    };
    bakuapi_core::tls::PROVIDER.as_ref().clone().install_default().ok();
    auth::authorize(&c, &key, &store, &j.transport, browse, &none).await.unwrap();
    let s = auth::status(&*store, &key).unwrap();
    assert!(s.present && s.refreshable);
    // The token lives for one second, which is less than the safety margin.
    let all = futures::future::join_all((0..5).map(|_| lab.engine.send(&j, &none))).await;
    for o in all {
        assert_eq!(o.unwrap().response.text(), "Bearer fresh-2");
    }
    assert_eq!(count.load(Ordering::SeqCst), 2, "one sign-in and one refresh");
}

#[tokio::test]
async fn unsafe_endpoints_are_refused() {
    let (a, ..) = idp(1).await;
    let lab = Lab::new();
    let mut r = request(a, Grant::ClientCredentials);
    let Auth::Oauth2(o) = &mut r.auth else { panic!() };
    o.token_url = "http://auth.example.test/token".into();
    assert!(lab.send(r).await.err().unwrap().message.contains("must use https"));
}

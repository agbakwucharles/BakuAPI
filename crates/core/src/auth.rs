//! OAuth 2.0: authorization code with PKCE (RFC 7636, RFC 8252), client credentials and refresh.
//! Tokens are kept in the credential store only.

use crate::{
    error::{Error, ErrorKind, Result},
    http::{self, Transport},
    model::{ClientAuth, Grant, RequestOptions},
    prepare::{Payload, Prepared},
    secrets::{Secret, SecretStore},
};
use base64::{
    Engine as _,
    prelude::{BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio_util::sync::CancellationToken;
use url::Url;
use zeroize::Zeroizing;

#[derive(Clone)]
pub struct OAuthConfig {
    pub grant: Grant,
    pub auth_url: String,
    pub token_url: String,
    pub client_id: String,
    pub client_secret: Secret,
    pub scope: String,
    pub audience: String,
    pub redirect_port: u16,
    pub client_auth: ClientAuth,
}
impl OAuthConfig {
    /// A stored token is only used with the settings it was issued for.
    fn fingerprint(&self) -> String {
        let text = [&self.token_url, &self.client_id, &self.scope, &self.audience].map(|s| s.trim()).join("\n");
        BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(text.as_bytes()))
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Token {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    /// Unix seconds
    #[serde(default)]
    pub expires_at: Option<i64>,
    #[serde(default)]
    pub scope: Option<String>,
    fingerprint: String,
}
impl Drop for Token {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.access_token);
        zeroize::Zeroize::zeroize(&mut self.refresh_token);
    }
}

/// What the interface may know about a token
#[derive(Debug, Clone, Serialize)]
pub struct TokenStatus {
    pub present: bool,
    pub expires_at: Option<i64>,
    pub refreshable: bool,
    pub scope: Option<String>,
}

pub fn status(store: &dyn SecretStore, key: &str) -> Result<TokenStatus> {
    let t = load(store, key)?;
    Ok(TokenStatus {
        present: t.is_some(),
        expires_at: t.as_ref().and_then(|t| t.expires_at),
        refreshable: t.as_ref().is_some_and(|t| t.refresh_token.is_some()),
        scope: t.as_ref().and_then(|t| t.scope.clone()),
    })
}
fn load(store: &dyn SecretStore, key: &str) -> Result<Option<Token>> {
    Ok(store.get(key)?.and_then(|s| serde_json::from_str(&s).ok()))
}
fn save(store: &dyn SecretStore, key: &str, t: &Token) -> Result<()> {
    store.set(key, &Zeroizing::new(serde_json::to_string(t)?))
}

/// Codes and tokens only travel over TLS, or to this computer.
fn endpoint(url: &str, what: &str) -> Result<Url> {
    let u = Url::parse(url.trim()).map_err(|_| Error::auth(format!("The {what} URL is not valid")))?;
    let local = match u.host() {
        Some(url::Host::Domain(d)) => d == "localhost" || d.ends_with(".localhost"),
        Some(url::Host::Ipv4(a)) => a.is_loopback(),
        Some(url::Host::Ipv6(a)) => a.is_loopback(),
        None => false,
    };
    match u.scheme() {
        "https" => Ok(u),
        "http" if local => Ok(u),
        _ => Err(Error::auth(format!("The {what} URL must use https. Plain http is only allowed for localhost."))),
    }
}

/// A usable access token: the stored one, a refreshed one, or a new one for client credentials.
/// The caller makes sure that only one task does this for the same key.
pub async fn token(c: &OAuthConfig, key: &str, store: &Arc<dyn SecretStore>, t: &Transport, cancel: &CancellationToken) -> Result<Token> {
    let (s, k) = (store.clone(), key.to_string());
    let stored = tokio::task::spawn_blocking(move || load(&*s, &k)).await.map_err(|e| Error::internal(e.to_string()))??;
    let stored = stored.filter(|s| s.fingerprint == c.fingerprint());
    if let Some(s) = &stored
        && s.expires_at.is_none_or(|e| e - 30 > chrono::Utc::now().timestamp())
    {
        return Ok(s.clone());
    }
    let fresh = match (stored.as_ref().and_then(|s| s.refresh_token.clone()), c.grant) {
        (Some(r), _) => {
            let mut fresh = exchange(c, &[("grant_type", "refresh_token"), ("refresh_token", &r)], t, cancel).await.map_err(|e| {
                if e.kind == ErrorKind::Auth {
                    e.hint("The sign-in has expired. Get a new token in the authentication settings.")
                } else {
                    e
                }
            })?;
            // A server that does not rotate refresh tokens leaves it out.
            fresh.refresh_token.get_or_insert(r);
            fresh
        }
        (None, Grant::ClientCredentials) => {
            let mut form = vec![("grant_type", "client_credentials")];
            if !c.scope.trim().is_empty() {
                form.push(("scope", c.scope.trim()));
            }
            if !c.audience.trim().is_empty() {
                form.push(("audience", c.audience.trim()));
            }
            exchange(c, &form, t, cancel).await?
        }
        (None, Grant::AuthorizationCode) => {
            return Err(
                Error::auth("There is no valid access token").hint("Choose \"Get token\" in the authentication settings to sign in.")
            );
        }
    };
    let (s, k, f) = (store.clone(), key.to_string(), fresh.clone());
    tokio::task::spawn_blocking(move || save(&*s, &k, &f)).await.map_err(|e| Error::internal(e.to_string()))??;
    Ok(fresh)
}

async fn exchange(c: &OAuthConfig, form: &[(&str, &str)], t: &Transport, cancel: &CancellationToken) -> Result<Token> {
    let url = endpoint(&c.token_url, "token")?;
    let mut pairs = form.to_vec();
    let mut headers = vec![
        ("Content-Type".to_string(), "application/x-www-form-urlencoded".to_string()),
        ("Accept".into(), "application/json".into()),
        ("User-Agent".into(), format!("BakuAPI/{}", crate::VERSION)),
    ];
    let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
    if c.client_secret.is_empty() || c.client_auth == ClientAuth::Body {
        pairs.push(("client_id", &c.client_id));
        if !c.client_secret.is_empty() {
            pairs.push(("client_secret", &c.client_secret));
        }
    } else {
        // RFC 6749, section 2.3.1: both parts are form-encoded first.
        headers.push((
            "Authorization".into(),
            format!("Basic {}", BASE64_STANDARD.encode(format!("{}:{}", enc(&c.client_id), enc(&c.client_secret)))),
        ));
    }
    let body = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(pairs).finish();
    let p = Prepared {
        method: "POST".into(),
        url,
        headers,
        payload: Payload::Bytes(body.into()),
        digest: None,
        identity: None,
        oauth: None,
        credential_header: None,
        options: RequestOptions { follow_redirects: Some(false), no_cookies: true, ..Default::default() },
        used: Default::default(),
        secrets: vec![c.client_secret.clone()],
        warnings: vec![],
    };
    let r = http::execute(&p, t, None, cancel).await?;
    let v: serde_json::Value = serde_json::from_str(&r.text()).unwrap_or_default();
    if r.info.status != 200 {
        let code = v["error"].as_str().unwrap_or("no error code");
        let text = v["error_description"].as_str().map(|d| format!(": {d}")).unwrap_or_default();
        return Err(Error::auth(format!("The token server answered with status {} ({code}{text})", r.info.status)));
    }
    let access =
        v["access_token"].as_str().filter(|s| !s.is_empty()).ok_or_else(|| Error::auth("The token server's answer has no access_token"))?;
    let lifetime = v["expires_in"].as_i64().or_else(|| v["expires_in"].as_str().and_then(|s| s.parse().ok()));
    Ok(Token {
        access_token: access.into(),
        refresh_token: v["refresh_token"].as_str().map(Into::into),
        expires_at: lifetime.map(|s| chrono::Utc::now().timestamp() + s),
        scope: v["scope"].as_str().map(Into::into),
        fingerprint: c.fingerprint(),
    })
}

fn random_token() -> String {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).expect("system random source");
    BASE64_URL_SAFE_NO_PAD.encode(b)
}

/// Signs in through the system browser. `browse` opens the address. The answer comes back to a
/// listener on 127.0.0.1 that exists only for the duration of this call.
pub async fn authorize(
    c: &OAuthConfig,
    key: &str,
    store: &Arc<dyn SecretStore>,
    t: &Transport,
    browse: impl FnOnce(&str) -> Result<()>,
    cancel: &CancellationToken,
) -> Result<()> {
    if c.grant == Grant::ClientCredentials {
        // Forces a new token.
        let (s, k) = (store.clone(), key.to_string());
        tokio::task::spawn_blocking(move || s.delete(&k)).await.map_err(|e| Error::internal(e.to_string()))??;
        return token(c, key, store, t, cancel).await.map(|_| ());
    }
    let mut url = endpoint(&c.auth_url, "authorization")?;
    endpoint(&c.token_url, "token")?;
    if c.client_id.trim().is_empty() {
        return Err(Error::auth("Enter the client ID"));
    }
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", c.redirect_port))
        .await
        .map_err(|_| Error::auth(format!("Port {} for the redirect address is in use", c.redirect_port)))?;
    let redirect = format!("http://127.0.0.1:{}/callback", listener.local_addr()?.port());
    let (verifier, state) = (Zeroizing::new(random_token()), random_token());
    let challenge = BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("response_type", "code").append_pair("client_id", c.client_id.trim()).append_pair("redirect_uri", &redirect);
        q.append_pair("state", &state).append_pair("code_challenge", &challenge).append_pair("code_challenge_method", "S256");
        if !c.scope.trim().is_empty() {
            q.append_pair("scope", c.scope.trim());
        }
        if !c.audience.trim().is_empty() {
            q.append_pair("audience", c.audience.trim());
        }
    }
    browse(url.as_str())?;
    let code = tokio::select! {
        r = callback(listener, &state) => r?,
        _ = cancel.cancelled() => return Err(Error::cancelled()),
        _ = tokio::time::sleep(Duration::from_secs(300)) => return Err(Error::new(ErrorKind::Timeout, "The sign-in was not completed within 5 minutes")),
    };
    let form = [("grant_type", "authorization_code"), ("code", &*code), ("redirect_uri", &redirect), ("code_verifier", &**verifier)];
    let fresh = exchange(c, &form, t, cancel).await?;
    let (s, k) = (store.clone(), key.to_string());
    tokio::task::spawn_blocking(move || save(&*s, &k, &fresh)).await.map_err(|e| Error::internal(e.to_string()))?
}

async fn callback(listener: tokio::net::TcpListener, state: &str) -> Result<Zeroizing<String>> {
    loop {
        let (mut s, _) = listener.accept().await?;
        let mut line = String::new();
        // Browsers open spare connections and ask for icons. Those must not end the sign-in.
        let read = tokio::time::timeout(
            Duration::from_secs(5),
            tokio::io::AsyncReadExt::take(BufReader::new(&mut s), 16 * 1024).read_line(&mut line),
        )
        .await;
        if !matches!(read, Ok(Ok(n)) if n > 0) {
            continue;
        }
        let path = line.split_whitespace().nth(1).unwrap_or("");
        let url = Url::parse("http://127.0.0.1").and_then(|u| u.join(path)).map_err(|_| Error::auth("Invalid redirect"))?;
        let get = |n: &str| url.query_pairs().find(|p| p.0 == n).map(|p| p.1.into_owned());
        // A wrong state can come from any page in the browser. It is ignored, not trusted.
        let ours = url.path() == "/callback" && get("state").as_deref() == Some(state);
        let (status, text) = match (ours, get("code")) {
            (false, _) => ("404 Not Found", "This is not the answer BakuAPI is waiting for."),
            (true, Some(_)) => ("200 OK", "You are signed in. You can close this page and return to BakuAPI."),
            (true, None) => ("200 OK", "The sign-in failed. Return to BakuAPI for details."),
        };
        let page =
            format!("<!doctype html><meta charset=utf-8><title>BakuAPI</title><p style=\"font:16px system-ui;margin:3rem\">{text}</p>");
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n",
            page.len()
        );
        let _ = s.write_all((head + &page).as_bytes()).await;
        let _ = s.shutdown().await;
        if ours {
            return get("code").map(Zeroizing::new).ok_or_else(|| {
                let why = get("error_description").or_else(|| get("error")).unwrap_or_else(|| "no code was returned".into());
                Error::auth(format!("The sign-in failed: {why}"))
            });
        }
    }
}

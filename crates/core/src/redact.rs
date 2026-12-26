//! Removes credentials from anything that is shown, logged, stored in history or exported.

use crate::model::{Auth, Body, Pair, SecretField};
use crate::secrets::Secret;
use regex::Regex;
use std::sync::LazyLock;

pub const MASK: &str = "••••••";

const NAMES: &[&str] =
    &["authorization", "cookie", "token", "secret", "password", "passwd", "apikey", "credential", "signature", "session", "privatekey"];

/// Whether a header, parameter or field of this name usually carries a credential.
pub fn is_sensitive(name: &str) -> bool {
    let n: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    NAMES.iter().any(|k| n.contains(k)) || n == "auth" || n == "xauth"
}

/// Replaces every known secret value. Longer values go first, so a secret inside another one leaves no rest.
pub fn values(text: &str, secrets: &[Secret]) -> String {
    let mut list: Vec<&str> = secrets.iter().map(|s| s.as_str()).filter(|s| s.len() > 3).collect();
    list.sort_by_key(|s| std::cmp::Reverse(s.len()));
    list.dedup();
    list.iter().fold(text.to_string(), |t, s| t.replace(s, MASK))
}

pub fn header(name: &str, value: &str, secrets: &[Secret]) -> String {
    if !is_sensitive(name) {
        return values(value, secrets);
    }
    // The scheme is useful and not secret.
    match value.split_once(' ') {
        Some((scheme, _)) if name.to_ascii_lowercase().ends_with("authorization") => format!("{scheme} {MASK}"),
        _ => MASK.into(),
    }
}

fn scrub(pairs: &mut [Pair], found: &mut usize) {
    for p in pairs {
        if is_sensitive(&p.name) && !p.value.is_empty() && !p.value.contains("{{") {
            p.value = String::new();
            *found += 1;
        }
    }
}

/// Empties literal credentials in headers, parameters and authentication. Returns how many there were.
pub fn item(i: &mut crate::model::Item) -> usize {
    let mut found = 0;
    for (_, field) in i.auth_mut().secrets_mut() {
        if field.literal().is_some() {
            found += 1;
        }
        if field.literal().is_some() || matches!(field, SecretField::Stored { .. }) {
            *field = SecretField::default();
        }
    }
    for v in i.variables_mut().iter_mut().filter(|v| v.secret && !v.value.is_empty()) {
        v.value = String::new();
        found += 1;
    }
    scrub(i.headers_mut(), &mut found);
    if let crate::model::Item::Request(r) = i {
        scrub(&mut r.params, &mut found);
        match &mut r.body {
            Body::Form { fields } => scrub(fields, &mut found),
            Body::Multipart { parts } => {
                for p in parts.iter_mut().filter(|p| is_sensitive(&p.name) && !p.value.is_empty() && !p.value.contains("{{")) {
                    p.value = String::new();
                    found += 1;
                }
            }
            Body::Json { text } | Body::Raw { text, .. } => scrub_json(text, &mut found),
            Body::Graphql { variables, .. } => scrub_json(variables, &mut found),
            _ => {}
        }
        for e in &mut r.examples {
            scrub(&mut e.headers, &mut found);
            scrub_json(&mut e.body, &mut found);
        }
        for m in &mut r.stream.messages {
            scrub_json(&mut m.text, &mut found);
        }
        for u in [&mut r.url, &mut r.stream.subscription_url] {
            let clean = url_query(u);
            if clean != *u {
                *u = clean.replace(MASK, "");
                found += 1;
            }
        }
        if let Some(clean) = url_userinfo(&r.url) {
            r.url = clean;
            found += 1;
        }
    }
    found
}

static JSON_FIELD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""([^"\\]{1,80})"(\s*:\s*)"((?:[^"\\]|\\.)+)""#).expect("a valid pattern"));

/// Empties text fields such as `"password": "..."` and leaves everything else as it was written.
fn scrub_json(text: &mut String, found: &mut usize) {
    let mut n = 0;
    let out = JSON_FIELD.replace_all(text, |c: &regex::Captures| {
        if is_sensitive(&c[1]) && !c[3].contains("{{") {
            n += 1;
            format!("\"{}\"{}\"\"", &c[1], &c[2])
        } else {
            c[0].to_string()
        }
    });
    if n > 0 {
        *text = out.into_owned();
        *found += n;
    }
}

/// The address without `user:password@`, if it has one.
pub fn url_userinfo(url: &str) -> Option<String> {
    let start = url.find("://")? + 3;
    let end = url[start..].find(['/', '?', '#']).map_or(url.len(), |i| start + i);
    let at = start + url[start..end].rfind('@')?;
    if url[start..at].contains("{{") {
        return None;
    }
    Some(format!("{}{}", &url[..start], &url[at + 1..]))
}

/// Hides the values of query parameters whose names suggest a credential.
pub fn url_query(url: &str) -> String {
    let Some((base, query)) = url.split_once('?') else { return url.into() };
    let list: Vec<String> = query
        .split('&')
        .map(|p| match p.split_once('=') {
            Some((n, v)) if is_sensitive(n) && !v.is_empty() && !v.contains("{{") => format!("{n}={MASK}"),
            _ => p.into(),
        })
        .collect();
    format!("{base}?{}", list.join("&"))
}

pub fn auth_type(a: &Auth) -> &'static str {
    match a {
        Auth::Inherit => "inherit",
        Auth::None => "none",
        Auth::Basic { .. } => "basic",
        Auth::Bearer { .. } => "bearer",
        Auth::ApiKey { .. } => "api key",
        Auth::Digest { .. } => "digest",
        Auth::Oauth2(_) => "oauth2",
        Auth::Mtls { .. } => "mtls",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Item, Request};
    use zeroize::Zeroizing;

    #[test]
    fn hides_credentials() {
        let s = [Zeroizing::new("hunter22".to_string()), Zeroizing::new("hunter".to_string())];
        assert_eq!(values("a=hunter22&b=hunter", &s), format!("a={MASK}&b={MASK}"));
        assert_eq!(header("Authorization", "Bearer abc", &[]), format!("Bearer {MASK}"));
        assert_eq!(header("X-Api-Key", "abc", &[]), MASK);
        assert_eq!(header("Accept", "application/json", &[]), "application/json");
        assert_eq!(url_userinfo("https://u:p@h/x?a=@b").unwrap(), "https://h/x?a=@b");
        assert!(url_userinfo("https://h/x@y").is_none());
        assert_eq!(url_query("https://h/?a=1&api_key=x&token={{t}}"), format!("https://h/?a=1&api_key={MASK}&token={{{{t}}}}"));

        let mut r = Request::http("a", "GET", "https://u:p@h/?q=1&api_key=abc&token={{t}}");
        r.body = Body::Json { text: r#"{ "user": "me", "password": "abc", "refresh_token" : "a\"bc", "secret": "{{t}}" }"#.into() };
        r.headers = vec![Pair::new("X-Api-Key", "abc"), Pair::new("Authorization", "Bearer {{t}}")];
        r.auth = Auth::Bearer { token: SecretField::text("abc"), prefix: "Bearer".into() };
        let mut i = Item::Request(r);
        assert_eq!(item(&mut i), 6);
        let text = serde_json::to_string(&i).unwrap();
        assert!(!text.contains("abc") && !text.contains("bc") && !text.contains("u:p") && text.contains("{{t}}"), "{text}");
        let Item::Request(r) = i else { unreachable!() };
        assert_eq!(r.url, "https://h/?q=1&api_key=&token={{t}}");
        assert_eq!(r.body, Body::Json { text: r#"{ "user": "me", "password": "", "refresh_token" : "", "secret": "{{t}}" }"#.into() });
    }
}

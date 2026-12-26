//! Parses a cURL command line. It is only read, never handed to a shell.

use super::{Level, Note, body_for, lift_auth, split_query};
use crate::{
    error::{Error, Result},
    model::*,
};

/// Splits like a POSIX shell, without any expansion. `$'...'` comes from the browsers' "Copy as cURL".
fn words(s: &str) -> Result<Vec<String>> {
    let mut out = vec![];
    let mut cur: Option<String> = None;
    let mut it = s.chars().peekable();
    let open = || Error::validation("A quote in the command is not closed");
    while let Some(c) = it.next() {
        match c {
            ' ' | '\t' | '\n' | '\r' => out.extend(cur.take()),
            // The rest would be other commands.
            '|' | ';' | '&' | '>' | '<' if cur.is_none() => break,
            '\\' | '^' if matches!(it.peek(), Some('\n' | '\r')) => {
                while matches!(it.peek(), Some('\n' | '\r')) {
                    it.next();
                }
            }
            '\\' => cur.get_or_insert_default().extend(it.next()),
            '\'' => {
                let w = cur.get_or_insert_default();
                loop {
                    match it.next().ok_or_else(open)? {
                        '\'' => break,
                        c => w.push(c),
                    }
                }
            }
            '"' => {
                let w = cur.get_or_insert_default();
                loop {
                    match it.next().ok_or_else(open)? {
                        '"' => break,
                        '\\' => match it.next().ok_or_else(open)? {
                            '\n' => {}
                            c @ ('"' | '\\' | '$' | '`') => w.push(c),
                            c => {
                                w.push('\\');
                                w.push(c);
                            }
                        },
                        c => w.push(c),
                    }
                }
            }
            '$' if it.peek() == Some(&'\'') => {
                it.next();
                let w = cur.get_or_insert_default();
                loop {
                    match it.next().ok_or_else(open)? {
                        '\'' => break,
                        '\\' => match it.next().ok_or_else(open)? {
                            'n' => w.push('\n'),
                            'r' => w.push('\r'),
                            't' => w.push('\t'),
                            k @ ('u' | 'x') => {
                                let mut hex = String::new();
                                while hex.len() < if k == 'u' { 4 } else { 2 } && it.peek().is_some_and(char::is_ascii_hexdigit) {
                                    hex.extend(it.next());
                                }
                                w.push(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).unwrap_or('\u{FFFD}'));
                            }
                            c => w.push(c),
                        },
                        c => w.push(c),
                    }
                }
            }
            c => cur.get_or_insert_default().push(c),
        }
    }
    out.extend(cur);
    Ok(out)
}

const WITH_VALUE: &str = "XHdFubAeomxwEcyYzCKTrtUDPQ";

pub fn parse(command: &str) -> Result<(Request, Vec<Note>)> {
    let words = words(command.trim().trim_start_matches("$ "))?;
    let mut it = words.into_iter().peekable();
    match it.next().as_deref() {
        Some("curl" | "curl.exe") => {}
        _ => return Err(Error::validation("The command does not start with curl")),
    }
    let mut r = Request::default();
    let mut notes: Vec<Note> = vec![];
    let (mut url, mut method, mut user, mut json) = (None, None, None, false);
    let (mut data, mut parts): (Vec<String>, Vec<Part>) = (vec![], vec![]);
    let (mut file, mut get, mut head, mut digest) = (None, false, false, false);
    let mut note = |level, m: String| notes.push(Note { level, item: "cURL command".into(), message: m });
    // Turns `-sSLd value`, `--opt=value` and `-XPOST` into pairs of option and value.
    let mut queue: Vec<(String, Option<String>)> = vec![];
    while let Some(w) = it.next() {
        if let Some(long) = w.strip_prefix("--") {
            if let Some((n, v)) = long.split_once('=') {
                queue.push((format!("--{n}"), Some(v.into())));
            } else {
                queue.push((w, None));
            }
        } else if w.len() > 1 && w.starts_with('-') {
            for (i, c) in w[1..].char_indices() {
                if WITH_VALUE.contains(c) {
                    let rest = &w[1 + i + c.len_utf8()..];
                    queue.push((format!("-{c}"), (!rest.is_empty()).then(|| rest.into())));
                    break;
                }
                queue.push((format!("-{c}"), None));
            }
        } else {
            queue.push((String::new(), Some(w)));
        }
        let Some((name, value)) = queue.last_mut().filter(|q| q.1.is_none() && !q.0.is_empty()) else { continue };
        const LONG: &[&str] = &[
            "--request",
            "--header",
            "--data",
            "--data-raw",
            "--data-ascii",
            "--data-binary",
            "--data-urlencode",
            "--json",
            "--form",
            "--form-string",
            "--user",
            "--cookie",
            "--user-agent",
            "--referer",
            "--output",
            "--max-time",
            "--connect-timeout",
            "--proxy",
            "--proxy-user",
            "--cert",
            "--key",
            "--cacert",
            "--url",
            "--oauth2-bearer",
            "--upload-file",
            "--max-redirs",
            "--write-out",
            "--cookie-jar",
            "--retry",
            "--resolve",
            "--interface",
            "--ciphers",
            "--config",
            "--range",
            "--limit-rate",
        ];
        if LONG.contains(&name.as_str()) || (name.len() == 2 && WITH_VALUE.contains(&name[1..])) {
            *value = Some(it.next().ok_or_else(|| Error::validation(format!("The option {name} has no value")))?);
        }
    }
    for (name, value) in queue {
        let v = value.unwrap_or_default();
        match name.as_str() {
            "" | "--url" if url.is_none() => url = Some(v),
            "" | "--url" => note(Level::Unsupported, format!("Only the first address is imported, not {v}")),
            "-X" | "--request" => method = Some(v),
            "-H" | "--header" => match v.split_once(':') {
                Some((n, x)) if !x.trim().is_empty() => r.headers.push(Pair::new(n.trim(), x.trim())),
                Some(_) => {}
                None => {
                    if let Some(n) = v.strip_suffix(';') {
                        r.headers.push(Pair::new(n.trim(), ""));
                    } else if let Some(f) = v.strip_prefix('@') {
                        note(Level::Unsupported, format!("Headers from the file {f}"));
                    }
                }
            },
            "-d" | "--data" | "--data-ascii" | "--data-binary" if v.starts_with('@') => file = Some(v[1..].to_string()),
            "-T" | "--upload-file" => {
                file = Some(v);
                method.get_or_insert("PUT".into());
            }
            "-d" | "--data" | "--data-ascii" | "--data-raw" | "--data-binary" => data.push(v),
            "--data-urlencode" => {
                let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
                match v.split_once('=') {
                    Some(("", x)) => data.push(enc(x)),
                    Some((n, x)) => data.push(format!("{n}={}", enc(x))),
                    None if v.contains('@') => note(Level::Unsupported, format!("Form data from a file: {v}")),
                    None => data.push(enc(&v)),
                }
            }
            "--json" => {
                json = true;
                data.push(v);
            }
            "-F" | "--form" | "--form-string" => {
                let (n, x) = v.split_once('=').unwrap_or((&v, ""));
                let mut p = Part { name: n.into(), value: String::new(), file: String::new(), content_type: String::new(), enabled: true };
                if name != "--form-string" && x.starts_with(['@', '<']) {
                    let mut fields = x[1..].split(';');
                    p.file = fields.next().unwrap_or("").trim_matches('"').into();
                    p.content_type = fields.find_map(|f| f.trim().strip_prefix("type=")).unwrap_or("").into();
                } else {
                    p.value = x.into();
                }
                parts.push(p);
            }
            "-u" | "--user" => user = Some(v),
            "--oauth2-bearer" => r.auth = Auth::Bearer { token: SecretField::text(v), prefix: "Bearer".into() },
            "--digest" => digest = true,
            "-b" | "--cookie" if v.contains('=') => r.headers.push(Pair::new("Cookie", v)),
            "-b" | "--cookie" => note(Level::Unsupported, format!("Cookies from the file {v}")),
            "-A" | "--user-agent" => r.headers.push(Pair::new("User-Agent", v)),
            "-e" | "--referer" => r.headers.push(Pair::new("Referer", v)),
            "-r" | "--range" => r.headers.push(Pair::new("Range", format!("bytes={v}"))),
            "-G" | "--get" => get = true,
            "-I" | "--head" => head = true,
            "-L" | "--location" => r.options.follow_redirects = Some(true),
            "--max-redirs" => r.options.max_redirects = v.parse().ok(),
            "-m" | "--max-time" => r.options.timeout_ms = v.parse::<f64>().ok().map(|s| (s * 1000.0) as u64),
            "-0" | "--http1.0" | "--http1.1" => r.options.http_version = HttpVersion::Http1,
            "--http2" | "--http2-prior-knowledge" => r.options.http_version = HttpVersion::Http2,
            "-k" | "--insecure" => note(
                Level::Unsupported,
                "Certificate checks stay on. Add an exception for the host in Settings → Network if you need one.".into(),
            ),
            "-x" | "--proxy" | "-U" | "--proxy-user" => {
                note(Level::Unsupported, "The proxy is set in Settings → Network, not in requests".into())
            }
            "-E" | "--cert" | "--key" | "--cacert" => {
                note(Level::Unsupported, format!("{name} {v}: add the certificate in the authentication settings"))
            }
            // These only change what curl prints or how it behaves.
            "-s" | "-S" | "-v" | "-i" | "-f" | "-N" | "-#" | "-g" | "-o" | "-O" | "-w" | "--compressed" | "--silent" | "--show-error"
            | "--verbose" | "--include" | "--fail" | "--output" | "--write-out" | "--no-buffer" | "--globoff" | "--progress-bar"
            | "--fail-with-body" => {}
            other => note(Level::Unsupported, format!("The option {other} is not supported")),
        }
    }
    let address = url.filter(|u| !u.is_empty()).ok_or_else(|| Error::validation("The command has no address"))?;
    let address = if address.contains("://") { address } else { format!("http://{address}") };
    let (base, params) = split_query(&address);
    r.url = base;
    r.params = params;
    let type_header = r.headers.iter().find(|h| h.name.eq_ignore_ascii_case("content-type")).map(|h| h.value.clone());
    let has_body = !data.is_empty() || !parts.is_empty() || file.is_some();
    if get && !data.is_empty() {
        r.params.extend(split_query(&format!("x?{}", data.join("&"))).1);
    } else if !parts.is_empty() {
        r.body = Body::Multipart { parts };
        r.headers.retain(|h| !h.name.eq_ignore_ascii_case("content-type"));
    } else if let Some(path) = file {
        r.body = Body::Binary { path, content_type: type_header.clone().unwrap_or_default() };
    } else if !data.is_empty() {
        let kind = if json {
            "application/json".into()
        } else {
            type_header.clone().unwrap_or_else(|| "application/x-www-form-urlencoded".into())
        };
        let text = data.join(if kind.contains("json") { "" } else { "&" });
        // `-d '{...}'` without a type is almost always meant as JSON, but curl labels it as a form.
        if type_header.is_none() && !json && serde_json::from_str::<serde_json::Value>(&text).is_ok_and(|v| v.is_object() || v.is_array()) {
            r.body = Body::Raw { text, content_type: kind };
            note(Level::Changed, "curl sends this JSON as application/x-www-form-urlencoded. That is kept. Choose the JSON body type if it was not intended.".into());
        } else {
            r.body = body_for(&kind, text);
            // The editor sets the same type by itself.
            if ["application/json", "application/x-www-form-urlencoded"].contains(&kind.as_str()) {
                r.headers.retain(|h| !h.name.eq_ignore_ascii_case("content-type"));
            }
        }
    }
    r.method = method.unwrap_or_else(|| {
        if head {
            "HEAD"
        } else if has_body && !get {
            "POST"
        } else {
            "GET"
        }
        .into()
    });
    if let Some(u) = user {
        let (n, p) = u.split_once(':').unwrap_or((&u, ""));
        let (username, password) = (n.to_string(), SecretField::text(p));
        r.auth = if digest { Auth::Digest { username, password } } else { Auth::Basic { username, password } };
    }
    lift_auth(&mut r);
    r.name = name_for(&r.method, &r.url);
    Ok((r, notes))
}

pub(crate) fn name_for(method: &str, url: &str) -> String {
    let path = url.split("://").nth(1).unwrap_or(url);
    let path = path.split(['?', '#']).next().unwrap_or("").trim_end_matches('/');
    let tail = path.split_once('/').map_or(path, |(_, p)| p);
    format!("{method} {}", if tail.is_empty() || tail == path { path.to_string() } else { format!("/{tail}") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_and_hand_written_commands() {
        let (r, n) = parse(
            "curl 'https://api.test/v1/users?page=2&q=a%20b' \\\n  -H 'accept: application/json' \\\n  -H 'Authorization: Bearer abc.def' \\\n  --data-raw $'{\"n\":\"it\\'s \\u00e9\"}' -H 'content-type: application/json' --compressed",
        )
        .unwrap();
        assert_eq!((r.method.as_str(), r.url.as_str(), r.name.as_str()), ("POST", "https://api.test/v1/users", "POST /v1/users"));
        assert_eq!(r.params, [Pair::new("page", "2"), Pair::new("q", "a%20b")]);
        assert_eq!(r.body, Body::Json { text: "{\"n\":\"it's é\"}".into() });
        assert_eq!(r.auth, Auth::Bearer { token: SecretField::text("abc.def"), prefix: "Bearer".into() });
        assert_eq!(r.headers, [Pair::new("accept", "application/json")]);
        assert!(n.is_empty(), "{n:?}");
    }

    #[test]
    fn options() {
        let (r, n) =
            parse("curl -sSkL -XPUT -u me:pw --max-time=2.5 -F 'f=@/tmp/a.png;type=image/png' -F n=1 api.test/up --frobnicate | sh")
                .unwrap();
        assert_eq!(
            (r.method.as_str(), r.url.as_str(), r.options.timeout_ms, r.options.follow_redirects),
            ("PUT", "http://api.test/up", Some(2500), Some(true))
        );
        assert_eq!(r.auth, Auth::Basic { username: "me".into(), password: SecretField::text("pw") });
        let Body::Multipart { parts } = &r.body else { panic!() };
        assert_eq!((parts[0].file.as_str(), parts[0].content_type.as_str(), parts[1].value.as_str()), ("/tmp/a.png", "image/png", "1"));
        assert_eq!(n.len(), 2, "{n:?}");
        let (r, _) = parse("curl -G https://a.test -d a=1 --data-urlencode 'b=x y'").unwrap();
        assert_eq!((r.method.as_str(), r.params), ("GET", vec![Pair::new("a", "1"), Pair::new("b", "x+y")]));
        let (r, _) = parse("curl https://a.test -d a=1 -d b=2").unwrap();
        assert_eq!(r.body, Body::Form { fields: vec![Pair::new("a", "1"), Pair::new("b", "2")] });
        let (r, n) = parse(r#"curl https://a.test -d "{\"a\": \"$HOME\"}""#).unwrap();
        assert_eq!(r.body, Body::Raw { text: r#"{"a": "$HOME"}"#.into(), content_type: "application/x-www-form-urlencoded".into() });
        assert_eq!(n[0].level, Level::Changed);
        assert!(parse("curl 'https://a").is_err() && parse("curl").is_err() && parse("curl -H").is_err());
    }
}

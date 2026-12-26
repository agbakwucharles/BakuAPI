//! Request examples for other languages. They are generated from the resolved request, with
//! placeholders where credentials belong.

use crate::prepare::{PartData, Payload, Prepared};
use serde::Serialize;
use serde_json::{Value, json};
use std::fmt::Write;

pub const TARGETS: &[(&str, &str, &str)] = &[
    ("curl", "cURL", "shell"),
    ("fetch", "JavaScript – Fetch", "javascript"),
    ("typescript", "TypeScript – Fetch", "typescript"),
    ("axios", "JavaScript – Axios", "javascript"),
    ("node", "Node.js – http", "javascript"),
    ("requests", "Python – requests", "python"),
    ("httpx", "Python – httpx", "python"),
    ("go", "Go – net/http", "go"),
    ("reqwest", "Rust – reqwest", "rust"),
];

#[derive(Debug, Clone, Serialize)]
pub struct Snippet {
    pub code: String,
    pub language: String,
}

enum Data {
    None,
    Text(String),
    Json(Value),
    File(String),
    /// Name, value or path, whether it is a file, media type
    Form(Vec<(String, String, bool, String)>),
}

struct Parts {
    method: String,
    url: String,
    headers: Vec<(String, String)>,
    data: Data,
    digest: Option<String>,
}

/// A string literal that JavaScript, TypeScript, Python, Go and Rust all read the same way.
fn q(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(o, "\\x{:02x}", c as u32);
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}
fn sh(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}
/// JSON as a Python literal
fn py(v: &Value, pad: usize) -> String {
    let (i, e) = (" ".repeat(pad + 4), " ".repeat(pad));
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::String(s) => q(s),
        Value::Array(a) if a.is_empty() => "[]".into(),
        Value::Object(o) if o.is_empty() => "{}".into(),
        Value::Array(a) => format!("[\n{}{e}]", a.iter().map(|x| format!("{i}{},\n", py(x, pad + 4))).collect::<String>()),
        Value::Object(o) => {
            format!("{{\n{}{e}}}", o.iter().map(|(k, x)| format!("{i}{}: {},\n", q(k), py(x, pad + 4))).collect::<String>())
        }
        n => n.to_string(),
    }
}
fn indent(s: &str, n: usize) -> String {
    s.replace('\n', &format!("\n{}", " ".repeat(n)))
}
fn dict(p: &[(String, String)], pad: usize, end: &str) -> String {
    let i = " ".repeat(pad);
    p.iter().map(|(n, v)| format!("{i}{}: {},\n", q(n), q(v))).collect::<String>() + end
}

/// `p` must be prepared with `Mode::Mask`, unless the user asked for real values.
pub fn generate(target: &str, p: &Prepared, url: &str) -> Option<Snippet> {
    let language = TARGETS.iter().find(|t| t.0 == target)?.2.to_string();
    let kind = p.headers.iter().find(|h| h.0.eq_ignore_ascii_case("content-type")).map(|h| h.1.clone()).unwrap_or_default();
    let mut headers = p.headers.clone();
    let data = match &p.payload {
        Payload::Empty => Data::None,
        Payload::Bytes(b) => {
            let t = String::from_utf8_lossy(b).into_owned();
            // Only objects and lists that survive a round trip can be written as native values.
            match serde_json::from_str::<Value>(&t) {
                Ok(v) if kind == "application/json" && (v.is_object() || v.is_array()) => Data::Json(v),
                _ => Data::Text(t),
            }
        }
        Payload::File(f) => Data::File(f.to_string_lossy().into_owned()),
        Payload::Multipart(parts) => {
            headers.retain(|h| !h.0.eq_ignore_ascii_case("content-type"));
            Data::Form(
                parts
                    .iter()
                    .map(|p| match &p.data {
                        PartData::Text(t) => (p.name.clone(), t.clone(), false, p.content_type.clone()),
                        PartData::File(f) => (p.name.clone(), f.to_string_lossy().into_owned(), true, p.content_type.clone()),
                    })
                    .collect(),
            )
        }
    };
    let r = Parts { method: p.method.clone(), url: url.into(), headers, data, digest: p.digest.as_ref().map(|d| d.username.clone()) };
    let mut code = match target {
        "curl" => curl(&r),
        "fetch" | "typescript" => fetch(&r, target == "typescript"),
        "axios" => axios(&r),
        "node" => node(&r),
        "requests" | "httpx" => python(&r, target),
        "go" => go(&r),
        "reqwest" => rust(&r),
        _ => return None,
    };
    if r.digest.is_some() && !matches!(target, "curl" | "requests" | "httpx") {
        let c = if language == "shell" { "#" } else { "//" };
        code = format!("{c} This request uses digest authentication, which needs an additional library here.\n{code}");
    }
    if p.identity.is_some() {
        let c = if matches!(language.as_str(), "shell" | "python") { "#" } else { "//" };
        code = format!("{c} This request also needs a client certificate.\n{code}");
    }
    Some(Snippet { code, language })
}

fn curl(r: &Parts) -> String {
    let mut o = String::from("curl");
    let mut add = |s: String| {
        o.push_str(&s);
        o.push_str(" \\\n  ");
    };
    if r.method == "HEAD" {
        add(" --head".into())
    } else {
        add(format!(" --request {}", sh(&r.method)))
    }
    add(format!("--url {}", sh(&r.url)));
    if let Some(u) = &r.digest {
        add(format!("--digest --user {}", sh(&format!("{u}:<password>"))));
    }
    for (n, v) in &r.headers {
        add(format!("--header {}", sh(&if v.is_empty() { format!("{n};") } else { format!("{n}: {v}") })));
    }
    match &r.data {
        Data::None => {}
        Data::Text(t) => add(format!("--data-raw {}", sh(t))),
        Data::Json(v) => add(format!("--data-raw {}", sh(&serde_json::to_string_pretty(v).unwrap_or_default()))),
        Data::File(f) => add(format!("--data-binary {}", sh(&format!("@{f}")))),
        Data::Form(l) => l.iter().for_each(|(n, v, file, kind)| {
            let t = if kind.is_empty() { String::new() } else { format!(";type={kind}") };
            add(if *file {
                format!("--form {}", sh(&format!("{n}=@{v}{t}")))
            } else {
                format!("--form-string {}", sh(&format!("{n}={v}")))
            })
        }),
    }
    o.trim_end_matches(" \\\n  ").into()
}

/// Statements that come first, and the expression for the body
fn js_body(d: &Data, node: bool) -> (String, Option<String>) {
    match d {
        Data::None => (String::new(), None),
        Data::Text(t) => (String::new(), Some(q(t))),
        Data::Json(v) => {
            (String::new(), Some(format!("JSON.stringify({})", indent(&serde_json::to_string_pretty(v).unwrap_or_default(), 2))))
        }
        Data::File(f) if node => ("import { readFile } from \"node:fs/promises\";\n\n".into(), Some(format!("await readFile({})", q(f)))),
        Data::File(f) => (format!("// `file` is a File, for example from an <input type=\"file\">. Original: {f}\n"), Some("file".into())),
        Data::Form(l) => {
            let mut s = String::from("const form = new FormData();\n");
            for (n, v, file, _) in l {
                let _ = if *file {
                    writeln!(s, "form.append({}, file); // a File: {}", q(n), v.replace('\n', " "))
                } else {
                    writeln!(s, "form.append({}, {});", q(n), q(v))
                };
            }
            (s + "\n", Some("form".into()))
        }
    }
}
fn fetch(r: &Parts, ts: bool) -> String {
    let (before, body) = js_body(&r.data, false);
    let mut o = format!(
        "{before}const response{} = await fetch({}, {{\n  method: {},\n",
        if ts { ": Response" } else { "" },
        q(&r.url),
        q(&r.method)
    );
    if !r.headers.is_empty() {
        let _ = write!(o, "  headers: {{\n{}  }},\n", dict(&r.headers, 4, ""));
    }
    if let Some(b) = body {
        let _ = writeln!(o, "  body: {b},");
    }
    o.push_str("});\n\n");
    o + if ts {
        "if (!response.ok) throw new Error(`Status ${response.status}`);\nconst body: string = await response.text();\nconsole.log(body);"
    } else {
        "console.log(response.status, await response.text());"
    }
}
fn axios(r: &Parts) -> String {
    let (before, body) = match &r.data {
        Data::Json(v) => (String::new(), Some(indent(&serde_json::to_string_pretty(v).unwrap_or_default(), 2))),
        d => js_body(d, false),
    };
    let mut o = format!(
        "import axios from \"axios\";\n\n{before}const response = await axios.request({{\n  method: {},\n  url: {},\n",
        q(&r.method),
        q(&r.url)
    );
    if !r.headers.is_empty() {
        let _ = write!(o, "  headers: {{\n{}  }},\n", dict(&r.headers, 4, ""));
    }
    if let Some(b) = body {
        let _ = writeln!(o, "  data: {b},");
    }
    o + "  validateStatus: () => true,\n});\n\nconsole.log(response.status, response.data);"
}
fn node(r: &Parts) -> String {
    if let Data::Form(_) = r.data {
        return format!("// Node.js 18 and later have fetch and FormData built in.\n{}", fetch(r, false));
    }
    let (before, body) = js_body(&r.data, true);
    let module = if r.url.starts_with("http://") { "http" } else { "https" };
    let mut o = format!("import {module} from \"node:{module}\";\n{before}");
    if before.is_empty() {
        o.push('\n');
    }
    if let Some(b) = &body {
        let _ = writeln!(o, "const body = {b};\n");
    }
    let _ = write!(
        o,
        "const request = {module}.request({}, {{\n  method: {},\n  headers: {{\n{}",
        q(&r.url),
        q(&r.method),
        dict(&r.headers, 4, "")
    );
    if body.is_some() {
        o.push_str("    \"Content-Length\": Buffer.byteLength(body),\n");
    }
    o.push_str("  },\n}, (response) => {\n  const chunks = [];\n  response.on(\"data\", (chunk) => chunks.push(chunk));\n  response.on(\"end\", () => console.log(response.statusCode, Buffer.concat(chunks).toString()));\n});\n\nrequest.on(\"error\", console.error);\n");
    o + if body.is_some() { "request.end(body);" } else { "request.end();" }
}
fn python(r: &Parts, lib: &str) -> String {
    let mut o = format!("import {lib}\n");
    if r.digest.is_some() && lib == "requests" {
        o.push_str("from requests.auth import HTTPDigestAuth\n");
    }
    let _ = write!(o, "\nresponse = {lib}.request(\n    {},\n    {},\n", q(&r.method), q(&r.url));
    if !r.headers.is_empty() {
        let _ = write!(o, "    headers={{\n{}    }},\n", dict(&r.headers, 8, ""));
    }
    if let Some(u) = &r.digest {
        let c = if lib == "requests" { "HTTPDigestAuth" } else { "httpx.DigestAuth" };
        let _ = writeln!(o, "    auth={c}({}, \"<password>\"),", q(u));
    }
    match &r.data {
        Data::None => {}
        Data::Json(v) => {
            let _ = writeln!(o, "    json={},", py(v, 4));
        }
        Data::Text(t) => {
            let _ = writeln!(o, "    {}={}.encode(),", if lib == "requests" { "data" } else { "content" }, q(t));
        }
        Data::File(f) => {
            let _ = writeln!(o, "    {}=open({}, \"rb\"),", if lib == "requests" { "data" } else { "content" }, q(f));
        }
        Data::Form(l) => {
            // `files` with a name of None sends a plain field, which keeps the request multipart.
            o.push_str("    files=[\n");
            for (n, v, file, kind) in l {
                let k = if kind.is_empty() { String::new() } else { format!(", {}", q(kind)) };
                let name = v.rsplit(['/', '\\']).next().unwrap_or(v);
                let _ = if *file {
                    writeln!(o, "        ({}, ({}, open({}, \"rb\"){k})),", q(n), q(name), q(v))
                } else {
                    writeln!(o, "        ({}, (None, {}{k})),", q(n), q(v))
                };
            }
            o.push_str("    ],\n");
        }
    }
    o + "    timeout=30,\n)\n\nprint(response.status_code, response.text)"
}
fn go(r: &Parts) -> String {
    let mut imports = vec!["fmt", "io", "net/http"];
    let (mut setup, mut body, mut form) = (String::new(), "nil".to_string(), false);
    match &r.data {
        Data::None => {}
        Data::Text(t) => {
            imports.push("strings");
            body = format!("strings.NewReader({})", q(t));
        }
        Data::Json(v) => {
            imports.push("strings");
            let t = serde_json::to_string_pretty(v).unwrap_or_default();
            body = format!("strings.NewReader({})", if t.contains('`') { q(&t) } else { format!("`{t}`") });
        }
        Data::File(f) => {
            imports.push("os");
            setup = format!("\tfile, err := os.Open({})\n\tif err != nil {{\n\t\tpanic(err)\n\t}}\n\tdefer file.Close()\n\n", q(f));
            body = "file".into();
        }
        Data::Form(l) => {
            form = true;
            imports.extend(["bytes", "mime/multipart"]);
            setup = "\tvar data bytes.Buffer\n\tform := multipart.NewWriter(&data)\n".into();
            for (n, v, file, _) in l {
                if *file {
                    if !imports.contains(&"os") {
                        imports.push("os");
                    }
                    let name = v.rsplit(['/', '\\']).next().unwrap_or(v);
                    let _ = write!(
                        setup,
                        "\t{{\n\t\tfile, err := os.Open({})\n\t\tif err != nil {{\n\t\t\tpanic(err)\n\t\t}}\n\t\tdefer file.Close()\n\t\tpart, err := form.CreateFormFile({}, {})\n\t\tif err != nil {{\n\t\t\tpanic(err)\n\t\t}}\n\t\tif _, err := io.Copy(part, file); err != nil {{\n\t\t\tpanic(err)\n\t\t}}\n\t}}\n",
                        q(v),
                        q(n),
                        q(name)
                    );
                } else {
                    let _ = writeln!(setup, "\tform.WriteField({}, {})", q(n), q(v));
                }
            }
            setup.push_str("\tform.Close()\n\n");
            body = "&data".into();
        }
    }
    imports.sort_unstable();
    let mut o = format!(
        "package main\n\nimport (\n{})\n\nfunc main() {{\n{setup}",
        imports.iter().map(|i| format!("\t\"{i}\"\n")).collect::<String>()
    );
    let _ = write!(o, "\treq, err := http.NewRequest({}, {}, {body})\n\tif err != nil {{\n\t\tpanic(err)\n\t}}\n", q(&r.method), q(&r.url));
    for (n, v) in &r.headers {
        let _ = writeln!(o, "\treq.Header.Add({}, {})", q(n), q(v));
    }
    if form {
        o.push_str("\treq.Header.Set(\"Content-Type\", form.FormDataContentType())\n");
    }
    o + "\n\tres, err := http.DefaultClient.Do(req)\n\tif err != nil {\n\t\tpanic(err)\n\t}\n\tdefer res.Body.Close()\n\n\tbody, err := io.ReadAll(res.Body)\n\tif err != nil {\n\t\tpanic(err)\n\t}\n\tfmt.Println(res.Status, string(body))\n}"
}
fn rust(r: &Parts) -> String {
    let feature = match &r.data {
        Data::Form(_) => ", features = [\"multipart\", \"stream\"]",
        _ => "",
    };
    let known = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"].contains(&r.method.as_str());
    let method = if known { format!("reqwest::Method::{}", r.method) } else { format!("reqwest::Method::from_bytes(b{})?", q(&r.method)) };
    let mut o = format!(
        "// Cargo.toml: reqwest = {{ version = \"0.13\"{feature} }}, tokio = {{ version = \"1\", features = [\"full\"] }}\n#[tokio::main]\nasync fn main() -> Result<(), Box<dyn std::error::Error>> {{\n"
    );
    let mut end = String::new();
    match &r.data {
        Data::None => {}
        Data::Text(t) => end = format!("        .body({})\n", q(t)),
        Data::Json(v) => {
            let t = serde_json::to_string_pretty(v).unwrap_or_default();
            let mut hashes = "#".to_string();
            while t.contains(&format!("\"{hashes}")) {
                hashes.push('#');
            }
            end = format!("        .body(r{hashes}\"{t}\"{hashes})\n");
        }
        Data::File(f) => end = format!("        .body(tokio::fs::read({}).await?)\n", q(f)),
        Data::Form(l) => {
            o.push_str("    let form = reqwest::multipart::Form::new()");
            for (n, v, file, _) in l {
                let _ = if *file {
                    write!(o, "\n        .file({}, {}).await?", q(n), q(v))
                } else {
                    write!(o, "\n        .text({}, {})", q(n), q(v))
                };
            }
            o.push_str(";\n");
            end = "        .multipart(form)\n".into();
        }
    }
    let _ = write!(o, "    let response = reqwest::Client::new()\n        .request({method}, {})\n", q(&r.url));
    for (n, v) in &r.headers {
        let _ = writeln!(o, "        .header({}, {})", q(n), q(v));
    }
    o + &end
        + "        .send()\n        .await?;\n\n    println!(\"{}\", response.status());\n    println!(\"{}\", response.text().await?);\n    Ok(())\n}"
}

pub fn targets() -> Value {
    TARGETS.iter().map(|t| json!({ "id": t.0, "label": t.1 })).collect()
}

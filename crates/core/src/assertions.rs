//! Declarative tests. They need no script and cannot do anything but compare.

use crate::{
    http::Response,
    model::{Assertion, Op, Subject},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TestResult {
    pub name: String,
    /// The collection, folder or request that defines the test
    pub source: String,
    pub passed: bool,
    /// What was found instead, when it failed
    #[serde(default)]
    pub message: String,
}

pub struct Facts {
    pub status: u16,
    pub ms: f64,
    pub size: u64,
    pub headers: Vec<(String, String)>,
    pub text: String,
    /// Set when only the start of the body is available
    pub partial: bool,
}
impl From<&Response> for Facts {
    fn from(r: &Response) -> Self {
        Self {
            status: r.info.status,
            ms: r.info.timing.total,
            size: r.info.size,
            headers: r.info.headers.clone(),
            text: r.text(),
            partial: r.body.file.is_some() || r.info.incomplete.is_some(),
        }
    }
}

fn op_text(o: Op) -> &'static str {
    match o {
        Op::Equals => "equals",
        Op::NotEquals => "does not equal",
        Op::Contains => "contains",
        Op::NotContains => "does not contain",
        Op::Matches => "matches",
        Op::LessThan => "is less than",
        Op::GreaterThan => "is greater than",
        Op::OneOf => "is one of",
        Op::Exists => "exists",
        Op::NotExists => "does not exist",
        Op::IsType => "is of type",
        Op::HasLength => "has length",
    }
}
pub fn title(a: &Assertion) -> String {
    let subject = match a.subject {
        Subject::Status => "Status".into(),
        Subject::Time => "Response time".into(),
        Subject::Size => "Response size".into(),
        Subject::Header => format!("Header {}", a.path),
        Subject::Body => "Body".into(),
        Subject::Json => format!("JSON {}", a.path),
        Subject::Schema => return "Body matches the JSON schema".into(),
    };
    let unit = match a.subject {
        Subject::Time => " ms",
        Subject::Size => " bytes",
        _ => "",
    };
    match a.op {
        Op::Exists | Op::NotExists => format!("{subject} {}", op_text(a.op)),
        _ => format!("{subject} {} {}{unit}", op_text(a.op), short(&a.expected)),
    }
}
fn short(s: &str) -> String {
    if s.chars().count() > 120 { format!("{}…", s.chars().take(120).collect::<String>()) } else { s.into() }
}
fn show(v: &Value) -> String {
    short(&match v {
        Value::String(s) => format!("\"{s}\""),
        v => v.to_string(),
    })
}

/// `expected` already has its variables filled in.
pub fn check(a: &Assertion, source: &str, f: &Facts) -> TestResult {
    let r = evaluate(a, f);
    TestResult { name: title(a), source: source.into(), passed: r.is_ok(), message: r.err().unwrap_or_default() }
}

fn evaluate(a: &Assertion, f: &Facts) -> Result<(), String> {
    match a.subject {
        Subject::Status => {
            let e = a.expected.trim().to_ascii_lowercase();
            if let (Some(class), Op::Equals | Op::NotEquals) = (e.strip_suffix("xx").and_then(|c| c.parse::<u16>().ok()), a.op) {
                let same = f.status / 100 == class;
                return if same == (a.op == Op::Equals) { Ok(()) } else { Err(format!("The status was {}", f.status)) };
            }
            compare(a.op, &Value::from(f.status), &a.expected).map_err(|e| e.unwrap_or(format!("The status was {}", f.status)))
        }
        Subject::Time => compare(a.op, &Value::from(f.ms), &a.expected).map_err(|e| e.unwrap_or(format!("It took {:.0} ms", f.ms))),
        Subject::Size => {
            compare(a.op, &Value::from(f.size), &a.expected).map_err(|e| e.unwrap_or(format!("The body has {} bytes", f.size)))
        }
        Subject::Header => {
            let found: Vec<&str> = f.headers.iter().filter(|h| h.0.eq_ignore_ascii_case(a.path.trim())).map(|h| h.1.as_str()).collect();
            match (a.op, found.is_empty()) {
                (Op::Exists, false) | (Op::NotExists, true) => Ok(()),
                (Op::NotExists, false) => Err(format!("The header is \"{}\"", short(&found.join(", ")))),
                (_, true) => Err("The response has no such header".into()),
                _ => {
                    let v = found.join(", ");
                    compare(a.op, &Value::String(v.clone()), &a.expected)
                        .map_err(|e| e.unwrap_or(format!("The header is \"{}\"", short(&v))))
                }
            }
        }
        Subject::Body => {
            partial(f)?;
            match a.op {
                Op::Exists if f.text.is_empty() => Err("The body is empty".into()),
                Op::NotExists if !f.text.is_empty() => Err("The body is not empty".into()),
                Op::Exists | Op::NotExists => Ok(()),
                op => compare(op, &Value::String(f.text.clone()), &a.expected)
                    .map_err(|e| e.unwrap_or(format!("The body is \"{}\"", short(&f.text)))),
            }
        }
        Subject::Json => {
            let v = json(f)?;
            let path = if a.path.trim().is_empty() { "$" } else { a.path.trim() };
            let path = serde_json_path::JsonPath::parse(path).map_err(|e| format!("The JSONPath is not valid: {e}"))?;
            let found = path.query(&v).all();
            match (a.op, found.len()) {
                (Op::NotExists, 0) => Ok(()),
                (Op::Exists, n) if n > 0 => Ok(()),
                (Op::NotExists, _) => Err(format!("The path has the value {}", show(found[0]))),
                (_, 0) => Err("The path selects nothing in the response".into()),
                (_, 1) => compare(a.op, found[0], &a.expected).map_err(|e| e.unwrap_or(format!("The value is {}", show(found[0])))),
                // Several matches are compared as one list.
                (_, _) => {
                    let list = Value::Array(found.into_iter().cloned().collect());
                    compare(a.op, &list, &a.expected).map_err(|e| e.unwrap_or(format!("The values are {}", show(&list))))
                }
            }
        }
        Subject::Schema => {
            let v = json(f)?;
            let schema: Value = serde_json::from_str(&a.expected).map_err(|e| format!("The schema is not valid JSON: {e}"))?;
            // References to other addresses are not loaded.
            let validator = jsonschema::validator_for(&schema).map_err(|e| format!("The schema is not usable: {e}"))?;
            let errors: Vec<String> = validator
                .iter_errors(&v)
                .take(5)
                .map(|e| short(&format!("{}: {e}", if e.instance_path().as_str().is_empty() { "/" } else { e.instance_path().as_str() })))
                .collect();
            if errors.is_empty() { Ok(()) } else { Err(errors.join("\n")) }
        }
    }
}
fn partial(f: &Facts) -> Result<(), String> {
    if f.partial { Err("The body is too large or incomplete, so it cannot be tested".into()) } else { Ok(()) }
}
fn json(f: &Facts) -> Result<Value, String> {
    partial(f)?;
    serde_json::from_str(&f.text).map_err(|e| format!("The body is not valid JSON: {e}"))
}

/// `Err(None)` is an ordinary mismatch. `Err(Some)` explains why there was nothing to compare.
fn compare(op: Op, actual: &Value, expected: &str) -> Result<(), Option<String>> {
    let text = match actual {
        Value::String(s) => s.clone(),
        v => v.to_string(),
    };
    let verdict = |b: bool| if b { Ok(()) } else { Err(None) };
    let same = |e: &str| match (actual, serde_json::from_str::<Value>(e)) {
        (Value::String(s), Ok(Value::String(x))) => *s == x || s == e,
        (Value::String(s), _) => s == e,
        (Value::Number(a), Ok(Value::Number(b))) => a.as_f64() == b.as_f64(),
        (a, Ok(b)) => *a == b,
        _ => text == e,
    };
    match op {
        Op::Equals => verdict(same(expected)),
        Op::NotEquals => verdict(!same(expected)),
        Op::OneOf => verdict(expected.split(',').any(|e| same(e.trim()))),
        Op::Contains | Op::NotContains => {
            let has = match actual {
                Value::Array(a) => a.iter().any(|x| compare(Op::Equals, x, expected).is_ok()),
                Value::Object(o) => o.contains_key(expected),
                _ => text.contains(expected),
            };
            verdict(has == (op == Op::Contains))
        }
        Op::Matches => {
            let r = regex::RegexBuilder::new(expected)
                .size_limit(1 << 20)
                .build()
                .map_err(|e| Some(format!("The pattern is not valid: {e}")))?;
            verdict(r.is_match(&text))
        }
        Op::LessThan | Op::GreaterThan => {
            let e: f64 = expected.trim().parse().map_err(|_| Some(format!("\"{expected}\" is not a number")))?;
            let a =
                actual.as_f64().or_else(|| text.trim().parse().ok()).ok_or_else(|| Some(format!("{} is not a number", show(actual))))?;
            verdict(if op == Op::LessThan { a < e } else { a > e })
        }
        Op::IsType => {
            let t = match actual {
                Value::Null => "null",
                Value::Bool(_) => "boolean",
                Value::Number(n) if expected.trim() == "integer" => return verdict(n.is_i64() || n.is_u64()),
                Value::Number(_) => "number",
                Value::String(_) => "string",
                Value::Array(_) => "array",
                Value::Object(_) => "object",
            };
            if t == expected.trim() { Ok(()) } else { Err(Some(format!("It is of type {t}"))) }
        }
        Op::HasLength => {
            let e: usize = expected.trim().parse().map_err(|_| Some(format!("\"{expected}\" is not a length")))?;
            let n = match actual {
                Value::Array(a) => a.len(),
                Value::Object(o) => o.len(),
                Value::String(s) => s.chars().count(),
                _ => return Err(Some("It has no length".into())),
            };
            if n == e { Ok(()) } else { Err(Some(format!("The length is {n}"))) }
        }
        Op::Exists | Op::NotExists => verdict(op == Op::Exists),
    }
}

/// Used by mock servers as well.
pub fn text_matches(op: Op, actual: Option<&str>, expected: &str) -> bool {
    match (op, actual) {
        (Op::NotExists, a) => a.is_none(),
        (Op::Exists, a) => a.is_some(),
        (_, None) => false,
        (op, Some(a)) => compare(op, &Value::String(a.into()), expected).is_ok(),
    }
}
pub fn json_matches(op: Op, body: &str, path: &str, expected: &str) -> bool {
    let a = Assertion { subject: Subject::Json, path: path.into(), op, expected: expected.into(), enabled: true };
    let f = Facts { status: 0, ms: 0.0, size: 0, headers: vec![], text: body.into(), partial: false };
    evaluate(&a, &f).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_subject_and_operator() {
        let f = Facts {
            status: 201,
            ms: 120.4,
            size: 90,
            headers: vec![("content-type".into(), "application/json".into())],
            text: r#"{"user":{"id":7,"name":"Ada","tags":["a","b"],"none":null},"items":[{"p":1},{"p":2.5}]}"#.into(),
            partial: false,
        };
        use Op::*;
        use Subject::*;
        let run = |subject, path: &str, op, expected: &str| {
            evaluate(&Assertion { subject, path: path.into(), op, expected: expected.into(), enabled: true }, &f)
        };
        for (s, p, o, e) in [
            (Status, "", Equals, "201"),
            (Status, "", Equals, "2xx"),
            (Status, "", NotEquals, "4xx"),
            (Status, "", OneOf, "200, 201"),
            (Time, "", LessThan, "500"),
            (Size, "", GreaterThan, "10"),
            (Header, "Content-Type", Contains, "json"),
            (Header, "X-No", NotExists, ""),
            (Body, "", Contains, "Ada"),
            (Body, "", Exists, ""),
            (Json, "$.user.id", Equals, "7"),
            (Json, "$.user.id", Equals, "7.0"),
            (Json, "$.user.name", Equals, "Ada"),
            (Json, "$.user.name", Equals, "\"Ada\""),
            (Json, "$.user.name", Matches, "^A.a$"),
            (Json, "$.user.tags", Contains, "b"),
            (Json, "$.user.tags", HasLength, "2"),
            (Json, "$.user", IsType, "object"),
            (Json, "$.user.id", IsType, "integer"),
            (Json, "$.user.none", IsType, "null"),
            (Json, "$.user.none", Exists, ""),
            (Json, "$.items[*].p", Equals, "[1,2.5]"),
            (Json, "$.nope", NotExists, ""),
            (Json, "$.user.tags", Equals, r#"["a","b"]"#),
            (Schema, "", Equals, r#"{"type":"object","required":["user"],"properties":{"items":{"type":"array"}}}"#),
        ] {
            assert_eq!(run(s, p, o, e), Ok(()), "{s:?} {p} {o:?} {e}");
        }
        for (s, p, o, e, why) in [
            (Status, "", Equals, "200", "status was 201"),
            (Header, "X-No", Equals, "a", "no such header"),
            (Json, "$.nope", Equals, "1", "selects nothing"),
            (Json, "$[", Exists, "", "not valid"),
            (Json, "$.user.name", LessThan, "3", "not a number"),
            (Json, "$.user.tags", HasLength, "3", "length is 2"),
            (Body, "", Matches, "(", "pattern is not valid"),
            (Time, "", LessThan, "100", "120 ms"),
            (Schema, "", Equals, r#"{"properties":{"user":{"required":["email"]}}}"#, "/user: \"email\" is a required property"),
            (Schema, "", Equals, r#"{"$ref":"https://example.test/x.json"}"#, "not usable"),
        ] {
            let m = run(s, p, o, e).unwrap_err();
            assert!(m.contains(why), "{s:?} {p}: {m}");
        }
    }
}

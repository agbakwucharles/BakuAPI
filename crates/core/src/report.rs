//! Reports for people and for CI systems.

use crate::runner::Report;
use std::fmt::Write;

fn esc(s: &str) -> String {
    // XML 1.0 has no way to write most control characters.
    let s: String = s.chars().filter(|c| matches!(c, '\t' | '\n' | '\r') || (*c >= ' ' && !matches!(c, '\u{FFFE}' | '\u{FFFF}'))).collect();
    quick_xml::escape::escape(s.as_str()).replace('\n', "&#10;")
}

/// JUnit XML as GitHub, GitLab and Jenkins read it. Each request is a suite and each test a case.
pub fn junit(r: &Report) -> String {
    let mut x = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let cases: usize = r.results.iter().map(|q| q.tests.len() + 1).sum();
    let failures: usize = r.results.iter().map(|q| q.tests.iter().filter(|t| !t.passed).count()).sum();
    let errors = r.results.iter().filter(|q| q.error.is_some()).count();
    let seconds = |ms: f64| format!("{:.3}", ms / 1000.0);
    let _ = writeln!(
        x,
        "<testsuites name=\"{}\" tests=\"{cases}\" failures=\"{failures}\" errors=\"{errors}\" time=\"{}\">",
        esc(&r.name),
        seconds(r.duration_ms as f64)
    );
    for q in &r.results {
        let name = if r.results.iter().any(|o| o.iteration > 0) { format!("{} [{}]", q.name, q.iteration + 1) } else { q.name.clone() };
        let failed = q.tests.iter().filter(|t| !t.passed).count();
        let _ = writeln!(
            x,
            "  <testsuite name=\"{}\" tests=\"{}\" failures=\"{failed}\" errors=\"{}\" time=\"{}\" timestamp=\"{}\">",
            esc(&name),
            q.tests.len() + 1,
            q.error.is_some() as u8,
            seconds(q.ms),
            esc(r.started.trim_end_matches('Z'))
        );
        let class = esc(&format!("{}.{}", r.name, q.name));
        let _ = write!(x, "    <testcase classname=\"{class}\" name=\"Request\" time=\"{}\"", seconds(q.ms));
        match &q.error {
            Some(e) => {
                let _ = writeln!(x, "><error message=\"{}\"/></testcase>", esc(e));
            }
            None => x.push_str("/>\n"),
        }
        for t in &q.tests {
            let _ = write!(x, "    <testcase classname=\"{class}\" name=\"{}\" time=\"0\"", esc(&t.name));
            if t.passed {
                x.push_str("/>\n");
            } else {
                let _ = writeln!(x, "><failure message=\"{}\"/></testcase>", esc(&t.message));
            }
        }
        x.push_str("  </testsuite>\n");
    }
    x.push_str("</testsuites>\n");
    x
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{assertions::TestResult, runner::RunResult};

    #[test]
    fn junit_is_well_formed() {
        let t = |passed, m: &str| TestResult { name: "a < b & \"c\"".into(), source: "x".into(), passed, message: m.into() };
        let q = RunResult {
            index: 0,
            iteration: 0,
            id: "1".into(),
            name: "Get <x>".into(),
            method: "GET".into(),
            url: "u".into(),
            status: Some(200),
            ms: 12.0,
            size: 1,
            passed: false,
            error: Some("bad\u{1}\nline".into()),
            tests: vec![t(true, ""), t(false, "got 'x'")],
            logs: vec![],
        };
        let r = Report {
            name: "C".into(),
            environment: None,
            started: crate::now(),
            duration_ms: 20,
            planned: 1,
            passed: 0,
            failed: 1,
            tests_passed: 1,
            tests_failed: 1,
            stopped: None,
            results: vec![q],
        };
        let x = junit(&r);
        let mut reader = quick_xml::Reader::from_str(&x);
        let mut cases = 0;
        loop {
            match reader.read_event().expect("well-formed") {
                quick_xml::events::Event::Eof => break,
                quick_xml::events::Event::Start(e) | quick_xml::events::Event::Empty(e) if e.name().as_ref() == "testcase" => cases += 1,
                _ => {}
            }
        }
        assert_eq!(cases, 3);
        assert!(x.contains("tests=\"3\" failures=\"1\" errors=\"1\""));
    }
}

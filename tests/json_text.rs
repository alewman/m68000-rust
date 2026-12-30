// SPDX-License-Identifier: MIT
//! JSON as text: the manifest reader takes and refuses what Python's `json.loads` does, and
//! what this crate writes reads back equal. Two refusals are stricter than Python: half a
//! surrogate pair, which has no UTF-8 form, and lists nested deeper than 127.

use m68000_rust::conformance::{load_manifest, trace_manifest};
use m68000_rust::trace::{parse_line, record_to_json};
use std::process::Command;

/// A whole manifest with these pieces of text as its name and its step count.
fn manifest(file: &str, name: &str, steps: &str) -> std::path::PathBuf {
    let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(file);
    let text = format!(
        r#"{{"version": 1, "name": {name}, "memory": [{{"address": 4096, "data": "70054e71"}}],
            "initial": {{"pc": 4096, "ssp": 32768}}, "stop": {{"max_steps": {steps}}}}}"#
    );
    std::fs::write(&path, text).unwrap();
    path
}

#[test]
fn names_read_as_python_reads_them() {
    for (text, name) in [
        (r#""plain""#, "plain"),
        (r#""\ud83d\ude00""#, "\u{1F600}"),
        ("\"\u{1F600}\"", "\u{1F600}"),
        (r#""\ud800\udc00 \udbff\udfff""#, "\u{10000} \u{10FFFF}"),
        (
            r#""\u00e9\uFFFF\u0000\"\\\/\b\f\n\r\t""#,
            "\u{E9}\u{FFFF}\0\"\\/\u{8}\u{C}\n\r\t",
        ),
        ("\"\u{7F}\"", "\u{7F}"),
    ] {
        let loaded = load_manifest(&manifest("name.json", text, "2")).unwrap();
        assert_eq!(loaded.name, name, "{text}");
    }
}

#[test]
fn what_is_not_json_is_refused_with_exit_2() {
    let nested = "[".repeat(200_000);
    for (name, steps) in [
        (r#""\ud800""#, "2"),  // half a pair: the first,
        (r#""\udc00""#, "2"),  // the second,
        (r#""\ud800A""#, "2"), // and the first with something else after it
        (r#""\ud800\u0041""#, "2"),
        (r#""\u+123""#, "2"),
        (r#""\u12""#, "2"),
        (r#""\x41""#, "2"),
        ("\"a\u{1}b\"", "2"), // a raw control character
        ("\"a\nb\"", "2"),
        (r#""t""#, "02"),
        (r#""t""#, "2."),
        (r#""t""#, "+2"),
        (r#""t""#, ".5"),
        (r#""t""#, "2e"),
        (r#""t""#, "2,"),
        (&nested, "2"),
    ] {
        let path = manifest("refused.json", name, steps);
        let run = Command::new(env!("CARGO_BIN_EXE_m68k-trace"));
        let output = { run }.arg(&path).output().unwrap();
        let said = String::from_utf8_lossy(&output.stderr);
        let case = &name[..name.len().min(20)];
        assert_eq!(output.status.code(), Some(2), "{case} {steps}: {said}");
        assert!(said.contains("not valid JSON"), "{case} {steps}: {said}");
        assert!(output.stdout.is_empty());
    }
    let output = Command::new(env!("CARGO_BIN_EXE_m68k-trace"))
        .arg(manifest("refused.json", r#""t""#, "2"))
        .output();
    assert!(output.unwrap().status.success(), "the control");
}

#[test]
fn every_written_line_reads_back_equal() {
    let loaded = load_manifest(&manifest("written.json", r#""t""#, "2")).unwrap();
    let mut count = 0;
    trace_manifest(&loaded, true, |record| {
        assert_eq!(parse_line(&record_to_json(&record)), Ok(Some(record)));
        count += 1;
    });
    assert_eq!(count, 2);
}

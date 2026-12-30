// SPDX-License-Identifier: MIT
//! The check programs say NOT RUN and exit 2 when their input is missing: never "0 of 0 cases
//! agree" or a pass with exit 0. The scripts around them: `scripts/test_scripts.py`.

use std::process::Command;

fn not_run(program: &str, argument: &std::path::Path) {
    let output = Command::new(program).arg(argument).output().unwrap();
    let said = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{program}: {said}");
    assert!(said.contains("NOT RUN"), "{program}: {said}");
}

#[test]
fn an_empty_corpus_or_a_short_table_is_not_a_pass() {
    let folder = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("empty");
    std::fs::create_dir_all(&folder).unwrap();
    not_run(env!("CARGO_BIN_EXE_m68k-680x0"), &folder);
    let table = folder.with_file_name("short-table.bin");
    std::fs::write(&table, [0; 16]).unwrap();
    not_run(env!("CARGO_BIN_EXE_m68k-bcd"), &table);
    not_run(env!("CARGO_BIN_EXE_m68k-bcd"), &folder.join("none"));
}

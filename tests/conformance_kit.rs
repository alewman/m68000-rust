// SPDX-License-Identifier: MIT
//! The manifest runner and the trace reader: m68000-python's `tests/test_conformance.py` and
//! `tests/test_trace_comparison.py` at `de16351`, as far as this crate has the part.
//!
//! Rungs 1, 3 and 5 rest on this code: a host or a stop rule that differs from the
//! reference's `docs/conformance.md` makes two cores see two machines.

use m68000_rust::conformance::{manifest_from_json, start, trace_manifest, Manifest};
use m68000_rust::trace::{
    compare_step_records, parse_line, record_to_json, BoundaryKind, StepRecord,
};
use m68000_rust::{Bus, CpuState, Cycle};
use serde_json::{json, Value};
use std::path::Path;

const NOP: &str = "4e71";
const STOP: &str = "4e722700"; // stop #$2700

/// The reference's `_manifest`: `program` at $1000 in supervisor mode, with `change` on top.
fn document(program: &str, change: Value) -> Value {
    let mut document = json!({
        "version": 1,
        "name": "test",
        "memory": [{"address": 0x1000, "data": program}],
        "initial": {"pc": 0x1000, "ssp": 0x8000},
        "stop": {"max_steps": 50},
    });
    for (key, value) in change.as_object().unwrap() {
        match value {
            Value::Null => document.as_object_mut().unwrap().remove(key),
            _ => document
                .as_object_mut()
                .unwrap()
                .insert(key.clone(), value.clone()),
        };
    }
    document
}

fn replay(devices: Value, data: &str) -> Value {
    json!({"host": "replay", "replay": {"devices": devices, "reads": {"data": data}}})
}

fn load(document: &Value) -> Result<Manifest, String> {
    manifest_from_json(document, Path::new("."))
}

fn run(program: &str, change: Value) -> (Vec<StepRecord>, (u64, u64, &'static str)) {
    let manifest = load(&document(program, change)).unwrap();
    let mut records = Vec::new();
    let run = trace_manifest(&manifest, true, |record| records.push(record));
    (records, (run.steps, run.clocks, run.reason))
}

/// (write, address, value) of every access a record holds.
fn accesses(record: &StepRecord) -> Vec<(bool, u32, u32)> {
    let list = record.accesses.as_ref().unwrap();
    list.iter().map(|a| (a.write, a.address, a.value)).collect()
}

/// `test_malformed_manifests_are_refused`, and what `manifest_from_dict` refuses besides.
#[test]
fn malformed_manifests_are_refused() {
    for (change, said) in [
        (json!({"version": 2}), "version"),
        (json!({"surprise": 1}), "surprise"),
        (json!({"host": "board"}), "host"),
        (json!({"reset": true}), "reset and initial"),
        (json!({"initial": {"pc": 0x1000, "ir": 0x4E71}}), "ir"),
        (json!({"initial": {"pc": 0x1000, "irc": 0x4E71}}), "irc"),
        (json!({"initial": {"pc": 0x1001}}), "pc must be even"),
        (json!({"acknowledge": {"8": 64}}), "1-7"),
        (json!({"acknowledge": {"+4": 64}}), "1-7"),
        (json!({"acknowledge": {"04": 64}}), "1-7"),
        (json!({"acknowledge": {"": 64}}), "1-7"),
        (json!({"acknowledge": {"4": 256}}), "acknowledge"),
        (json!({"acknowledge": {"4": "never"}}), "acknowledge"),
        (json!({"bus_error": [{"address": 0}]}), "length"),
        (
            json!({"bus_error": [{"address": 0, "length": 0x100_0001}]}),
            "length",
        ),
        (
            json!({"bus_error": [{"address": 0x100_0000, "length": 1}]}),
            "address",
        ),
        (
            json!({"memory": [{"address": 0, "data": "0"}]}),
            "hexadecimal",
        ),
        (
            json!({"memory": [{"address": 0, "data": "0g"}]}),
            "hexadecimal",
        ),
        (
            json!({"bus_error": [{"address": 0xFF_FFFF, "length": 2}]}),
            "does not fit",
        ),
        (
            json!({"bus_error": [{"address": 0, "length": 0}]}),
            "length",
        ),
        (
            replay(json!([{"address": 0xFF_FFFF, "length": 2}]), "1234"),
            "does not fit",
        ),
        (
            replay(json!([{"address": 0, "length": 0}]), "1234"),
            "length",
        ),
        (
            json!({"host": "replay", "replay":
                   {"devices": [], "reads": {"data": "1234", "offset": 0}}}),
            "go with file",
        ),
        (
            json!({"host": "replay", "replay":
                   {"devices": [], "reads": {"data": "1234", "length": 2}}}),
            "go with file",
        ),
        (replay(json!([]), "+f+f"), "hexadecimal"),
        (replay(json!([]), "0\u{f1}0"), "hexadecimal"),
        (
            json!({"memory": [{"address": 0, "data": "+f"}]}),
            "hexadecimal",
        ),
        (
            json!({"memory": [{"address": 0, "data": "0\u{f1}0"}]}),
            "hexadecimal",
        ),
        (
            json!({"memory": [{"address": 0, "data": "4e71", "offset": 0}]}),
            "go with file",
        ),
        (
            json!({"memory": [{"address": 0, "data": "4e71", "length": 2}]}),
            "go with file",
        ),
        (json!({"memory": [{"address": 0, "data": ""}]}), "memory[0]"),
        (json!({"tas_write": "maybe"}), "tas_write"),
        (
            json!({"replay": {"devices": [], "reads": {"data": ""}}}),
            "replay",
        ),
        (json!({"host": "replay"}), "replay"),
        (
            json!({"host": "replay", "replay": {"devices": [], "reads": {"data": "12"}}}),
            "replay",
        ),
        (
            json!({"events": [{"at_step": 2, "kind": "reset"}, {"at_step": 1, "kind": "reset"}]}),
            "ordered",
        ),
        (
            json!({"events": [{"at_step": 1, "kind": "ipl"}]}),
            "needs a level",
        ),
        (
            json!({"events": [{"at_step": 1, "kind": "reset", "level": 1}]}),
            "kind",
        ),
        (
            json!({"memory": [{"address": 0xFFFFFF, "data": "0000"}]}),
            "does not fit",
        ),
        (
            json!({"memory": [{"address": 0, "data": "00", "file": "x"}]}),
            "exactly one of",
        ),
        (json!({"stop": {}}), "max_steps"),
        (json!({"stop": {"max_steps": 0}}), "max_steps"),
    ] {
        let message = load(&document(NOP, change.clone())).expect_err(&change.to_string());
        assert!(message.contains(said), "{change}: {message}");
    }
    assert!(load(&document(NOP, json!({}))).is_ok(), "the control");
    for (address, length) in [(0, 0x100_0000), (0xFF_FFFF, 1)] {
        let window = json!([{"address": address, "length": length}]);
        assert!(load(&document(NOP, json!({"bus_error": window}))).is_ok());
        assert!(load(&document(NOP, replay(window, ""))).is_ok());
    }
    let segment = json!([{"address": 0, "data": "aBcDeF09"}]);
    let manifest = load(&document("", json!({"memory": segment}))).unwrap();
    assert_eq!(manifest.memory, [(0, vec![0xAB, 0xCD, 0xEF, 0x09])]);
}

/// `test_the_queue_is_filled_from_memory_when_initial_does_not_give_it` and
/// `test_file_segments_resolve_beside_the_manifest`, with what `_bytes` makes of `offset` and
/// `length`: the bytes named, an end past the file refused, and nothing left refused for
/// memory only.
#[test]
fn the_queue_and_file_segments() {
    let queue = |change| {
        let cpu = start(&load(&document("70054e71", change)).unwrap());
        (cpu.ir, cpu.irc)
    };
    assert_eq!(queue(json!({})), (0x7005, 0x4E71));
    let given = json!({"initial": {"pc": 0x1000, "ir": 1, "irc": 2}});
    assert_eq!(queue(given), (1, 2));
    let folder = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    std::fs::write(folder.join("program.bin"), b"\xFF\xFF\x70\x05\x4E\x71").unwrap();
    let cases: [(Value, Option<&[u16]>); 15] = [
        (json!({}), Some(&[0xFFFF, 0x7005, 0x4E71])),
        (json!({"offset": 2}), Some(&[0x7005, 0x4E71])),
        (json!({"length": 4}), Some(&[0xFFFF, 0x7005])),
        (json!({"offset": 2, "length": 2}), Some(&[0x7005])),
        (json!({"offset": 2, "length": 4}), Some(&[0x7005, 0x4E71])),
        (json!({"offset": 6, "length": 0}), Some(&[])),
        (json!({"offset": 6}), Some(&[])),
        (json!({"length": 0}), Some(&[])),
        (json!({"offset": 2, "length": 5}), None),
        (json!({"offset": 2, "length": u64::MAX}), None),
        (json!({"offset": u64::MAX, "length": 1}), None),
        (json!({"offset": 7, "length": 1}), None),
        (json!({"offset": 7}), None),
        (json!({"offset": -1}), None),
        (json!({"length": -1}), None),
    ];
    for (mut source, words) in cases {
        source["file"] = json!("program.bin");
        let reads = json!({"devices": [], "reads": source});
        let change = json!({"host": "replay", "replay": reads});
        let replay = manifest_from_json(&document(NOP, change), &folder);
        assert_eq!(replay.ok().map(|m| m.reads).as_deref(), words, "{source}");
        source["address"] = json!(0x1000);
        let change = json!({"memory": [source]});
        let memory = manifest_from_json(&document("", change), &folder);
        let bytes: Option<Vec<u8>> =
            words.map(|words| words.iter().flat_map(|word| word.to_be_bytes()).collect());
        let bytes = bytes.filter(|bytes| !bytes.is_empty());
        assert_eq!(
            memory.ok().map(|m| m.memory),
            bytes.map(|b| vec![(0x1000, b)])
        );
    }
    let reads = manifest_from_json(
        &document(
            NOP,
            json!({"host": "replay", "replay":
                {"devices": [], "reads": {"file": "program.bin", "offset": 2, "length": 5}}}),
        ),
        &folder,
    )
    .unwrap_err();
    assert!(
        reads.contains("replay.reads: offset + length is 7, past the file's 6 bytes"),
        "{reads}"
    );
    let memory = manifest_from_json(
        &document(
            "",
            json!({"memory": [{"address": 0x1000, "file": "program.bin", "length": 7}]}),
        ),
        &folder,
    )
    .unwrap_err();
    assert!(
        memory.contains("memory[0]: offset + length is 7, past the file's 6 bytes"),
        "{memory}"
    );
    let overflow = manifest_from_json(
        &document(
            NOP,
            json!({"host": "replay", "replay":
                {"devices": [], "reads":
                    {"file": "program.bin", "offset": u64::MAX, "length": 1}}}),
        ),
        &folder,
    )
    .unwrap_err();
    assert!(
        overflow.contains("offset + length is 18446744073709551616, past the file's 6 bytes"),
        "{overflow}"
    );
}

/// `test_reset_reads_the_vectors...` and `test_a_reset_event_restarts_without_a_record`.
#[test]
fn a_reset_is_not_a_record_but_its_clocks_count() {
    let memory = json!([{"address": 0x1000, "data": "4e714e714e714e722700"},
                        {"address": 0, "data": "0000800000001000"}]);
    let (records, (steps, clocks, reason)) = run(
        "",
        json!({"initial": null, "reset": true, "memory": memory}),
    );
    assert_eq!(
        (records[0].before.pc, records[0].before.clock),
        (0x1000, 40)
    );
    assert_eq!((steps, clocks, reason), (4, 16, "idle"));
    let events = json!([{"at_step": 2, "kind": "reset"}]);
    let (records, _) = run(
        "",
        json!({"memory": memory, "events": events, "stop": {"max_steps": 3}}),
    );
    assert_eq!(
        (records[2].before.pc, records[2].before.clock),
        (0x1000, 48)
    );
    let change = json!({"memory": memory, "events": events});
    let manifest = load(&document("", change)).unwrap();
    let ends = [true, false].map(|record| {
        let run = trace_manifest(&manifest, record, |_| {});
        (run.steps, run.clocks, run.reason)
    });
    assert_eq!(ends[0], ends[1], "a run without records counts the same");
    let nops = json!([{"address": 0x1000, "data": "4e714e714e714e71"}]);
    let change = json!({"memory": nops, "stop": {"max_steps": 3}});
    let manifest = load(&document("", change)).unwrap();
    let end = trace_manifest(&manifest, false, |_| panic!("a record nobody asked for"));
    assert_eq!((end.steps, end.clocks, end.reason), (3, 12, "max_steps"));
    // A reset ends a STOP.
    let stopped = json!([{"address": 0, "data": "0000800000001000"},
                         {"address": 0x1000, "data": STOP}]);
    let stop = json!({"max_steps": 4});
    let (records, ended) = run(
        "",
        json!({"initial": null, "reset": true, "memory": stopped, "events": events, "stop": stop}),
    );
    assert_eq!(ended, (3, 12, "idle"));
    let seen: Vec<_> = records
        .iter()
        .map(|record| (record.kind, record.before.stopped, record.before.clock))
        .collect();
    let (instruction, idle) = (BoundaryKind::Instruction, BoundaryKind::StoppedIdle);
    assert_eq!(
        seen,
        [
            (instruction, false, 40),
            (idle, true, 44),
            (instruction, false, 88),
        ]
    );
}

/// The highest vector number `_acknowledge` takes, and the highest word a trace can hold.
#[test]
fn the_highest_vector_and_word_are_taken() {
    let manifest = load(&document(NOP, json!({"acknowledge": {"4": 255}}))).unwrap();
    assert_eq!(manifest.acknowledge[4], 255);
    let mut record: Value = serde_json::from_str(&record_to_json(&one_record())).unwrap();
    record["accesses"] = json!([["w", 0, 0xFFFF, 2]]);
    let read = parse_line(&record.to_string()).unwrap().unwrap();
    assert_eq!(accesses(&read), [(true, 0, 0xFFFF)]);
}

/// An access's value fits its size and a word access is at an even address.
#[test]
fn accesses_fit_their_size_and_words_are_even() {
    let good: Value = serde_json::from_str(&record_to_json(&one_record())).unwrap();
    for accesses in [
        json!([]),
        json!([["r", 0, 0, 1]]),
        json!([["w", 0xFF_FFFE, 0xFFFF, 2], ["r", 0xFF_FFFF, 0xFF, 1]]),
    ] {
        let mut record = good.clone();
        record["accesses"] = accesses.clone();
        let parsed = parse_line(&record.to_string()).unwrap().unwrap();
        let count = accesses.as_array().unwrap().len();
        assert_eq!(parsed.accesses.unwrap().len(), count, "{accesses}");
    }
    for (access, said) in [
        (json!(["w", 0, 0x100, 1]), "access value"),
        (json!(["w", 0, 0x10000, 2]), "access value"),
        (json!(["r", 1, 0, 2]), "even"),
        (json!(["w", 0, 0, 0]), "access size"),
        (json!(["w", 0, 0, true]), "access size"),
    ] {
        let mut record = good.clone();
        record["accesses"] = json!([access.clone()]);
        let message = parse_line(&record.to_string()).unwrap_err();
        assert!(message.contains(said), "{access}: {message}");
    }
}

/// Instruction hex text is read as characters: non-ASCII text is refused, never sliced.
#[test]
fn instruction_data_is_ascii_hexadecimal() {
    let good: Value = serde_json::from_str(&record_to_json(&one_record())).unwrap();
    for text in [
        "4\u{e9}7",
        "\u{e9}",
        "4\u{e9}",
        "4e\u{20ac}1",
        "\u{1F600}",
        "4e7",
    ] {
        let mut record = good.clone();
        record["instruction"]["data"] = json!(text);
        let message = parse_line(&record.to_string()).unwrap_err();
        assert!(message.contains("hexadecimal"), "{text}: {message}");
    }
    for text in ["4\u{e9}7", "\u{20ac}4", "0\u{f1}0"] {
        let change = replay(json!([]), text);
        let message = manifest_from_json(&document(NOP, change), Path::new(".")).unwrap_err();
        assert!(message.contains("hexadecimal"), "{text}: {message}");
    }
}

/// `test_a_bus_error_range_faults_reads_and_writes` and
/// `test_a_write_that_raises_a_bus_error_is_recorded`: only the write is recorded.
#[test]
fn a_faulting_write_is_recorded_and_a_faulting_read_is_not() {
    for (program, recorded) in [("303900f00000", false), ("33c000f00000", true)] {
        let memory = json!([{"address": 0x1000, "data": program},
                            {"address": 8, "data": "00002000"},
                            {"address": 0x2000, "data": STOP}]);
        let window = json!([{"address": 0xF00000, "length": 2}]);
        let (records, _) = run("", json!({"memory": memory, "bus_error": window}));
        assert_eq!(records[0].after.pc, 0x2000, "{program}");
        let list = accesses(&records[0]);
        assert_eq!(list.contains(&(true, 0xF0_0000, 0)), recorded);
        assert!(!list.contains(&(false, 0xF0_0000, 0)));
        let writes = list.iter().filter(|access| access.0).count();
        assert_eq!(writes, 7 + usize::from(recorded), "the frame's seven");
    }
}

/// `test_the_tas_write_under_each_mode` and `test_tas_write_drop_discards_the_write...`.
#[test]
fn tas_write_and_drop() {
    let memory = json!([{"address": 0x1000, "data": "4af830004e722700"},
                        {"address": 0x3000, "data": "05"}]);
    let window = json!([{"address": 0x3002, "length": 2}]);
    for (mode, value, writes) in [("write", 0x85, 1), ("drop", 0x05, 0)] {
        let change = json!({"memory": memory, "tas_write": mode, "bus_error": window});
        let (records, _) = run("", change.clone());
        let list = accesses(&records[0]);
        assert_eq!(list.iter().filter(|access| access.0).count(), writes);
        let mut cpu = start(&load(&document("", change)).unwrap());
        cpu.step();
        assert_eq!(cpu.bus.memory[0x3000], value, "{mode}");
        let cycle = Cycle {
            fc: 5,
            step_clocks: 4,
            irc: 0,
        };
        assert!(cpu.bus.tas_write(0x3002, 0x80, cycle).is_err(), "{mode}");
    }
}

/// `test_replay_windows_take_reads_from_the_stream_and_drop_writes`.
#[test]
fn replayed_devices() {
    // move.w $100000,D0; move.b $100001,D1; move.w D0,$100000; move.w $100000,D2 (no more)
    let program = "303900100000123900100001\
                   33c0001000003439001000004e722700";
    let change = json!({
        "host": "replay",
        "replay": {"devices": [{"address": 0x100000, "length": 0x100}],
                   "reads": {"data": "1234abcd"}},
        "memory": [{"address": 0x1000, "data": program}, {"address": 0x100000, "data": "5555"}],
    });
    let (records, _) = run("", change.clone());
    assert_eq!(records[3].after.d[..3], [0x1234, 0xCD, 0xFFFF]);
    let mut cpu = start(&load(&document("", change)).unwrap());
    for _ in 0..4 {
        cpu.step();
    }
    assert_eq!(cpu.bus.peek_word(0x10_0000), 0x5555, "the write is dropped");
}

/// `test_stop_rules` and `test_an_idle_run_continues_while_an_event_remains`.
#[test]
fn stop_rules() {
    let program = "4e714e714e714e722700";
    let ends = |stop| {
        let (_, (steps, _, reason)) = run(program, json!({"stop": stop}));
        (steps, reason)
    };
    assert_eq!(ends(json!({"max_steps": 50})), (4, "idle"));
    let through = json!({"max_steps": 10, "on_idle": false});
    assert_eq!(ends(through), (10, "max_steps"));
    let at = json!({"max_steps": 10, "at_pc": [0x1004]});
    assert_eq!(ends(at), (2, "at_pc"));
    let events = json!([{"at_step": 5, "kind": "ipl", "level": 7}]);
    let (records, _) = run(STOP, json!({"events": events}));
    let kinds: Vec<_> = records.iter().map(|record| record.kind).collect();
    assert_eq!(kinds[1..5], [BoundaryKind::StoppedIdle; 4]);
    assert_eq!(kinds[5], BoundaryKind::Interrupt);
}

type Change = fn(&mut CpuState);

fn one_record() -> StepRecord {
    let mut records = run("70054e71", json!({"stop": {"max_steps": 1}})).0;
    records.remove(0)
}

/// `test_record_dictionary_round_trip_preserves_every_boundary_form` and the blank line of
/// `test_read_trace_reports_the_malformed_line_number_lazily`.
#[test]
fn a_record_survives_its_json_line() {
    let written = run("3080", json!({"stop": {"max_steps": 1}})).0.remove(0);
    assert!(accesses(&written).iter().any(|access| access.0), "a write");
    let mut idle = one_record();
    idle.kind = BoundaryKind::StoppedIdle;
    idle.before.stopped = true;
    idle.instruction = None;
    let mut untracked = one_record();
    untracked.accesses = None;
    for record in [one_record(), written, idle, untracked] {
        let line = record_to_json(&record);
        assert_eq!(parse_line(&line), Ok(Some(record)));
    }
    assert_eq!(parse_line(" \n"), Ok(None));
    assert!(parse_line("{bad json}").is_err());
}

/// `test_persisted_schema_rejects_missing_unknown_and_invalid_fields`, without the lines on
/// `mnemonic` and `operands`, which this crate ignores (src/trace.rs).
#[test]
fn a_record_that_breaks_the_schema_is_refused() {
    let good: Value = serde_json::from_str(&record_to_json(&one_record())).unwrap();
    let changes: [(&str, Value, &str); 25] = [
        ("/version", json!(999), "version"),
        ("/sequence", json!("1"), "integer"),
        ("/cycles", json!(-1), "cycles"),
        ("/cycles", json!(0), "cycles"),
        ("/kind", json!("sleep"), "sleep"),
        ("/kind", json!("trace"), "disagrees with before"),
        ("/kind", json!("interrupt"), "disagrees with before"),
        ("/kind", json!("stopped_idle"), "disagrees with before"),
        ("/kind", json!("halted_idle"), "disagrees with before"),
        ("/instruction/data", json!("+e71"), "hexadecimal"),
        ("/instruction/data", json!("4\u{f1}7"), "hexadecimal"),
        ("/instruction/data", json!("not hex!"), "hexadecimal"),
        ("/instruction/data", json!("33c0"), "exactly one"),
        ("/instruction/data", json!("4e714e71"), "exactly one"),
        ("/accesses", json!([["x", 0, 0, 1]]), "access"),
        ("/accesses", json!([["w", 0, 0, 3]]), "access size"),
        ("/accesses", json!([["w", 0, 0, 0]]), "access size"),
        ("/accesses", json!([["w", 0, 0, true]]), "access size"),
        ("/accesses", json!([["w", 0, 0x100, 1]]), "access value"),
        ("/accesses", json!([["w", 0, 0x10000, 2]]), "access value"),
        ("/accesses", json!([["r", 1, 0, 2]]), "even"),
        ("/accesses", json!("r"), "accesses"),
        ("/before/pc", json!(1u64 << 32), "pc"),
        ("/before/pc", json!(0x1001), "even"),
        ("/before/sr", json!(0x4000), "sr"),
    ];
    for (place, value, said) in changes {
        let mut record = good.clone();
        *record.pointer_mut(place).unwrap() = value;
        let message = parse_line(&record.to_string()).unwrap_err();
        assert!(message.contains(said), "{place}: {message}");
    }
    for (parent, key) in [("", "version"), ("/before", "pc"), ("/instruction", "data")] {
        let mut record = good.clone();
        let object = record.pointer_mut(parent).unwrap().as_object_mut();
        let object = object.unwrap();
        let value = object.remove(key).unwrap();
        object.insert("unknown".into(), json!(1));
        assert!(parse_line(&record.to_string()).is_err(), "{key} missing");
        let object = record.pointer_mut(parent).unwrap().as_object_mut();
        object.unwrap().insert(key.into(), value);
        assert!(parse_line(&record.to_string()).is_err(), "unknown key");
    }
    let mut trace_pending = good.clone();
    trace_pending["before"]["trace_pending"] = json!(true);
    trace_pending["kind"] = json!("trace");
    let message = parse_line(&trace_pending.to_string()).unwrap_err();
    assert!(message.contains("only instruction"), "{message}");
}

/// A record whose kind disagrees with its before is refused, as the schema says.
#[test]
fn a_kind_must_agree_with_its_before() {
    let good: Value = serde_json::from_str(&record_to_json(&one_record())).unwrap();
    let cases: [(&str, Value); 5] = [
        ("instruction", json!({})),
        ("trace", json!({"trace_pending": true})),
        ("stopped_idle", json!({"stopped": true})),
        ("halted_idle", json!({"halted": true})),
        ("interrupt", json!({"sr": 0x2000, "ipl": 1})),
    ];
    for (kind, change) in &cases {
        let kind = *kind;
        let mut record = good.clone();
        record["kind"] = json!(kind);
        record["instruction"] = Value::Null;
        for (key, value) in change.as_object().unwrap() {
            record["before"][key.as_str()] = value.clone();
        }
        assert!(parse_line(&record.to_string()).is_ok(), "{kind}");
        for (other, _) in &cases {
            let other = *other;
            if other == kind {
                continue;
            }
            let mut disagreeing = record.clone();
            disagreeing["kind"] = json!(other);
            let message = parse_line(&disagreeing.to_string()).unwrap_err();
            assert!(
                message.contains("disagrees with before"),
                "{other} on {kind}: {message}"
            );
        }
    }
}

/// `test_every_cpu_state_field_participates_in_the_comparison`,
/// `test_accesses_are_compared_only_when_both_records_carry_them` and
/// `test_comparison_reports_kind_cycles_and_each_state_side`.
#[test]
fn every_field_is_compared() {
    let one = one_record();
    let paths = |other: &StepRecord| -> Vec<String> {
        let list = compare_step_records(&one, other);
        list.into_iter().map(|difference| difference.path).collect()
    };
    let mut later = one.clone();
    later.sequence += 1;
    assert!(paths(&later).is_empty(), "sequence numbers are ignored");
    let changes: [(&str, Change); 14] = [
        ("d", |s| s.d[7] ^= 1),
        ("a", |s| s.a[6] ^= 1),
        ("usp", |s| s.usp ^= 2),
        ("ssp", |s| s.ssp ^= 2),
        ("sr", |s| s.sr ^= 1),
        ("pc", |s| s.pc ^= 2),
        ("ir", |s| s.ir ^= 1),
        ("irc", |s| s.irc ^= 1),
        ("ipl", |s| s.ipl ^= 1),
        ("nmi_edge", |s| s.nmi_edge ^= true),
        ("trace_pending", |s| s.trace_pending ^= true),
        ("stopped", |s| s.stopped ^= true),
        ("halted", |s| s.halted ^= true),
        ("clock", |s| s.clock ^= 1),
    ];
    for (field, change) in changes {
        let mut other = one.clone();
        change(&mut other.before);
        change(&mut other.after);
        assert_eq!(
            paths(&other),
            [format!("before.{field}"), format!("after.{field}")]
        );
    }
    let mut other = one.clone();
    other.kind = BoundaryKind::Trace;
    other.cycles += 2;
    other.instruction.as_mut().unwrap().data[1] ^= 1;
    other.accesses.as_mut().unwrap()[0].value ^= 1;
    assert_eq!(
        paths(&other),
        ["kind", "cycles", "instruction.data", "accesses"]
    );
    let mut plain = one.clone();
    plain.accesses = None;
    assert!(
        paths(&plain).is_empty(),
        "compared only when both have them"
    );
}

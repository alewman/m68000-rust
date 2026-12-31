<!-- SPDX-License-Identifier: MIT -->
# Status

Where the crate stands on 2026-12-31: its code is commit `0995b67`'s (the reader mends on
`36f5d4a`, the carry of m68000-python `de16351`); the sections below are the baseline they were
carried on. Every count names the commit and the date of the run it came from. What each rung
compares is in [validation.md](validation.md).

Every rung shows agreement with m68000-python, the Python reference, or with a test set the
reference also runs. None is evidence about a real 68000; for that, read the reference's
`docs/claims.md`.

## A second model beside the crate (2026-12-31)

`tests/second_model/` is another 68000, written from m68000-python's documents, which plans an
instruction whole and then plays the plan. It is compared with the crate on every first word,
random programs, host calls and bus errors: every field of `CpuState`, the clocks, and every
access in its order. Both rest on the same documents, so their agreement says nothing about a
real 68000. It was written at `e11b724`, where the crate slept on after a STOP whose trace entry
faulted; `7640513` mended that, and nothing differs since. `src/` is `7640513`'s.

| Check | Result |
| --- | --- |
| `cargo fmt --check`; `cargo clippy --release --all-targets -- -D warnings` | clean; clean |
| `cargo test --release` | 68 pass (the table below and manual_rules 24, second_model 14) |
| `python3 scripts/test_scripts.py` | 10 tests pass |
| Rungs 1 to 7 and the seeded faults | not run for this change, which is tests only |

## The trace reader follows m68000-python 652675a (2026-12-31, branch `reader-mends-2026-12-31`)

m68000-python's `f5877bb`, `14aa420` and `b92a2fa` (at `652675a`) tighten the conformance
reader: an access's value must fit its size and a word access be at an even address; a record's
kind must agree with its before state (and is refused before the instruction rule); a manifest's
file entry past the end of its file is refused, with `offset + length` computed by checked_add
and the reference's message; the instruction hex text is read as characters, so non-ASCII text
is refused rather than split across a byte slice. The core is unchanged. Four commits: `7df483d`
(access rules), `2707fe3` (kind vs before), `5b97423` (file entry past the end, and the
file-offset rule fault moved to the new line), `0995b67` (hex as characters). `tests/conformance_kit.rs`
gains `accesses_fit_their_size_and_words_are_even`, `a_kind_must_agree_with_its_before` and
`instruction_data_is_ascii_hexadecimal` (11 -> 14 functions; the schema table 21 -> 25, the file
cases 12 -> 15). The fetch pin stays `de16351` (the core's pin, megadrive-python's); the rungs
below ran against a checkout of `652675a`, named through `M68000_PYTHON_COMMIT`, so each rung
printed its notice that the reference is `652675a`, not the pin.

Run on Linux x86_64, rustc 1.100.1, the reference at `652675a` on CPython 3.12.3 (rungs 1, 5,
7) and PyPy 7.3.23 (rungs 3, 6), `CARGO_BUILD_JOBS=4`:

| Check | Result |
| --- | --- |
| `cargo fmt --check`; `cargo clippy --release --all-targets -- -D warnings` | clean; clean |
| `cargo test --release` | 53 pass (conformance_kit 14, instruction_words 1, ipl_sample 7, json_text 3, manual_rules 23, reference_sweep 1, rung1 2, runners 1, doc 1) |
| `python3 scripts/test_scripts.py` | 10 tests pass |
| Rung 1 | 3 of 3 `traces are identical` |
| Rung 2 | `TOTAL: 317500 passed, 0 failed / 317500 cases in 127 files; step_clocks checked in 261894` |
| Rung 3 | genesis 28,253,448 records, 306,763,197 clocks; altbeast 24,597,382 records, 263,504,451 clocks; both `traces are identical` |
| Rung 4 | `BCD tables: all 525,312 inputs agree` (SHA-256 `8432868c...80147e5`) |
| Rung 5 | 20 of 20 `traces are identical` |
| Rung 6 | `787,660 of 1,000,060 cases agree`; the classification is the reference's, line for line |
| Rung 7 | `ipl_sample_clock` is the reference's for every opcode (131,070 lines) |
| `python3 scripts/seeded_faults.py --self-test` | 4 of 4 as they must be |
| `python3 scripts/seeded_faults.py` | control passes; **9 of 9 caught** |
| `python3 scripts/seeded_faults.py --rules` | control passes; **118 of 118 caught** (file-offset caught by the_queue_and_file_segments) |

## The fault runner judges the unchanged copy first (2026-12-29, commit `5ee2171`)

`scripts/seeded_faults.py` had no control and took any failure of `cargo test`, and a run past its
time limit, for a catch ([validation.md](validation.md), notes of 2026-12-29). `src/` and `tests/`
are `b3783d7`'s. `serde`, a direct dependency that nothing used, is out of `Cargo.toml`.

| Check, 2026-12-29 | Result |
| --- | --- |
| `python3 scripts/seeded_faults.py --self-test` | 4 of 4: a real fault caught, a change of a comment survives, a fault that kills the tests NOT JUDGED, one that does not compile BREAKS |
| `python3 scripts/seeded_faults.py` | the control passes; **9 of 9 caught** |
| `cargo test --release`; `cargo fmt --check`; `cargo clippy --release --all-targets -- -D warnings` | 11 passed; clean; clean |
| Rungs 1, 5, 7, against m68000-python `de16351` on CPython 3.14.4 | 3 of 3 and 20 of 20 `traces are identical`; 131,070 lines the same |
| Rung 4 | all 525,312 inputs agree |
| Rungs 2, 3 and 6 | NOT RUN: SingleStepTests/m68000, the replay manifests and SingleStepTests/680x0 were not on this machine |

rustc 1.101.0, Linux x86_64, offline: some crates of `Cargo.lock` were not on the machine, so these
runs used near versions that were (flate2 1.1.11, crc32fast 1.5.6, serde_json 1.0.154, itoa
1.0.19). They read the test data and write traces; the
core uses none of them.

## The 68000's own sample (2026-12-25, commit `b3783d7`)

The port of m68000-python `5ad9e84`, `ef33f4d` and `21f3ed1` (at the pin `de16351`, whose
`src/` adds `ipl_sample_clock` to `4454d54`'s; megadrive-python pins `de16351`).
`M68000::ipl_sample_clock()` is the clock of the step at which the interrupt inputs were
sampled: the start of the last microword that loads IR from IRC, None when a step loaded no
instruction. It is set in both prefetches before their 4 clocks; the handlers whose microcode
loads IR earlier put their own clock back after the closing prefetch (ADDX/SUBX, CMPM,
ABCD/SBCD, MOVE/MOVEM/MOVEP/LINK/UNLK, PEA indexed, RESET); it is cleared at the start of every
step and after the step or reset that halts the CPU. It is not part of `CpuState` nor of
`state.rs`: a host keeps its own deadline. It changes no clock, no bus cycle and no level taken.

rustc 1.100.1 on a shared Linux machine under load, at low priority; the reference was the
m68000-python checkout at `de16351`, its Python on PyPy for rungs 3, 6 and 7.

| Check | Command | Result |
| --- | --- | --- |
| Tests | `cargo test --release` | 11 passed (`tests/ipl_sample.rs`: the forms of `validation/ipl_sampling.tsv` — including the DMA figures, the PEA entre-cycles sample and RESET — the no-sample steps, the halting step and reset, and every opcode's rule with 0 and 5 registers in a MOVEM list; plus the existing instruction-length, rung-1 and README checks) |
| Format and lints | `cargo fmt --check`, `cargo clippy --release --all-targets -- -D warnings` | clean |
| Rung 1: three example programs side by side with the reference | `scripts/rung1.sh <m68000-python> <python>` | 3 of 3 `traces are identical` |
| Rung 2: SingleStepTests/m68000 (pin `64b2531`) | `scripts/rung2.sh <corpus v1 directory>` | `TOTAL: 317500 passed, 0 failed / 317500 cases in 127 files; step_clocks checked in 261894` |
| Rung 3: the two recorded MAME 0.285 runs replayed through both cores | `scripts/rung3.sh <manifest> <m68000-python> <python>` | Genesis Altered Beast 28,253,448 records, 306,763,197 clocks; System 16B Altered Beast 24,597,382 records, 263,504,451 clocks; both `traces are identical` |
| Rung 4: the BCD tables | `scripts/rung4.sh` | `BCD tables: all 525,312 inputs agree` |
| Rung 5: twenty interrupt and STOP scenarios side by side | `scripts/rung5.sh <m68000-python> <python>` | 20 of 20 `traces are identical` |
| Rung 6: SingleStepTests/680x0 (pin `e0d5ece`) classified as the reference classifies it | `scripts/rung6.sh <SST_680X0> <m68000-python> <python>` | `787,660 of 1,000,060 cases agree`; `rung 6: the classification is the reference's, line for line` |
| Rung 7: `ipl_sample_clock` for every opcode | `scripts/rung7.sh <m68000-python> <python>` | `ipl_sample_clock is the reference's for every opcode (131,070 lines)` |
| Deliberate faults | `python3 scripts/seeded_faults.py` | 9 of 9 caught: the field not cleared; set after the 4 clocks in each prefetch; a handler's own clock left out (ALU, BCD, loads, system); None missing after the double fault in a step and in a reset |

Both game replays ran on 2026-12-25; rung 3 had been owed at the previous commit.

This repository's history was reset to one commit, `6d701a5`, on 2026-11-20, and so was the
reference's. A hash older than that (in [build-record.md](build-record.md),
[provenance.md](provenance.md) and the moved README text) no longer resolves; it is kept as the
name of a recorded run. Since `6d701a5`, `src/` and `tests/` have not changed
(`git diff 6d701a5 fd45f83 -- src tests` is empty); the two later commits repinned the fetch
script and added licence header lines to the scripts and the CI workflow.

## Checks run for this page (2026-12-22, commit `fd45f83`)

rustc 1.93.1 on a shared Linux machine under load, at low priority. For rungs 1 and 5 the
reference was a m68000-python checkout at `587c2a2`, not the pinned `4454d54`; its `src/` differs
from the pin's by licence header lines and one docstring. Its interpreter was CPython 3.14.4.

| Check | Command | Result |
| --- | --- | --- |
| Tests | `cargo test --release` | 4 passed (stored copies of the reference's traces replayed without Python, and the instruction-length table) |
| Format and lints | `cargo fmt --check`, `cargo clippy --release --all-targets -- -D warnings` | clean |
| Rung 1: three example programs side by side with the reference | `scripts/rung1.sh <m68000-python> <python>` | 3 of 3 `traces are identical` |
| Rung 2: SingleStepTests/m68000 (pin `64b2531`) | `scripts/rung2.sh <corpus v1 directory>` | `TOTAL: 317500 passed, 0 failed / 317500 cases in 127 files; step_clocks checked in 261894` |
| Rung 4: the BCD tables | `scripts/rung4.sh` | `BCD tables: all 525,312 inputs agree`, SHA-256 `8432868c...80147e5` |
| Rung 5: twenty interrupt and STOP scenarios side by side | `scripts/rung5.sh <m68000-python> <python>` | 20 of 20 `traces are identical` |
| The README's example | built as a program against this checkout and run | its three assertions hold |

Continuous integration (format, lints, tests, rungs 2 and 4) was green on the push of `fd45f83`
(2026-12-03).

## Recorded runs, not repeated on 2026-12-22

| Check | Command | Count | Run |
| --- | --- | --- | --- |
| Rung 3: two recorded MAME 0.285 runs replayed through both cores | `scripts/rung3.sh` | System 16B Altered Beast 24,597,382 records and Genesis Altered Beast 28,253,448 records, both identical | 2026-11-19, against m68000-python `27c3792`, the reference on PyPy ([provenance.md](provenance.md), "Wave 2, second pass") |
| Rung 6: SingleStepTests/680x0 (pin `e0d5ece`) classified as the reference classifies it | `scripts/rung6.sh` | 787,660 of 1,000,060 agree; the table equals the reference's line for line | 2026-11-19, the same run; again on 2026-12-23 with m68000-python at `4454d54`, the same count and verdict |
| All six rungs together | the six scripts | all pass | 2026-11-19, the same run |
| Faults put in on purpose | by hand | V never set for ADD.w: rung 2 fails 250 cases and rung 6 fails; TAS's write two clocks early: rung 2 fails 2,108 cases | 2026-10-02 and 2026-10-03 ([build-record.md](build-record.md)) |
| Speed, the reference's four workloads | `target/release/m68k-bench` | 101 to 157 million instructions a second | 2026-10-02, one run, one build |

Why the rows of 2026-11-19 are still believed: the pinned reference `4454d54` has the tree of
`27c3792` plus one line of a document (the pin's own record, [validation.md](validation.md)), and
this crate's `src/` and `tests/` have not changed since the reset. What is not shown: rung 3 was
not run since. It needs replay files made from MAME recordings of two games, which are not
committed anywhere. Rung 6 needs a test set with no licence, kept outside this repository
([validation.md](validation.md)).

## Upstream and downstream

Upstream is m68000-python. This crate transcribes commit `de16351`
(`scripts/fetch_m68000python.sh`), whose `src/` is `4454d54`'s plus `ipl_sample_clock` (the tree
of `21f3ed1`). The reference's `main` has gone on to `01bb5f9` (a reset fix); it is not carried
here, as megadrive-python pins `de16351`.

| Depends on this crate | At revision (its `Cargo.toml`, read 2026-12-22) |
| --- | --- |
| m68000-rust-fast (the speed fork) | merges `main`; last merge `fd45f83` |
| megadrive-rust, segacd-rust | git revision `8a5bbb7`; megadrive-rust's carry of 2026-12-25 pins `b3783d7` |
| neogeo-rust and neogeo-rust-fast | git revision `fd45f83` |
| cps2-rust, system16-rust, saturn-rust and the first and last one's `-fast` forks | a copy at `fd45f83` under their `external/` |

`8a5bbb7` and `fd45f83` are the same crate: the commit between them adds licence header lines to
the scripts and the workflow and the lineage line to the README.

## Branches

`main` only. Its `src/` is `b3783d7`'s (`ipl_sample_clock`, 2026-12-25). When the fork m68000-rust-fast next merges this repository it
will meet two new files with names it also uses or may use, `docs/status.md` and
`docs/validation.md`; the fork's own status page should win there.

## Owed

- A script that runs every rung in order (the fork has `scripts/ladder.sh`; this repository has
  only the seven rung scripts).

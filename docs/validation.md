<!-- SPDX-License-Identifier: MIT -->
# Validation: the seven rungs, their pins, and how to rerun them

> **Moved from the README on 2026-12-22.** The sections below ("Certification", "Reproducing",
> "Notes for the reference", "Speed") are the README's as it stood at commit `fd45f83`
> (2026-12-02), whole, so that the README could become a short top-down page; nothing is changed
> but one relative link (to provenance.md), which now resolves from `docs/`, and rung 3's line under
> "Reproducing" (2026-12-29: it names its argument). It was written when there were six rungs;
> rung 7 is in the notes of 2026-12-25 at the end.
> The latest run of each rung, with its commit and date, is in [status.md](status.md); where the
> two differ, status.md is right. Notes added on 2026-12-22 follow the moved text.

## Certification

Pinned oracles, as m68000-python's `docs/conformance.md` requires:

| What | Version |
| --- | --- |
| m68000-python (reference core and conformance kit) | commit `4454d54` (2026-11-20, the history reset: the tree of the removed `dd93178`, which is `27c3792` plus one docs line; `27c3792` was wave 2's second pass: nothing rests on MAME's header-less microcode files; [docs/provenance.md](provenance.md)). Hashes below, and those cited in docs/, name the history removed on 2026-11-20 (this repository's and the reference's). Before that `7b11f4d` (the rewrite of the divide clocks and divide-by-zero flags), and before that 0.1.0 plus the conformance kit at commit `b3df005` (branch `conformance-kit`, [m68000-python#5](https://github.com/alewman/m68000-python/pull/5): main `38dbd0f` + the kit + the reader fix this port found) |
| Trace schema | version 1 |
| SingleStepTests/m68000 corpus | revision `64b253116a3de04aaac4346c43680960dc9b67e5` |
| SingleStepTests/680x0 (rung 6, a detector) | revision `e0d5ece9670205cc84a0101081837deb446f86a3`, the `68000/v1` files |
| flamewing/68k-bcd-verifier | commit `39a01be528b0744302bf1dc9b3463fc22a3fc45f`, table SHA-256 `8432868c…80147e5` |

Ladder status at this commit, each rung reproduced with the script named
(`scripts/`) on Linux x86_64 with rustc 1.93.1, CPython 3.14.4 and PyPy
7.3.20 / Python 3.11.13:

| Rung | What | Result | Script |
| --- | --- | --- | --- |
| 1 | The example manifests of the reference's kit diff clean | `exceptions`, `flags-and-branches`, `tas-drop`: `traces are identical` | `rung1.sh` |
| 2 | SingleStepTests/m68000, 127 files: registers, SR, both stack pointers, the prefetch address and pair, RAM, clocks, every bus transaction with strobes and function code, and `step_clocks` at every access end of the cases without an address error | `TOTAL: 317500 passed, 0 failed / 317500 cases in 127 files; step_clocks checked in 261894` | `rung2.sh` |
| 3 | The reference's two MAME 0.285 lockstep recordings as `replay` manifests (real game code, its interrupts, every device read replayed), diffed in lockstep through a pipe | System 16B `altbeast`, 30 s: 24,597,382 records, 263,504,451 clocks; Genesis Altered Beast, 40 s: 28,253,448 records, 306,763,197 clocks; both `traces are identical`, 5 min 6 s and 5 min 49 s wall with the reference on PyPy | `rung3.sh` |
| 4 | ABCD, SBCD and NBCD over every input against flamewing's hardware-verified table (T1) | `BCD tables: all 525,312 inputs agree` | `rung4.sh` |
| 5 | The interrupt and STOP scenarios as manifests with events (`examples/conformance/interrupts/` in the reference) | all 20 `traces are identical` | `rung5.sh` |
| 6 | SingleStepTests/680x0 (Tom Harte's corpus, CLK-generated, T3) as a detector: every disagreement sorted into the reference's named causes, and the table required to be the reference's line for line, as z80-rust's FUSE rung requires FUSE's six divergences | `787,660 of 1,000,060 cases agree`, 19 causes, identical to the reference's `scripts/classify_680x0.py` (9 s here, 33 s for the reference on PyPy) | `rung6.sh` |

A gate that cannot fail proves nothing. Rung 6 fails on the first ADD.w
case when V is never set for ADD.w, and rung 2 was checked against two
seeded faults: V never set for ADD.w fails 250 cases, and TAS's write moved
two clocks earlier (same total) fails 2,108 on `step_clocks` alone.

CI (`.github/workflows/ci.yml`) runs `cargo fmt --check`, `cargo clippy -D
warnings` and `cargo test` (which replays the example manifests against
copies of the reference traces without Python), and rungs 2 and 4 on every
push; rungs 1 and 5 need the reference checked out (below).

The replay manifests are made from ROMs and MAME traces, so neither
repository commits them: `python validation/lockstep.py export` in the
reference builds them from its recorded runs (its `docs/conformance.md`,
rung 3). The export follows MAME's registers before every instruction of
both games, so the replayed machine is the game, not an approximation of it.

### Reproducing

```text
scripts/fetch_m68000python.sh        # m68000-python at the pin into external/, with a venv
scripts/fetch_test_vectors.sh        # SingleStepTests/m68000 at the pinned revision into external/
scripts/rung1.sh
scripts/rung2.sh
scripts/rung3.sh <manifest>          # once for each replay manifest, above
scripts/rung4.sh
scripts/rung5.sh
export SST_680X0=<dir>               # a directory outside this repository: the set has no licence
scripts/fetch_680x0.sh               # SingleStepTests/680x0 (68000/v1) at the pinned revision
scripts/rung6.sh
```

## Notes for the reference

Rung 3 found one bug, in the reference's trace reader rather than its core:
`disassemble_bytes` keyed an instruction's words at the full address while
the disassembler reads at the 24-bit one, so any record at a PC above
`$FFFFFF` was rejected. Genesis Altered Beast runs code at `$FFFFF200`,
reached through a sign-extended short jump. The test and fix are commits
`f7dec3f` and `b3df005` on the reference's `conformance-kit` branch. No
divergence between the two cores was found at any rung.

## Speed

`m68k-bench` runs the reference's benchmark programs through `step()`, one
process pinned to one core of an i9-13900K that was also running other
people's jobs (2026-10-02):

| Workload | m68000-rust | m68000-python, PyPy 7.3.20 | m68000-python, CPython 3.14.4 |
| --- | ---: | ---: | ---: |
| base (a copy loop through (An)+, DBF) | 156 M instr/s | 32.9 M | 1.39 M |
| memory (long moves, MOVEM, PEA) | 101 M | 18.7 M | 0.65 M |
| arithmetic (MULU, DIVU, shifts, ABCD) | 157 M | 19.1 M | 1.18 M |
| exceptions (TRAP #0, RTE) | 157 M | 33.5 M | 1.32 M |

The reference's columns are its own record (its `docs/validation.md`,
"Speed"); this is a transcription, not an optimised core, and speed is the
job of a `-fast` fork, as z80-rust-fast is for the Z80.

## Notes of 2026-12-22

- **What the rungs can and cannot show.** Rungs 1, 3 and 5 compare this crate with m68000-python
  directly. Rungs 2, 4 and 6 run, in Rust, test sets that m68000-python also runs, and require
  the results it gets. None of them compares anything with a real 68000: "proven equivalent"
  above means equivalent to m68000-python on these inputs, and this crate is as right as that
  reference and no more. The one row whose expected values trace back to hardware is rung 4 (the
  table's rule was worked out from a Sega Genesis by the verifier's author).
- **Where the 680x0 set is fetched.** The test set has no licence, so it is kept outside this
  checkout, in the directory `SST_680X0` names (or the script's argument).
  `scripts/fetch_680x0.sh` refuses to run without a destination, with one inside the repository,
  or into a directory that is not empty, and `scripts/rung6.sh` reads `$SST_680X0/68000/v1`.
  Both are m68000-rust-fast's scripts of 2026-12-03, carried here on 2026-12-23; before that the
  default was the git-ignored `external/680x0`.
- **The faults.** The two seeded faults and the hand-corrupted access value of
  [build-record.md](build-record.md) were all the fault testing this repository had had by then
  (nine more: the notes of 2026-12-25). No fault was tried against rungs 3 and 4.
- **Speed.** The table is one run of 2026-10-02 on one build; it was not repeated and no other
  code layout was measured.


## Notes of 2026-12-25

- **The pin and the sample clock.** The reference pin is m68000-python `de16351` (the tree of
  `21f3ed1`); its `src/` is `4454d54`'s plus `ipl_sample_clock`. Rung 7 (`scripts/rung7.sh`,
  `src/bin/m68k-ipl.rs`) runs the reference's own set-up for every opcode with 0 and 5 registers
  in a MOVEM list and diffs the opcode, list length, step clocks and sample clock or `-`:
  131,070 lines identical.
- **Faults.** `scripts/seeded_faults.py` puts nine deliberate faults into a copy of `src/` and
  runs `tests/ipl_sample.rs`: the field not cleared at the start of a step; set after the 4
  clocks in each prefetch; a handler's own clock left out (ALU, BCD, loads, system); None missing
  after the double fault (step and reset). All nine are caught.
- **Rung 3 run again.** Both replays were run on 2026-12-25 against `de16351` on PyPy: Genesis
  Altered Beast 28,253,448 records and System 16B Altered Beast 24,597,382 records, both
  `traces are identical`.

## Notes of 2026-12-29

- **The fault runner judges the unchanged copy first.** Until then `scripts/seeded_faults.py` took
  any failure of `cargo test` for a catch: a fault that did not compile, a missing
  `tests/data/ipl_sampling.tsv`, tests killed by a signal or stopped at the time limit. Now the
  unchanged copy must pass before anything is judged (exit code 2 otherwise); a fault that does not
  build is counted apart (BREAKS), and so are tests that were stopped or killed (NOT JUDGED); each
  fails the run. `--self-test` asks the runner about a change of a comment only, which must survive,
  about a fault that kills the tests and about one that does not compile.
- **Rung 3's Python.** `scripts/rung3.sh` uses PyPy from the reference's `.venv-pypy` when there is
  one. No script here makes it: `pypy3 -m venv external/m68000-python/.venv-pypy` does. Without it
  the rung runs on the `.venv` that `scripts/fetch_m68000python.sh` makes, far more slowly.

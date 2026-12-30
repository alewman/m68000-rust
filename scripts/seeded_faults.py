#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Break the ipl_sample_clock rule on purpose and see whether the tests notice.

Each fault is one replacement in one source file, made in a temporary copy of ``src/``,
``tests/`` and the manifest under ``external/faults/``; ``cargo test --release --test
ipl_sample`` is run there, and the fault is **caught** when a test fails. The working tree is
never written to. Stdlib only.

    python3 scripts/seeded_faults.py [--only NAME ...] [--list]
    python3 scripts/seeded_faults.py --rules       # scripts/rule_faults.txt, by all of cargo test
    python3 scripts/seeded_faults.py --self-test   # the runner itself: a comment must survive

The control comes first: the unchanged copy must pass, or nothing is judged (exit code 2, with
what cargo said; 2 too when the tests' table is missing, by name). Tests stopped at the time
limit or killed by a signal have NOT JUDGED the fault. A fault that does not build BREAKS; tests
that could not run, or a text that is not in the source exactly once, are an ERROR. None is a
catch.

Ends with "N of N caught" and exits 1 if any fault is not.
"""

from __future__ import annotations

import argparse
import os
import re
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
WORK = ROOT / "external/faults"
TABLE = "tests/data/ipl_sampling.tsv"  # what the tests read
RULES = ROOT / "scripts/rule_faults.txt"  # its head says how a fault is written there
LIMIT_S = 600  # for the build, and again for the tests; the control's take seconds

#: (name, file, the text, its replacement). Each text occurs exactly once.
FAULTS = [
    ("the field not cleared at the start of a step", "src/cpu.rs",
     "        self.ipl_clock = -1; // until a prefetch sets it; STOP and idle steps have none\n",
     ""),
    ("set after the 4 clocks instead of before (prefetch)", "src/core.rs",
     "        self.opcode = self.irc;\n        self.ipl_clock = self.cycles as i32;\n        self.cycles += 4;\n",
     "        self.opcode = self.irc;\n        self.cycles += 4;\n        self.ipl_clock = self.cycles as i32;\n"),
    ("set after the 4 clocks instead of before (prefetch_before_write)", "src/core.rs",
     "        self.ir = self.irc;\n        self.ipl_clock = self.cycles as i32;\n        self.cycles += 4;\n        match self.bus_read_program(address) {\n            Ok(word) => self.irc = word as u16,\n            Err(BusError) => return Err(self.fault(VECTOR_BUS_ERROR, address, false, true)),\n        }\n        self.pc = address.wrapping_add(2);\n        Ok(())\n    }\n\n    /// Refill the queue from `target`: two program reads (UM Table 8-9).",
     "        self.ir = self.irc;\n        self.cycles += 4;\n        self.ipl_clock = self.cycles as i32;\n        match self.bus_read_program(address) {\n            Ok(word) => self.irc = word as u16,\n            Err(BusError) => return Err(self.fault(VECTOR_BUS_ERROR, address, false, true)),\n        }\n        self.pc = address.wrapping_add(2);\n        Ok(())\n    }\n\n    /// Refill the queue from `target`: two program reads (UM Table 8-9)."),
    ("alu: ADDX/SUBX's own clock left out", "src/alu.rs",
     "            let sample = self.cycles; // IR is loaded with the first write (asxl7)\n            self.write_word(destination_address.wrapping_add(2), result)?;\n            self.prefetch()?;\n            self.ipl_clock = sample as i32;\n",
     "            self.write_word(destination_address.wrapping_add(2), result)?;\n            self.prefetch()?;\n"),
    ("bcd: ABCD/SBCD's own clock left out", "src/bcd.rs",
     "        let sample = self.cycles; // IR is loaded with the second operand's read (asbb4)\n        let destination = self.read_byte(destination_address)?;\n        let (result, flags) = operation(destination, source, extend);\n        self.set_bcd_flags(flags);\n        self.prefetch()?;\n        self.ipl_clock = sample as i32;\n",
     "        let destination = self.read_byte(destination_address)?;\n        let (result, flags) = operation(destination, source, extend);\n        self.set_bcd_flags(flags);\n        self.prefetch()?;\n"),
    ("loads: LINK's own clock left out", "src/loads.rs",
     "        let sample = self.cycles; // IR is loaded with the first write (link3)\n        self.write_long(sp, value)?;\n        self.r[15] = sp.wrapping_add(displacement);\n        self.prefetch()?;\n        self.ipl_clock = sample as i32;\n",
     "        self.write_long(sp, value)?;\n        self.r[15] = sp.wrapping_add(displacement);\n        self.prefetch()?;\n"),
    ("system: RESET's own clock left out", "src/system.rs",
     "        self.ipl_clock = 2;\n",
     ""),
    ("None missing after the double fault (step)", "src/core.rs",
     "            self.halted = true;\n            self.ipl_clock = -1; // a prefetch before the fault took no instruction in\n",
     "            self.halted = true;\n"),
    ("None missing after the double fault (reset)", "src/cpu.rs",
     "            self.halted = true;\n            self.ipl_clock = -1;\n",
     "            self.halted = true;\n"),
]


STEP = "        self.ipl_clock = -1; // until a prefetch sets it; STOP and idle steps have none\n"
#: What the runner itself must say of four changes (--self-test), in this order: a real fault
#: first, so a stale build of it would show in the comment's verdict.
SELF_TEST = [
    ("caught", FAULTS[0]),
    ("SURVIVED", ("a comment only", "src/cpu.rs", STEP, STEP.replace("until", "changed: until"))),
    ("NOT JUDGED", ("the tests killed by a signal", "src/cpu.rs", STEP, STEP + "        std::process::abort();\n")),
    ("BREAKS", ("does not build", "src/cpu.rs", STEP, STEP + "        let _: u8 = \"\";\n")),
]


def slug(name: str) -> str:
    return re.sub(r"[^a-z0-9]+", "-", name.lower()).strip("-")


def rule_faults() -> list[tuple[str, str, str, str]]:
    faults = []
    for part in RULES.read_text(encoding="utf-8").split("\n== ")[1:]:
        head, *lines = part.rstrip("\n").split("\n")
        name, _, path = head.split(" | ")
        faults.append((name, path, *("\n".join(x[1:] for x in lines if x[0] == sign) for sign in "-+")))
    return faults


def cargo_env() -> dict[str, str]:
    return dict(os.environ, PATH=f"{Path.home()}/.cargo/bin:" + os.environ["PATH"],
                CARGO_TARGET_DIR=str(WORK / "target"))  # fmt: skip


def run(command: list[str], work: Path, limit: float) -> tuple[int | None, str]:
    """The exit code, None past the limit, and all it said."""
    process = subprocess.Popen(["nice", *command], cwd=work, env=cargo_env(), text=True, errors="replace",
                               stdout=subprocess.PIPE, stderr=subprocess.STDOUT, start_new_session=True)  # fmt: skip
    try:
        said, _ = process.communicate(timeout=limit)
        return process.returncode, said
    except subprocess.TimeoutExpired:
        os.killpg(process.pid, signal.SIGKILL)  # cargo's own children with it
        said, _ = process.communicate()
        return None, said


def judge(path: str, old: str, new: str, limit: float, tests: list[str]) -> tuple[str, str]:
    """(the verdict on a fresh copy with ``old`` replaced, none for the control; why)."""
    work = WORK / "work"
    if work.exists():
        shutil.rmtree(work)  # our own scratch copy under external/
    shutil.copytree(ROOT / "src", work / "src", copy_function=shutil.copy)
    shutil.copytree(ROOT / "tests", work / "tests", copy_function=shutil.copy)
    for extra in ("Cargo.toml", "Cargo.lock", "build.rs", "README.md"):
        if (ROOT / extra).exists():
            shutil.copy(ROOT / extra, work / extra)
    if old:
        source = (work / path).read_text(encoding="utf-8")
        if source.count(old) != 1:
            return "ERROR", f"its text is in {path} {source.count(old)} times"
        (work / path).write_text(source.replace(old, new), encoding="utf-8")
    test = ["cargo", "test", "--release", "-q", *tests]
    code, said = run([*test, "--no-run"], work, LIMIT_S)
    if code != 0:
        return ("NOT JUDGED", f"not built in {LIMIT_S} s") if code is None else ("BREAKS", said.strip()[-600:])
    code, said = run(test, work, limit)
    if code is None:
        return "NOT JUDGED", f"stopped at its time limit, {limit:g} s"
    if code < 0 or re.search(r"\(signal: \d+", said):
        return "NOT JUDGED", "killed by a signal"
    if code == 0 and re.search(r"^test result: ok\. [1-9]\d* passed", said, re.M):
        return "SURVIVED", ""
    if code != 0 and re.search(r"^test result: FAILED\. \d+ passed; [1-9]\d* failed", said, re.M):
        return "caught", ", ".join(re.findall(r"^    (\w+)$", said.rsplit("failures:", 1)[-1], re.M))
    return "ERROR", "the tests could not run: " + said.strip()[-3000:]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--only", action="append", default=[])
    parser.add_argument("--list", action="store_true")
    parser.add_argument("--limit", type=float, default=LIMIT_S, help="seconds for the tests")
    parser.add_argument("--rules", action="store_true", help="the faults of scripts/rule_faults.txt")
    parser.add_argument("--self-test", action="store_true", help="judge the runner, not the tests")
    args = parser.parse_args()
    tests = [] if args.rules else ["--test", "ipl_sample"]
    judges = "all of cargo test" if args.rules else "tests/ipl_sample.rs"
    chosen = [f for f in (rule_faults() if args.rules else FAULTS) if not args.only or slug(f[0]) in args.only]
    if args.self_test:
        chosen = [fault for _, fault in SELF_TEST]
    if args.list:
        for name, path, *_ in chosen:
            print(f"{path.rsplit('/', 1)[1]:14s} {name}")
        return 0
    if not chosen:
        print("no such fault")
        return 2
    if not (ROOT / TABLE).is_file():
        print(f"tests/ipl_sample.rs NOT RUN: no {TABLE}; nothing is judged")
        return 2
    verdict, why = judge("", "", "", args.limit, tests)
    if verdict != "SURVIVED":
        print(f"control FAILED, nothing is judged: {verdict} {why}")
        return 2
    print(f"control: the unchanged copy passes {judges}", flush=True)
    verdicts = {}
    for name, path, old, new in chosen:
        started = time.perf_counter()
        verdicts[name], why = judge(path, old, new, args.limit, tests)
        seconds = time.perf_counter() - started
        print(f"{name:62} {verdicts[name]} ({why + '; ' if why else ''}{seconds:.1f} s)", flush=True)
    print(f"the judge that ran: {judges}; the rungs judge no fault here")
    if args.self_test:
        wrong = [f"{name}: {verdicts[name]}, not {want}" for want, (name, *_) in SELF_TEST if verdicts[name] != want]
        print("self-test: " + ("; ".join(wrong) or f"{len(SELF_TEST)} of {len(SELF_TEST)} as they must be"))
        return 1 if wrong else 0
    caught = sum(verdict == "caught" for verdict in verdicts.values())
    print(f"{caught} of {len(chosen)} caught")
    for bad in ("SURVIVED", "NOT JUDGED", "BREAKS", "ERROR"):
        if bad in verdicts.values():
            print(f"  {bad}: {', '.join(name for name, v in verdicts.items() if v == bad)}")
    return 0 if caught == len(chosen) else 1


if __name__ == "__main__":
    sys.exit(main())

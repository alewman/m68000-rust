#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Break the ipl_sample_clock rule on purpose and see whether the tests notice.

Each fault is one replacement in one source file, made in a temporary copy of ``src/``,
``tests/`` and the manifest under ``external/faults/``; ``cargo test --release --test
ipl_sample`` is run there, and the fault is **caught** when a test fails or hangs. The
working tree is never written to. Stdlib only.

    python3 scripts/seeded_faults.py [--only NAME ...] [--list]

Ends with "N of N caught" and exits 1 if a fault survives or if a fault's text is no
longer in the source exactly once.
"""

from __future__ import annotations

import argparse
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
WORK = ROOT / "external/faults"
LIMIT_S = 600  # a fault that makes the tests hang is caught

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


def slug(name: str) -> str:
    return re.sub(r"[^a-z0-9]+", "-", name.lower()).strip("-")


def cargo_env() -> dict[str, str]:
    return dict(os.environ, PATH=f"{Path.home()}/.cargo/bin:" + os.environ["PATH"],
                CARGO_TARGET_DIR=str(WORK / "target"))  # fmt: skip


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--only", action="append", default=[])
    parser.add_argument("--list", action="store_true")
    args = parser.parse_args()
    chosen = [f for f in FAULTS if not args.only or slug(f[0]) in args.only]
    if args.list:
        for name, path, *_ in chosen:
            print(f"{path.rsplit('/', 1)[1]:14s} {name}")
        return 0
    work = WORK / "work"
    caught = total = 0
    for name, path, old, new in chosen:
        total += 1
        if work.exists():
            shutil.rmtree(work)  # our own scratch copy under external/
        shutil.copytree(ROOT / "src", work / "src", copy_function=shutil.copy)
        shutil.copytree(ROOT / "tests", work / "tests", copy_function=shutil.copy)
        for extra in ("Cargo.toml", "Cargo.lock", "build.rs"):
            if (ROOT / extra).exists():
                shutil.copy(ROOT / extra, work / extra)
        source = (work / path).read_text(encoding="utf-8")
        if source.count(old) != 1:
            print(f"{name}: its text is in {path} {source.count(old)} times")
            continue
        (work / path).write_text(source.replace(old, new), encoding="utf-8")
        started = time.perf_counter()
        try:
            result = subprocess.run(
                ["nice", "cargo", "test", "--release", "-q", "--test", "ipl_sample"],
                cwd=work, env=cargo_env(), capture_output=True, text=True, timeout=LIMIT_S)
            seen = result.returncode != 0
            text = "failed" if seen else "SURVIVED"
        except subprocess.TimeoutExpired:
            seen = True
            text = f"hangs (over {LIMIT_S} s)"
        seconds = time.perf_counter() - started
        caught += seen
        print(f"{name:62} {text} ({seconds:.1f} s)", flush=True)
    print(f"{caught} of {total} caught")
    return 0 if caught == total else 1


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Write tests/data/sweep.tsv: what the reference does with every first word in six settings.

Runs m68000-python, never this crate. For each of the 65,536 first words and each setting
below, a CPU state and a memory are made up from the numbers alone, three steps are run, and
everything a host can see is written as text: every bus access with its value, function code,
clock and IRC, the acknowledge cycles, the hooks, each step's clocks and sample clock, and the
state at the end. The file holds the CRC-32 of that text for each 256 words and setting;
tests/reference_sweep.rs makes the same text with this crate and compares.

    0  supervisor mode, even addresses and even data
    1  user mode, T at random, any address and any data
    2  boundary values (0, 1, $7F, $80, $7FFF, $8000, ...) in registers and memory
    3  the host answers one word address in 32 with a bus error
    4  interrupts, STOP, a trace pending; six acknowledge answers; TAS's write dropped
    5  bus errors, odd exception vectors, T at random

    python3 scripts/reference_sweep.py --reference DIR            # check the file, exit 1 if it differs
    python3 scripts/reference_sweep.py --reference DIR --write    # write it
    python3 scripts/reference_sweep.py --reference DIR --lines 4E 3   # the text of one cell

DIR is a m68000-python checkout at the pin (default external/m68000-python,
scripts/fetch_m68000python.sh). CPython takes some minutes, PyPy well under one.
"""

from __future__ import annotations

import argparse
import subprocess
import sys
from pathlib import Path
from zlib import crc32

ROOT = Path(__file__).resolve().parents[1]
DATA = ROOT / "tests/data/sweep.tsv"
SETTINGS = 6
STEPS = 3
M32 = 0xFFFFFFFF
LONGS = (0, 1, 0x7F, 0x80, 0xFF, 0x7FFF, 0x8000, 0xFFFF, 0x10000, 0x7FFFFFFF, 0x80000000,
         0xFFFFFFFF, 0xFFFF0000, 0x12340000, 0xFFFF8000, 0xFFFFFF80)  # fmt: skip
WORDS = (0, 1, 0x7FFF, 0x8000, 0xFFFF, 0xFF, 0x80, 0x7F80)
ANSWERS = (-1, -1, -1, -2, 0x40, 0xFF, 300, -1)  # -1 autovector, -2 spurious, 300 uninitialized


def mix(value: int) -> int:
    value = value * 0x9E3779B1 & M32
    value ^= value >> 15
    value = value * 0x85EBCA6B & M32
    return value ^ value >> 13


class Numbers:
    def __init__(self, seed: int) -> None:
        self.state = mix(seed)

    def __call__(self) -> int:
        self.state = self.state + 0x6D2B79F5 & M32
        return mix(self.state)


class Host:
    """Memory made up from the address, with what was written on top; it logs everything."""

    def __init__(self, setting: int, bus_error: type[Exception]) -> None:
        self.setting = setting
        self.bus_error = bus_error
        self.written: dict[int, int] = {}
        self.log: list[str] = []
        self.answer = -1
        self.credit = 0

    def word(self, address: int) -> int:
        if address in self.written:
            return self.written[address]
        value = mix(address ^ 0x5A5A5A)
        if address < 0x400:  # vectors: even handlers, but for setting 5
            value &= 0xFFFF if self.setting == 5 and value & 0x30000 == 0 else 0xFFFE
        elif self.setting == 2:
            value = WORDS[value >> 16 & 7]
        elif self.setting != 1:
            value &= 0xFFFE
        return value & 0xFFFF

    def check(self, kind: str, address: int, fc: int) -> None:
        if self.setting in (3, 5) and mix(address >> 1 ^ 0x3C3C3C) & 0x1F == 0:
            self.log.append(f"{kind}! {address:x} {fc} {self.cpu.step_clocks} {self.cpu.irc:x}\n")
            raise self.bus_error(address)

    def note(self, kind: str, address: int, value: int, fc: int) -> None:
        self.log.append(
            f"{kind} {address:x} {value:x} {fc} {self.cpu.step_clocks} {self.cpu.irc:x}\n"
        )

    def read_byte(self, address: int, fc: int) -> int:
        self.check("rb", address, fc)
        word = self.word(address & ~1)
        value = word & 0xFF if address & 1 else word >> 8
        self.note("rb", address, value, fc)
        return value

    def read_word(self, address: int, fc: int) -> int:
        self.check("rw", address, fc)
        value = self.word(address)
        self.note("rw", address, value, fc)
        return value

    def write_byte(self, address: int, value: int, fc: int) -> None:
        self.check("wb", address, fc)
        self.note("wb", address, value, fc)
        word = self.word(address & ~1)
        self.written[address & ~1] = (
            word & 0xFF00 | value if address & 1 else word & 0xFF | value << 8
        )

    def write_word(self, address: int, value: int, fc: int) -> None:
        self.check("ww", address, fc)
        self.note("ww", address, value, fc)
        self.written[address] = value

    def tas_write(self, address: int, value: int, fc: int) -> None:
        if self.setting != 4:
            return self.write_byte(address, value, fc)
        self.note("tas", address, value, fc)  # dropped, as the Genesis does
        return None

    def address_error(self, address: int, write: bool, fc: int) -> None:
        self.log.append(f"ae {address:x} {int(write)} {fc}\n")

    def reset_devices(self) -> None:
        self.log.append("reset\n")

    def acknowledge(self, level: int) -> int:
        self.log.append(f"ack {level} {self.cpu.step_clocks} {self.cpu.irc:x}\n")
        self.cpu.clock += self.credit
        return self.answer


def case(cpu, host: Host, state_type, opcode: int, setting: int) -> str:
    """Three steps from the state (opcode, setting) names, as text."""
    numbers = Numbers(opcode * 8 + setting + 1)
    if setting == 2:
        d = [LONGS[numbers() >> 8 & 15] for _ in range(8)]
        a = [LONGS[numbers() >> 8 & 15] & ~1 for _ in range(7)]
    else:
        d = [numbers() for _ in range(8)]
        a = [numbers() & (M32 if setting == 1 else ~1) for _ in range(7)]
    usp, ssp = numbers() & ~1, numbers() & ~1
    sr = numbers() & 0xA71F
    if setting in (0, 2):
        sr = sr & 0x071F | 0x2000
    elif setting == 1:
        sr &= 0x871F
    elif setting == 3:
        sr &= 0x271F
    irc = numbers()
    irc = WORDS[irc >> 16 & 7] if setting == 2 else irc & (0xFFFF if setting == 1 else 0xFFFE)
    flags = numbers()
    lifecycle = setting == 4
    host.written.clear()
    host.log.clear()
    host.answer = ANSWERS[flags >> 16 & 7]
    host.credit = flags >> 20 & 7
    cpu.restore_state(state_type(
        d=tuple(d), a=tuple(a), usp=usp, ssp=ssp, sr=sr, pc=numbers() & ~1, ir=opcode, irc=irc,
        ipl=flags & 7 if lifecycle else 0, nmi_edge=lifecycle and flags >> 3 & 1 == 1,
        trace_pending=lifecycle and flags >> 4 & 7 == 0, stopped=lifecycle and flags >> 7 & 7 == 0,
        halted=False, clock=numbers() >> 4))  # fmt: skip
    for _ in range(STEPS):
        clocks = cpu.step()
        sample = cpu.ipl_sample_clock
        host.log.append(
            f"= {clocks} {cpu.step_clocks} {'-' if sample is None else sample} {cpu.PC:x}\n"
        )
    s = cpu.capture_state()
    registers = " ".join(
        f"{value:x}" for value in (*s.d, *s.a, s.usp, s.ssp, s.sr, s.pc, s.ir, s.irc)
    )
    bits = "".join("01"[bit] for bit in (s.nmi_edge, s.trace_pending, s.stopped, s.halted))
    host.log.append(f"{registers} {s.ipl} {bits} {s.clock} {cpu.last_acknowledge_phase}\n")
    return f"{opcode:04x} {setting}\n" + "".join(host.log)


def cell(kit, block: int, setting: int) -> str:
    """The text of 256 first words in one setting, on a CPU of its own."""
    host = Host(setting, kit.BusError)
    host.cpu = kit.M68000CPU(
        host.read_byte, host.read_word, host.write_byte, host.write_word, function_codes=True,
        tas_write=host.tas_write, address_error=host.address_error,
        reset_devices=host.reset_devices, acknowledge=host.acknowledge)  # fmt: skip
    return "".join(
        case(host.cpu, host, kit.CPUState, block << 8 | low, setting) for low in range(256)
    )


def at_the_pin(reference: Path) -> bool:
    """scripts/not_run.sh's check of the checkout, as the rungs make it."""
    check = 'ROOT=$1; . "$1/scripts/not_run.sh"; need_reference "$2" "$3"'
    command = ["bash", "-c", check, "reference_sweep", ROOT, reference, sys.executable]
    return subprocess.run(command).returncode == 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--reference", type=Path, default=ROOT / "external/m68000-python")
    parser.add_argument("--write", action="store_true")
    parser.add_argument("--lines", nargs=2, metavar=("BLOCK", "SETTING"))
    args = parser.parse_args()
    source = args.reference / "src"
    if not (source / "m68000_python").is_dir():
        print(f"NOT RUN: no m68000-python in {args.reference} (scripts/fetch_m68000python.sh)",
              file=sys.stderr)  # fmt: skip
        return 2
    if not at_the_pin(args.reference):
        return 2
    sys.path.insert(0, str(source))
    import m68000_python as kit

    if args.lines:
        sys.stdout.write(cell(kit, int(args.lines[0], 16), int(args.lines[1])))
        return 0
    rows = ["# CRC-32 of what m68000-python does; scripts/reference_sweep.py writes this file.\n",
            "block\t" + "\t".join(str(setting) for setting in range(SETTINGS)) + "\n"]  # fmt: skip
    for block in range(256):
        sums = (crc32(cell(kit, block, setting).encode()) for setting in range(SETTINGS))
        rows.append(f"{block:02x}\t" + "\t".join(f"{value:08x}" for value in sums) + "\n")
    text = "".join(rows)
    if args.write:
        DATA.write_text(text, encoding="utf-8")
        print(f"wrote {DATA.relative_to(ROOT)}: {256 * SETTINGS} sums")
        return 0
    if DATA.read_text(encoding="utf-8") != text:
        print("tests/data/sweep.tsv is not what this reference does", file=sys.stderr)
        return 1
    print(f"tests/data/sweep.tsv is what the reference does ({256 * SETTINGS} sums)")
    return 0


if __name__ == "__main__":
    sys.exit(main())

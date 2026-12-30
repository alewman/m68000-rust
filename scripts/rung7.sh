#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Rung 7: `ipl_sample_clock` for every opcode (STOP aside), with register lists
# of 0 and 5 entries: the core `m68k-ipl` and the reference's set-up from
# m68000-python's tests/test_ipl_sample.py (test_every_opcode_follows_the_charts)
# print opcode, list length, step clocks and the sample clock (or -); the two
# outputs are diffed.
# Usage: scripts/rung7.sh [m68000-python checkout] [python]
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
. "$ROOT/scripts/not_run.sh"
REFERENCE=${1:-"$ROOT/external/m68000-python"}
PYTHON=${2:-"$REFERENCE/.venv/bin/python"}
need_reference "$REFERENCE" "$PYTHON"
cargo build --release -q --manifest-path "$ROOT/Cargo.toml"
ours=$(mktemp)
theirs=$(mktemp)
trap 'rm -f "$ours" "$theirs"' EXIT
"$ROOT/target/release/m68k-ipl" > "$ours"
PYTHONPATH="$REFERENCE/src" "$PYTHON" - <<'EOF' > "$theirs"
from m68000_python import M68000CPU


def read(address, fc=0):
    if address < 0x400:
        return 0x2000 if address & 2 else 0
    return 0x4000


def write(address, value, fc=0):
    pass


for count in (0, 5):
    cpu = M68000CPU(read, read, write, write, function_codes=True)
    for opcode in range(0x10000):
        if opcode == 0x4E72:
            continue
        cpu.R[:] = [count] * 8 + [0x4000] * 8
        cpu.SR = 0x2700
        cpu._pc, cpu.ir, cpu.irc = 0x1004, opcode, 0x4000
        clocks = cpu.step()
        sample = cpu.ipl_sample_clock
        print(f"{opcode:04x} {count} {clocks} {'-' if sample is None else sample}")
EOF
# Two silent sides agree: 65,535 opcodes with two list lengths are 131,070 lines.
lines=$(wc -l < "$ours")
if [ "$lines" -ne 131070 ]; then
    echo "rung 7: m68k-ipl printed $lines lines, not 131070" >&2
    exit 1
fi
if cmp -s "$theirs" "$ours"; then
    echo "rung 7: ipl_sample_clock is the reference's for every opcode ($lines lines)"
else
    echo "rung 7: ipl_sample_clock differs from the reference's" >&2
    diff "$theirs" "$ours" | head -20 >&2 || true
    exit 1
fi

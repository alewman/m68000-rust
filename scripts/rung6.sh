#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Rung 6: SingleStepTests/680x0 as a detector. This core's classification of
# every disagreement must be the reference's, line for line: the reference's
# scripts/classify_680x0.py and m68k-680x0 both print the table, and the two
# are diffed.
# The corpus has no licence: run only, kept outside this repository (since
# 2026-12-23) in the directory SST_680X0 names (scripts/fetch_680x0.sh).
# Usage: scripts/rung6.sh [corpus 68000/v1 directory] [m68000-python checkout] [python]
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
. "$ROOT/scripts/not_run.sh"
CORPUS=${1:-${SST_680X0:+$SST_680X0/68000/v1}}
shopt -s nullglob
files=("${CORPUS:-/nonexistent}"/*.json.gz)
[ "${#files[@]}" -gt 0 ] ||
    not_run "no SingleStepTests/680x0 files (${CORPUS:-SST_680X0 is unset}). The set has no" \
        "licence, so it is kept outside this MIT repository: set SST_680X0 to its checkout" \
        "(for example under \$EMU_TOOLS_GPL; scripts/fetch_680x0.sh fetches it there)"
REFERENCE=${2:-"$ROOT/external/m68000-python"}
PYTHON=${3:-"$REFERENCE/.venv/bin/python"}
need_reference "$REFERENCE" "$PYTHON"
cargo build --release -q --manifest-path "$ROOT/Cargo.toml"
ours=$(mktemp)
theirs=$(mktemp)
trap 'rm -f "$ours" "$theirs"' EXIT
"$ROOT/target/release/m68k-680x0" "$CORPUS" 2>/dev/null > "$ours" || {
    cat "$ours"
    echo "rung 6: m68k-680x0 failed, or met a disagreement it has no cause for" >&2
    exit 1
}
# The reference reads the corpus from its own tests/ directory.
# A link only: the corpus itself stays outside this working tree.
link="$REFERENCE/tests/68000_test_vectors/680x0/68000/v1"
want=$(cd "$CORPUS" && pwd)
mkdir -p "$(dirname "$link")"
if [ -L "$link" ] && [ "$(readlink "$link")" != "$want" ]; then
    echo "rung 6: $link points at $(readlink "$link"), not $want: move it aside" >&2
    exit 1
fi
[ -e "$link" ] || ln -s "$want" "$link"
PYTHONPATH="$REFERENCE/src" "$PYTHON" "$REFERENCE/scripts/classify_680x0.py" 2>/dev/null > "$theirs" || {
    echo "rung 6: the reference's scripts/classify_680x0.py failed; run it by hand to see why" >&2
    exit 1
}
cat "$ours"
# Two silent sides agree, and so do two that both read half the set.
if ! grep -q ' of 1,000,060 cases agree' "$ours"; then
    grep -q ' cases agree' "$ours" && not_run "$CORPUS does not hold the set's 1,000,060 cases"
    echo "rung 6: m68k-680x0 printed no total" >&2
    exit 1
fi
if diff "$theirs" "$ours"; then
    echo "rung 6: the classification is the reference's, line for line"
else
    echo "rung 6: the classification differs from the reference's" >&2
    exit 1
fi

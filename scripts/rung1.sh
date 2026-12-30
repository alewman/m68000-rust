#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Rung 1: the example manifests diff clean against the reference.
# Usage: scripts/rung1.sh [m68000-python checkout] [python]
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
. "$ROOT/scripts/not_run.sh"
REFERENCE=${1:-"$ROOT/external/m68000-python"}
PYTHON=${2:-"$REFERENCE/.venv/bin/python"}
need_reference "$REFERENCE" "$PYTHON"
shopt -s nullglob
manifests=("$REFERENCE"/examples/conformance/*.json)
[ "${#manifests[@]}" -ge 3 ] ||
    not_run "${#manifests[@]} of the 3 example manifests in $REFERENCE/examples/conformance"
cargo build --release -q --manifest-path "$ROOT/Cargo.toml"
status=0
for manifest in "${manifests[@]}"; do
    "$ROOT/target/release/m68k-trace" "$manifest" 2>/dev/null \
        | PYTHONPATH="$REFERENCE/src" "$PYTHON" -m m68000_python.conformance diff "$manifest" - \
        || status=1
done
echo "${#manifests[@]} example manifests diffed"
exit $status

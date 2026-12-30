# SPDX-License-Identifier: MIT
# Sourced by the rung scripts. A rung whose input is missing says "NOT RUN" with the reason and
# exits 2; exit 1 is a rung that ran and failed; exit 0 is one that ran and passed.
not_run() {
    echo "$(basename "$0" .sh): NOT RUN: $*" >&2
    exit 2
}
# need_reference <m68000-python checkout> <python>: the checkout is at the pin of
# scripts/fetch_m68000python.sh (or at M68000_PYTHON_COMMIT, as there, and then it says so),
# nothing the rungs read from it is changed, and the Python runs it.
need_reference() {
    [ -d "$1/src/m68000_python" ] ||
        not_run "no m68000-python in $1 (scripts/fetch_m68000python.sh, or name a checkout)"
    local pin at changed
    pin=$(sed -n 's/^COMMIT=.*:-\([0-9a-f]\{40\}\)}$/\1/p' "$ROOT/scripts/fetch_m68000python.sh")
    at=$(git -C "$1" rev-parse HEAD) || not_run "$1 is not a git checkout, so its commit is unknown"
    [ "$at" = "${M68000_PYTHON_COMMIT:-$pin}" ] ||
        not_run "$1 is at $at, not at the pin ${M68000_PYTHON_COMMIT:-$pin}"
    [ "$at" = "$pin" ] || echo "$(basename "$0" .sh): the reference is $at, NOT the pin $pin" >&2
    changed=$(git -C "$1" status --porcelain -- src examples scripts)
    [ -z "$changed" ] || not_run "$1 is not the commit's:"$'\n'"$changed"
    PYTHONPATH="$1/src" "$2" -c 'import m68000_python' 2>/dev/null ||
        not_run "$2 does not run m68000-python (name a Python 3 as the last argument)"
}

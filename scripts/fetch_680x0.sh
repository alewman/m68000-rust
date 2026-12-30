#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Fetch the 68000 part of SingleStepTests/680x0 (Tom Harte's corpus) at the
# revision m68000-python classifies. It has no license file: run only, never
# committed, and (since 2026-12-23; m68000-rust-fast since 2026-12-03) never
# kept inside this MIT repository's working tree. Fetch it outside, into the directory
# SST_680X0 names (new or empty; about 390 MB); rung6.sh reads it there.
# Usage: SST_680X0=<dir outside this repository> scripts/fetch_680x0.sh
#        scripts/fetch_680x0.sh <dir outside this repository>
set -euo pipefail
REVISION=e0d5ece9670205cc84a0101081837deb446f86a3
ROOT=$(cd "$(dirname "$0")/.." && pwd)
DEST=${1:-${SST_680X0:-}}
if [ -z "$DEST" ]; then
    echo "fetch_680x0: name a destination outside this repository (argument or SST_680X0;" \
        "new or empty, about 390 MB): the corpus has no licence and is not kept here" >&2
    exit 3
fi
DEST=$(realpath -m "$DEST")
case "$DEST/" in
    "$ROOT"/*)
        echo "fetch_680x0: $DEST is inside this MIT repository; choose a directory outside" >&2
        exit 3
        ;;
esac
mkdir -p "$DEST"
if [ -e "$DEST/.revision" ] && [ "$(cat "$DEST/.revision")" = "$REVISION" ]; then
    echo "SingleStepTests/680x0 already at $REVISION in $DEST"
    exit 0
fi
if [ -n "$(ls -A "$DEST")" ]; then
    echo "fetch_680x0: $DEST is not empty; move it aside first" >&2
    exit 1
fi
git -C "$DEST" init -q
git -C "$DEST" sparse-checkout set --no-cone /68000/v1/
git -C "$DEST" fetch -q --depth 1 --filter=blob:none https://github.com/SingleStepTests/680x0.git "$REVISION"
git -C "$DEST" checkout -q --detach FETCH_HEAD
actual=$(git -C "$DEST" rev-parse HEAD)
[ "$actual" = "$REVISION" ] || { echo "revision mismatch: $actual" >&2; exit 1; }
echo "$REVISION" > "$DEST/.revision"
echo "Fetched SingleStepTests/680x0 (68000/v1) at $REVISION into $DEST"

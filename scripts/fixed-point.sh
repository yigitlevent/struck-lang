#!/usr/bin/env bash
# The compiler's fixed point (04 §11.01.01): a first compiler builds stage 1
# from compiler/, stage 1 builds stage 2, stage 2 builds stage 3, and stages
# 2 and 3 must be the same bytes.
#
#   scripts/fixed-point.sh [FIRST]
#
# FIRST is the compiler that builds stage 1: the released `struck` the
# repository pins, or by default the Rust compiler of this tree
# (target/release/struck, built first). The stages go to target/fixed/.
set -euo pipefail
cd "$(dirname "$0")/.."

first="${1:-}"
if [ -z "$first" ]; then
  cargo build --release --locked --bin struck
  first=target/release/struck
fi

out=target/fixed
mkdir -p "$out"
previous="$first"
for stage in 1 2 3; do
  start=$(date +%s)
  "$previous" build --mode release --root compiler --out "$out/stage$stage" > "$out/stage$stage.txt" 2>&1 || {
    tail -20 "$out/stage$stage.txt"
    echo "stage $stage didn't build: see $out/stage$stage.txt" >&2
    exit 1
  }
  echo "stage $stage built by $previous in $(( $(date +%s) - start )) s"
  previous="$out/stage$stage"
done

if cmp -s "$out/stage2" "$out/stage3"; then
  echo "fixed point: stages 2 and 3 are the same bytes"
else
  echo "no fixed point: stages 2 and 3 differ" >&2
  exit 1
fi

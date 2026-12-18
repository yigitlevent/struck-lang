#!/usr/bin/env bash
# The compiler's fixed point (04 §11.01.01): a first compiler builds stage 1
# from compiler/, stage 1 builds stage 2, stage 2 builds stage 3, and stages
# 2 and 3 must be the same bytes.
#
#   scripts/fixed-point.sh [FIRST]
#   scripts/fixed-point.sh --from-ll FILE
#
# FIRST is the compiler that builds stage 1: the released `struck` the
# repository pins, or by default the Rust compiler of this tree
# (target/release/struck, built first). With --from-ll, stage 1 is FILE,
# the LLVM text of compiler/ for this machine (`struck build --emit ll`),
# compiled with the runtime by this machine's `clang`: how a macOS or
# Windows machine starts. The stages go to target/fixed/.
set -euo pipefail
cd "$(dirname "$0")/.."

out=target/fixed
mkdir -p "$out"

exe=""
libraries=(-pthread -lm)
case "$(uname -s)" in
  MINGW* | MSYS* | CYGWIN*)
    exe=".exe"
    libraries=(-fuse-ld=lld -lws2_32 -lbcrypt -lsynchronization)
    ;;
esac

first_stage=1
if [ "${1:-}" = "--from-ll" ]; then
  ll="${2:?--from-ll needs the LLVM text}"
  start=$(date +%s)
  clang -O2 -w -DSTRUCK_STANDALONE "$ll" compiler/assets/runtime/struck_rt.c \
    -o "$out/stage1$exe" "${libraries[@]}"
  echo "stage 1 compiled from $ll in $(( $(date +%s) - start )) s"
  previous="$out/stage1$exe"
  first_stage=2
else
  first="${1:-}"
  if [ -z "$first" ]; then
    cargo build --release --locked --bin struck
    first=target/release/struck
  fi
  previous="$first"
fi

for stage in $(seq "$first_stage" 3); do
  start=$(date +%s)
  "$previous" build --mode release --root compiler --out "$out/stage$stage$exe" > "$out/stage$stage.txt" 2>&1 || {
    tail -20 "$out/stage$stage.txt"
    echo "stage $stage didn't build: see $out/stage$stage.txt" >&2
    exit 1
  }
  echo "stage $stage built by $previous in $(( $(date +%s) - start )) s"
  previous="$out/stage$stage$exe"
done

if cmp -s "$out/stage2$exe" "$out/stage3$exe"; then
  echo "fixed point: stages 2 and 3 are the same bytes"
else
  echo "no fixed point: stages 2 and 3 differ" >&2
  exit 1
fi

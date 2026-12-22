#!/usr/bin/env bash
# The compiler's fixed point (04 §11.01.01): a first compiler builds stage 1
# from compiler/, stage 1 builds stage 2, stage 2 builds stage 3, and stages
# 2 and 3 must be the same bytes.
#
#   scripts/fixed-point.sh [FIRST]
#   scripts/fixed-point.sh --from-ll FILE
#
# FIRST is the compiler that builds stage 1: $STRUCK, else the released
# `struck` that scripts/bootstrap.json pins (its Linux archive is downloaded
# into target/bootstrap/ and its SHA-256 checked; scripts/pin-release.sh
# writes the pin). With --from-ll, stage 1 is FILE,
# the LLVM text of compiler/ for this machine (`struck build --emit ll`),
# compiled with the runtime by this machine's `clang`: how a macOS or
# Windows machine starts. The stages go to target/fixed/.
set -euo pipefail
cd "$(dirname "$0")/.."

out=target/fixed
mkdir -p "$out"

exe=""
libraries=(-pthread -lm)
# compiler/struck.json names Linux x86-64; another machine builds for its own
# target (04 §12.01).
target=()
case "$(uname -s)" in
  Darwin)
    target=(--target aarch64-apple-darwin)
    ;;
  MINGW* | MSYS* | CYGWIN*)
    exe=".exe"
    target=(--target x86_64-pc-windows-msvc)
    # Clang's builtins hold the helpers of 128-bit arithmetic, which the
    # MSVC link leaves out (04 §12.04).
    libraries=(-fuse-ld=lld -lws2_32 -lbcrypt -lsynchronization "$(clang -rtlib=compiler-rt -print-libgcc-file-name)")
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
  first="${1:-${STRUCK:-}}"
  if [ -z "$first" ]; then
    first=$(scripts/fetch-pinned.sh)
  fi
  previous="$first"
fi

# Stage 1 is built from a copy whose packages state no compiler release line
# (their `struck` field, 05 §14.01.09): in a release that starts a new line
# they state it, and the first compiler, of the line before, refuses them
# (M0009). Stage 1 is of the new line, so stages 2 and 3 are built from the
# sources as they are.
root=compiler
if [ "$first_stage" = 1 ]; then
  copy="$out/first"
  rm -rf "$copy"
  mkdir -p "$copy"
  cp -R compiler packages "$copy/"
  for manifest in "$copy"/packages/*/struck.json; do
    sed '/^  "struck": /d' "$manifest" > "$manifest.new"
    mv "$manifest.new" "$manifest"
  done
  root="$copy/compiler"
fi

for stage in $(seq "$first_stage" 3); do
  start=$(date +%s)
  "$previous" build --mode release --root "$root" ${target[@]+"${target[@]}"} --out "$out/stage$stage$exe" > "$out/stage$stage.txt" 2>&1 || {
    tail -20 "$out/stage$stage.txt"
    echo "stage $stage didn't build: see $out/stage$stage.txt" >&2
    if [ "$stage" = 1 ] && [ -z "${1:-}${STRUCK:-}" ]; then
      echo "the pinned compiler ($(sed -n 's/.*"version": "\(.*\)",/\1/p' scripts/bootstrap.json)) couldn't build compiler/: pin a newer release with scripts/pin-release.sh" >&2
    fi
    exit 1
  }
  echo "stage $stage built by $previous in $(( $(date +%s) - start )) s"
  previous="$out/stage$stage$exe"
  root=compiler
done

if cmp -s "$out/stage2$exe" "$out/stage3$exe"; then
  echo "fixed point: stages 2 and 3 are the same bytes"
else
  echo "no fixed point: stages 2 and 3 differ" >&2
  exit 1
fi

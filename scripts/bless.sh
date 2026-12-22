#!/usr/bin/env bash
# Re-pins goldens after an intended change and lists the files that changed.
# A bless writes what the compiler prints; `--verify` runs the tests of the
# changed goldens again without bless.
#
#   scripts/bless.sh               # the lowering goldens (tests/fixtures/ir/source/*.ir)
#   scripts/bless.sh conformance   # the conformance pins (diagnostics, facts, effects, runs)
#   scripts/bless.sh all           # both
#   scripts/bless.sh all --verify  # and run the changed goldens' tests again
#
# Review every file it lists: a bless accepts whatever the compiler prints.
# The interpreter tests' run pins (compiler/tests/interp/runs.txt) bless
# apart: delete the changed program's line, then run its test file with
# STRUCK_BLESS=1. The compiler is $STRUCK, else target/fixed/stage2, else
# `struck` on PATH.
set -euo pipefail
cd "$(dirname "$0")/.."

# Takes the machine-wide heavy-run lock (scripts/heavy.sh) for the whole run.
[[ -n ${STRUCK_HEAVY_LOCKED:-} ]] || exec scripts/heavy.sh "$0" "$@"

struck=${STRUCK:-}
if [[ -z $struck ]]; then
  if [[ -x target/fixed/stage2 ]]; then struck=$PWD/target/fixed/stage2; else struck=struck; fi
fi

what=${1:-ir}
verify=
[[ ${2:-} == --verify || ${1:-} == --verify ]] && verify=1
[[ $what == --verify ]] && what=ir
case "$what" in
  ir | conformance | all) ;;
  *)
    echo "usage: scripts/bless.sh [ir|conformance|all] [--verify]" >&2
    exit 2
    ;;
esac

ir_tests=tests/lower_sweeps.sweep.tests.sr
conformance_tests=tests/conformance.sweep.tests.sr
run_tests=tests/interp/conformance_runs.sweep.tests.sr

dirs=()
[[ $what != conformance ]] && dirs+=(tests/fixtures/ir/source)
[[ $what != ir ]] && dirs+=(tests/fixtures/conformance)

sums() {
  find "${dirs[@]}" -type f -print0 | sort -z | xargs -0 sha256sum
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Runs the test files given, one after another: the conformance pins and the
# run pins each rewrite manifest.json from the text they read, so the run
# pins bless after the others, from the manifest they wrote. On a failure,
# prints why and stops.
run() {
  local file
  for file in "$@"; do
    if ! "$struck" test --native --root compiler "$file" >"$work/log" 2>&1; then
      echo "failed: $file" >&2
      grep -A4 '^FAIL' "$work/log" | cut -c1-400 >&2 || true
      grep -E 'error\[' "$work/log" | head -5 >&2 || true
      exit 1
    fi
  done
}

files=()
[[ $what != conformance ]] && files+=("$ir_tests")
[[ $what != ir ]] && files+=("$conformance_tests" "$run_tests")

sums >"$work/before"
echo "blessing ($what)..."
STRUCK_BLESS=1 run "${files[@]}"
sums >"$work/after"

changed=$(diff "$work/before" "$work/after" | awk '/^[<>]/ { print $3 }' | sort -u || true)
if [[ -z "$changed" ]]; then
  echo "no golden changed"
  exit 0
fi
echo "changed, review each:"
echo "$changed" | sed 's/^/  /'
[[ -n $verify ]] || exit 0

# Checks again only what the changed files pin.
again=()
grep -q "^tests/fixtures/ir/source/" <<<"$changed" && again+=("$ir_tests")
grep -q "^tests/fixtures/conformance/" <<<"$changed" && again+=("$conformance_tests" "$run_tests")
echo "checking without bless..."
run "${again[@]}"
echo "ok"

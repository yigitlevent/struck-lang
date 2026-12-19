#!/usr/bin/env bash
# The check between steps: every test of `compiler/` but the sweeps (the
# tests in a `*.sweep.tests.sr` file, which run every fixture, sample or
# case), then the conformance fixtures the change touches.
#
#   scripts/quick.sh                              # the tests without sweeps
#   scripts/quick.sh pipelines-valid-try,views-   # and these conformance fixtures
#
# The arguments are STRUCK_CONFORMANCE_ONLY's id prefixes. The full suite
# (`scripts/test-all.sh`) runs once, when the work is done. The compiler that
# builds the tests is $STRUCK, else target/fixed/stage2, else `struck` on
# PATH. Takes no lock: it is short.
set -euo pipefail
cd "$(dirname "$0")/.."

struck=${STRUCK:-}
if [[ -z $struck ]]; then
  if [[ -x target/fixed/stage2 ]]; then struck=$PWD/target/fixed/stage2; else struck=struck; fi
fi
only=${1:-}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

start=$SECONDS
failed=0
"$struck" test --native --root compiler --skip .sweep. >"$work/tests" 2>&1 || failed=1
grep -v '^$' "$work/tests" | grep -v '^warning' | tail -60
if [[ -n $only ]]; then
  STRUCK_CONFORMANCE_ONLY=$only "$struck" test --native --root compiler \
    tests/conformance.sweep.tests.sr >"$work/conformance" 2>&1 || failed=1
  grep -v '^$' "$work/conformance" | grep -v '^warning' | tail -30
fi
if ((failed)); then
  echo "FAILED in $((SECONDS - start))s"
  exit 1
fi
echo "ok in $((SECONDS - start))s"

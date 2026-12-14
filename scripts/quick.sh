#!/usr/bin/env bash
# The check between steps: the lib tests without the sweeps (the tests in a
# `sweep` module, which run every fixture, sample or case), and the
# conformance fixtures the change touches, both at once.
#
#   scripts/quick.sh                          # the lib tests alone
#   scripts/quick.sh pipelines-valid-try,views-   # and these conformance fixtures
#
# The arguments are STRUCK_CONFORMANCE_ONLY's id prefixes. The full suite
# (`scripts/test-all.sh`) runs once, when the work is
# done. Takes no lock: it is short.
set -euo pipefail
cd "$(dirname "$0")/.."

only=${1:-}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cargo test --quiet --no-run --lib --test conformance >"$work/build.log" 2>&1 || {
  grep -E "^error" -A8 "$work/build.log" | head -40 >&2
  exit 1
}

start=$SECONDS
pids=() logs=()
cargo test --quiet --lib -- --skip sweep:: >"$work/lib.log" 2>&1 &
pids+=($!) logs+=("$work/lib.log")
if [[ -n $only ]]; then
  STRUCK_CONFORMANCE_ONLY=$only cargo test --quiet --test conformance >"$work/conformance.log" 2>&1 &
  pids+=($!) logs+=("$work/conformance.log")
fi

failed=0
for n in "${!pids[@]}"; do
  if ! wait "${pids[$n]}"; then
    failed=1
    grep -E -A6 "panicked at" "${logs[$n]}" | grep -v RUST_BACKTRACE | cut -c1-400 || true
    grep -E "^test .* FAILED$|^error(\[|:)" "${logs[$n]}" | sort -u || true
  fi
done
grep -hE "^test result" "${logs[@]}" || true
if ((failed)); then
  echo "FAILED in $((SECONDS - start))s"
  exit 1
fi
echo "ok in $((SECONDS - start))s"

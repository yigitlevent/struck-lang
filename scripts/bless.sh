#!/usr/bin/env bash
# Re-pins goldens after an intended change and lists the files that changed.
# A bless writes what the compiler prints, and the conformance test checks
# every fixture twice while blessing, so the pins it writes are its output;
# `--verify` runs the tests of the changed goldens again without bless.
#
#   scripts/bless.sh               # the lowering goldens (tests/fixtures/ir/source/*.ir)
#   scripts/bless.sh conformance   # the conformance pins (diagnostics, facts, effects, runs)
#   scripts/bless.sh all           # both
#   scripts/bless.sh all --verify  # and run the changed goldens' tests again
#
# Review every file it lists: a bless accepts whatever the compiler prints.
set -euo pipefail
cd "$(dirname "$0")/.."

# Takes the machine-wide heavy-run lock (scripts/heavy.sh) for the whole run.
[[ -n ${STRUCK_HEAVY_LOCKED:-} ]] || exec scripts/heavy.sh "$0" "$@"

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

ir_test=accepts_source_programs_that_lower_to_their_ir_goldens
run_test=accepts_conformance_fixtures_that_pin_a_run

dirs=()
[[ $what != conformance ]] && dirs+=(tests/fixtures/ir/source)
[[ $what != ir ]] && dirs+=(tests/fixtures/conformance)

sums() {
  find "${dirs[@]}" -type f -print0 | sort -z | xargs -0 sha256sum
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Runs the lib tests named by $lib (none when empty) and, when $conformance
# is set, the conformance binary, both at once, each into its own log; the
# caller sets STRUCK_BLESS. On a failure, prints why (each panic and the
# lines after it, cut to 400 characters) and the failing tests, then stops.
run_tests() {
  local lib=("$@") pids=() logs=()
  if ((${#lib[@]})); then
    cargo test --quiet --lib -- "${lib[@]}" >"$work/lib.log" 2>&1 &
    pids+=($!) logs+=("$work/lib.log")
  fi
  if [[ -n $conformance ]]; then
    cargo test --quiet --test all conformance:: >"$work/conformance.log" 2>&1 &
    pids+=($!) logs+=("$work/conformance.log")
  fi
  local failed=0 n
  for n in "${!pids[@]}"; do
    if ! wait "${pids[$n]}"; then
      failed=1
      echo "failed:" >&2
      grep -E -A6 "panicked at" "${logs[$n]}" | grep -v RUST_BACKTRACE | cut -c1-400 >&2 || true
      grep -E "^test .* FAILED$" "${logs[$n]}" | sort -u >&2 || true
      grep -E "^error(\[|:)" "${logs[$n]}" | head -5 >&2 || true
    fi
  done
  ((failed == 0)) || exit 1
}

# One build first, so the two runs don't wait on each other's build.
cargo test --quiet --no-run --lib --test all >"$work/build.log" 2>&1 || {
  grep -E "^error" -A8 "$work/build.log" | head -40 >&2
  exit 1
}

conformance=
[[ $what != ir ]] && conformance=1

sums >"$work/before"
echo "blessing ($what)..."
# The conformance test and the run pins each rewrite manifest.json from the
# text they read, so blessed at once, the last to write drops the other's
# pins. The IR goldens bless beside the conformance pins; the run pins
# after them, from the manifest they wrote.
first=()
[[ $what != conformance ]] && first+=("$ir_test")
STRUCK_BLESS=1 run_tests "${first[@]}"
if [[ $what != ir ]]; then
  saved=$conformance
  conformance=
  STRUCK_BLESS=1 run_tests "$run_test"
  conformance=$saved
fi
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
lib=()
conformance=
grep -q "^tests/fixtures/ir/source/" <<<"$changed" && lib+=("$ir_test")
if grep -q "^tests/fixtures/conformance/" <<<"$changed"; then
  lib+=("$run_test")
  conformance=1
fi
echo "checking without bless..."
run_tests "${lib[@]}"
echo "ok"

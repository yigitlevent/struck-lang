#!/usr/bin/env bash
# Re-pins goldens after an intended change, lists the files that changed,
# then runs the same tests without bless to confirm they pass.
#
#   scripts/bless.sh               # the lowering goldens (tests/fixtures/ir/source/*.ir)
#   scripts/bless.sh conformance   # the conformance pins (diagnostics, facts, effects, runs)
#   scripts/bless.sh all           # both
#
# Review every file it lists: a bless accepts whatever the compiler prints.
set -euo pipefail
cd "$(dirname "$0")/.."

# Takes the machine-wide heavy-run lock (scripts/heavy.sh) for the whole run.
[[ -n ${STRUCK_HEAVY_LOCKED:-} ]] || exec scripts/heavy.sh "$0" "$@"

what=${1:-ir}
case "$what" in
  ir | conformance | all) ;;
  *)
    echo "usage: scripts/bless.sh [ir|conformance|all]" >&2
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

# Runs the tests of the chosen goldens; the caller sets STRUCK_BLESS.
run_tests() {
  if [[ $what != conformance ]]; then
    cargo test --quiet --lib "$ir_test" || return
  fi
  if [[ $what != ir ]]; then
    cargo test --quiet --test conformance || return
    cargo test --quiet --lib "$run_test" || return
  fi
}

before=$(mktemp)
after=$(mktemp)
log=$(mktemp)
trap 'rm -f "$before" "$after" "$log"' EXIT

# Runs the tests quietly; on a failure, prints why (each panic and the lines
# after it, cut to 400 characters) and the failing tests, then stops.
run_quietly() {
  if "$@" >"$log" 2>&1; then
    return 0
  fi
  echo "failed:" >&2
  grep -E -A6 "panicked at" "$log" | grep -v RUST_BACKTRACE | cut -c1-400 >&2 || true
  grep -E "^test .* FAILED$" "$log" | sort -u >&2 || true
  grep -E "^error(\[|:)" "$log" | head -5 >&2 || true
  exit 1
}

sums >"$before"
echo "blessing ($what)..."
STRUCK_BLESS=1 run_quietly run_tests
sums >"$after"

changed=$(diff "$before" "$after" | awk '/^[<>]/ { print $3 }' | sort -u || true)
if [[ -z "$changed" ]]; then
  echo "no golden changed"
else
  echo "changed, review each:"
  echo "$changed" | sed 's/^/  /'
fi

echo "checking without bless..."
run_quietly run_tests
echo "ok"

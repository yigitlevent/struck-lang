#!/usr/bin/env bash
# Runs the SAI fuzzer (`acceptsMutatedSourcesInEverySaiRequestWithoutAPanic`)
# and the body-edit fuzzer (`acceptsBodyEditsCheckedThroughASessionLikeAFreshCheck`,
# 04 §11.01.03 "Incremental checking") side by side for a time, a shard a
# core each, each shard with its own seed.
#
#   scripts/fuzz.sh            # 60 s
#   scripts/fuzz.sh 600        # the long run: ten minutes
#   SEED=101 scripts/fuzz.sh   # other seeds (shard n uses SEED + 2n)
#
# Seeds step by 2: the fuzzer makes every seed odd, so 8 and 9 would be the
# same. A failure names its seed and case; after a stack overflow, the input
# is in $TMPDIR/struck-fuzz-case-<seed>-<case>.txt. The compiler that builds
# the test is $STRUCK, else target/fixed/stage2, else `struck` on PATH.
set -euo pipefail
cd "$(dirname "$0")/.."

# Takes the machine-wide heavy-run lock (scripts/heavy.sh) for the whole run.
[[ -n ${STRUCK_HEAVY_LOCKED:-} ]] || exec scripts/heavy.sh "$0" "$@"

struck=${STRUCK:-}
if [[ -z $struck ]]; then
  if [[ -x target/fixed/stage2 ]]; then struck=$PWD/target/fixed/stage2; else struck=struck; fi
fi
seconds=${1:-60}
seed=${SEED:-1}

start=$SECONDS
echo "fuzzing for ${seconds}s, ${STRUCK_TEST_THREADS:-every core} shards from seed $seed"
STRUCK_FUZZ_SECONDS=$seconds STRUCK_FUZZ_SEED=$seed STRUCK_SWEEP_THREADS=${STRUCK_TEST_THREADS:-} \
  "$struck" test --native --root compiler tests/sai/fuzz_sweeps.sweep.tests.sr >"${TMPDIR:-/tmp}/struck-fuzz.txt" 2>&1 || {
  grep -v '^warning\|^$' "${TMPDIR:-/tmp}/struck-fuzz.txt" | grep -v '^\s' | tail -20
  grep -A3 '^FAIL' "${TMPDIR:-/tmp}/struck-fuzz.txt" | cut -c1-400 | head -20
  echo "FAILED in $((SECONDS - start))s"
  exit 1
}
cases=$(grep -v 'edit fuzz:' "${TMPDIR:-/tmp}/struck-fuzz.txt" | sed -n 's/.*fuzz: \([0-9]*\) cases.*/\1/p' | tail -1)
edits=$(sed -n 's/.*edit fuzz: \([0-9]*\) cases.*/\1/p' "${TMPDIR:-/tmp}/struck-fuzz.txt" | tail -1)
echo "ok: ${cases:-?} cases, ${edits:-?} edit cases, $((SECONDS - start))s"

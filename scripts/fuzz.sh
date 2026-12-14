#!/usr/bin/env bash
# Runs the SAI fuzzer (`accepts_mutated_sources_in_every_sai_request`) in parallel shards, one per core.
#
#   scripts/fuzz.sh            # 5000 cases over every core (about 2 minutes)
#   scripts/fuzz.sh 20000      # the long run
#   SHARDS=8 scripts/fuzz.sh   # fewer shards
#   SEED=101 scripts/fuzz.sh   # other seeds (shard n uses SEED + 2n)
#
# Each shard has its own seed, so together they cover different cases. Seeds
# step by 2: the fuzzer makes every seed odd, so 8 and 9 would be the same.
# A failing shard's output is printed; after a stack overflow its input is
# in $TMPDIR/struck-fuzz-last-case-<seed>.txt.
set -euo pipefail
cd "$(dirname "$0")/.."

# Takes the machine-wide heavy-run lock (scripts/heavy.sh) for the whole run.
[[ -n ${STRUCK_HEAVY_LOCKED:-} ]] || exec scripts/heavy.sh "$0" "$@"

total=${1:-5000}
shards=${SHARDS:-$(nproc)}
seed=${SEED:-1}
per=$(( (total + shards - 1) / shards ))

echo "building the release test binary..."
bin=$(cargo test --release --lib --no-run --message-format=json 2>/dev/null \
  | grep -o '"executable":"[^"]*struck_lang-[^"]*"' | tail -1 | cut -d'"' -f4)
if [[ -z "$bin" ]]; then
  echo "build failed; run: cargo test --release --lib --no-run" >&2
  exit 1
fi

logs=$(mktemp -d)
trap 'rm -rf "$logs"' EXIT
echo "fuzzing $((per * shards)) cases: $shards shards × $per (seeds $seed, $((seed + 2)), … $((seed + 2 * (shards - 1))))"
start=$SECONDS
pids=()
for ((n = 0; n < shards; n++)); do
  STRUCK_FUZZ_CASES=$per STRUCK_FUZZ_SEED=$((seed + 2 * n)) \
    "$bin" --test-threads=1 accepts_mutated_sources_in_every_sai_request >"$logs/$n.log" 2>&1 &
  pids+=($!)
done

failed=0
for ((n = 0; n < shards; n++)); do
  if ! wait "${pids[$n]}"; then
    failed=$((failed + 1))
    echo "--- shard $n (STRUCK_FUZZ_SEED=$((seed + 2 * n))) failed:"
    grep -E "panicked|case [0-9]+|overflow|SIGSEGV|SIGABRT" "$logs/$n.log" | head -20 || tail -20 "$logs/$n.log"
  fi
done

if ((failed)); then
  echo "FAILED: $failed of $shards shards, in $((SECONDS - start))s"
  exit 1
fi
echo "ok: $((per * shards)) cases, $shards shards, $((SECONDS - start))s"

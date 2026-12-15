#!/usr/bin/env bash
# Runs the SAI fuzzer (`accepts_mutated_sources_in_every_sai_request`) in
# parallel release processes, one per core, each with one worker: processes
# side by side run faster than as many threads in one.
#
#   scripts/fuzz.sh            # 60 s over every core
#   scripts/fuzz.sh 600        # the long run: ten minutes
#   SHARDS=8 scripts/fuzz.sh   # fewer processes
#   SEED=101 scripts/fuzz.sh   # other seeds (process n uses SEED + 2n)
#
# Each process has its own seed, so together they cover different cases.
# Seeds step by 2: the fuzzer makes every seed odd, so 8 and 9 would be the
# same. A failing process's output is printed; after a stack overflow, the
# input is in $TMPDIR/struck-fuzz-case-<seed>-<case>.txt.
set -euo pipefail
cd "$(dirname "$0")/.."

# Takes the machine-wide heavy-run lock (scripts/heavy.sh) for the whole run.
[[ -n ${STRUCK_HEAVY_LOCKED:-} ]] || exec scripts/heavy.sh "$0" "$@"

seconds=${1:-60}
shards=${SHARDS:-$(nproc)}
seed=${SEED:-1}

echo "building the release test binary..."
bin=$(cargo test --release --lib --no-run --message-format=json 2>/dev/null \
  | grep -o '"executable":"[^"]*struck_lang-[^"]*"' | tail -1 | cut -d'"' -f4)
if [[ -z "$bin" ]]; then
  echo "build failed; run: cargo test --release --lib --no-run" >&2
  exit 1
fi

logs=$(mktemp -d)
trap 'rm -rf "$logs"' EXIT
echo "fuzzing for ${seconds}s: $shards processes (seeds $seed, $((seed + 2)), … $((seed + 2 * (shards - 1))))"
start=$SECONDS
pids=()
for ((n = 0; n < shards; n++)); do
  STRUCK_FUZZ_SECONDS=$seconds STRUCK_FUZZ_SEED=$((seed + 2 * n)) \
    "$bin" --test-threads=1 --nocapture accepts_mutated_sources_in_every_sai_request >"$logs/$n.log" 2>&1 &
  pids+=($!)
done

failed=0
for ((n = 0; n < shards; n++)); do
  if ! wait "${pids[$n]}"; then
    failed=$((failed + 1))
    echo "--- process $n (STRUCK_FUZZ_SEED=$((seed + 2 * n))) failed:"
    grep -E "case\(s\) failed|^case [0-9]+|overflow|SIGSEGV|SIGABRT" "$logs/$n.log" | head -20 || tail -20 "$logs/$n.log"
  fi
done

if ((failed)); then
  echo "FAILED: $failed of $shards processes, in $((SECONDS - start))s"
  exit 1
fi
cases=$(cat "$logs"/*.log | sed -n 's/.*fuzz: \([0-9]*\) cases.*/\1/p' | awk '{ total += $1 } END { print total + 0 }')
echo "ok: $cases cases, $shards processes, $((SECONDS - start))s"

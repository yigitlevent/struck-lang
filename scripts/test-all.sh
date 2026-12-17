#!/usr/bin/env bash
# The full suite, as `cargo test --all-targets` runs it, and, with
# `--slow`, the check that keeps it fast: no test may take more than 20 s on
# its own: a sweep alone already uses every core, so its time alone is its
# work spread over them.
#
#   scripts/heavy.sh timeout 300 scripts/test-all.sh
#   scripts/test-all.sh --slow             # and the check
#   LIMIT=5 scripts/test-all.sh --slow     # another limit, in seconds
#
# Every test binary runs at once, with libtest's per-test times. With
# `--slow`, a test over the limit there ran beside every other, so it runs
# again alone; one still over the limit fails the run, named with its time.
# Fix it (a sweep goes through `test_support::for_each_fixture`) or report it
# as a bug. The check guards the suite's speed, not the compiler, so it runs
# on its own, not before every commit. `--slow` also times each stage of
# `compiler/` against this compiler's, on release builds (the `within_time`
# tests).
set -euo pipefail
cd "$(dirname "$0")/.."

limit=${LIMIT:-20}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cargo test --all-targets --no-run --message-format=json 2>"$work/build.err" \
  | jq -r 'select(.executable != null and .profile.test) | .executable' >"$work/binaries" || {
  grep -E "^error" -A8 "$work/build.err" | head -40 >&2
  exit 1
}

start=$SECONDS
failed=0
: >"$work/slow"
# Every binary at once: the end of the lib run, where a few long tests are
# left, would leave cores idle.
pids=() names=()
while read -r bin; do
  name=$(basename "$bin" | sed 's/-[0-9a-f]*$//')
  # libtest gives per-test times only as an unstable option; RUSTC_BOOTSTRAP
  # lets a stable test binary take it.
  RUSTC_BOOTSTRAP=1 "$bin" -Z unstable-options --format json --report-time \
    >"$work/$name.json" 2>"$work/$name.err" &
  pids+=($!) names+=("$name:$bin")
done <"$work/binaries"
# A progress line every 30 s while they run: tests finished of all, failures,
# and each test running for more than 5 minutes (`scripts/full.sh --status`
# prints the last line).
progress() {
  local started=$SECONDS
  : >"$work/seen"
  while sleep 30; do
    cat "$work"/*.json 2>/dev/null | jq -rs --argjson now $((SECONDS - started)) '
      (map(select(.type == "suite" and .event == "started") | .test_count) | add // 0) as $total
      | (map(select(.type == "test" and .event != "started")) ) as $ended
      | ($ended | map(.name)) as $names
      | "progress \($ended | length)/\($total) tests, \($ended | map(select(.event == "failed")) | length) failed, \($now / 60 | floor) min",
        (map(select(.type == "test" and .event == "started") | .name) - $names | .[] | "running \(.)")' \
      >"$work/now" 2>/dev/null || continue
    head -1 "$work/now"
    # Each running test's first sighting; one seen over 5 minutes ago is named.
    while read -r _ name; do
      grep -qxF "$name" <(cut -f2 "$work/seen") || printf '%s\t%s\n' "$SECONDS" "$name" >>"$work/seen"
    done < <(grep '^running ' "$work/now")
    while IFS=$'\t' read -r since name; do
      if grep -qxF "running $name" "$work/now" && ((SECONDS - since > 300)); then
        echo "  still running after $(((SECONDS - since) / 60)) min: $name"
      fi
    done <"$work/seen"
  done
}
progress &
progress_pid=$!
for n in "${!pids[@]}"; do
  wait "${pids[$n]}" || failed=1
done
kill "$progress_pid" 2>/dev/null || true
wait "$progress_pid" 2>/dev/null || true
for entry in "${names[@]}"; do
  name=${entry%%:*} bin=${entry#*:}
  jq -r 'select(.type == "test" and .event == "failed") | "FAILED \(.name)\n\(.stdout // "")"' \
    "$work/$name.json" 2>/dev/null | cut -c1-400 || true
  jq -r 'select(.type == "suite" and .event != "started")
    | "\(.event): \(.passed) passed, \(.failed) failed, \(.ignored) ignored, \(.exec_time | floor) s"' \
    "$work/$name.json" 2>/dev/null | sed "s/^/$name: /" || true
  jq -r 'select(.type == "test" and .event == "ok") | [.exec_time, .name] | @tsv' \
    "$work/$name.json" 2>/dev/null | sort -rn | head -5 \
    | awk -F'\t' -v bin="$name" '$1 > 1 { printf "  %s %5.1f s  %s\n", bin, $1, $2 }' || true
  jq -r --argjson limit "$limit" \
    'select(.type == "test" and .event == "ok" and (.exec_time // 0) > $limit) | .name' \
    "$work/$name.json" 2>/dev/null | sed "s|^|$bin |" >>"$work/slow" || true
done
echo "suite: $((SECONDS - start)) s"
if ((failed)); then
  echo "FAILED" >&2
  exit 1
fi

if [[ ${1:-} != --slow ]]; then
  echo "ok"
  exit 0
fi

# Each test over the limit beside the others, alone.
over=0
while read -r bin test; do
  [[ -n $bin ]] || continue
  RUSTC_BOOTSTRAP=1 "$bin" -Z unstable-options --format json --report-time --exact "$test" \
    >"$work/alone.json" 2>/dev/null || true
  seconds=$(jq -r 'select(.type == "test" and .event != "started") | .exec_time // 0' "$work/alone.json")
  if jq -e --argjson limit "$limit" 'select(.type == "test" and .event != "started") | (.exec_time // 0) > $limit' \
    "$work/alone.json" >/dev/null; then
    printf 'over %s s alone: %s (%.1f s)\n' "$limit" "$test" "$seconds"
    over=1
  fi
done <"$work/slow"
if ((over)); then
  echo "FAILED: tests over ${limit} s" >&2
  exit 1
fi
echo "ok: no test over ${limit} s alone"

cargo build -q --release --bin struck
if ! cargo test -q --release --lib within_time -- --ignored; then
  echo "FAILED: a stage of compiler/ over 1.5 times this compiler's time" >&2
  exit 1
fi
echo "ok: every stage of compiler/ within 1.5 times this compiler's time"

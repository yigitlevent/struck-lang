#!/usr/bin/env bash
# The full suite: every test of `compiler/`, run natively by `struck test`
# (05 §14.01.03), and, with `--slow`, the check that keeps it fast: no test
# but a sweep (a `*.sweep.tests.sr` file's) may take more than 20 s on its
# own.
#
#   scripts/heavy.sh timeout 1800 scripts/test-all.sh
#   scripts/test-all.sh --slow             # and the check
#   LIMIT=5 scripts/test-all.sh --slow     # another limit, in seconds
#
# The compiler that builds the tests is $STRUCK, else target/fixed/stage2
# (scripts/fixed-point.sh), else `struck` on PATH. The tests run on
# STRUCK_TEST_THREADS threads (scripts/heavy.sh sets it), each in a child
# process; a sweep runs its cases on STRUCK_SWEEP_THREADS threads (4 here,
# so sweeps side by side don't each take every core). A progress line every
# 30 s gives the tests finished and each test running for more than 5
# minutes (`scripts/full.sh --status` prints the
# last line). With `--slow`, a test over the limit ran beside every other,
# so its file runs again alone; a test still over the limit fails the run,
# named with its time. Fix it (split the sweep) or report it as a bug.
set -euo pipefail
cd "$(dirname "$0")/.."

struck=${STRUCK:-}
if [[ -z $struck ]]; then
  if [[ -x target/fixed/stage2 ]]; then struck=$PWD/target/fixed/stage2; else struck=struck; fi
fi
limit=${LIMIT:-20}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

start=$SECONDS
export STRUCK_SWEEP_THREADS=${STRUCK_SWEEP_THREADS:-4}
STRUCK_TEST_TRACE=1 "$struck" test --native --root compiler >"$work/report" 2>"$work/trace" &
pid=$!

# Each running test's first sighting; one seen over 5 minutes ago is named.
progress() {
  : >"$work/seen"
  while sleep 30; do
    echo "progress $(grep -a -c '^ran ' "$work/trace" || true) tests, $(((SECONDS - start) / 60)) min"
    grep -a '^running ' "$work/trace" | cut -d' ' -f2- | sort >"$work/started" || true
    grep -a '^ran ' "$work/trace" | sed 's/^ran //; s/ in [0-9]* ms$//' | sort >"$work/ended" || true
    comm -23 "$work/started" "$work/ended" >"$work/running" || true
    while read -r name; do
      grep -qF "	$name" "$work/seen" || printf '%s\t%s\n' "$SECONDS" "$name" >>"$work/seen"
    done <"$work/running"
    while IFS=$'\t' read -r since name; do
      if grep -qxF "$name" "$work/running" && ((SECONDS - since > 300)); then
        echo "  still running after $(((SECONDS - since) / 60)) min: $name"
      fi
    done <"$work/seen"
  done
}
progress &
progress_pid=$!
failed=0
wait "$pid" || failed=1
kill "$progress_pid" 2>/dev/null || true
wait "$progress_pid" 2>/dev/null || true

# The failures and the counts, then the five slowest tests.
# `-a`: a test's output may hold bytes that aren't text. `head` closes the
# pipe early, which `pipefail` would otherwise count as a failure.
grep -a -v '^$' "$work/report" | cut -c1-400 | tail -200 || true
{ sed -n 's/^ran \(.*\) in \([0-9]*\) ms$/\2\t\1/p' "$work/trace" | sort -rn | head -5 \
  | awk -F'\t' '$1 > 1000 { printf "  %5.1f s  %s\n", $1 / 1000, $2 }'; } || true
echo "suite: $((SECONDS - start)) s"
if ((failed)); then
  echo "FAILED" >&2
  exit 1
fi

if [[ ${1:-} != --slow ]]; then
  echo "ok"
  exit 0
fi

# Each file with a test over the limit runs again alone.
sed -n 's/^ran \(.*\) in \([0-9]*\) ms$/\2\t\1/p' "$work/trace" \
  | awk -F'\t' -v limit="$limit" '$1 > limit * 1000 && $2 !~ /\.sweep\./ { print $2 }' >"$work/slow"
slow=0
for file in $(sed 's/.* \(tests\/[^:]*\):.*/\1/' "$work/slow" | sort -u); do
  STRUCK_TEST_TRACE=1 "$struck" test --native --root compiler "$file" >/dev/null 2>"$work/alone" || true
  while read -r name; do
    ms=$(sed -n "s/^ran $(printf '%s' "$name" | sed 's/[][\.*^$/]/\\&/g') in \([0-9]*\) ms$/\1/p" "$work/alone")
    if [[ -n $ms ]] && ((ms > limit * 1000)); then
      echo "slow: $name took $((ms / 1000)) s alone (limit $limit s)"
      slow=1
    fi
  done < <(grep -F " $file:" "$work/slow")
done
if ((slow)); then
  echo "FAILED: tests over ${limit} s" >&2
  exit 1
fi
echo "ok"

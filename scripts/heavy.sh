#!/usr/bin/env bash
# Runs a command that uses every core (the full suite, conformance, a bless,
# the fuzzer) under one machine-wide lock, so runs from different sessions
# or agents take turns instead of slowing each other down. A run takes a
# few minutes at most, so a second one waits about that long.
#
#   scripts/heavy.sh scripts/test-all.sh
#   scripts/heavy.sh timeout 300 struck test --native --root compiler tests/docs.tests.sr
#   scripts/heavy.sh --status      # who holds the lock, if anyone
#
# The run gets every core but 4 (`STRUCK_CORES=<n>` for another count), at a
# lower priority, so the desktop stays usable: `available_parallelism`, and
# so every sweep and test thread pool, sees only those cores, and
# `struck test` runs that many tests at once (STRUCK_TEST_THREADS).
#
# A second run waits, printing who holds the lock, then starts. Put a
# `timeout` after heavy.sh, not before it, so the wait doesn't count.
# bless.sh and fuzz.sh take the lock themselves; inside a locked run, a
# nested heavy.sh runs its command at once.
set -euo pipefail

lock=${XDG_RUNTIME_DIR:-/tmp}/struck-heavy.lock
holder=$lock.holder

if [[ ${1:-} == --status ]]; then
  if flock -n "$lock" true 2>/dev/null; then
    echo "free"
  else
    echo "held by: $(cat "$holder" 2>/dev/null || echo unknown)"
  fi
  exit 0
fi

if [[ $# -eq 0 ]]; then
  echo "usage: scripts/heavy.sh <command…> | --status" >&2
  exit 2
fi

if [[ -n ${STRUCK_HEAVY_LOCKED:-} ]]; then
  exec "$@"
fi

exec 9>>"$lock"
if ! flock -n 9; then
  echo "waiting for the heavy-run lock, held by: $(cat "$holder" 2>/dev/null || echo unknown)" >&2
  start=$SECONDS
  flock 9
  echo "got the lock after $((SECONDS - start))s" >&2
fi
echo "$(date +%H:%M:%S) pid $$ in $PWD: $*" >"$holder"
export STRUCK_HEAVY_LOCKED=1
all=$(nproc)
cores=${STRUCK_CORES:-$((all > 4 ? all - 4 : all))}
# A Struck program counts the machine's cores, not taskset's: the test
# threads and each sweep's are given.
export STRUCK_TEST_THREADS=$cores
if command -v taskset >/dev/null && ((cores < all)); then
  set -- taskset -c "0-$((cores - 1))" "$@"
fi
nice -n 10 "$@"

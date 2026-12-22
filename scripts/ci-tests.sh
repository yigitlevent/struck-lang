#!/usr/bin/env bash
# One CI job's part of the tests of `compiler/`, run natively.
#
#   scripts/ci-tests.sh 2/9            # job 2 of 9
#   scripts/ci-tests.sh --print 2/9    # the command it runs
#
# The files of `alone` take most of the suite's time, so each has a job of its
# own: the first jobs. The jobs after them share every other test file with
# `struck test --shard` (05 §14.01.03), which leaves the files of `alone` out
# by the same list: a file is in exactly one job, a new one in the shared
# ones. The compiler is $STRUCK, else target/fixed/stage2.
set -euo pipefail
cd "$(dirname "$0")/.."

alone=(
  tests/conformance.sweep.tests.sr
  tests/docs/examples.tests.sr
  tests/interp/conformance_runs.sweep.tests.sr
  tests/lower_sweeps.sweep.tests.sr
  tests/native/targets_sweeps.sweep.tests.sr
  tests/native/try_operator_sweeps.sweep.tests.sr
)

print=
if [[ ${1:-} == --print ]]; then print=1; shift; fi
if [[ ! ${1:-} =~ ^([1-9][0-9]*)/([1-9][0-9]*)$ ]]; then
  echo "usage: scripts/ci-tests.sh [--print] <job>/<jobs>" >&2
  exit 2
fi
job=${BASH_REMATCH[1]}
jobs=${BASH_REMATCH[2]}
shared=$((jobs - ${#alone[@]}))
if ((job > jobs || shared < 1)); then
  echo "scripts/ci-tests.sh: no job $job of $jobs; ${#alone[@]} files have a job of their own" >&2
  exit 2
fi

command=("${STRUCK:-target/fixed/stage2}" test --native --root compiler)
for file in "${alone[@]}"; do
  # A renamed file would run in no job of its own and pass with no test.
  if [[ ! -f compiler/$file ]]; then
    echo "scripts/ci-tests.sh: no file compiler/$file; update the list" >&2
    exit 1
  fi
done
if ((job <= ${#alone[@]})); then
  command+=("${alone[job - 1]}")
else
  for file in "${alone[@]}"; do command+=(--skip "$file"); done
  command+=(--shard "$((job - ${#alone[@]}))/$shared")
fi

echo "${command[*]}"
[[ -n $print ]] || exec "${command[@]}"

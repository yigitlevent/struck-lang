#!/usr/bin/env bash
# The full run, on a snapshot of the tree, so work can go on while it runs:
# the snapshot's compiler is built, then it runs the suite
# (`scripts/test-all.sh`) and the 60 s fuzz. A pull request's CI runs the
# same suite, so this is for a change that reaches every test (the stl, the
# runtime, the backend), where a failure is cheaper to find here.
#
#   scripts/full.sh            # the working tree (tracked and new files)
#   scripts/full.sh --staged   # the staged files alone
#   scripts/full.sh --status   # how far the run is: its last progress line
#
# The snapshot is a copy in target/full-run/src. Its compiler is built by
# $STRUCK, else target/fixed/stage2, else `struck` on PATH, into
# target/full-run/struck. The result is target/full-run/result
# (`<tree id> pass|fail <time>`), the output target/full-run/log. Takes
# the heavy-run lock (scripts/heavy.sh).
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD

if [[ ${1:-} == --status ]]; then
  log=$root/target/full-run/log
  if [[ -f $root/target/full-run/result ]]; then
    echo "done: $(cat "$root/target/full-run/result")"
  elif [[ -f $log ]]; then
    # The last progress line and the long-running tests it names.
    awk '/^progress /{ block = $0 "\n"; next } /^  still running/{ block = block $0 "\n" }
      END { printf "%s", block == "" ? "starting: no progress line yet\n" : block }' "$log"
  else
    echo "no full run"
  fi
  exit 0
fi

[[ -n ${STRUCK_HEAVY_LOCKED:-} ]] || exec scripts/heavy.sh "$0" "$@"

first=${STRUCK:-}
if [[ -z $first ]]; then
  if [[ -x target/fixed/stage2 ]]; then first=$root/target/fixed/stage2; else first=struck; fi
fi

dir=$root/target/full-run
mkdir -p "$dir"
index=$(mktemp)
trap 'rm -f "$index"' EXIT
if [[ ${1:-} == --staged ]]; then
  cp "$(git rev-parse --git-path index)" "$index"
else
  cp "$(git rev-parse --git-path index)" "$index"
  GIT_INDEX_FILE=$index git add -A
fi
tree=$(GIT_INDEX_FILE=$index git write-tree)
rm -rf "$dir/src" "$dir/struck"
GIT_INDEX_FILE=$index git checkout-index --all --prefix="$dir/src/"
rm -f "$dir/result"

echo "full run of tree $tree, output in $dir/log"
status=pass
(
  cd "$dir/src"
  start=$SECONDS
  "$first" build --mode release --root compiler --out "$dir/struck" 2>&1 | grep -v '^.*warning\[' | tail -3
  [[ -x $dir/struck ]] || { echo "the snapshot's compiler didn't build"; exit 1; }
  echo "compiler built in $((SECONDS - start)) s"
  export STRUCK=$dir/struck STRUCK_CLI_BINARY=$dir/struck
  scripts/test-all.sh && scripts/fuzz.sh 60
) >"$dir/log" 2>&1 || status=fail
echo "$tree $status $(date +%H:%M:%S)" >"$dir/result"
tail -25 "$dir/log"
echo "full run: $status (tree $tree)"
[[ $status == pass ]]

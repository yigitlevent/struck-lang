#!/usr/bin/env bash
# The full run before a commit: the suite (`scripts/test-all.sh`) and the
# 60 s fuzz, on a snapshot of the tree, so work can go on while it runs.
#
#   scripts/full.sh            # the working tree (tracked and new files)
#   scripts/full.sh --staged   # the staged files alone
#   scripts/full.sh --status   # how far the run is: its last progress line
#
# The snapshot is a copy in target/full-run/src with its own build folder,
# so edits made while it runs change nothing it tests. The result is
# target/full-run/result (`<tree id> pass|fail <time>`), the output
# target/full-run/log. Takes the heavy-run lock (scripts/heavy.sh).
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
rm -rf "$dir/src"
GIT_INDEX_FILE=$index git checkout-index --all --prefix="$dir/src/"
rm -f "$dir/result"

echo "full run of tree $tree, output in $dir/log"
status=pass
(
  cd "$dir/src"
  export CARGO_TARGET_DIR=$dir/build
  scripts/test-all.sh && scripts/fuzz.sh 60
) >"$dir/log" 2>&1 || status=fail
echo "$tree $status $(date +%H:%M:%S)" >"$dir/result"
tail -25 "$dir/log"
echo "full run: $status (tree $tree)"
[[ $status == pass ]]

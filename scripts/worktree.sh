#!/usr/bin/env bash
# Creates, lists and removes the git worktrees that agents work in, one
# folder and one branch per item, beside this checkout (see AGENTS.md
# "Parallel work").
#
#   scripts/worktree.sh new <name> [base]   # ../struck-<name> on new branch <name>, from base (default dev)
#   scripts/worktree.sh list                # every worktree and its branch
#   scripts/worktree.sh rm <name>           # remove the folder, delete the branch if merged
#   scripts/worktree.sh rm <name> --force   # remove even with changes; keep the branch
#
# rm refuses while the worktree has uncommitted changes or a plan in
# docs/plan/ (ignored by git, so it would be lost). It deletes the branch
# only once it is merged; an unmerged branch is kept and named.
set -euo pipefail
cd "$(dirname "$0")/.."

main=$(git rev-parse --path-format=absolute --git-common-dir)
main=$(dirname "$main")
parent=$(dirname "$main")

usage() {
  sed -n '6,9p' "$0" | sed 's/^# //' >&2
  exit 2
}

path_of() { echo "$parent/struck-$1"; }

check_name() {
  [[ $1 =~ ^[A-Za-z0-9._-]+$ ]] || {
    echo "name may use letters, digits, '.', '_' and '-': $1" >&2
    exit 2
  }
}

cmd=${1:-}
case "$cmd" in
  new)
    [[ $# -ge 2 && $# -le 3 ]] || usage
    name=$2
    base=${3:-dev}
    check_name "$name"
    dir=$(path_of "$name")
    [[ ! -e $dir ]] || {
      echo "already exists: $dir" >&2
      exit 1
    }
    git -C "$main" worktree add -b "$name" "$dir" "$base"
    echo
    echo "ready: $dir (branch $name, from $base)"
    echo "open it: code $dir"
    ;;

  list)
    git -C "$main" worktree list
    ;;

  rm)
    [[ $# -ge 2 && $# -le 3 ]] || usage
    name=$2
    force=${3:-}
    [[ -z $force || $force == --force ]] || usage
    check_name "$name"
    dir=$(path_of "$name")
    [[ -d $dir ]] || {
      echo "no worktree at $dir" >&2
      exit 1
    }
    [[ $(cd "$dir" && pwd -P) != $(pwd -P) ]] || {
      echo "run rm from another worktree, not from $dir" >&2
      exit 1
    }

    if [[ -z $force ]]; then
      if [[ -n $(git -C "$dir" status --porcelain) ]]; then
        echo "uncommitted changes in $dir; commit them or pass --force:" >&2
        git -C "$dir" status --short >&2
        exit 1
      fi
      plans=$(find "$dir/docs/plan" -type f 2>/dev/null || true)
      if [[ -n $plans ]]; then
        echo "plans in $dir/docs/plan would be lost; move them or pass --force:" >&2
        echo "$plans" | sed 's/^/  /' >&2
        exit 1
      fi
      git -C "$main" worktree remove "$dir"
    else
      git -C "$main" worktree remove --force "$dir"
    fi
    echo "removed $dir"

    if git -C "$main" branch -d "$name" >/dev/null 2>&1; then
      echo "deleted branch $name (merged)"
    else
      echo "kept branch $name: not merged. Merge it, or delete it with: git branch -D $name"
    fi
    ;;

  *)
    usage
    ;;
esac

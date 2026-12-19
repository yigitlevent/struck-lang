#!/usr/bin/env sh
# Builds the `struck` compiler from compiler/ in release mode and installs it
# to ~/.local/bin (or $STRUCK_INSTALL_DIR), so `struck` runs from any shell.
# Run it again after pulling changes to update. Remove with:
#   rm ~/.local/bin/struck
#
# The compiler builds itself in two stages: an existing `struck` builds
# stage 1 from this checkout, then stage 1 builds stage 2, which carries this
# checkout's stl and runtime. The first compiler is $STRUCK, else the one
# installed before, else target/fixed/stage2, else `struck` on PATH, else the
# release scripts/bootstrap.json pins (downloaded by scripts/fetch-pinned.sh).
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
dest="${STRUCK_INSTALL_DIR:-$HOME/.local/bin}"
work="$root/target/install"

if ! command -v clang >/dev/null 2>&1; then
  echo "install.sh: \`struck build\` needs clang; install it (Arch: sudo pacman -S clang)" >&2
  exit 1
fi

# Each candidate builds against its own stl, so one older than this checkout
# can fail on what the checkout uses; then the next is tried.
candidates=""

if [ -n "${STRUCK:-}" ]; then
  candidates="$STRUCK"
else
  [ -x "$dest/struck" ] && candidates="$candidates $dest/struck"
  [ -x "$root/target/fixed/stage2" ] && candidates="$candidates $root/target/fixed/stage2"
  command -v struck >/dev/null 2>&1 && candidates="$candidates $(command -v struck)"
fi

if [ -z "$candidates" ]; then
  candidates=$("$root/scripts/fetch-pinned.sh")
fi

mkdir -p "$work" "$dest"
built=""

for first in $candidates; do
  echo "stage 1: building compiler/ with $first"

  if "$first" build --mode release --root "$root/compiler" --out "$work/stage1" > "$work/stage1.txt" 2>&1; then
    built="$first"
    break
  fi

  grep -E "error\[" "$work/stage1.txt" | head -5 >&2
  echo "stage 1 failed with $first; trying the next compiler" >&2
done

if [ -z "$built" ]; then
  echo "install.sh: no compiler could build compiler/; the full output is in $work/stage1.txt" >&2
  exit 1
fi

echo "stage 2: building compiler/ with stage 1"
"$work/stage1" build --mode release --root "$root/compiler" --out "$work/stage2"

# Through a temporary name, so a running `struck` is never half-written.
cp "$work/stage2" "$dest/struck.new"
mv "$dest/struck.new" "$dest/struck"

echo
echo "installed $("$dest/struck" --version) to $dest/struck"

case ":$PATH:" in
  *":$dest:"*) ;;
  *)
    echo
    echo "$dest isn't on your PATH. Add this line to ~/.zshrc (or ~/.bashrc):"
    echo "  export PATH=\"$dest:\$PATH\""
    ;;
esac

if command -v struck >/dev/null 2>&1 && [ "$(command -v struck)" != "$dest/struck" ]; then
  echo
  echo "note: \`struck\` on your PATH is $(command -v struck), not this one;"
  echo "remove it or put $dest first."
fi

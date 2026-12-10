#!/usr/bin/env sh
# Builds the `struck` compiler in release mode and installs it to
# ~/.cargo/bin (cargo's install folder), so `struck` runs from any shell.
# Run it again after pulling changes to update. Remove with:
#   cargo uninstall struck-lang
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)

if ! command -v cargo >/dev/null 2>&1; then
  echo "install.sh: cargo isn't installed; get it from https://rustup.rs" >&2
  exit 1
fi

cargo install --path "$root" --locked --force

bin="${CARGO_HOME:-$HOME/.cargo}/bin"
echo
echo "installed $("$bin/struck" --version) to $bin/struck"

case ":$PATH:" in
  *":$bin:"*) ;;
  *)
    echo
    echo "$bin isn't on your PATH. Add this line to ~/.zshrc (or ~/.bashrc):"
    echo "  export PATH=\"$bin:\$PATH\""
    ;;
esac

if ! command -v clang >/dev/null 2>&1; then
  echo
  echo "note: \`struck build\` needs clang; install it (Arch: sudo pacman -S clang)"
fi

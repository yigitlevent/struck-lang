#!/usr/bin/env sh
# Builds the Struck VS Code extension from editors/vscode, packages it as
# struck.vsix and installs it into VS Code. Run it again after pulling
# changes to update. Remove with:
#   code --uninstall-extension struck-lang.struck
# Set CODE to use another editor CLI (CODE=codium, CODE=code-insiders).
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
ext="$root/editors/vscode"
code_cli="${CODE:-code}"

for tool in npm npx "$code_cli"; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "install-vscode-ext.sh: \`$tool\` isn't on your PATH" >&2
    case "$tool" in
      npm | npx) echo "  get Node.js from https://nodejs.org (Arch: sudo pacman -S npm)" >&2 ;;
      *) echo "  in VS Code run \"Shell Command: Install 'code' command in PATH\", or set CODE" >&2 ;;
    esac
    exit 1
  fi
done

cd "$ext"
npm install
npx --yes @vscode/vsce@3 package --out struck.vsix
"$code_cli" --install-extension struck.vsix --force

echo
echo "installed the Struck extension from $ext/struck.vsix"
echo "reload open VS Code windows (Developer: Reload Window) to use it"

if ! command -v struck >/dev/null 2>&1 && [ ! -x "${CARGO_HOME:-$HOME/.cargo}/bin/struck" ]; then
  echo
  echo "note: diagnostics need the \`struck\` binary; install it with scripts/install.sh"
fi

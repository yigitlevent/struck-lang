#!/usr/bin/env bash
# Pins the compiler that starts the fixed point (04 §11.01.01): downloads the
# Linux x86-64 archive of a release and writes its version and SHA-256 to
# scripts/bootstrap.json, which scripts/fixed-point.sh reads.
#
#   scripts/pin-release.sh 0.6.0
#
# A compiler release pins itself: release-please.yml runs this after the
# release's archives are up and commits the pin to `dev`. Run it by hand for
# a release that isn't one, such as a bootstrap pre-release cut when the last
# release can't build compiler/ (04 §11.01.01).
set -euo pipefail
cd "$(dirname "$0")/.."

version=${1:?usage: scripts/pin-release.sh <version>, such as 0.6.0}
version=${version#struck-v}
version=${version#v}
repository=yigitlevent/struck-lang
archive=struck-v$version-x86_64-unknown-linux-gnu.tar.gz
url=https://github.com/$repository/releases/download/struck-v$version/$archive

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
curl --fail --location --silent --show-error --output "$work/$archive" "$url"

# The archive must hold the binary before it is pinned.
listing=$(tar -tzf "$work/$archive")
grep -qx "struck-v$version-x86_64-unknown-linux-gnu/struck" <<<"$listing" || {
  echo "pin-release.sh: $archive has no struck-v$version-x86_64-unknown-linux-gnu/struck" >&2
  exit 1
}
sha256=$(sha256sum "$work/$archive" | cut -d' ' -f1)

cat > scripts/bootstrap.json <<JSON
{
  "version": "$version",
  "archive": "$archive",
  "url": "$url",
  "sha256": "$sha256"
}
JSON
echo "pinned struck $version ($sha256) in scripts/bootstrap.json"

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

# The release's SHA256SUMS, written when its archives were built, must give
# the same hash as the download. A release made before it had one says so.
sums_url=https://github.com/$repository/releases/download/struck-v$version/SHA256SUMS
if curl --fail --location --silent --show-error --output "$work/SHA256SUMS" "$sums_url" 2>/dev/null; then
  published=$(awk -v name="$archive" '$2 == name || $2 == "*" name { print $1 }' "$work/SHA256SUMS")
  if [[ -z $published ]]; then
    echo "pin-release.sh: the release's SHA256SUMS has no line for $archive" >&2
    exit 1
  fi
  if [[ $published != "$sha256" ]]; then
    echo "pin-release.sh: $archive hashes to $sha256, but the release's SHA256SUMS says $published" >&2
    exit 1
  fi
else
  echo "pin-release.sh: struck $version has no SHA256SUMS; pinning the hash of the download" >&2
fi

cat > scripts/bootstrap.json <<JSON
{
  "version": "$version",
  "archive": "$archive",
  "url": "$url",
  "sha256": "$sha256"
}
JSON
echo "pinned struck $version ($sha256) in scripts/bootstrap.json"

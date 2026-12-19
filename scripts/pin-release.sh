#!/usr/bin/env bash
# Pins the compiler that starts the fixed point (04 §11.01.01): downloads the
# Linux x86-64 archive of a release and writes its version and SHA-256 to
# scripts/bootstrap.json, which scripts/fixed-point.sh reads.
#
#   scripts/pin-release.sh 0.6.0
#
# A compiler release pins itself: release-please.yml runs this after the
# release's archives are up and commits the pin to `dev`, and bootstrap.yml
# after it publishes a bootstrap pre-release (04 §11.01.01). By hand, it pins
# any release, such as an earlier one again.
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
# the same hash as the download. A release made before it had one (a 404)
# says so; any other failure stops.
sums_url=https://github.com/$repository/releases/download/struck-v$version/SHA256SUMS
status=$(curl --location --silent --show-error --output "$work/SHA256SUMS" --write-out '%{http_code}' "$sums_url")
if [[ $status == 200 ]]; then
  published=$(awk -v name="$archive" '$2 == name || $2 == "*" name { print $1 }' "$work/SHA256SUMS")
  if [[ -z $published ]]; then
    echo "pin-release.sh: the release's SHA256SUMS has no line for $archive" >&2
    exit 1
  fi
  if [[ $published != "$sha256" ]]; then
    echo "pin-release.sh: $archive hashes to $sha256, but the release's SHA256SUMS says $published" >&2
    exit 1
  fi
elif [[ $status == 404 ]]; then
  echo "pin-release.sh: struck $version has no SHA256SUMS; pinning the hash of the download" >&2
else
  echo "pin-release.sh: fetching the release's SHA256SUMS gave HTTP $status" >&2
  exit 1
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

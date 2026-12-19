#!/usr/bin/env bash
# Prints the path of the pinned compiler (04 §11.01.01): the `struck` of the
# Linux archive that scripts/bootstrap.json names, downloaded into
# target/bootstrap/<version>/ when it isn't there, and checked against the
# pinned SHA-256 every time. The pin is the Linux x86-64 binary: another
# machine starts the fixed point from its own first compiler or from LLVM
# text (scripts/fixed-point.sh FIRST, or --from-ll).
set -euo pipefail
cd "$(dirname "$0")/.."

pin() { sed -n "s/^ *\"$1\": \"\\(.*\\)\",\\{0,1\\}\$/\\1/p" scripts/bootstrap.json; }
version=$(pin version)
archive=$(pin archive)
url=$(pin url)
sha256=$(pin sha256)
[[ -n $version && -n $archive && -n $url && -n $sha256 ]] || {
  echo "fetch-pinned.sh: scripts/bootstrap.json is incomplete; write it with scripts/pin-release.sh" >&2
  exit 1
}

dir=target/bootstrap/$version
mkdir -p "$dir"
if [[ ! -f $dir/$archive ]]; then
  curl --fail --location --silent --show-error --output "$dir/$archive.part" "$url" >&2
  mv "$dir/$archive.part" "$dir/$archive"
fi
if ! echo "$sha256  $dir/$archive" | sha256sum --check --status; then
  rm -f "$dir/$archive"
  echo "fetch-pinned.sh: $archive doesn't match the pinned SHA-256 $sha256" >&2
  exit 1
fi
tar -xzf "$dir/$archive" -C "$dir"
echo "$PWD/$dir/${archive%.tar.gz}/struck"

#!/usr/bin/env bash
# Links the static Linux binaries of `compiler/`, x86-64 and ARM64, as a
# release ships them. The release workflow runs it, and CI runs it on every
# pull request, so a link that fails shows up before a release.
#
#   scripts/link-linux.sh out          # out/struck-<triple>, out/<triple>.ll
#
# $STRUCK, else target/fixed/stage2, writes the LLVM text of compiler/ for
# each target, and clang links it with the C runtime, as
# `fixed-point.sh --from-ll` does. Each binary must then start and report the
# version of compiler/. It needs clang, lld, the ARM64 C library and GCC
# (Ubuntu: gcc-aarch64-linux-gnu, libc6-dev-arm64-cross) and qemu-aarch64.
set -euo pipefail
cd "$(dirname "$0")/.."

out=${1:?usage: scripts/link-linux.sh <folder>}
struck=${STRUCK:-target/fixed/stage2}
version="struck $(jq -r .version compiler/struck.json)"
mkdir -p "$out"

link() { # <triple> <what runs it, or nothing> [clang option]…
  local triple=$1 runner=$2 found
  shift 2
  "$struck" build --mode release --root compiler --target "$triple" --emit ll --out "$out/$triple.ll"
  clang -O2 -w -static -DSTRUCK_STANDALONE "$@" "$out/$triple.ll" compiler/assets/runtime/struck_rt.c \
    -o "$out/struck-$triple" -pthread -lm
  found=$($runner "$out/struck-$triple" --version)
  if [ "$found" != "$version" ]; then
    echo "link-linux.sh: struck-$triple reports \`$found\`, not \`$version\`" >&2
    exit 1
  fi
  echo "linked $out/struck-$triple ($found)"
}

link x86_64-unknown-linux-gnu ""
# Ubuntu keeps its cross GCC in /usr/lib/gcc-cross: clang finds it and the C
# library by itself, and with a --sysroot it finds no GCC files. Elsewhere
# (Arch) the C library is a sysroot, and without it clang links the host's.
arm64=(--target=aarch64-unknown-linux-gnu -fuse-ld=lld)
if [ ! -d /usr/lib/gcc-cross/aarch64-linux-gnu ]; then
  arm64+=(--sysroot=/usr/aarch64-linux-gnu)
fi
link aarch64-unknown-linux-gnu qemu-aarch64 "${arm64[@]}"

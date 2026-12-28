#!/bin/bash
# Fetches Firecracker 1.19.0, the program that makes a virtual machine for a job (libs/azci/src/vm.rs), as its publisher has built it:
#   firecracker.sh x86_64|aarch64 NEWFOLDER
# NEWFOLDER gets the program `firecracker`, unchanged, and its licence texts: LICENSE (Apache-2.0), NOTICE and THIRD-PARTY.
# The publisher signs neither the tag nor the release, and GitHub has no attestation of it (looked at on 28 December 2026): what holds are the digests
# here, of the archive and of each file. A newer version gets new digests here and in ../install/SERVER-FILES.md.
set -euo pipefail
[ $# = 2 ] || { echo "firecracker.sh x86_64|aarch64 NEWFOLDER" >&2; exit 2; }
version=v1.19.0 kind="$1" out="$2"
case "$kind" in
  x86_64) archive=400ed33374acad0ab938d0462bfcc4b86a972ea0ae36c8caaab2cf9dc9df5d4a program=2f356bb4eeb6b2a2d7985825f68d88025a15d61b3018143c641c692de9da7c7a ;;
  aarch64) archive=73ff6d342a3a318c8c233325dbcbc422ee40713ea174d53c190bf76cd2f6d19d program=ac5ea76a9751955a0c181c0fb4574426ff948c10d332eca6fc8a2e01539aa574 ;;
  *) echo "x86_64 or aarch64" >&2; exit 2 ;;
esac
is() { # FILE SHA256
  local got; if command -v sha256sum > /dev/null; then got=$(sha256sum "$1"); else got=$(shasum -a 256 "$1"); fi
  [ "${got%% *}" = "$2" ] || { echo "$1 is not the file that is written down here (SHA-256 $2)" >&2; exit 1; }
}
mkdir "$out"
file="$out/firecracker-$version-$kind.tgz" top="release-$version-$kind"
curl -fsSL --retry 5 -o "$file" "https://github.com/firecracker-microvm/firecracker/releases/download/$version/firecracker-$version-$kind.tgz"
is "$file" "$archive"
tar -xzf "$file" -C "$out" --strip-components=1 "$top/firecracker-$version-$kind" "$top/LICENSE" "$top/NOTICE" "$top/THIRD-PARTY"
mv "$out/firecracker-$version-$kind" "$out/firecracker"
is "$out/firecracker" "$program"
is "$out/LICENSE" cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30
is "$out/NOTICE" 0f443af83ca8226c7ec44e2ade3a09fa3eed8c9b923b6c014b6d439816b6f1c2
is "$out/THIRD-PARTY" a6d3ebd1c2f37d4fd83d0676621f695fc0cc2d8c6e646cdbb831b46e0650c208
chmod 755 "$out/firecracker"
echo "$out/firecracker"

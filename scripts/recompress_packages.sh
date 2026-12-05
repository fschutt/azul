#!/usr/bin/env bash
# recompress_packages.sh deb|rpm|arch <file>...: pack finished packages again with a larger window.
#
# nfpm packs with gzip (32 KiB window) or with its own xz (8 MiB window).
# Each package holds libazul.so and six C++ headers of 11 MB. The headers are nearly equal.
# Only a window of 64 MiB sees that. Measured on the amd64 package:
#
#   deb   gzip 40.8 MB, nfpm xz 35.7 MB, xz level 9 24.5 MB
#   rpm   gzip 41.9 MB, nfpm xz 35.7 MB, xz level 9 24.5 MB
#   arch  nfpm zstd 40.1 MB, zstd level 19 with a 64 MiB window 26.5 MB
#
# Files, modes and owners stay the same. Only the codec changes.
#   deb   data.tar.xz at level 9. Unpacking needs 65 MiB. dpkg reads xz since 1.15.6.
#   rpm   xz payload at level 9, which every rpm reads. scripts/recompress_rpm.py renews the digests.
#   arch  zstd level 19. Unpacking needs 64 MiB. pacman reads it like any zstd file.
# Alpine's apk-tools reads gzip only, so the apk stays as nfpm packs it.
set -euo pipefail

kind="${1:?usage: recompress_packages.sh deb|rpm|arch <file>...}"
shift
[ "$#" -gt 0 ] || { echo "::error::recompress_packages.sh $kind: no package given"; exit 2; }

# Permissions, owner, size and name of every file. dpkg-deb lists the root directory "./", nfpm does not.
listing() { dpkg-deb -c "$1" | awk '$6 != "./" { print $1, $2, $3, $6 }' | sort -k4; }

for pkg in "$@"; do
  [ -f "$pkg" ] || { echo "::error::$pkg is not a file"; exit 1; }
  before="$(stat -c %s "$pkg")"
  work="$(mktemp -d)"
  case "$kind" in
    deb)
      dpkg-deb -R "$pkg" "$work/root"
      dpkg-deb --root-owner-group -Zxz -z9 -b "$work/root" "$work/new" >/dev/null
      # The same files with the same modes and owners, and a package dpkg can still read.
      if ! diff <(listing "$pkg") <(listing "$work/new") >/dev/null; then
        echo "::error::$pkg: the file list changed when the package was packed again"
        diff <(listing "$pkg") <(listing "$work/new") | head -20
        exit 1
      fi
      [ "$(dpkg-deb -f "$work/new" Package Version Architecture)" = "$(dpkg-deb -f "$pkg" Package Version Architecture)" ] \
        || { echo "::error::$pkg: the control data changed"; exit 1; }
      ;;
    rpm)
      python3 "$(dirname "$0")/recompress_rpm.py" "$pkg" "$work/new" >/dev/null
      ;;
    arch)
      zstd -dc "$pkg" | zstd -19 --long=26 -T0 -q -c > "$work/new"
      cmp <(zstd -dc "$pkg") <(zstd -dc "$work/new") \
        || { echo "::error::$pkg: the tar changed when it was packed again"; exit 1; }
      ;;
    *) echo "::error::unknown kind '$kind' (deb, rpm or arch)"; exit 2 ;;
  esac
  after="$(stat -c %s "$work/new")"
  if [ "$after" -lt "$before" ]; then
    mv "$work/new" "$pkg"
  else
    echo "$pkg: not smaller after packing again ($before -> $after bytes), kept as it was"
    after="$before"
  fi
  rm -rf "$work"
  echo "$(basename "$pkg"): $before -> $after bytes"
done

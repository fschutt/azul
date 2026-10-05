#!/usr/bin/env bash
# mkdata.sh OUT: blank data disks for local VMs (§8.5): 8 GiB sparse whole-disk XFS, labelled
# azlin-data0 and azlin-data1, compressed with zstd (sparse on decompression). macOS has no mkfs.xfs, so
# the Mac downloads these from CI.
set -euo pipefail
OUT="$1"
for i in 0 1; do
  name="data-blank$([ "$i" = 0 ] || echo "$i").img"
  img="$OUT/$name"
  rm -f "$img" "$img.zst"
  truncate -s 8G "$img"
  mkfs.xfs -q -L "azlin-data$i" -m crc=1,finobt=1 -f "$img" >/dev/null
  zstd -q -19 --rm "$img" -o "$img.zst"
  echo "== wrote $img.zst ($(du -h "$img.zst" | cut -f1))"
done

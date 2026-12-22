#!/usr/bin/env bash
# mkdata.sh OUT [COUNT]: blank data disks for local VMs (§8.5): 8 GiB sparse whole-disk XFS, labelled
# azlin-data0 .. azlin-data<COUNT-1> (12 by default: the stage 0 server's bays, so one VM is the first
# customer's server), compressed with zstd (sparse on decompression, a few hundred KiB each). macOS
# has no mkfs.xfs, so the Mac builds them in the build container or downloads them from CI.
set -euo pipefail
OUT="$1"
COUNT="${2:-12}"
for i in $(seq 0 $((COUNT - 1))); do
  name="data-blank$([ "$i" = 0 ] || echo "$i").img"
  img="$OUT/$name"
  rm -f "$img" "$img.zst"
  truncate -s 8G "$img"
  mkfs.xfs -q -L "azlin-data$i" -m crc=1,finobt=1 -f "$img" >/dev/null
  zstd -q -19 --rm "$img" -o "$img.zst"
  echo "== wrote $img.zst ($(du -h "$img.zst" | cut -f1))"
done

#!/usr/bin/env bash
# provision-rescue.sh DISK_IMAGE_URL NODE_TOML_PATH [DATA_DISKS...]: runs inside the Hetzner rescue system
# (§7.5, M8), driven by `azctl node provision` / `node move` over SSH. Writes the GPT disk image to the
# boot disk, puts node.toml into the ESP, creates XFS on every data disk (labels azlin-data0..), and
# reboots.
#
# Environment (azctl sets all of them; nothing is guessed):
#   BOOT_DISK=/dev/sdX     the disk the image goes to (required: the rescue system's disk order is not
#                          stable, so a missing BOOT_DISK stops here instead of writing to /dev/sda).
#                          /dev/disk/by-id/... names work too.
#   BOOT_DATA=1            the boot disk past its first GiB becomes GPT partition 3, XFS azlin-data0 (an
#                          SX65-2 has four 16 TB HDDs and no NVMe: without it one disk holds only the
#                          300 MiB image). The data disks are numbered from 1 then.
#   KEEP_DATA=1            `node move --keep-data` (§7.14): a filesystem that already carries an
#                          azlin-data* label is kept (the node's volumes, meta.db and Raft log are on it).
#   IMAGE_SHA256=<hex>     the SHA-256 of the compressed image (the release row's); checked before a
#                          byte is written.
#
# Destructive by design: `azctl node provision` asks for confirmation before calling this (§7.9).
set -euo pipefail
die() { echo "provision-rescue: $*" >&2; exit 1; }

IMAGE_URL="$1"; NODE_TOML="$2"; shift 2
DATA_DISKS=("$@")
BOOT_DISK="${BOOT_DISK:?BOOT_DISK is required: the disk the image goes to (azctl --boot-disk); nothing is guessed}"
BOOT_DATA="${BOOT_DATA:-0}"
KEEP_DATA="${KEEP_DATA:-0}"
IMAGE_SHA256="${IMAGE_SHA256:-}"
# GPT partition 3 of the boot disk starts at 1 GiB (sector 2097152 of 512 bytes): the same start on
# every run, so `node move --keep-data` finds the filesystem where it left it.
DATA_START=2097152

# the rescue system is a Debian with most of these; whatever is missing comes from its mirror
need=()
for tool in curl zstd sgdisk partprobe mkfs.xfs blkid lsblk sha256sum; do
  command -v "$tool" >/dev/null || need+=("$tool")
done
if [ "${#need[@]}" -gt 0 ]; then
  echo "== installing what the rescue system lacks: ${need[*]}"
  apt-get update -qq && apt-get install -y -qq curl zstd gdisk parted xfsprogs coreutils util-linux >/dev/null
fi

[ -b "$BOOT_DISK" ] || die "BOOT_DISK $BOOT_DISK is not a block device"
BOOT_REAL="$(readlink -f "$BOOT_DISK")"
[ "$(lsblk -dno TYPE "$BOOT_REAL")" = disk ] || die "BOOT_DISK $BOOT_DISK ($BOOT_REAL) is not a whole disk"
for d in "${DATA_DISKS[@]}"; do
  [ -b "$d" ] || die "data disk $d is not a block device"
  [ "$(readlink -f "$d")" != "$BOOT_REAL" ] || die "data disk $d is the boot disk $BOOT_DISK"
done

echo "== disks in this server:"
lsblk -d -o NAME,SIZE,ROTA,TRAN,MODEL,SERIAL
echo "== boot disk $BOOT_DISK ($BOOT_REAL), data partition on it: $BOOT_DATA; data disks ${DATA_DISKS[*]:-none}"
[ -d /sys/firmware/efi ] && echo "== firmware: UEFI" || echo "== firmware: legacy BIOS (Limine handles both)"

# the image, checked before anything is written
IMG=/tmp/azlin-image.img.zst
curl -fsSL --retry 3 -o "$IMG" "$IMAGE_URL"
if [ -n "$IMAGE_SHA256" ]; then
  echo "$IMAGE_SHA256  $IMG" | sha256sum -c - || die "the image's SHA-256 is not the release's"
else
  echo "== no IMAGE_SHA256: the image is not checked (an --image-url without --image-sha256)"
fi

# the boot disk's data partition: kept on KEEP_DATA=1 when it is there already
part_by_label() { # disk partlabel
  lsblk -rno PATH,PARTLABEL "$1" | awk -v l="$2" '$2==l{print $1}' | head -1
}
KEEP_BOOT_DATA=0
if [ "$BOOT_DATA" = 1 ] && [ "$KEEP_DATA" = 1 ]; then
  old="$(part_by_label "$BOOT_REAL" azlin-data0 || true)"
  if [ -n "$old" ] && [[ "$(blkid -s LABEL -o value "$old" 2>/dev/null || true)" == azlin-data* ]]; then
    KEEP_BOOT_DATA=1
    echo "== keeping the data partition $old on the boot disk"
  fi
fi

zstd -dc "$IMG" | dd of="$BOOT_REAL" bs=4M conv=fsync status=progress
rm -f "$IMG"
# the image's GPT ends after 300 MiB: its backup header moves to the end of the disk
sgdisk -e "$BOOT_REAL" >/dev/null
if [ "$BOOT_DATA" = 1 ]; then
  sgdisk -n "3:$DATA_START:0" -t 3:8300 -c 3:azlin-data0 "$BOOT_REAL" >/dev/null
fi
partprobe "$BOOT_REAL" || true
sleep 2

ESP="$(part_by_label "$BOOT_REAL" AZLINESP)"
[ -n "$ESP" ] || die "no AZLINESP partition on $BOOT_DISK"
mkdir -p /mnt/esp && mount "$ESP" /mnt/esp
mkdir -p /mnt/esp/azlin && install -m 0600 "$NODE_TOML" /mnt/esp/azlin/node.toml
umount /mnt/esp

i=0
if [ "$BOOT_DATA" = 1 ]; then
  BOOT_PART="$(part_by_label "$BOOT_REAL" azlin-data0)"
  [ -n "$BOOT_PART" ] || die "no azlin-data0 partition on $BOOT_DISK after sgdisk"
  if [ "$KEEP_BOOT_DATA" = 1 ]; then
    echo "== keeping $BOOT_PART ($(blkid -s LABEL -o value "$BOOT_PART"))"
  else
    mkfs.xfs -q -f -L azlin-data0 -m crc=1,finobt=1 "$BOOT_PART"
  fi
  i=1
fi
# KEEP_DATA=1 (`azctl node move --keep-data`, §7.14): a disk that already carries an azlin-data* label
# is kept as it is (the node's volumes, meta.db and Raft log are on it); only unlabelled disks get XFS.
for d in "${DATA_DISKS[@]}"; do
  label="$(blkid -s LABEL -o value "$d" 2>/dev/null || true)"
  if [ "$KEEP_DATA" = "1" ] && [[ "$label" == azlin-data* ]]; then
    echo "== keeping $d ($label)"
  else
    mkfs.xfs -q -f -L "azlin-data$i" -m crc=1,finobt=1 "$d"
  fi
  i=$((i+1))
done
sync
echo "== provisioned; rebooting"
reboot

#!/usr/bin/env bash
# provision-rescue.sh DISK_IMAGE NODE_TOML_PATH [DATA_DISKS...]: runs inside the provider's rescue system
# (§7.5, M8), driven by `azctl node provision` / `node move` over SSH. azctl copies the disk image there
# first, from its own copy read out of the control database and checked against the signed manifest
# (`azctl image media`): this script fetches nothing. It checks the file against IMAGE_SHA256, writes
# it to the boot disk, puts node.toml and the profile's boot arguments into the ESP, creates XFS on
# every data disk (labels azlin-data0..), and reboots.
#
# Environment (azctl sets all of them; nothing is guessed):
#   BOOT_DISK=/dev/sdX     the disk the image goes to (required: the rescue system's disk order is not
#                          stable, so a missing BOOT_DISK stops here instead of writing to /dev/sda).
#                          /dev/disk/by-id/... names work too.
#   BOOT_DATA=1            the boot disk past its first GiB becomes GPT partition 3, XFS azlin-data0 (on a
#                          server whose disks are all HDDs, without it one disk holds only the
#                          300 MiB image). The data disks are numbered from 1 then.
#   KEEP_DATA=1            `node move --keep-data` (§7.14): a filesystem that already carries an
#                          azlin-data* label is kept (the node's volumes, meta.db and Raft log are on it),
#                          and so is the metadata SSD's azlin-meta.
#   META_DISK=/dev/X       the server's SSD for the metadata group (`--meta-disk`, REVIEW27 R01): XFS
#                          azlin-meta, which init mounts at /data/azlin-meta (node.toml [meta] dir).
#                          Unset: the metadata stays on the data disks.
#   IMAGE_SHA256=<hex>     the SHA-256 of the compressed image, as the signed manifest lists it (required);
#                          checked before a byte is written.
#   BOOT_ARGS="..."        the server's profile's boot arguments (its consoles): they replace the console
#                          arguments of the ESP's limine.conf, so this model's console shows the boot.
#
# Destructive by design: `azctl node provision` asks for confirmation before calling this (§7.9).
set -euo pipefail
die() { echo "provision-rescue: $*" >&2; exit 1; }

IMAGE="$1"; NODE_TOML="$2"; shift 2
DATA_DISKS=("$@")
BOOT_DISK="${BOOT_DISK:?BOOT_DISK is required: the disk the image goes to (azctl --boot-disk); nothing is guessed}"
BOOT_DATA="${BOOT_DATA:-0}"
KEEP_DATA="${KEEP_DATA:-0}"
IMAGE_SHA256="${IMAGE_SHA256:?IMAGE_SHA256 is required: the disk image is checked against its signed hash}"
BOOT_ARGS="${BOOT_ARGS:-}"
META_DISK="${META_DISK:-}"
# GPT partition 3 of the boot disk starts at 1 GiB (sector 2097152 of 512 bytes): the same start on
# every run, so `node move --keep-data` finds the filesystem where it left it.
DATA_START=2097152

# the rescue system is a Debian with most of these; whatever is missing comes from its mirror
need=()
for tool in zstd sgdisk partprobe mkfs.xfs blkid lsblk sha256sum; do
  command -v "$tool" >/dev/null || need+=("$tool")
done
if [ "${#need[@]}" -gt 0 ]; then
  echo "== installing what the rescue system lacks: ${need[*]}"
  apt-get update -qq && apt-get install -y -qq zstd gdisk parted xfsprogs coreutils util-linux >/dev/null
fi

[ -b "$BOOT_DISK" ] || die "BOOT_DISK $BOOT_DISK is not a block device"
BOOT_REAL="$(readlink -f "$BOOT_DISK")"
[ "$(lsblk -dno TYPE "$BOOT_REAL")" = disk ] || die "BOOT_DISK $BOOT_DISK ($BOOT_REAL) is not a whole disk"
for d in "${DATA_DISKS[@]}"; do
  [ -b "$d" ] || die "data disk $d is not a block device"
  [ "$(readlink -f "$d")" != "$BOOT_REAL" ] || die "data disk $d is the boot disk $BOOT_DISK"
done
if [ -n "$META_DISK" ]; then
  [ -b "$META_DISK" ] || die "META_DISK $META_DISK is not a block device"
  META_REAL="$(readlink -f "$META_DISK")"
  [ "$META_REAL" != "$BOOT_REAL" ] || die "META_DISK $META_DISK is the boot disk $BOOT_DISK"
  for d in "${DATA_DISKS[@]}"; do
    [ "$(readlink -f "$d")" != "$META_REAL" ] || die "META_DISK $META_DISK is the data disk $d"
  done
fi

echo "== disks in this server:"
lsblk -d -o NAME,SIZE,ROTA,TRAN,MODEL,SERIAL
echo "== boot disk $BOOT_DISK ($BOOT_REAL), data partition on it: $BOOT_DATA; data disks ${DATA_DISKS[*]:-none}; metadata SSD ${META_DISK:-none}"
[ -d /sys/firmware/efi ] && echo "== firmware: UEFI" || echo "== firmware: legacy BIOS (Limine handles both)"

# the image azctl copied here, checked before anything is written
IMG="$IMAGE"
[ -f "$IMG" ] || die "no disk image at $IMG"
echo "$IMAGE_SHA256  $IMG" | sha256sum -c - || die "the image's SHA-256 is not the signed manifest's"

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
# this model's consoles (the profile's boot_args) in place of the image's default console
if [ -n "$BOOT_ARGS" ]; then
  conf=/mnt/esp/boot/limine/limine.conf
  args="$(printf '%s' "$BOOT_ARGS" | sed 's/[&|\\]/\\&/g')"
  sed -i "s|^\(    cmdline: \)console=[^ ]* |\1$args |" "$conf"
fi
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
# the metadata SSD (R01): its own label, never a data disk's; kept on KEEP_DATA=1 when it is one
if [ -n "$META_DISK" ]; then
  label="$(blkid -s LABEL -o value "$META_DISK" 2>/dev/null || true)"
  if [ "$KEEP_DATA" = "1" ] && [ "$label" = azlin-meta ]; then
    echo "== keeping $META_DISK ($label)"
  else
    mkfs.xfs -q -f -L azlin-meta -m crc=1,finobt=1 "$META_DISK"
  fi
fi
sync
echo "== provisioned; rebooting"
reboot

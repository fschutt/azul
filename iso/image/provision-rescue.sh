#!/usr/bin/env bash
# provision-rescue.sh DISK_IMAGE_URL NODE_TOML_PATH [DATA_DISKS...]: runs inside the Hetzner rescue system
# (§7.5, M8), driven by `azctl node provision` over SSH. Writes the GPT disk image to the boot disk, puts
# node.toml into the ESP, creates XFS on every data disk (labels azlin-data0..), and reboots.
#
# Destructive by design: `azctl node provision` asks for confirmation before calling this (§7.9).
set -euo pipefail
IMAGE_URL="$1"; NODE_TOML="$2"; shift 2
DATA_DISKS=("$@")
BOOT_DISK="${BOOT_DISK:-/dev/sda}"
echo "== boot disk $BOOT_DISK, data disks ${DATA_DISKS[*]:-none}"
[ -d /sys/firmware/efi ] && echo "== firmware: UEFI" || echo "== firmware: legacy BIOS (Limine handles both)"
curl -fsSL "$IMAGE_URL" | zstd -d | dd of="$BOOT_DISK" bs=4M conv=fsync status=progress
partprobe "$BOOT_DISK" || true
sleep 2
ESP="$(lsblk -rno PATH,PARTLABEL "$BOOT_DISK" | awk '$2=="AZLINESP"{print $1}' | head -1)"
[ -n "$ESP" ] || { echo "no AZLINESP partition on $BOOT_DISK" >&2; exit 1; }
mkdir -p /mnt/esp && mount "$ESP" /mnt/esp
mkdir -p /mnt/esp/azlin && install -m 0600 "$NODE_TOML" /mnt/esp/azlin/node.toml
umount /mnt/esp
# KEEP_DATA=1 (`azctl node move --keep-data`, §7.14): a disk that already carries an azlin-data* label
# is kept as it is (the node's volumes, meta.db and Raft log are on it); only unlabelled disks get XFS.
i=0
for d in "${DATA_DISKS[@]}"; do
  label="$(blkid -s LABEL -o value "$d" 2>/dev/null || true)"
  if [ "${KEEP_DATA:-0}" = "1" ] && [[ "$label" == azlin-data* ]]; then
    echo "== keeping $d ($label)"
  else
    mkfs.xfs -q -f -L "azlin-data$i" -m crc=1,finobt=1 "$d"
  fi
  i=$((i+1))
done
sync
echo "== provisioned; rebooting"
reboot

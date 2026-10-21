#!/usr/bin/env bash
# mkdisk.sh TARGET OUT LIMINE_PREFIX: the raw GPT disk image for `dd` from a rescue system (§8.5): a
# 256 MiB ESP labelled AZLINESP (FAT32) with Limine (BIOS + UEFI), limine.conf and the kernel in slots A
# and B. The provisioning script writes /azlin/node.toml into the ESP afterwards (image/provision-rescue.sh).
set -euo pipefail
TARGET="$1"; OUT="$2"; LIMINE="$3"
KERNEL="$OUT/$TARGET.bzImage"
[ -f "$KERNEL" ] || { echo "missing $KERNEL" >&2; exit 1; }
IMG="$OUT/$TARGET.img"
ESP="$OUT/$TARGET.esp.img"
rm -f "$IMG" "$IMG.zst" "$ESP"
# the ESP as a standalone FAT32 image (mtools needs no root)
truncate -s 256M "$ESP"
mformat -i "$ESP" -F -v AZLINESP ::
mmd -i "$ESP" ::/EFI ::/EFI/BOOT ::/boot ::/boot/limine ::/azlin ::/azlin/slot-a ::/azlin/slot-b
# sx65: D12, and the console on Hetzner's VGA KVM last (the last console= is /dev/console)
SX_CMD=""; [ "$TARGET" = sx65 ] && SX_CMD=" mitigations=off console=tty0"
# t640: iDRAC's virtual console (VGA), then its serial-over-LAN on COM2 last (/dev/console)
[ "$TARGET" = t640 ] && SX_CMD=" console=tty0 console=ttyS1,115200"
sed "s|init=/init|init=/init$SX_CMD azlin.target=$TARGET|" "$(dirname "$0")/limine.conf" > "$OUT/.limine.conf"
mcopy -i "$ESP" "$OUT/.limine.conf" ::/boot/limine/limine.conf
mcopy -i "$ESP" "$LIMINE/share/limine/limine-bios.sys" ::/boot/limine/
mcopy -i "$ESP" "$LIMINE/share/limine/BOOTX64.EFI" ::/EFI/BOOT/
mcopy -i "$ESP" "$KERNEL" ::/azlin/slot-a/kernel
mcopy -i "$ESP" "$KERNEL" ::/azlin/slot-b/kernel
rm -f "$OUT/.limine.conf"
# the disk: GPT with a 1 MiB BIOS boot partition (Limine's BIOS stage 2) and the ESP at 2 MiB
truncate -s 300M "$IMG"
sgdisk -o -n 1:2048:4095 -t 1:ef02 -c 1:BIOSBOOT -n 2:4096:0 -t 2:ef00 -c 2:AZLINESP "$IMG" >/dev/null 2>&1
dd if="$ESP" of="$IMG" bs=1M seek=2 conv=notrunc,sparse status=none
"$LIMINE/bin/limine" bios-install "$IMG" >/dev/null
rm -f "$ESP"
zstd -q -19 --rm "$IMG" -o "$IMG.zst"
echo "== wrote $IMG.zst ($(du -h "$IMG.zst" | cut -f1))"

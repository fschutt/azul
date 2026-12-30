#!/usr/bin/env bash
# mkdisk.sh x86|arm64 KERNEL OUT_ZST LIMINE_PREFIX: the raw GPT disk image for `dd` from a rescue system
# (§8.5): a 256 MiB ESP labelled AZLINESP (FAT32) with Limine, limine.conf and the kernel in slots A and B,
# compressed to OUT_ZST. An x86 server starts it by BIOS or by UEFI, an ARM64 server by UEFI: that is the only
# difference between the two. The provisioning script writes /azlin/node.toml into the ESP afterwards and the
# server's profile's boot arguments into limine.conf (image/provision-rescue.sh).
# azlin-node-setup writes the settings of a server over /azlin/node.json without making it longer, so the file is
# 4096 bytes long from the start: all spaces, which means that there are no settings yet.
set -euo pipefail
ARCH="$1"; KERNEL="$2"; OUT_ZST="$3"; LIMINE="$4"
case "$ARCH" in
  x86) EFI=BOOTX64.EFI ;;
  arm64) EFI=BOOTAA64.EFI ;;
  *) echo "mkdisk.sh: the processor is x86 or arm64, not $ARCH" >&2; exit 2 ;;
esac
[ -f "$KERNEL" ] || { echo "missing $KERNEL" >&2; exit 1; }
IMG="${OUT_ZST%.zst}"
ESP="$IMG.esp"
NODE_JSON="$IMG.node.json"
rm -f "$IMG" "$OUT_ZST" "$ESP" "$NODE_JSON"
# the ESP as a standalone FAT32 image (mtools needs no root)
truncate -s 256M "$ESP"
mformat -i "$ESP" -F -v AZLINESP ::
mmd -i "$ESP" ::/EFI ::/EFI/BOOT ::/boot ::/boot/limine ::/azlin ::/azlin/slot-a ::/azlin/slot-b
MENU="$IMG.limine.conf"
bash "$(dirname "$0")/menu.sh" > "$MENU"
mcopy -i "$ESP" "$MENU" ::/boot/limine/limine.conf
rm -f "$MENU"
if [ "$ARCH" = x86 ]; then mcopy -i "$ESP" "$LIMINE/share/limine/limine-bios.sys" ::/boot/limine/; fi
mcopy -i "$ESP" "$LIMINE/share/limine/$EFI" ::/EFI/BOOT/
head -c 4096 /dev/zero | tr '\0' ' ' >"$NODE_JSON"
mcopy -i "$ESP" "$NODE_JSON" ::/azlin/node.json
mcopy -i "$ESP" "$KERNEL" ::/azlin/slot-a/kernel
mcopy -i "$ESP" "$KERNEL" ::/azlin/slot-b/kernel
# the disk: GPT with a 1 MiB BIOS boot partition (Limine's BIOS stage 2) and the ESP at 2 MiB. On ARM64 the
# first one stays empty: so the ESP is partition 2 and the data partition 3 on every server.
truncate -s 300M "$IMG"
sgdisk -o -n 1:2048:4095 -t 1:ef02 -c 1:BIOSBOOT -n 2:4096:0 -t 2:ef00 -c 2:AZLINESP "$IMG" >/dev/null 2>&1
dd if="$ESP" of="$IMG" bs=1M seek=2 conv=notrunc,sparse status=none
if [ "$ARCH" = x86 ]; then "$LIMINE/bin/limine" bios-install "$IMG" >/dev/null; fi
rm -f "$ESP" "$NODE_JSON"
# --long=27: a 128 MiB window finds slot B's copy of the kernel, so the second slot costs almost nothing.
# 27 is the largest window a stock `zstd -d` takes without --long, so the rescue system's pipe needs no flag.
zstd -q -19 --long=27 --rm "$IMG" -o "$OUT_ZST"
echo "== wrote $OUT_ZST ($(du -h "$OUT_ZST" | cut -f1))"

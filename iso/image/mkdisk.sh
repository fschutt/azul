#!/usr/bin/env bash
# mkdisk.sh KERNEL OUT_ZST LIMINE_PREFIX: the raw GPT disk image for `dd` from a rescue system (§8.5): a
# 256 MiB ESP labelled AZLINESP (FAT32) with Limine (BIOS + UEFI), limine.conf and the kernel in slots A
# and B, compressed to OUT_ZST. The provisioning script writes /azlin/node.toml into the ESP afterwards and
# the server's profile's boot arguments into limine.conf (image/provision-rescue.sh).
# azlin-node-setup writes the settings of a server over /azlin/node.json and limine.conf without making them longer,
# so both are 4096 bytes long from the start: node.json is all spaces (no settings yet), and limine.conf ends
# with empty lines.
set -euo pipefail
KERNEL="$1"; OUT_ZST="$2"; LIMINE="$3"
[ -f "$KERNEL" ] || { echo "missing $KERNEL" >&2; exit 1; }
IMG="${OUT_ZST%.zst}"
ESP="$IMG.esp"
NODE_JSON="$IMG.node.json"
MENU="$IMG.limine.conf"
rm -f "$IMG" "$OUT_ZST" "$ESP" "$NODE_JSON" "$MENU"
# the ESP as a standalone FAT32 image (mtools needs no root)
truncate -s 256M "$ESP"
mformat -i "$ESP" -F -v AZLINESP ::
mmd -i "$ESP" ::/EFI ::/EFI/BOOT ::/boot ::/boot/limine ::/azlin ::/azlin/slot-a ::/azlin/slot-b
LIMINE_CONF="$(dirname "$0")/limine.conf"
menu_bytes="$(wc -c <"$LIMINE_CONF")"
[ "$menu_bytes" -lt 3072 ] || { echo "$LIMINE_CONF leaves no room for the consoles of a server" >&2; exit 1; }
{ cat "$LIMINE_CONF"; head -c "$((4096 - menu_bytes))" /dev/zero | tr '\0' '\n'; } >"$MENU"
head -c 4096 /dev/zero | tr '\0' ' ' >"$NODE_JSON"
mcopy -i "$ESP" "$MENU" ::/boot/limine/limine.conf
mcopy -i "$ESP" "$NODE_JSON" ::/azlin/node.json
mcopy -i "$ESP" "$LIMINE/share/limine/limine-bios.sys" ::/boot/limine/
mcopy -i "$ESP" "$LIMINE/share/limine/BOOTX64.EFI" ::/EFI/BOOT/
mcopy -i "$ESP" "$KERNEL" ::/azlin/slot-a/kernel
mcopy -i "$ESP" "$KERNEL" ::/azlin/slot-b/kernel
# the disk: GPT with a 1 MiB BIOS boot partition (Limine's BIOS stage 2) and the ESP at 2 MiB
truncate -s 300M "$IMG"
sgdisk -o -n 1:2048:4095 -t 1:ef02 -c 1:BIOSBOOT -n 2:4096:0 -t 2:ef00 -c 2:AZLINESP "$IMG" >/dev/null 2>&1
dd if="$ESP" of="$IMG" bs=1M seek=2 conv=notrunc,sparse status=none
"$LIMINE/bin/limine" bios-install "$IMG" >/dev/null
rm -f "$ESP" "$NODE_JSON" "$MENU"
# --long=27: a 128 MiB window finds slot B's copy of the kernel, so the second slot costs almost nothing.
# 27 is the largest window a stock `zstd -d` takes without --long, so the rescue system's pipe needs no flag.
zstd -q -19 --long=27 --rm "$IMG" -o "$OUT_ZST"
echo "== wrote $OUT_ZST ($(du -h "$OUT_ZST" | cut -f1))"

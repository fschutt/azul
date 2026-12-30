#!/usr/bin/env bash
# mkiso.sh x86|arm64 KERNEL OUT_ISO LIMINE_PREFIX: the Limine hybrid ISO of an image (§8.5), for a CD drive or
# a USB stick: x86 starts it by BIOS or by UEFI, ARM64 by UEFI. It carries the kernel in slot A and the disk
# image's boot menu, which names every console of every server.
#
# A server that starts from it is no node. It takes the orders of its owner, writes the node to its disk and
# starts that one, also when the ISO stays in the drive (crates/azinit/src/init/installer.rs). The file
# azlin/start.cpi holds the settings of the one server that the ISO is for. Here it is empty, 32 KiB of zeros,
# and `azctl iso` writes over them. The boot loader hands the file to the kernel, which has no driver for a CD.
# Its name, its length and the mark on the command line stand in crates/azlin-proto/src/iso_start.rs.
set -euo pipefail
ARCH="$1"; KERNEL="$2"; OUT_ISO="$3"; LIMINE="$4"
case "$ARCH" in
  x86) EFI=BOOTX64.EFI ;;
  arm64) EFI=BOOTAA64.EFI ;;
  *) echo "mkiso.sh: the processor is x86 or arm64, not $ARCH" >&2; exit 2 ;;
esac
[ -f "$KERNEL" ] || { echo "missing $KERNEL" >&2; exit 1; }
ROOT="$(mktemp -d)"
trap 'rm -rf "$ROOT"' EXIT
# an ISO is never upgraded in place, so it carries slot A only (the disk image has both slots)
mkdir -p "$ROOT/azlin/slot-a" "$ROOT/EFI/BOOT" "$ROOT/boot/limine"
cp "$KERNEL" "$ROOT/azlin/slot-a/kernel"
START=/azlin/start.cpi
head -c 32768 /dev/zero > "$ROOT$START"
MENU="$ROOT/boot/limine/limine.conf"
bash "$(dirname "$0")/menu.sh" | sed -e '/^\/Azlin slot B/,$d' -e 's|^/Azlin slot A$|/Azlin from the ISO|' \
  -e "s|^\\( *\\)path: .*|&\\n\\1module_path: boot():$START|" -e 's/ azlin\.slot=a$/ azlin.start=iso/' > "$MENU"
for line in "    module_path: boot():$START" ' azlin.start=iso'; do
  grep -q -- "$line\$" "$MENU" || { echo "mkiso.sh: the boot menu has no line that ends with '$line'" >&2; exit 1; }
done
cp "$LIMINE/share/limine/limine-uefi-cd.bin" "$ROOT/boot/limine/"
cp "$LIMINE/share/limine/$EFI" "$ROOT/EFI/BOOT/"
BIOS=()
if [ "$ARCH" = x86 ]; then
  cp "$LIMINE/share/limine/limine-bios.sys" "$LIMINE/share/limine/limine-bios-cd.bin" "$ROOT/boot/limine/"
  BIOS=(-b boot/limine/limine-bios-cd.bin -no-emul-boot -boot-load-size 4 -boot-info-table)
fi
# reproducible: fixed mtimes, sorted entries, no build paths
find "$ROOT" -exec touch -h -d "@${SOURCE_DATE_EPOCH:-0}" {} +
xorriso -as mkisofs -quiet -R -r -J -l \
  ${BIOS[@]+"${BIOS[@]}"} \
  --efi-boot boot/limine/limine-uefi-cd.bin -efi-boot-part --efi-boot-image --protective-msdos-label \
  -volid AZLIN -o "$OUT_ISO" "$ROOT" 2>/dev/null
if [ "$ARCH" = x86 ]; then "$LIMINE/bin/limine" bios-install "$OUT_ISO" >/dev/null; fi
echo "== wrote $OUT_ISO ($(du -h "$OUT_ISO" | cut -f1))"

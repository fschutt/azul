#!/usr/bin/env bash
# mkiso.sh KERNEL OUT_ISO LIMINE_PREFIX: the Limine hybrid ISO (BIOS + UEFI) of an x86 image (§8.5).
# The ISO carries the kernel in slot A and limine.conf with every console the x86 profiles use (VGA, COM1,
# COM2), since one ISO boots them all. COM2 is last, so /dev/console: the T640's iDRAC serial-over-LAN, the
# machine the ISO is booted on (iDRAC's virtual media); the VMs and the Cloud boot the disk image or the
# kernel directly. node.toml comes from fw_cfg, the ESP or the metadata service at boot (§4.8), never from
# the ISO.
set -euo pipefail
KERNEL="$1"; OUT_ISO="$2"; LIMINE="$3"
[ -f "$KERNEL" ] || { echo "missing $KERNEL" >&2; exit 1; }
ROOT="$(mktemp -d)"
trap 'rm -rf "$ROOT"' EXIT
# an ISO is never upgraded in place, so it carries slot A only (the disk image has both slots)
mkdir -p "$ROOT/azlin/slot-a" "$ROOT/EFI/BOOT" "$ROOT/boot/limine"
cp "$KERNEL" "$ROOT/azlin/slot-a/kernel"
sed 's|console=ttyS0,115200|console=tty0 console=ttyS0,115200 console=ttyS1,115200|' "$(dirname "$0")/limine.conf" \
  | sed '/^\/Azlin slot B/,$d' > "$ROOT/boot/limine/limine.conf"
cp "$LIMINE/share/limine/limine-bios.sys" "$LIMINE/share/limine/limine-bios-cd.bin" "$LIMINE/share/limine/limine-uefi-cd.bin" "$ROOT/boot/limine/"
cp "$LIMINE/share/limine/BOOTX64.EFI" "$ROOT/EFI/BOOT/"
# reproducible: fixed mtimes, sorted entries, no build paths
find "$ROOT" -exec touch -h -d "@${SOURCE_DATE_EPOCH:-0}" {} +
xorriso -as mkisofs -quiet -R -r -J -l \
  -b boot/limine/limine-bios-cd.bin -no-emul-boot -boot-load-size 4 -boot-info-table \
  --efi-boot boot/limine/limine-uefi-cd.bin -efi-boot-part --efi-boot-image --protective-msdos-label \
  -volid AZLIN -o "$OUT_ISO" "$ROOT" 2>/dev/null
"$LIMINE/bin/limine" bios-install "$OUT_ISO" >/dev/null
echo "== wrote $OUT_ISO ($(du -h "$OUT_ISO" | cut -f1))"

#!/usr/bin/env bash
# mkiso.sh TARGET OUT LIMINE_PREFIX: the Limine hybrid ISO (BIOS + UEFI) for cloud-x86, sx65 or t640 (§8.5).
# The ISO carries the kernel in slot A and limine.conf; node.toml comes from fw_cfg, the ESP or the
# metadata service at boot (§4.8), never from the ISO.
set -euo pipefail
TARGET="$1"; OUT="$2"; LIMINE="$3"
KERNEL="$OUT/$TARGET.bzImage"
[ -f "$KERNEL" ] || { echo "missing $KERNEL" >&2; exit 1; }
ROOT="$(mktemp -d)"
trap 'rm -rf "$ROOT"' EXIT
# an ISO is never upgraded in place, so it carries slot A only (the disk image has both slots)
mkdir -p "$ROOT/azlin/slot-a" "$ROOT/EFI/BOOT" "$ROOT/boot/limine"
cp "$KERNEL" "$ROOT/azlin/slot-a/kernel"
# sx65: D12, and the console on Hetzner's VGA KVM last (the last console= is /dev/console)
SX_CMD=""; [ "$TARGET" = sx65 ] && SX_CMD=" mitigations=off console=tty0"
# t640: iDRAC's virtual console (VGA), then its serial-over-LAN on COM2 last (/dev/console)
[ "$TARGET" = t640 ] && SX_CMD=" console=tty0 console=ttyS1,115200"
sed "s|init=/init|init=/init$SX_CMD azlin.target=$TARGET|" "$(dirname "$0")/limine.conf" | sed '/^\/Azlin slot B/,$d' > "$ROOT/boot/limine/limine.conf"
cp "$LIMINE/share/limine/limine-bios.sys" "$LIMINE/share/limine/limine-bios-cd.bin" "$LIMINE/share/limine/limine-uefi-cd.bin" "$ROOT/boot/limine/"
cp "$LIMINE/share/limine/BOOTX64.EFI" "$ROOT/EFI/BOOT/"
# reproducible: fixed mtimes, sorted entries, no build paths
find "$ROOT" -exec touch -h -d "@${SOURCE_DATE_EPOCH:-0}" {} +
xorriso -as mkisofs -quiet -R -r -J -l \
  -b boot/limine/limine-bios-cd.bin -no-emul-boot -boot-load-size 4 -boot-info-table \
  --efi-boot boot/limine/limine-uefi-cd.bin -efi-boot-part --efi-boot-image --protective-msdos-label \
  -volid AZLIN -o "$OUT/$TARGET.iso" "$ROOT" 2>/dev/null
"$LIMINE/bin/limine" bios-install "$OUT/$TARGET.iso" >/dev/null
echo "== wrote $OUT/$TARGET.iso ($(du -h "$OUT/$TARGET.iso" | cut -f1))"

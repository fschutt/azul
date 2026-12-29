#!/usr/bin/env bash
# run-vm.sh: the sync scenarios inside a QEMU/KVM guest (the Linux round; never on the 8 GB Mac).
#
#   run-vm.sh linux [harness args]     a Debian 12 guest with three test disks (ext4, xfs, btrfs):
#                                      every host and vm scenario runs on each of them, as an
#                                      unprivileged user with passwordless sudo (loop volumes for
#                                      FAT32, exFAT and case-folding ext4, bind mounts, mknod)
#   run-vm.sh windows                  what the Windows guest needs (it is not automated)
#
# Results: target/sync-chaos/vm/<fs>.json and .log; the exit code is non-zero when any
# scenario failed. Extra arguments go to the harness in the guest (--scenario X, --full,
# --selftest). Needs: qemu-system-x86_64 (or -aarch64), KVM, cloud-localds (cloud-image-utils),
# curl, sha512sum.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
HARNESS="$(cd "$HERE/.." && pwd)"
CACHE="${XDG_CACHE_HOME:-$HOME/.cache}/azlin/sync-chaos"
OUT="${SYNCCHAOS_VM_OUT:-$HARNESS/../target/sync-chaos/vm}"
MEM="${SYNCCHAOS_VM_MEMORY_MB:-4096}"

guest="${1:-}"; shift || true
case "$guest" in
  linux) ;;
  windows)
    cat <<'EOF'
The Windows guest is not automated. What it needs:
  - a Windows 11 Enterprise evaluation VHDX or ISO (90 days, from Microsoft's Evaluation Center;
    the licence must be accepted by a person, so no script downloads it), the virtio-win drivers;
  - in the guest: Python 3.12 (python.org installer, "add to PATH"), OpenSSH server, long paths
    enabled (HKLM\SYSTEM\CurrentControlSet\Control\FileSystem LongPathsEnabled = 1), Developer
    Mode on (unprivileged symlinks), a second NTFS disk as D:;
  - the harness copied to D:\sync-chaos; then, in PowerShell:
      cd D:\sync-chaos; python -m synchaos --host --work D:\work --json D:\results.json
    port-windows-names, sec-remote-traversal and port-long-names carry their Windows checks;
    port-windows-ntfs (junctions, ADS, a file held open by Word, a root at D:\) is the guest's own,
    and moves from pending to runnable once the steps below exist in the harness: mklink /J, a
    process holding a file without FILE_SHARE_DELETE, a root at a drive root.
EOF
    exit 2 ;;
  *) sed -n '2,15p' "$0" >&2; exit 2 ;;
esac

arch="$(uname -m)"
case "$arch" in
  x86_64) img=debian-12-genericcloud-amd64.qcow2; qemu=qemu-system-x86_64; machine=(-machine q35,accel=kvm -cpu host) ;;
  aarch64) img=debian-12-genericcloud-arm64.qcow2; qemu=qemu-system-aarch64; machine=(-machine virt,accel=kvm -cpu host -bios /usr/share/qemu-efi-aarch64/QEMU_EFI.fd) ;;
  *) echo "no guest image for $arch" >&2; exit 2 ;;
esac
for t in "$qemu" cloud-localds curl sha512sum; do
  command -v "$t" >/dev/null || { echo "needs $t" >&2; exit 2; }
done
[ -w /dev/kvm ] || { echo "needs KVM (/dev/kvm writable)" >&2; exit 2; }

mkdir -p "$CACHE" "$OUT"
base="https://cloud.debian.org/images/cloud/bookworm/latest"
if [ ! -f "$CACHE/$img" ]; then
  curl -fsSL --connect-timeout 30 --speed-limit 1000 --speed-time 60 -A 'azul-supply-chain-gate (+https://github.com/fschutt/azul)' -o "$CACHE/$img.part" "$base/$img"
  curl -fsSL --connect-timeout 30 --speed-limit 1000 --speed-time 60 -A 'azul-supply-chain-gate (+https://github.com/fschutt/azul)' -o "$CACHE/SHA512SUMS" "$base/SHA512SUMS"
  want="$(grep " $img\$" "$CACHE/SHA512SUMS" | cut -d' ' -f1)"
  got="$(sha512sum "$CACHE/$img.part" | cut -d' ' -f1)"
  [ -n "$want" ] && [ "$want" = "$got" ] || { echo "the image's SHA-512 does not match SHA512SUMS" >&2; exit 1; }
  mv "$CACHE/$img.part" "$CACHE/$img"
fi

run="$(mktemp -d "$OUT/run.XXXXXX")"
trap 'rm -rf "$run"' EXIT
qemu-img create -q -f qcow2 -F qcow2 -b "$CACHE/$img" "$run/root.qcow2" 20G
for fs in ext4 xfs btrfs; do truncate -s 3G "$run/$fs.img"; done
printf '%s\n' "$@" >"$OUT/args.txt"
sed "s|@ARGS_FILE@|/mnt/results/args.txt|" "$HERE/user-data.yaml" >"$run/user-data"
printf 'instance-id: sync-chaos\nlocal-hostname: sync-chaos\n' >"$run/meta-data"
cloud-localds "$run/seed.iso" "$run/user-data" "$run/meta-data"

"$qemu" "${machine[@]}" -m "$MEM" -smp 4 -nographic -no-reboot \
  -drive file="$run/root.qcow2",if=virtio \
  -drive file="$run/seed.iso",media=cdrom \
  -drive file="$run/ext4.img",if=virtio,format=raw \
  -drive file="$run/xfs.img",if=virtio,format=raw \
  -drive file="$run/btrfs.img",if=virtio,format=raw \
  -virtfs local,path="$HARNESS",mount_tag=harness,security_model=none,readonly=on \
  -virtfs local,path="$OUT",mount_tag=results,security_model=mapped-xattr \
  -netdev user,id=n0 -device virtio-net-pci,netdev=n0 | tee "$OUT/console.log"

failed=0
for fs in ext4 xfs btrfs; do
  f="$OUT/$fs.json"
  [ -f "$f" ] || { echo "$fs: no results (see $OUT/console.log)"; failed=1; continue; }
  python3 - "$f" "$fs" <<'PY' || failed=1
import json, sys
runs = json.load(open(sys.argv[1]))["runs"]
bad = [r for r in runs if r["status"] == "fail"]
counts = {}
for r in runs:
    counts[r["status"]] = counts.get(r["status"], 0) + 1
print(sys.argv[2], counts)
for r in bad:
    print("  FAIL", r["id"], r["client"], " | ".join(r["messages"])[:300])
sys.exit(1 if bad else 0)
PY
done
exit "$failed"

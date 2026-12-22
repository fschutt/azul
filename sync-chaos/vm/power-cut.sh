#!/usr/bin/env bash
# power-cut.sh: the port-power-cut drill (the Linux round). A guest downloads 200 files of 256 KiB
# with the reference engine; the host kills QEMU in the middle (no flush, no shutdown: a power
# cut); the guest boots again from the same disk and checks that every file of the folder is the
# old or the new version, never empty or partial, then that one more pass finishes the work.
#
#   power-cut.sh [--after SECONDS]      when to cut (default 3)
#
# Needs what run-vm.sh needs. Passes when the second boot prints POWER-CUT OK.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
HARNESS="$(cd "$HERE/.." && pwd)"
LOCAL="$(cd "$HARNESS/.." && pwd)"
CACHE="${XDG_CACHE_HOME:-$HOME/.cache}/azlin/sync-chaos"
OUT="${SYNCCHAOS_VM_OUT:-$LOCAL/state/sync-chaos/vm}"
after=3
[ "${1:-}" = --after ] && after="$2"
img="$CACHE/debian-12-genericcloud-amd64.qcow2"
[ -f "$img" ] || { echo "run vm/run-vm.sh linux once first (it fetches and checks the image)" >&2; exit 2; }
mkdir -p "$OUT"
run="$(mktemp -d "$OUT/power.XXXXXX")"
trap 'rm -rf "$run"' EXIT
qemu-img create -q -f qcow2 -F qcow2 -b "$img" "$run/root.qcow2" 20G
truncate -s 2G "$run/data.img"

boot() { # phase
  cat >"$run/user-data" <<EOF
#cloud-config
users: [{name: chaos, sudo: "ALL=(ALL) NOPASSWD:ALL", shell: /bin/bash}]
packages: [python3, e2fsprogs]
bootcmd:
  - mkdir -p /mnt/harness /mnt/data
  - mount -t 9p -o trans=virtio,version=9p2000.L,ro harness /mnt/harness
runcmd:
  - [sh, -c, "[ \$(blkid -o value -s TYPE /dev/vdb) = ext4 ] || mkfs.ext4 -q -F /dev/vdb"]
  - mount /dev/vdb /mnt/data && chown chaos:chaos /mnt/data
  - su chaos -c "cd /mnt/harness && PYTHONPATH=/mnt/harness python3 vm/power-cut-guest.py $1 /mnt/data"
  - poweroff
EOF
  printf 'instance-id: power-%s\nlocal-hostname: sync-chaos\n' "$1" >"$run/meta-data"
  cloud-localds "$run/seed.iso" "$run/user-data" "$run/meta-data"
  qemu-system-x86_64 -machine q35,accel=kvm -cpu host -m 2048 -smp 2 -nographic -no-reboot \
    -drive file="$run/root.qcow2",if=virtio,cache=writeback \
    -drive file="$run/data.img",if=virtio,format=raw,cache=writeback \
    -drive file="$run/seed.iso",media=cdrom \
    -virtfs local,path="$HARNESS",mount_tag=harness,security_model=none,readonly=on \
    -netdev user,id=n0 -device virtio-net-pci,netdev=n0 >"$run/console-$1.log" 2>&1 &
  echo $!
}

pid="$(boot cut)"
# Wait until the guest says the download pass started, then cut the power.
for _ in $(seq 1 600); do
  grep -q "DOWNLOAD STARTED" "$run/console-cut.log" 2>/dev/null && break
  sleep 1
done
sleep "$after"
kill -9 "$pid"
wait "$pid" 2>/dev/null || true
echo "power cut $after s into the download"
pid="$(boot check)"
wait "$pid" || true
cp "$run"/console-*.log "$OUT/"
grep -q "POWER-CUT OK" "$run/console-check.log" && { echo PASS port-power-cut; exit 0; }
echo "FAIL port-power-cut (see $OUT/console-check.log)"; exit 1

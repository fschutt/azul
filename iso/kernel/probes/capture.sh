#!/usr/bin/env bash
# capture.sh: what a hardware profile is written from (iso/docs/RELEASES.md, "Adding a new server type").
# Run it as root in the provider's rescue system or a live Debian on the server itself; it prints one file
# with `== <section>` headers, which `azctl profile capture <file> --slug <slug>` reads. Serials, MAC addresses
# and UUIDs are cut out before anything is printed, so the file can leave the machine.
set -uo pipefail

section() { echo "== $1"; }
scrub() {
  sed -E \
    -e 's/(Serial Number|serial|UUID|Asset Tag|Part Number):.*/\1: (cut)/I' \
    -e 's/([0-9a-f]{2}:){5}[0-9a-f]{2}/xx:xx:xx:xx:xx:xx/Ig'
}

section "lspci -nnk";            lspci -nnk 2>&1
section "modalias";              for d in /sys/bus/pci/devices/*; do echo "$(basename "$d") $(cat "$d/modalias" 2>/dev/null)"; done
section "/proc/cpuinfo";         cat /proc/cpuinfo
section "dmidecode";             dmidecode -t system,bios,baseboard,processor,memory 2>&1 | scrub
section "efi";                   if [ -d /sys/firmware/efi ]; then echo uefi; ls /sys/firmware/efi; else echo bios; fi
section "lsblk";                 lsblk -d -o NAME,SIZE,ROTA,TRAN,MODEL 2>&1
section "smartctl --scan";       smartctl --scan 2>&1
section "ethtool";               for i in /sys/class/net/*; do n="$(basename "$i")"; [ "$n" = lo ] && continue; echo "-- $n"; ethtool -i "$n" 2>&1; ethtool "$n" 2>&1 | grep -E 'Speed|Link detected|Port'; done
section "ipmi";                  ls /dev/ipmi* 2>&1
section "watchdog";              for w in /sys/class/watchdog/*; do echo "$(basename "$w") $(cat "$w/identity" 2>/dev/null)"; done
section "dmesg";                 dmesg 2>/dev/null | grep -iE 'firmware|microcode|edac|ipmi|ttyS|tco|wdt|megaraid|mpt3sas|ahci|nvme' | scrub

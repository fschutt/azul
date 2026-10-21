# Hardware probes (§8.1)

The bare-metal x86 kernel (`kernel/sx65.config`, the provider-neutral target for the rented server) carries
the drivers for whatever board, controller and NIC the provider delivers, and nothing else: every driver
left in is boot time and attack surface. No provider documents a rented server's board well enough to narrow
that list on paper, so it is narrowed on the first real server, and on every server after it (the kernel
carries the union of the probes).

## The probe

Boot a rescue system or a live Linux on the server (iDRAC virtual media, KVM-over-IP, or the provider's
rescue image) and run:

```sh
H=probe-$(dmidecode -s system-product-name | tr ' /' '--')-$(date +%F).txt
lspci -nnk > "$H"
lsmod >> "$H"
dmidecode >> "$H"
cat /proc/cpuinfo >> "$H"
ls /sys/firmware/efi >> "$H" 2>&1
lsblk -d -o NAME,SIZE,ROTA,TRAN,MODEL,SERIAL >> "$H"
lsscsi >> "$H" 2>&1
dmesg | grep -i -e watchdog -e tco -e ahci -e sas -e megaraid -e nvme -e eno -e enp -e eth >> "$H"
```

Commit the output here under that name, then narrow the fragment from it:

1. **CPU vendor** (`/proc/cpuinfo`): `CPU_SUP_INTEL` or `CPU_SUP_AMD`, the matching `X86_MCE_*`, the EDAC
   driver for the board, the temperature sensor (`CORETEMP` or `K10TEMP`).
2. **The NIC** (the `[0200]` line of `lspci -nnk`): keep the `Kernel driver in use`, drop the rest. A driver
   that needs firmware (`request_firmware` in its source, an entry in linux-firmware's WHENCE) gets it
   embedded; prefer a card whose driver needs none. A 10 Gbit/s port is required from stage 0 on, so the
   fragment keeps the Intel 10G drivers (`ixgbe`, `i40e`) until a probe says which; `bnxt`, `mlx5` and
   Realtek's `r8169` (needs `rtl_nic/*` firmware) only when a probe shows one.
3. **The storage controller** (`[0100]`, `[0106]`, `[0107]`): with AHCI every disk is a plain `/dev/sdX` and
   `ahci` is all that is needed; a SAS HBA is `mpt3sas`; a RAID controller in "non-RAID" mode is
   `megaraid_sas`, where SMART needs the controller's own pass-through and the disk cache policy is a
   controller setting. Ask the provider for HBA mode before ordering (monetization5.md §10.1).
4. **The disks** (`lsblk`): `ROTA=1`, `TRAN`, the models. Enterprise CMR only; an SMR model or one with
   pending sectors is refused at admission. The SSD's model, for its power-loss protection.
5. **The watchdog** (dmesg): `iTCO_wdt` on Intel chipsets, `sp5100_tco` on AMD, or the BMC's; keep that one.
6. **Console and boot mode:** `/sys/firmware/efi` present means UEFI (the image boots both). A screen
   console (iDRAC, KVM-over-IP) wants the VT, the VGA text console and the EFI framebuffer with
   `console=tty0` last on the command line; a serial one `console=ttyS0,115200`.
7. **The boot disk:** the SSD (on the T640 also the metadata log and the disk indexes), or the first HDD
   with the rest of it as `azlin-data0`.

Then rebuild the kernel (`azctl build --kernels --target sx65`), boot the server from it, and keep
`azctl test kernel` green.

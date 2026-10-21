# Hardware probes (§8.1)

**The stage-0 server is not an SX65:** it is a Dell PowerEdge T640 at Rack Rental (monetization5 §10.1). Its
target `t640` (`../t640.config`) takes its driver list from Dell's documentation: the HBA330 (mpt3sas) or a PERC
in HBA mode (megaraid_sas), ahci, Broadcom (bnxt_en, tg3) and Intel (ixgbe, i40e, ice) NICs, the C620's iTCO
watchdog. Probe the first one to narrow it: boot the `t640` ISO, or any live Linux, from the iDRAC's virtual
media, run the commands below (add `lspci -nnk | grep -i -A3 -e sas -e raid -e ethernet` for the HBA and the
10 Gbit/s NIC), and commit the output here as `t640.txt`. The SX65 notes below are kept for the block store's
Hetzner servers.

Hetzner does not document the SX65's NIC or mainboard. Boot the rescue system of the first one
(`azctl node rescue <node>`, or Robot -> Rescue before `node provision`) and run:

```sh
lspci -nnk > sx65-2.txt
lsmod >> sx65-2.txt
dmidecode >> sx65-2.txt
cat /proc/cpuinfo >> sx65-2.txt
ls /sys/firmware/efi >> sx65-2.txt 2>&1
lsblk -d -o NAME,SIZE,ROTA,TRAN,MODEL,SERIAL >> sx65-2.txt
dmesg | grep -i -e sp5100 -e igb -e e1000 -e nvme >> sx65-2.txt
```

Commit the output here as `sx65-2.txt` and narrow `kernel/sx65.config`'s driver list to it.

## Until the probe exists (researched 2026-10-10, TRIAL17)

- **Disks.** Hetzner's SX line table lists the SX65-2 as 4 x 16 TB SATA HDD with no NVMe; SX65-1
  and SX65-3 add 2 x 1 TB NVMe to 4 x 22 TB HDD
  (https://docs.hetzner.com/robot/dedicated-server/server-lines/sx-server/). So on an SX65-2 the
  image goes onto one HDD and `provision-rescue.sh` makes the rest of it `azlin-data0`
  (`BOOT_DATA=1`); `CONFIG_BLK_DEV_NVME` is in the fragment for the NVMe variants.
- **Board and NIC.** Hardware probes of Hetzner SX65s show an ASRockRack B565D4-V1L with an
  onboard Intel I210 (8086:1533), driver `igb`, "works" (https://linux-hardware.org/?probe=e091800dc0,
  https://linux-hardware.org/?probe=a363492ad6; the board discussed at
  https://forum.level1techs.com/t/asrock-rack-b565d4-v1l-am4-odm-oem-hetzner-server-mobo/252375).
  `igb` loads no firmware (no `request_firmware` in igb_main.c; no igb entry in linux-firmware's
  WHENCE). Third-party evidence, not Hetzner's: hence `e1000e` stays as a safety net.
- **10G.** Hetzner sells a "10 Gbit Intel Network Card" and a "10 Gbit Uplink"
  (https://docs.hetzner.com/robot/dedicated-server/dedicated-server-hardware/price-server-addons/)
  without naming the chip: `ixgbe` and `i40e`. With the 10G uplink the Robot firewall is not
  available (https://docs.hetzner.com/robot/dedicated-server/network/10g-uplink/), so `azctl
  firewall` cannot protect ports 7000 and 9100 there.
- **Left out:** `r8169` (Realtek; needs `rtl_nic/*` firmware embedded), `mlx5` (no Mellanox card
  is offered for the SX line), Broadcom `bnxt` (no evidence of one in an SX65).
- **Watchdog:** the FCH SMBus device (1022:790b) binds `sp5100_tco` in the probes above.
- **Console:** there is no BMC; Hetzner's KVM console (on request) is VGA + USB
  (https://docs.hetzner.com/robot/dedicated-server/maintainance/kvm-console/). The sx65 kernel has
  the VT, the VGA text console and the EFI framebuffer, and `console=tty0` last on its command line.
- **Boot mode:** not documented for the SX65; Hetzner deploys newer models UEFI-only
  (https://docs.hetzner.com/robot/dedicated-server/operating-systems/uefi/). The image boots both.

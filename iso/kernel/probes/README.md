# Hardware probes (§8.1)

**The stage-0 server is a Dell PowerEdge T640 at Rack Rental** (monetization5 §10.1). Its hardware profile
`t640-x86-v4-xfs12disk` (`../profiles/t640-x86-v4-xfs12disk.toml` and `.config`, a draft) is built into the x86
image `generic-x86-v1` and takes its driver list from Dell's documentation: the HBA330 (mpt3sas) or a PERC in HBA
mode (megaraid_sas), ahci, Broadcom (bnxt_en, tg3) and Intel (ixgbe, i40e, ice) NICs, the C620's iTCO watchdog.
Probe the first one to confirm it: boot the x86 ISO, or any live Linux, from the iDRAC's virtual media, run
`capture.sh` as root (`azctl profile capture <file> --slug t640-x86-v4-xfs12disk` reads its output and writes the
confirmed profile), and for the record the commands below (add `lspci -nnk | grep -i -A3 -e sas -e raid -e
ethernet` for the HBA and the 10 Gbit/s NIC). Run

```sh
lspci -nnk > t640.txt
lsmod >> t640.txt
dmidecode >> t640.txt
cat /proc/cpuinfo >> t640.txt
ls /sys/firmware/efi >> t640.txt 2>&1
lsblk -d -o NAME,SIZE,ROTA,TRAN,MODEL,SERIAL >> t640.txt
lspci -nnk | grep -i -A3 -e sas -e raid -e ethernet >> t640.txt
dmesg | grep -i -e tco -e wdt -e edac -e megaraid -e mpt3sas >> t640.txt
```

and commit the output here as `t640.txt`. What a fragment for it has to cover, each checked
against the probe rather than assumed:

- **CPU vendor:** Intel (`CONFIG_CPU_SUP_INTEL`), with its machine-check and memory-error
  reporting (`X86_MCE_INTEL`, an `EDAC` driver for its memory controller).
- **Disks:** the PERC controller in HBA mode (`megaraid_sas` or `mpt3sas`, by the card): a
  RAID-mode controller hides the per-disk failure domain the design depends on.
- **Watchdog:** the chipset's TCO device (`iTCO_wdt`); init kicks it.
- **NIC:** the 10 Gbit/s card the order names, and no driver that needs firmware embedded.
- **Console:** the iDRAC's virtual console and serial-over-LAN.
- **Boot mode:** UEFI or BIOS as the machine is set up; the image boots both.

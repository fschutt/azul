# Hardware probes (§8.1)

Hetzner does not document the SX65-2's NIC or mainboard. Rent one, boot the rescue system and run:

```sh
lspci -nnk > sx65-2.txt
lsmod >> sx65-2.txt
dmidecode >> sx65-2.txt
cat /proc/cpuinfo >> sx65-2.txt
ls /sys/firmware/efi >> sx65-2.txt 2>&1
```

Commit the output here as `sx65-2.txt` and derive `kernel/sx65.config`'s driver list from it. Until then
the fragment carries the likely candidates (`igb`, `e1000e`, `r8169`, and `ixgbe`, `i40e`, `mlx5_core`
for the 10G uplink). `r8169` wants firmware blobs for some revisions: add them with
`CONFIG_EXTRA_FIRMWARE` once the probe names the chip.

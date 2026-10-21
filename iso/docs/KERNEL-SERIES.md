# Which kernel series the image follows: 7.2 stable or 6.18 longterm

Status: evaluation, not performed. The image pins 7.2.12 (stable). This page says what moving to
the 6.18 longterm line would change and cost, so the decision can be made on facts.

## Why the question comes up

7.2 is a stable series of the mainline line. kernel.org stops fixing a stable series a few weeks
after the next one opens, and 7.3 opened on 2026-10-18. When 7.2 drops off `releases.json`,
`azctl build check-inputs` reports the series as end of life (`ctl/inputs.rs`, `kernel_latest`)
and `local/security/build/r-build-03-pinned-inputs.sh` fails. From then on, staying patched
means moving to 7.3: a new series every two to three months, each time with a new `.config`
resolution, a new boot test round and the regressions a fresh series brings.

A longterm series (6.18 on 2026-10-21, with 6.12, 6.6, 6.1, 5.15 and 5.10 below it) gets fixes
for years. Staying patched becomes a patch bump inside one series: `azctl build bump-kernel`
with the next 6.18.y, the same config, the same driver set.

## What changes in the configuration

The configuration is not a full `.config`. It is a set of fragments applied on top of
`allnoconfig` (`image/build.sh`, `KCONFIG_ALLCONFIG`), and the build fails when a requested
`=y` option does not take effect. So a series change cannot silently lose an option: an option
that 6.18 does not know, or knows under another name, stops the build with
`fragment option ... did not take effect`. That check is the migration's acceptance test.

- `kernel/common.config` (166 lines). Everything in it is old, stable Kconfig: the syscall
  surface (`IO_URING=n`, `NAMESPACES=n`, `CGROUPS=n`, `BPF_SYSCALL` absent), XFS, VFAT, netfilter
  with nf_tables, BBR and fq, virtio, `KEXEC_FILE`, `EFI_STUB`, the hardening set
  (`STRICT_KERNEL_RWX`, `RANDOMIZE_BASE`, `STACKPROTECTOR_STRONG`). None of these was introduced
  after 6.18. Expected change: none, confirmed by the build's own check.
- `kernel/cloud-x86.config` (28 lines): KVM guest, 8250 serial, CMOS RTC, the i6300esb
  watchdog. All present in 6.18. Expected change: none.
- `kernel/qemu-arm64.config` (20 lines): PL011, PL031, PL061, PSCI, the generic PCI host,
  virtio-mmio. All present in 6.18. Expected change: none.
- `kernel/sx65.config` (53 lines): the Ryzen 7 3700X (Zen 2) and the B565D4-V1L board.
  `EDAC_AMD64`, `SENSORS_K10TEMP`, `SP5100_TCO`, AHCI, NVMe, `IGB` (Intel I210), `E1000E`,
  `IXGBE`, `I40E`, the VGA and EFI framebuffer consoles. Zen 2 and the I210 are years older
  than 6.18; every one of these drivers is in 6.18. Expected change: none.

The one place a difference is plausible is where 7.x renamed or split an option that a
fragment names. The build's check finds that on the first run; the fix is the fragment line.

## What it costs

- One kernel build per target (`azctl build --kernels --images --target <t>`) and one boot
  round (`azctl test kernel --target <t>`, 5 of 5 expected) on the Linux build host, for
  `cloud-x86`, `qemu-arm64` and `sx65`. The SX65 needs a real machine for the driver check,
  which `kernel/probes/README.md` already asks for.
- `r-build-01-kernel-config` (51 checks) re-run against the built 6.18 configs.
- The `KEXEC_FILE` hand-over across series: a node on 7.2 kexecs into a 6.18 kernel once. That
  is the ordinary upgrade path (`init/upgrade.rs`), but it should be part of the boot round:
  stage a 6.18 release on a 7.2 node and check it comes back.
- The CVE matching in `check-inputs` is series-agnostic (it matches announced files against
  `out/<target>.files.txt`), so it keeps working unchanged.
- In return, the recurring cost of a series migration every few months becomes a patch bump.

## What 6.18 gives up

Hardware and features merged after 6.18. Nothing in the three targets depends on them today.
A future target with very new hardware would be the reason to reconsider.

## Recommendation

Move to 6.18 longterm in its own unit, before 7.2 is marked end of life: change the kernel pin
(`azctl build bump-kernel 6.18.<latest>`: given a version it fetches that series' signed sums
from kernel.org's `v6.x` directory and rewrites every copy of the pin), build all three targets, fix any fragment line the build
names, and run the boot round above. `kernel_latest` then follows 6.18.y, which is what a server
image wants.

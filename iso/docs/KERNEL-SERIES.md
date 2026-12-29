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
- `kernel/x86.config` (the x86 platform: KVM guest, 8250 serial, CMOS RTC) and
  `kernel/arm64.config` (PL011, PL031, PL061, PSCI, the generic PCI host, virtio-mmio). All present
  in 6.18. Expected change: none.
- `kernel/profiles/<slug>.config`, one per hardware profile: the QEMU watchdog for the VMs, and the
  T640's draft (EDAC_SKX, MEGARAID_SAS, SCSI_MPT3SAS, TIGON3, BNXT, I40E, IXGBE, IPMI, iTCO, the VGA
  console, FW_LOADER for the microcode). Written against the series in use, so 6.18 or 7.2 is the
  same work for them.

One thing is new in 7.2 and missing in 6.18: Landlock's rules for UDP ports (version 10 of Landlock,
`WITH_UDP` in `libs/syscalls/src/reach.rs`). s3d and logship of the image do not start without them,
so a move to 6.18 needs a decision about UDP first. The build does not see this: the option
`CONFIG_SECURITY_LANDLOCK` exists in both.

The one place a difference is plausible is where 7.x renamed or split an option that a
fragment names. The build's check finds that on the first run; the fix is the fragment line.

## What it costs

- One kernel build per image line (`azctl build --kernels --images --image <line>`) and one boot
  round (`azctl test kernel --profile <slug>`, 5 of 5 expected) on the Linux build host, for
  `qemu-x86-v1-virtio` and `qemu-arm64-v80-virtio`; the T640 needs the real machine for the driver
  check, which `kernel/probes/capture.sh` asks for.
- `r-build-01-kernel-config` (51 checks) re-run against the built 6.18 configs.
- The `KEXEC_FILE` hand-over across series: a node on 7.2 kexecs into a 6.18 kernel once. That
  is the ordinary upgrade path (`init/upgrade.rs`), but it should be part of the boot round:
  stage a 6.18 release on a 7.2 node and check it comes back.
- The CVE matching in `check-inputs` is series-agnostic (it matches announced files against
  `out/images/<line>/files.txt`), so it keeps working unchanged.
- In return, the recurring cost of a series migration every few months becomes a patch bump.

## What 6.18 gives up

Hardware and features merged after 6.18. Nothing in the three targets depends on them today.
A future target with very new hardware would be the reason to reconsider.

## Recommendation

Move to 6.18 longterm in its own unit, before 7.2 is marked end of life: change the kernel pin
(`azctl build bump-kernel 6.18.<latest>`: given a version it fetches that release's tarball and its
detached maintainer signature from kernel.org's `v6.x` directory, checks the signature with `gpgv` against the
keys in `iso/kernel/keys/` (Greg Kroah-Hartman's; a release another maintainer signed needs that key added to
`KERNEL_SIGNERS` first) and rewrites every copy of the pin with the SHA-256 of the tarball that verified), build all three targets, fix any fragment line the build
names, and run the boot round above. `kernel_latest` then follows 6.18.y, which is what a server
image wants.

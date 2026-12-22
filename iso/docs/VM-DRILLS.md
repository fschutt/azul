# VM drills: the final run on the Linux PC

The v1 store's drills that need real kernels, real block devices and links between datacenters run
on the Linux PC (x86_64, 16 GB, KVM), in one command, from a fresh clone of azul-apps `main`:

```sh
git clone <azul-apps> && cd azul-apps
local/vm-drills.sh                    # every drill in order, about 5 hours
local/vm-drills.sh --only pull,errors # some of them
local/vm-drills.sh --list
```

Every drill prints `PASS` or `FAIL` per check with its evidence, keeps its whole output in
`local/state/vm-drills/<time>/<drill>.log`, and the summary (`summary.txt` there) lists every FAIL;
the exit code is their number. Send back `summary.txt` and the logs of the failed drills.

## Prerequisites

The first drill (`prereqs`) checks them and says what is missing. The host side is the Linux
setup's: `sudo local/linux-sudo-setup.sh` installs the packages and the groups, and
`local/linux-preflight.sh` (which `prereqs` runs first) names what is still missing; the table
lists what the drills need beyond it.

| What | Why | Install (Debian, Ubuntu, Mint) |
|---|---|---|
| x86_64 Linux, KVM (`/dev/kvm`, the user in group `kvm`) | the VMs boot the x86 image (`generic-x86-v1`) under KVM | `sudo adduser $USER kvm`, log in again |
| 16 GB of memory | four VMs of 2.5 GB at stage 1' | - |
| 40 GB free | the inputs (~2 GB), kernels, ISOs, VM disks | - |
| rustup | `iso/rust-toolchain.toml` pins Rust 1.100.1; rustup installs it on the first build | https://rustup.rs |
| qemu-system-x86_64, zstd, python3, curl, git | the VMs, the blank data disks, the scripts | `sudo apt install qemu-system-x86 zstd python3 curl git` |
| docker | the kernels and images build in the pinned Debian container (`image/Dockerfile`) | `sudo apt install docker.io`, `sudo adduser $USER docker` |
| sqld | the control plane of the local stack | the `libsql-server-x86_64-unknown-linux-gnu` release of tursodatabase/libsql, on PATH |
| sudo, nftables, iproute2 (tc), cgroup v2 | `net.sh`'s links between datacenters: a cgroup per datacenter, nftables marks by the sending cgroup and the target port, tc `htb` + `netem` on `lo` (and the kernel's `sch_netem`, `sch_htb`, `cls_fw`, `nft_socket`) | `sudo apt install nftables iproute2`; cgroup v2 is the default since Ubuntu 21.10 |

The script asks for the sudo password once (`sudo -v`).

## The drills

| Drill | What it does | What must hold (each a PASS line) | About |
|---|---|---|---|
| `prereqs` | checks the host | the table above | seconds |
| `build` | `cargo build -p azctl -p azinit`, `azctl build fetch`, `azctl build --image-binaries --kernels --images --image generic-x86-v1` | the x86 image (`iso/out/images/generic-x86-v1/`) and the blank data disks in `iso/out` | 30 min |
| `t640` | `azctl build --kernels --images --image generic-x86-v1`, `azctl test kernel --profile t640-x86-v4-xfs12disk` | every option of the x86 image's merged fragments (`kernel/common.config`, `kernel/x86.config`, every x86 profile's, the T640's `kernel/profiles/t640-x86-v4-xfs12disk.config` among them) survives `allnoconfig` (the build fails otherwise); `kernel`, `iso`, `disk.img.zst`, `kernel.config` in `iso/out/images/generic-x86-v1/`; the kernel boots under KVM with the T640's consoles (its log on COM2) and a blank data disk, `/health` answers, the image is under 15 MB, the built config is as specified, the power button stops it cleanly | 20 min |
| `stage0` | `local/up.sh --vms --stage0`: one VM, 12 virtual disks | 12 burn-ins pass and the 4+2 map is signed and applied; every node holds the map's epoch; `azctl test e2e --vms --no-up` green; the off-site copy's lag under a minute; `backup export` and `backup drill` through the throwaway secrets repo; `azctl check` exits 0 | 25 min |
| `pull` | `disk.sh pull n1 azlin-data5` under the soak, then `disk.sh plug` and `azctl disk rescan n1` | the probe fails the disk within 60 s, no crash; every PG back at 6 of 6; the rescan takes the disk back under its map id (init lets go of the dead mount and mounts the disk again); it serves again; every PG at 6 of 6 and settled (the copies made meanwhile deleted); the node's log says it took the disk back; the soak checker clean | 30 min |
| `errors` | `disk.sh errors n1 azlin-data3 2048 read` (QEMU blkdebug: EIO on the reads of the disk's volumes; the VM restarts), two looks of the disk monitor | the node boots with the erroring disk; no disk without errors is advised to drain (before the fix, ten of eleven were); no server-wide page for one disk's errors; the soak checker clean | 25 min |
| `throttle` | `disk.sh throttle n1 azlin-data7 1048576` for two minutes | the node stays healthy; the soak checker clean | 5 min |
| `latency` | `disk.sh throttle n1 azlin-data9 0 4` (four I/Os a second: its reads wait in the guest's kernel) under the soak; the disk monitor looks every 8 s through the node's test hook | the monitor advises draining the disk for being slower than its siblings after its run of outlier samples (the process stack's `drain-on-latency` with real latency instead of an injected delay); the disk drains to no live shard; every PG at 6 of 6; the soak checker clean | 40 min |
| `slowstart` | `[dev] start_delay_secs = 150` in the stage 0 node's node.toml (the VM restarts), then `start_step_budget_secs = 20` with `start_delay_secs = 300` | the node reaches serving after the pause and init's log has no `answered nothing` line (its admin port answers 503 with the step for the whole start, so the liveness probe never takes the start for hung: before, a start of more than 150 s was killed in a loop); the node says it paused; a step past its budget ends the node's own start (`for more than 20 s (its budget)`) and init saw `s3d exit 70` (the release's fault, counted toward the rollback; an exit of the environment is 75 and is not); without the knobs the node serves again | 10 min |
| `stage1` | `drills/growth.sh --to 1`: `azctl dev add-server --dc dc2` and `dc3`, `server adopt`, `server confirm`, `map rule three-dcs-one-server`, `map apply`, net.sh links of 10 Gbit/s and 2 ms | every node at the new epoch; every PG at 6 of 6; the bytes moved within 10 % of `map plan`'s; the layout survives a dead disk; the soak checker clean | 40 min |
| `netem` | the links growth.sh made; a one-way cut dc1 -> dc3 for a minute, then heal | net.sh shows the datacenters; tc's netem is on `lo`; every PG at 6 of 6 after the heal | 10 min |
| `dcloss` | `drills/dc-loss.sh dc3 --minutes 8` | the watcher opens `dc-loss`; nothing below 4 of 6 on the other servers; after the return the substitutes move home and every PG is at 6 of 6; the soak checker clean | 20 min |
| `upgrade` | a dev image of the x86 line, the local build as the artifact (`image import-ci --dir`, `image sign --dev` with the dev key's passphrase, `image upload`, `image verify`, `image activate`), `azctl rollout start` over the three servers | every server reports the new release (each kexecs it); each went into maintenance for its reboot (the v1 gate sets the flag from two servers on, so the others rebuild nothing meanwhile); none is left in maintenance; every PG at 6 of 6 | 30 min |
| `restore` | `local/up.sh --vms` (the 2+1 block layout, three VMs), `azctl test e2e --vms --no-up --only token` | the token suite green, with "restore as of a time brings a deleted object back (D38)" and its run with every node's clock 2 s behind the host's (the process stack runs both in the CI e2e) | 15 min |

## What the process stack on the Mac proved already

The same faults through the fault layer on the process stack (`azctl test chaos --store --processes`):
the pulled and returning disk (`disk-returns`), the failed disk left out of the passes, the drain
advice's cap and the server-wide page (unit tests of the bound), the burn-in record that reaches
Turso at once, the filled bays taking their share, the power cut while writes are unsynced, the
snapshot damaged on one device. The VM drills add what only a kernel shows: an XFS that shuts down
under a pulled SCSI disk and its mount let go of, blkdebug's EIO, QEMU's throttle, real links
between datacenters, kexec.

`smr-disk-refused` has no VM drill: a VM's disks are QEMU's, so the node reports them as virtual
and admission takes them at full weight whatever model they name (what QEMU says about rotation
and TRIM says nothing about the media). The process stack proves the refusal with a disk that names
a known SMR model (`azctl test chaos --store --processes --only smr-disk-refused`), the unit tests
of `admit_model` cover every rule, and the first real server shows it at `server confirm`.

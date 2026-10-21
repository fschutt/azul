# Azlin Storage: the server side

Everything under `iso/` is the storage node, the operator CLI, the token server and the Workers of
[PLAN.md](PLAN.md). The storage design (the cluster map, 4+2 across disks, the stages, the off-site copy,
hardware and prices) is [planning/monetization5.md](../planning/monetization5.md), the authority where the
two disagree. The core code is shared; `azctl` links `azinit` as a library.

| Program | Build | What |
|---|---|---|
| `azinit` as PID 1 | image (musl, static, `crates/azinit`) | the image's init (§4.8): mounts, network, the firewall, disks, watchdog, supervises s3d |
| `azinit s3d` | image and host | the storage node: control cache, the shard store, erasure coding, the cluster map, the metadata group, the S3 API, the off-site copier (`dev up` starts it as processes) |
| `azctl <command>` | host (`crates/azctl`, Linux / macOS / Windows) | the operator CLI |
| `azctl token` | host | the token server, natively (production: the Worker under `azworker/token`) |
| `azctl lb` / `azctl proxy` | host with `dev` | the local load balancer of §10 and the fault proxy |
| `azctl init` | host | the interactive first-time setup (Turso URL, keys, secrets repo), secrets to the OS keychain |
| `azworker/token`, `azworker/watcher` | wasm32 (`worker-build`) | the Cloudflare Workers: token server (D54) and the watcher (§7.8) |

## The storage

Stage 0 is one server in one datacenter: 12 disks, 4+2 Reed-Solomon over 4 MiB chunks with one shard per
disk (the failure domain is the disk), a write acked at 5 of 6 fsynced shards, placement by a signed,
versioned cluster map, and an asynchronous off-site copy of the ciphertext on Hetzner Storage Boxes over
WebDAV. The pick is a Rack Rental T640: 12 x 16 TB on "No RAID", 64 GB, a 240 GB enterprise SSD for the
metadata log and the disk indexes, 10 Gbit/s, about EUR 514 a month, cancelable monthly; the goal is about
100 users and raised capital before spending more. Stage 0+ fills the free bays (17 disks); then 3 servers
in 1 datacenter, 3 in 3, 3 x 2, 3 x 3, 4 datacenters; two servers is skipped on purpose. Every step is a new
signed map, nothing is re-encoded. Turso is the operator's control plane only; customer metadata is
client-encrypted in the bucket. Used disks: enterprise CMR only, admission, then a 3-4 day burn-in. Hetzner
cannot supply this hardware; it stays a candidate for the overflow block of small VMs and holds the off-site
copy. The why and the numbers: monetization5.md §2, §4, §6 and §9.

## Documentation

| Document | What |
|---|---|
| [../planning/monetization5.md](../planning/monetization5.md) | the storage design: map, parity modes, ack rule, repair, disks, store, metadata, stages, hardware, prices |
| [PLAN.md](PLAN.md) | everything else (decisions D1-D61, §1-§18), with the deviation table in §17 |
| [NEXT.md](NEXT.md) | what is left and what is known to be red |
| [docs/GETTING-STARTED.md](docs/GETTING-STARTED.md) | build, the local environment, first-time setup of a real environment, where things are |
| [docs/HARDCODED.md](docs/HARDCODED.md) | every value fixed in code that a local stack or another operator has to replace |
| [docs/COMMANDS.md](docs/COMMANDS.md) | every `azctl` command with every flag (generated from `--help`) |
| [docs/AZCTL-JSON.md](docs/AZCTL-JSON.md) | `azctl --json`: the envelope, the error kinds, every command's document (the AzCtl GUI's contract) |
| [docs/RUNBOOKS.md](docs/RUNBOOKS.md) | daily operation, secrets, the first server, blocks, a dead server, moving a node or a bucket, disks, overflow, DSA, a hacked user, outages |
| [docs/STORE-V2-P0.md](docs/STORE-V2-P0.md) | what to measure on the first server before the store's defaults are fixed |
| [docs/RELEASES.md](docs/RELEASES.md) | build, sign, publish and roll out a release; rollback |
| [docs/AZDRIVE-INTEGRATION.md](docs/AZDRIVE-INTEGRATION.md) | what AzDrive needs (the `azlin-client` crate), "S3 over iroh" |
| [docs/TESTING.md](docs/TESTING.md) | every test suite, the chaos catalogue, reading a failure, the manual CI workflows |

## Build

```sh
cd iso
cargo build -p azctl -p azinit --features azctl/dev,azinit/dev   # the host CLI and the node binary with the dev extras
cargo test --workspace --features azctl/dev,azinit/dev           # unit tests
./target/debug/azctl build fetch             # pinned inputs into ~/.cache/azlin/build (kernel, Limine, Zig, sqld, crates)
./target/debug/azctl build --all             # every artifact into iso/out/ (D59); --offline builds from the cache (D60)
```

`azctl build` is the one build entry point: natively on Linux, inside the pinned Debian container
(`image/Dockerfile`, Docker / colima / OrbStack) on macOS. CI (`.github/workflows/iso.yml`) calls the same
commands. Toolchains and inputs are pinned by version and SHA-256 (PLAN.md §8.4; `rust-toolchain.toml`,
`crates/azctl/src/ctl/build.rs`, `image/build.sh`).

## Run locally

```sh
./target/debug/azctl dev up --processes      # sqld (fake Turso, JWT auth), a 3-node 2+1 test block, the token server, the load balancer
./target/debug/azctl dev up --processes --nodes 1 --layout 4+2 --disks-per-node 12   # stage 0: one node, 12 disks under the 4+2 map, the WebDAV stand-in for the copy
./target/debug/azctl dev status
./target/debug/azctl test e2e --processes --no-up   # the acceptance suites against the running cluster
./target/debug/azctl dev logs --node n2
./target/debug/azctl dev down --wipe
curl -s -X POST 127.0.0.1:8081/v1/drives -H 'content-type: application/json' -d '{"tier":"100GB","name":"Azlin Storage"}'   # a drive the way AzDrive makes one
```

`azctl test e2e --processes` on its own brings the environment up, runs every suite and tears it down. It
needs `sqld` (`AZLIN_SQLD=/path/to/sqld`, `azctl build fetch --only sqld`, or `turso dev` in `PATH`). State
lives in `iso/dev/state/` (never committed). `--vms` boots the same nodes as QEMU VMs from the built kernel.
The whole stack with the Workers, the relay and the apps' database is [`local/`](../local/README.md).

## The CLI

The full list with every flag is [docs/COMMANDS.md](docs/COMMANDS.md); `--json` turns any command's text
into one JSON document ([docs/AZCTL-JSON.md](docs/AZCTL-JSON.md), what the AzCtl GUI in `apps/azctl` reads),
and every paid or destructive command shows its plan with `--dry-run`. The groups are:

```
azctl init | config | schema apply                      setup (keys to the keychain, Turso URL, secrets repo)
azctl block | node | bucket | key | creds | revoke     the fleet and its tenants
azctl map | server | disk | site                        the cluster map: rule and epochs, servers, disks (add, burn-in, replace, drain), sites
azctl status | logs | report | disks | repair | check | scrub | capacity | trace | watch | alerts   operating it (§7)
azctl offsite | backup | verify | canary                the off-site copy, the Turso export, end-to-end checks
azctl connections | net | speed | selftest              who is connected, DNS and reachability, throughput, an object end to end
azctl secrets ...                                       the age-encrypted secrets repo (D26)
azctl cert | lb | dns                                   the block certificate (Let's Encrypt), the Cloudflare LB and DNS
azctl hetzner | block order | node provision|reset|rescue|replace | firewall | vswitch   Hetzner's Robot and Cloud, for the overflow block (--dry-run prints the calls)
azctl release | rollout | rollback                      releases and upgrades (docs/RELEASES.md)
azctl bucket move | overflow | incident | link | voucher | trial report | reports | payments | prices | drives | finance | authority | audit
azctl dev up|down|status|logs                           the local environment (§10)
azctl test e2e|chaos|sim|cli|kernel|providers|differential|s3tests|overflow|warp|gui|release|client
azctl build [--all] | build fetch | build check-inputs  the artifacts (D59, D60)
```

Secrets `azctl` keeps in the OS keychain (macOS Keychain, Secret Service, Windows Credential Manager; an
argon2id + XSalsa20-Poly1305 file with `AZLIN_KEYCHAIN_PASSPHRASE` where no keychain exists):
`<env>/turso-token`, `<env>/jwt-seed`, `<env>/token-master`, `<env>/block/<name>/box-secret`,
`<env>/node/<name>/admin-token`, `<env>/discord-webhook`, `<env>/alert-webhook`, `<env>/healthchecks-ping`.
`AZLIN_SECRET_<ENV>_<NAME>` environment variables override them (CI).

## Image, kernel, upgrades

`azctl build --kernels --images` produces per target the kernel with the static `azinit` as its initramfs,
the Limine hybrid ISO (BIOS + UEFI), the raw GPT disk image for `dd` (ESP with slots A/B) and blank data
disks. The targets are `qemu-arm64` (the local VMs on Apple silicon), `cloud-x86` (cloud VMs, the local VMs
elsewhere) and one provider-neutral bare-metal x86 target for the rented server; the code and the generated
help still call that one `sx65`, and its driver list is narrowed on the first real server
([kernel/probes/README.md](kernel/probes/README.md)). `init` (PID 1) mounts, logs to kmsg, reads `node.toml`
from fw_cfg, the ESP or a cloud VM's metadata service, brings up the network, applies the node's own firewall
(nftables; on by default, the local stack turns it off), mounts the `azlin-data*` XFS disks, kicks the
watchdog and supervises `s3d` as uid 1000; the power button or SIGTERM drains and powers off.

`azctl rollout start v2` sets `desired_release` canary first; the node waits for the gate (peers ready,
nothing missing, its repair done, every placement group whole under the current map), verifies the release's
`SHA256SUMS` and signature, drains and hands over to `init`, which kexecs into the other ESP slot; ten healthy
minutes make it the cold-boot default. `rollout halt`, `rollback <version>`; process mode re-executes instead
of kexec. Releases: [docs/RELEASES.md](docs/RELEASES.md).

## The first server

One bare-metal server with 12 data disks and the SSD, booting our ISO from the provider's console (iDRAC
virtual media on the T640). Before ordering, get the provider's written answers to monetization5.md §0.3
question 7 (HBA mode, the disk and SSD models, that the console boots our ISO, inbound traffic, adding
disks). The same layout runs locally (`azctl dev up --processes --nodes 1 --layout 4+2 --disks-per-node 12
&& azctl test e2e --processes --no-up`, or `local/up.sh --stage0`). Bringing it up and everything after is
[docs/RUNBOOKS.md](docs/RUNBOOKS.md); what to measure on the box first is
[docs/STORE-V2-P0.md](docs/STORE-V2-P0.md).

## Layout

```
crates/azlin-proto   types shared with the token server and the Workers: control rows, the cluster map, Hrana client,
                     credentials, Raft entries, SigV4, the S3 request builder, paging rules, releases, vouchers
crates/azlin-token   the token server logic (native and Worker);  crates/azlin-tax  the tax engine (docs/TAX-PLAN.md)
crates/azinit        the node: init (PID 1: firewall, disks, watchdog, upgrade) and s3d (control, store, ec, map, pg,
                     meta, raft, s3, offsite, disklife, burnin, repair, status)
crates/azctl         the control plane: ctl, the native token server, lb and the fault proxy (dev)
crates/azlin-client  what AzDrive links: signup, credentials, S3 with failover, CAS, parallel transfers, iroh transport
schema/              control.sql (the admin plane, §4.6, plus the token server's tables), tax.sql
image/               Dockerfile, build.sh, mkiso.sh, mkdisk.sh, mkdata.sh, mkxfs.sh, limine.conf, provision-rescue.sh
kernel/              config fragments per target, probes/, initramfs.list
azworker/            token (the production token server) and watcher (paging, dead-man's switch, status.json), workers-rs
fixtures/            recorded provider answers (Hetzner, Cloudflare, ACME, Turso) for `azctl test providers`
docs/, dev/state/ (ignored), out/ (ignored)
```

## What the node does

- **Control plane** (§4.6): polls Turso every 10 s, caches `control-cache.json` on the first data disk,
  serves from it when Turso is down, refuses writes once it is older than 24 h. Never in the request path.
- **Map, store, disks** (monetization5.md §2, §6, §7): placement is a function of chunk id and map, a new
  signed epoch moves shards in the background; append-only volumes per disk with a per-disk index, BLAKE3
  needle headers, group commit (the knobs are estimates until docs/STORE-V2-P0.md is run); disks pass
  admission, burn-in, hourly SMART, drain, retire, replace; a dead disk heals into the others' free space.
- **Erasure coding**: 4 MiB chunks, Reed-Solomon 4+2, a write acked at 5 of 6 fsynced shards on 5 different
  disks; the 3-node `2+1` block of `dev up` is a test layout.
- **Metadata** (monetization5.md §8): one Raft group (openraft 0.9), its log on the SSD; `meta.db` (SQLite,
  WAL) keeps every version as a tombstone for the retention window; snapshots by `VACUUM INTO`.
- **The off-site copy** (monetization5.md §9.3): committed objects go as ciphertext over WebDAV, minutes
  behind, never part of the ack; `azctl offsite` shows the lag, repairs a chunk or restores a server from it.
- **S3** (§6): s3s 0.17, temporary credentials verified statelessly against the block-secret epochs,
  conditional PUT/GET, multipart, copy by reference, ListObjectsV2; `x-azlin-error`, `Retry-After`,
  `x-azlin-alt-endpoints` on every error.
- **Admin, repair, reporting** (§5, §7): `/health` and `/admin/*` behind the firewall's `admin_from`;
  placement groups below 6 shards are rebuilt 4-of-6 first; tombstones purged per bucket window (D48);
  heartbeats, events and SMART to Turso, compacted daily into rollups and the `azlin-ops` bucket.

## Tests

```sh
cargo test --workspace --features azctl/dev,azinit/dev   # unit tests
azctl test e2e --processes                               # the acceptance suites (azdrive, metadata, multipart, token, aws, rclone)
azctl test cli                                           # every operator command against the dev environment (stage 0 included)
azctl test chaos --processes --quick                     # the quick chaos scenarios under load, invariants I1-I9
azctl test chaos --processes --scenario rolling-upgrade  # one scenario; --list prints the catalogue
azctl test sim --seeds 1000                              # the deterministic simulation (turmoil)
azctl test kernel                                        # boots the built kernel in QEMU
```

Every suite, the chaos catalogue, how to read a failure and the manual CI workflows (`iso.yml`,
`iso-nightly.yml`, `iso-weekly.yml`, `iso-kernel-check.yml`, `iso-release.yml`; all `workflow_dispatch`)
are in [docs/TESTING.md](docs/TESTING.md).

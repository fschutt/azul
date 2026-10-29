# Azlin Storage: the server side

Everything under `iso/` is the storage node, the operator CLI, the token server and the Workers. The storage
design is storage v1 ([monetization5.md](../planning/monetization5.md)): servers with about 12 HDDs boot our
image, a signed cluster map places 4+2 shards, and the first stage is one server with an off-site copy.
[PLAN.md](PLAN.md) is the design around it: the control plane, the S3 front, the token server, upgrades and the
security model, with the stage ladder and every decision. What is built and
proven is [STATUS.md](STATUS.md), what is left [NEXT.md](NEXT.md), and the map of every document is the
[Docs map](../README.md#docs-map).

Three programs; the core code is shared, `azctl` links `azinit` as a library, and the azctl CLI is a thin
command line over the azctl library (`crates/azctl/src/lib.rs`), which the AzCtl GUI (`apps/azctl`) links too:

| Program | Build | What |
|---|---|---|
| `azinit` as PID 1 | image (musl, static, `crates/azinit`) | the image's init: mounts, network, disks (and formatting a blank one), watchdog, logs, supervises s3d |
| `azinit s3d` | image and host | the storage node: the map, the shard store, the metadata group, ingest, repair, the off-site copy, the S3 API (`dev up` starts it as processes) |
| `azctl <command>` | host (`crates/azctl`, Linux / macOS / Windows) | the operator CLI; `azctl ctl <command>` is the same |
| `azctl token` | host | the token server, natively (production: the Worker under `azworker/token`) |
| `azctl lb` / `azctl proxy` / `azctl acme-mock` | host with `dev` | the local load balancer, the fault proxy, the local ACME stand-in |
| `azctl init` | host | the interactive first-time setup (Turso URL, keys, secrets repo), secrets to the OS keychain |
| `azworker/token`, `azworker/watcher` | wasm32 (`worker-build`) | the Cloudflare Workers: the token server and the watcher |

The node runs one of two stores. The **v1 store** (placed by the cluster map) is the production design;
the **block store** (blocks of 3 or 6 servers, one piece per server, PLAN.md D4) came first and is still
the default of `azctl dev up` and `local/up.sh`. A node runs the v1 store once a signed map names its disks.

## Build

```sh
cd iso
cargo build -p azctl -p azinit --features azctl/dev,azinit/dev   # the host CLI and the node binary with the dev extras
cargo test --workspace --features azctl/dev,azinit/dev           # unit tests
./target/debug/azctl build fetch             # pinned inputs into ~/.cache/azlin/build (kernel, Limine, Zig, sqld, xfsprogs, crates)
./target/debug/azctl build --all             # every artifact into iso/out/; --offline builds from the cache
```

`azctl build` is the one build entry point: on Linux it runs natively, on macOS the kernels and images run
inside the pinned Debian container (`image/Dockerfile`, Docker / colima / OrbStack). The CI workflows
(`.github/workflows/iso*.yml`) call the same commands; they are manual and not run, every suite runs locally.

Pinned versions: Rust 1.99.1 (`rust-toolchain.toml`), kernel 7.2.12, Limine 12.9.4, Zig 0.17.0 /
cargo-zigbuild 0.23.4, sqld 0.24.32, xfsprogs 7.2.1, Debian trixie-20261020-slim. The SHA-256 of every input
is in `crates/azctl/src/ctl/build.rs`, `image/build.sh` and `image/mkxfs.sh`.

## Run locally

Stage 0, the production layout (one node, 4+2 over 12 directory disks, the WebDAV stand-in as the off-site
target, every disk burned in and a one-server map signed and applied):

```sh
./target/debug/azctl dev up --processes --nodes 1 --layout 4+2 --disks-per-node 12
./target/debug/azctl --env dev check                 # "is everything OK?"
./target/debug/azctl test e2e --processes --no-up    # the acceptance suites against the running node
./target/debug/azctl dev down --wipe
```

`--vms` instead of `--processes` boots the node in QEMU from `iso/out/` (`azctl build --kernels --images`
first). Without `--nodes 1 --layout 4+2`, `dev up` starts the block store (2+1 on three nodes). It needs
`sqld` (`AZLIN_SQLD=/path/to/sqld`, or `azctl build fetch --only sqld`, or `turso dev` in `PATH`). State
lives in `iso/dev/state/` (never committed). [docs/GETTING-STARTED.md](docs/GETTING-STARTED.md) has the
details and the fully local stack with the apps.

Create a drive the way AzDrive does:

```sh
curl -s -X POST 127.0.0.1:8081/v1/drives -H 'content-type: application/json' -d '{"tier":"100GB","name":"Azlin Storage"}'
```

The answer carries `drive` (for `drives.json`), `credentials` (for the keyring), `failover`, `nodes` and the
`drive_token`. `--base-url <url>` on `azctl token` is the address clients reach the server at (`pay_url`, a
drive's `account_url`; default `http://<--listen>`, which `dev up` passes), `--issuer-year <yyyy>` the year
of new issuer keys: the Worker's `BASE_URL` and `ISSUER_YEAR` vars. `--issuer-keys <file>` gives it the
blind-RSA issuer keys `azctl token keys --file` made (the Worker's `ISSUER_KEYS`); the server never makes one.

## The CLI

The full list with every flag is [docs/COMMANDS.md](docs/COMMANDS.md); `--json` turns any command's text
into one JSON document ([docs/AZCTL-JSON.md](docs/AZCTL-JSON.md), what the AzCtl app in `apps/azctl` reads),
and every paid or destructive command shows its plan with `--dry-run`. The groups:

```
azctl init | config | schema apply                      setup (keys to the keychain, Turso URL, secrets repo)
azctl map | server | disk | check | repair | scrub       storage v1: the cluster map, servers and disks, "is everything OK?", repair
azctl offsite | backup                                  the off-site copy, Turso's backup and restore drill
azctl status | logs | report | disks | trace | reports | alerts | watch   operating it
azctl connections | net | speed | selftest              who is connected, DNS and reachability, throughput, an object end to end
azctl secrets | cert | node-config                      the age-encrypted secrets repo, TLS, runtime knobs
azctl prices | payments | voucher | finance             price ladders, payments, vouchers and cash, the books
azctl drives | revoke | link | incident | authority     customers: bans, revocations, public links, incidents, authority requests
azctl release | rollout | rollback                      releases and upgrades (docs/RELEASES.md)
azctl block | node | bucket | site | overflow | lb | dns | providers | firewall   the block store's fleet, and the providers
azctl dev up|down|status|logs|...                       the local environment
azctl test e2e|chaos|sim|soak|cli|kernel|client|gui|... the test suites (docs/TESTING.md)
azctl build [--all] | build fetch | build check-inputs  the artifacts
```

Secrets `azctl` keeps in the OS keychain (macOS Keychain, Secret Service, Windows Credential Manager; an
argon2id + XSalsa20-Poly1305 file with `AZLIN_KEYCHAIN_PASSPHRASE` where no keychain exists):
`<env>/turso-token`, `<env>/jwt-seed`, `<env>/token-master`, `<env>/block/<name>/box-secret`,
`<env>/node/<name>/admin-token`, `<env>/map-key`, `<env>/inventory-key`, `<env>/discord-webhook`,
`<env>/alert-webhook`, `<env>/healthchecks-ping`. `AZLIN_SECRET_<ENV>_<NAME>` environment variables
override them (CI).

## Image and kernel

`azctl build --kernels --images` (Linux, or inside the Debian container on macOS) produces one image per arch
(`generic-x86-v1`, `generic-arm64-v80`, in `out/images/<line>/`), carrying the drivers of every hardware profile
of that arch (`kernel/profiles/`): the kernel with the static `azinit` (and a static `mkfs.xfs`) as its
initramfs, the Limine hybrid ISO (BIOS + UEFI), the raw GPT disk image for `dd` (BIOS boot partition, ESP
`AZLINESP` with slots A/B and `limine.conf`), the signed-to-be manifest, and blank data disks. The profiles are
`qemu-arm64-v80-virtio` and `qemu-x86-v1-virtio` (the local VMs), and the drafts `kvm-x86-v3-virtio` and
`t640-x86-v4-xfs12disk` (the stage-0 server, [NEXT.md](NEXT.md)); see [docs/RELEASES.md](docs/RELEASES.md). `init` (PID 1) mounts, logs to kmsg
and Turso, reads `node.toml` from fw_cfg, the ESP or a cloud metadata service, runs DHCP or a static setup,
SNTP, mounts the `azlin-data*` XFS disks (and formats a blank disk when s3d asks), kicks the watchdog and
supervises `s3d` as uid 1000; the power button or SIGTERM drains and powers off.

## Upgrades

`azctl rollout start v2` sets `desired_release`, canary first. The node sees it on its next control poll,
waits for its gate, fetches the release's `SHA256SUMS` and signature, verifies them against the
compiled-in keys (`AZLIN_RELEASE_PUBKEY`, plus `dev.release_pubkeys` in node.toml), downloads its target's
kernel, checks the SHA-256, drains for 60 s and hands over: `init` writes the kernel into the other ESP slot,
records the pending promotion and kexecs. After ten healthy minutes on the new slot `init` makes it the
cold-boot default; a boot from the old slot with a promotion pending is logged as a rollback. `rollout halt`
freezes everything, `rollback <version>` points every node back. In process mode the node re-executes
itself with the new release label instead of kexec (chaos `rolling-upgrade`, `bad-release`,
`upgrade-panic`, `upgrade-hang`, `mixed-versions`); the real kexec has not run yet. Building, signing and
publishing a release is [docs/RELEASES.md](docs/RELEASES.md).

## The first server

The sequence (accounts, a release, `server add`, the virtual-media boot, burn-in, `map apply`, TLS, the
token Worker, prices) is [docs/RUNBOOKS.md](docs/RUNBOOKS.md) "The first server (stage 0)". It has not run
on real hardware yet.

## Layout

```
crates/azlin-proto   types shared with the token server, the Workers and the client: control rows, the cluster map and
                     placement, needles, receipts, shard RPCs, Raft entries, SigV4, alerts, prices and the ladder, ACME
crates/azlin-token   the token server logic (native and Worker): drives, tokens, checkouts, vouchers, cash, TLS renewal
crates/azlin-tax     the books: VAT, OSS, jurisdictions, the SKR04 ledger, year-end, ELSTER and DATEV files
crates/azinit        the node: init (PID 1), s3d (map, store, meta, ingest, pg, offsite, burn-in, s3, status), util
crates/azctl         the control plane: ctl, the native token server, lb, the fault proxy and the test suites (dev)
crates/azlin-client  what AzDrive links: signup, credentials, S3 with failover, CAS, parallel transfers, iroh transport
schema/control.sql   the control plane's tables (and the token server's); schema/tax.sql the books'
image/               Dockerfile, build.sh, mkiso.sh, mkdisk.sh, mkdata.sh, mkxfs.sh, limine.conf, provision-rescue.sh
kernel/              config fragments per target, probes/ (build.sh writes the initramfs list)
azworker/token       the production token server (workers-rs)
azworker/watcher     paging, dead-man's switch, status.json
fixtures/            recorded provider and Cloudflare answers for `azctl test providers` (one folder per type)
fuzz/                cargo-fuzz targets
releases/<tag>/      SHA256SUMS of every prepared release (committed; made by the first `release prepare`)
docs/                getting started, commands, runbooks, releases, testing, prices, payments, taxes
dev/state/           local state (ignored)
out/                 build artifacts (ignored)
```

## What the node does (v1 store)

- **Control plane:** polls Turso every 10 s (2 s in dev), caches `control-cache.json` on the first data disk,
  serves from the cache when Turso is down and refuses writes once the cache is older than 24 h. It verifies
  every cluster map against the anchored map key, remembers the newest epoch and refuses forks and rollbacks.
- **Shard store:** per disk, preallocated volume files with append-only needles (v2 header, BLAKE3 and
  per-64-KiB block hashes), a per-disk index on the SSD (rebuildable from the needles, copied to a data disk),
  group commit, a receipt signed after `fdatasync`; a liveness probe reads each disk every 15 s.
- **Writes (mode b):** a node takes the S3 upload, cuts 4 MiB chunks, codes 4+2 and sends the six shards to
  the disks the map names; the metadata group commits the object once five receipts satisfy the rule.
- **Metadata group:** Raft (openraft 0.9) over bucket -> object -> chunk list, sessions, quota on stored bytes;
  its log double-written on the SSD, verified snapshots, checked on open.
- **Repair:** the placement-group engine heals groups at 4 of 6 before 5 of 6, within disk and link budgets;
  light and deep scrub; maintenance compaction.
- **Disk lifecycle:** admission (SMR and RAID controllers refused), burn-in only on an empty disk, a signed
  burn-in record without which a disk takes no shard, SMART monitoring and drain advice.
- **Off-site copy:** committed ciphertext and metadata snapshots to a WebDAV target at another provider,
  single-chunk repair and whole-server restore from it.
- **S3:** s3s 0.17 with temporary credentials verified statelessly, long-lived keys, revocations, read-only and
  banned drives; conditional PUT/GET, multipart, ListObjectsV2; `x-amz-request-id` on every error,
  `x-azlin-error` on Azlin's own refusals, `Retry-After` and `x-azlin-alt-endpoints` only with the transient ones.
- **Reporting:** heartbeats (`node_status`), folded and rate-limited events (`node_events`), the hardware
  report (`node_inventory`), disk states and burn-in records, SMART; the kernel log, init's and s3d's go to
  Turso. `/admin/status`, `/admin/logs`, `/admin/pg/status`, `/admin/disks/life` on the admin port.
- **The admin port** (9100, open only to `admin_from`) speaks TLS only. Its certificate carries the node's
  own Ed25519 identity, and azctl (and AzCtl, which links it) takes no other: it reads the key from the
  node's `nodes` row, checks that row's signature against the token-master generations the keychain pins,
  and refuses a certificate with any other key. There is no CA, no name check and no plain HTTP. The bearer
  token (`Authorization: Bearer`, kept in the operator's keychain) lives 90 days from node.toml's
  `admin_token_set_at`; every accepted answer names its start and end (`azlin-admin-token-set-at`,
  `azlin-admin-token-expires-at`). Once a third of its life has passed, the next azctl command that reaches
  the node rotates it (`POST /admin/admin-token`, as `azctl secrets rotate node-admin` does); one that
  expired anyway is answered 401 `azlin-admin-token: expired`, and azctl renews it with a renewal the token
  master signs (the keychain may ask). A leaked old token renews nothing. RUNBOOKS.md, "Rotating keys" and
  "The control plane's certificate is refused", has the operator's side.

## Tests

```sh
cargo test --workspace --features azctl/dev,azinit/dev   # unit tests
azctl test e2e --processes                               # the acceptance suites (azdrive, metadata, multipart, token, aws, rclone)
azctl test chaos --store --processes --scenario <name>   # one v1 scenario (--list prints the catalogue)
azctl test sim --store --stage 0 --seeds 50              # the deterministic simulation of the v1 store
azctl test soak --minutes 240                            # hours of random faults under a checker
azctl test kernel                                        # boots the built kernel in QEMU
```

The v1 store's tests are [docs/STORAGE-TESTS.md](docs/STORAGE-TESTS.md); every suite, the block store's
chaos catalogue and how to read a failure are in [docs/TESTING.md](docs/TESTING.md).

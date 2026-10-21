# Azlin Storage: the server side

Everything under `iso/` is the storage node, the operator CLI, the token server and the Workers of
[PLAN.md](PLAN.md). Three programs (X23; the core code is shared, `azctl` links `azinit` as a library):

| Program | Build | What |
|---|---|---|
| `azinit` as PID 1 | image (musl, static, `crates/azinit`) | the image's init (§4.8): mounts, network, disks, watchdog, supervises s3d |
| `azinit s3d` | image and host | the S3 node: control cache, volumes, erasure coding, Raft, the S3 API (`dev up` starts it as processes) |
| `azctl <command>` | host (`crates/azctl`, Linux / macOS / Windows) | the operator CLI (`ctl`); `azctl ctl <command>` is the same |
| `azctl token` | host | the token server, natively (production: the Worker under `azworker/token`) |
| `azctl lb` / `azctl proxy` | host with `dev` | the local load balancer of §10 and the fault proxy |
| `azctl init` | host | the interactive first-time setup (Turso URL, keys, secrets repo), secrets to the OS keychain |
| `azworker/token`, `azworker/watcher` | wasm32 (`worker-build`) | the Cloudflare Workers: token server (D54) and the watcher (§7.8) |

## Documentation

| Document | What |
|---|---|
| [docs/GETTING-STARTED.md](docs/GETTING-STARTED.md) | build, the local environment, the fully local stack (the `local` profile), first-time setup of a real environment, where things are |
| [docs/HARDCODED.md](docs/HARDCODED.md) | every value fixed in code that a local stack or another operator has to replace, what replaces it, what is still open |
| [docs/COMMANDS.md](docs/COMMANDS.md) | every `azctl` command with every flag (generated from `--help`) |
| [docs/AZCTL-JSON.md](docs/AZCTL-JSON.md) | `azctl --json`: the envelope, the error kinds, every command's document, the plan / confirm / run of the paid and destructive commands (the AzCtl GUI's contract) |
| [docs/RUNBOOKS.md](docs/RUNBOOKS.md) | daily operation, secrets, the first SX65, adding a block, a dead server, moving a node or a bucket, adding disks, overflow, DSA, a hacked user, trial exit, outages |
| [docs/RELEASES.md](docs/RELEASES.md) | build, sign, publish and roll out a release; what the node and `init` do; rollback |
| [docs/AZDRIVE-INTEGRATION.md](docs/AZDRIVE-INTEGRATION.md) | what AzDrive needs (the `azlin-client` crate and its tests), "S3 over iroh" and whether it is faster |
| [docs/TESTING.md](docs/TESTING.md) | every test suite, the chaos catalogue, reading a failure, the manual CI workflows |
| [PLAN.md](PLAN.md) | the design (decisions D1-D60, §1-§18), with the deviation table in §17 |
| [NEXT.md](NEXT.md) | what is left and what is known to be red |

## Build

```sh
cd iso
cargo build -p azctl -p azinit --features azctl/dev,azinit/dev   # the host CLI and the node binary with the dev extras
cargo test --workspace --features azctl/dev,azinit/dev           # unit tests
./target/debug/azctl build fetch             # pinned inputs into ~/.cache/azlin/build (kernel, Limine, Zig, sqld, crates)
./target/debug/azctl build --all             # every artifact into iso/out/ (D59); --offline builds from the cache (D60)
```

`azctl build` is the one build entry point: on Linux it runs natively, on macOS the kernels and images run
inside the pinned Debian container (`image/Dockerfile`, Docker / colima / OrbStack). CI calls the same
commands (`.github/workflows/iso.yml`).

Pinned versions (§8.4): Rust 1.99.1 (`rust-toolchain.toml`), kernel 7.2.12, Limine 12.9.4, Zig 0.17.0 /
cargo-zigbuild 0.23.4, sqld 0.24.32, Debian trixie-20261020-slim. The SHA-256 of every input is in
`crates/azctl/src/ctl/build.rs` and `image/build.sh`.

## Run locally (phase 0, §10)

```sh
./target/debug/azctl dev up --processes      # sqld (fake Turso, JWT auth), 3 x s3d, the token server, the load balancer
./target/debug/azctl dev status
./target/debug/azctl test e2e --processes --no-up   # the acceptance suites against the running cluster
./target/debug/azctl dev logs --node n2
./target/debug/azctl dev down --wipe
```

`azctl test e2e --processes` on its own brings the environment up, runs every suite and tears it down. It
needs `sqld` (`AZLIN_SQLD=/path/to/sqld`, or `azctl build fetch --only sqld`, or `turso dev` in `PATH`).
State lives in `iso/dev/state/` (never committed).

Create a drive the way AzDrive does:

```sh
curl -s -X POST 127.0.0.1:8081/v1/drives -H 'content-type: application/json' -d '{"tier":"100GB","name":"Azlin Storage"}'
```

The answer carries `drive` (for `drives.json`), `credentials` (for the keyring), `failover`, `nodes` and the
`drive_token`. `azctl token --long-lived` returns a long-lived key with `{"type":"keyring"}` instead, for
today's AzDrive (§10.1). `--base-url <url>` is the address clients reach the server at (`pay_url`, a
drive's `account_url`; default `http://<--listen>`, which `dev up` passes), `--issuer-year <yyyy>` the year
of new issuer keys - the Worker's `BASE_URL` and `ISSUER_YEAR` vars. `--issuer-keys <file>` gives it the
blind-RSA issuer keys `azctl token keys --file` made (the Worker's `ISSUER_KEYS`); the server never makes one.

## The CLI

The full list with every flag is [docs/COMMANDS.md](docs/COMMANDS.md); `--json` turns any command's text
into one JSON document ([docs/AZCTL-JSON.md](docs/AZCTL-JSON.md), what the AzCtl GUI in `apps/azctl` reads),
and every paid or destructive command shows its plan with `--dry-run`. The groups are:

```
azctl init | config | schema apply                      setup (keys to the keychain, Turso URL, secrets repo)
azctl block | node | bucket | key | creds | revoke     the fleet and its tenants
azctl status | logs | report | disks | repair | capacity | trace | reports | watch   operating it (§7)
azctl connections | net | speed | selftest                who is connected, DNS and reachability, throughput, an object end to end
azctl secrets ...                                       the age-encrypted secrets repo (D26)
azctl block order | node provision|reset|rescue|replace | hetzner | lb | dns   Hetzner and Cloudflare (--dry-run prints the calls)
azctl release | rollout | rollback                      releases and upgrades (docs/RELEASES.md)
azctl site | disk | node move|set-site                     sites, placement, draining, disks at runtime (§7.14)
azctl bucket move | overflow | incident | link | voucher | verify | trial report
azctl dev up|down|status|logs                           the local environment (§10)
azctl test e2e|chaos|sim|cli|kernel|providers|differential|s3tests|overflow|warp|gui|release
azctl build [--all] | build fetch | build check-inputs  the artifacts (D59, D60)
```

Secrets `ctl` keeps in the OS keychain (macOS Keychain, Secret Service, Windows Credential Manager; an
argon2id + XSalsa20-Poly1305 file with `AZLIN_KEYCHAIN_PASSPHRASE` where no keychain exists):
`<env>/turso-token`, `<env>/jwt-seed`, `<env>/token-master`, `<env>/block/<name>/box-secret`,
`<env>/node/<name>/admin-token`, `<env>/discord-webhook`, `<env>/alert-webhook`, `<env>/healthchecks-ping`. `AZLIN_SECRET_<ENV>_<NAME>` environment variables
override them (CI).

## Image and kernel (M1)

`azctl build --kernels --images` (Linux, or inside the Debian container on macOS) produces per target the
kernel with the static `azctl` as its initramfs (`cloud-x86.bzImage`, 8.9 MB), the Limine hybrid ISO
(`cloud-x86.iso`, 12 MB, BIOS + UEFI), the raw GPT disk image for `dd` (`cloud-x86.img.zst`: BIOS boot
partition, ESP `AZLINESP` with slots A/B and `limine.conf`) and the blank data disks. `init` (PID 1)
mounts, logs to kmsg, reads `node.toml` from fw_cfg, the ESP or Hetzner's metadata service, runs DHCP or
the static /32 setup, SNTP, mounts `azlin-data*` XFS disks, kicks the watchdog and supervises `s3d` as
uid 1000; the power button or SIGTERM drains and powers off.

## Upgrades (M7)

`azctl rollout start v2` sets `desired_release` canary first, one node per block. The node (`azinit
s3d`) sees it on its next control poll, waits for the gate (every peer ready and not draining, no
missing piece in the block, its own repair done, rollouts not halted), fetches the release's
`SHA256SUMS` and signature, verifies them against the compiled-in keys (`AZLIN_RELEASE_PUBKEY`, plus
`dev.release_pubkeys` in node.toml), downloads its target's kernel (`azlin.target=` on the kernel
command line), checks the SHA-256, drains for 60 s and hands over: `/run/azlin/next/ready` tells `init`
to write the kernel into the other ESP slot (`azlin.slot=`), record the pending promotion, load it with
`kexec_file_load` and kexec. After ten healthy minutes on the new slot `init` makes it the cold-boot
default (`default_entry` in `limine.conf`); a boot from the old slot with a promotion pending is logged
as a rollback. `rollout start` waits for each node (`--wait-secs`, `--soak-secs`) before the next;
`rollout halt` freezes everything, `rollback <version>` points every node back. In process mode the node
re-executes itself with the new release label instead of kexec, which is what `azctl test chaos
--scenario rolling-upgrade` (and `bad-release`, `upgrade-panic`, `upgrade-hang`, `mixed-versions`)
exercise. Building, signing and publishing a release is [docs/RELEASES.md](docs/RELEASES.md).

## The first SX65 (trial runbook)

One server is enough to boot the image and run the suites against real hardware; a `1+0` block has no
redundancy and is for testing only (the trial block is 3 x SX65-2 with `2+1`, §7.13). The same layout
runs locally: `azctl dev up --processes --nodes 1 --layout 1+0 && azctl test e2e --processes --no-up`
passes every suite. The sequence (order, build, publish, `block create`, `node provision`, `lb sync`,
a test bucket, `verify`) is [docs/RUNBOOKS.md](docs/RUNBOOKS.md) "The first SX65"; the other runbooks
there cover adding blocks and disks, dead servers, moving nodes and buckets, overflow, DSA notices,
hacked users and outages.

## Layout

```
crates/azlin-proto   types shared with the token server and the Workers: control rows, Hrana client, credentials,
                     Raft entries, SigV4, the S3 request builder, paging rules, releases, vouchers
crates/azlin-token   the token server logic (native and Worker)
crates/azinit        the node: init (PID 1), s3d (control, store, ec, meta, raft, cluster, s3, repair, status), util
crates/azctl         the control plane: ctl, the native token server, lb and the fault proxy (dev)
crates/azlin-client  what AzDrive links: signup, credentials, S3 with failover, CAS, parallel transfers, iroh transport
schema/control.sql   the admin plane (§4.6) plus the token server's tables
image/               Dockerfile, build.sh, mkiso.sh, mkdisk.sh, mkdata.sh, limine.conf, provision-rescue.sh
kernel/              config fragments per target, probes/, initramfs.list
azworker/token       the production token server (workers-rs)
azworker/watcher     paging, dead-man's switch, status.json
fixtures/            recorded Hetzner / Cloudflare answers for `azctl test providers`
releases/<tag>/      SHA256SUMS of every prepared release (committed)
docs/                getting started, commands, runbooks, releases, testing
dev/state/           local state (ignored)
out/                 build artifacts (ignored)
```

## What the node does

- **Control plane** (§4.6): polls Turso every 10 s (2 s in dev), caches `control-cache.json` on the first
  data disk, unseals the block key and the block-secret epochs in memory, serves from the cache when Turso
  is down and refuses writes once the cache is older than 24 h.
- **Store** (§4.5): append-only volume files per disk, 64-byte needle headers with BLAKE3, one writer thread
  per disk with group commit (5 ms / 8 MiB), torn tails truncated on open, cold volumes numbered from
  `0x8000_0000`, fault hooks for the chaos tests.
- **Erasure coding** (§4.2): 4 MiB chunks, k+m Reed-Solomon (`reed-solomon-simd`), parity rotating over the
  slots, a write needs k+m-1 fsynced pieces (2 of 3, 5 of 6).
- **Metadata** (§4.4): one Raft group per block (openraft 0.9); the state machine is `meta.db` (SQLite, WAL)
  with every version kept as a tombstone for the retention window, refcounted chunks shared by copies;
  the log in `raft.db`; snapshots by `VACUUM INTO`, streamed as files.
- **S3** (§6): s3s 0.17 with temporary credentials verified statelessly against the block-secret epochs,
  long-lived keys from the cache, revocations, read-only and blocked objects; conditional PUT/GET,
  multipart, copy by reference, ListObjectsV2 with delimiters and tokens; `x-azlin-error`, `Retry-After`,
  `x-azlin-alt-endpoints`, `x-amz-request-id` on every error.
- **Health and admin** (§7.2): `/health` on the S3 and the admin port, `/admin/status`, `/admin/logs`,
  `/admin/fault` (dev), `/admin/retention`, `/admin/drain`.
- **Repair** (§5): a node rebuilds its missing or corrupt pieces from its peers at 50 MB/s; the leader's
  retention tick flags, cools and purges tombstones per bucket window (D48) and executes restore
  requests queued by the token server (D38).
- **Reporting** (§7.8): heartbeats every 30 s (`node_status`), events folded and rate-limited
  (`node_events`), hourly SMART (`disk_health`, ATA PASS-THROUGH over SG_IO), block stats every 5 min.
  The leader compacts once a day: raw rows stay 3 days, then `event_rollups` / `stats_rollups` /
  `disk_health_daily`, and the day's raw events go as brotli NDJSON to the `azlin-ops` bucket
  (`event_archives`). `/admin/compact` runs it on demand.

## Tests

```sh
cargo test --workspace --features azctl/dev,azinit/dev   # unit tests
azctl test e2e --processes                               # the acceptance suites (azdrive, metadata, multipart, token, aws, rclone)
azctl test cli                                           # every operator command against the dev environment
azctl test chaos --processes --quick                     # the quick chaos scenarios under load, invariants I1-I9
azctl test chaos --processes --scenario rolling-upgrade  # one scenario; --list prints the catalogue
azctl test sim --seeds 1000                              # the deterministic simulation (turmoil)
azctl test kernel                                        # boots the built kernel in QEMU
```

Every suite, the chaos catalogue, how to read a failure and the manual CI workflows (`iso.yml`,
`iso-nightly.yml`, `iso-weekly.yml`, `iso-kernel-check.yml`, `iso-release.yml`; all `workflow_dispatch`)
are in [docs/TESTING.md](docs/TESTING.md).

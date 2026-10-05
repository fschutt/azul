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

Pinned versions (§8.4): Rust 1.99.0 (`rust-toolchain.toml`), kernel 7.2.9, Limine 12.9.2, Zig 0.17.0 /
cargo-zigbuild 0.23.4, sqld 0.24.32, Debian trixie-20260918-slim. The SHA-256 of every input is in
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
today's AzDrive (§10.1).

## The CLI

```
azctl init [--non-interactive]                      first-time setup (prompts; secrets to the keychain)
azctl config show | set <key> <value>               e.g. config set secrets.repo git@...:azlin-secrets.git
azctl --env trial|live schema apply                 apply schema/control.sql
azctl block create --name b1 --endpoint URL --layout 2+1|4+2 [--backend local|remote-s3]
azctl block list | block secret-rotate --block b1
azctl node add --block b1 --slot 0 --name n1 --cluster-addr host:7000 --public-url https://n1.s3.azlin.io [--out node.toml]
azctl node list
azctl bucket create --name d-x --block b1 --quota 1TB [--canary] [--retention-days 90]
azctl bucket list | set <name> --read-only true | delete <name>
azctl key create --bucket d-x --perms rw --expires 365d | key revoke <id>
azctl creds --bucket d-x                            temporary credentials minted by ctl (tests, curl)
azctl revoke <drive> [--member <m>]                 immediate cut-off (nodes poll revocations)
azctl node-config <key> <value>                     runtime knobs read on every poll (delete_rate_per_10s, retention_interval_secs)
azctl jwt --access rw|ro [--dev]                    an sqld-style JWT from the environment's signing seed
azctl status [b1]                                   fleet overview: health, repair, capacity, releases, open pages
azctl logs [-f] [--node n2] [--level warn] [--since 24h|30d] [--raw]   events; --node adds the live ring; --raw the archives
azctl report [--discord]                            the daily report (§7.8)
azctl disks | repair b1 | capacity | reports [all|decide <id> <text> --block] | trace <request-id>
azctl watch [--dry-run] [--interval 300]            the watcher natively (pages to Discord, dead-man's ping)
azctl secrets init|edit|get|set|list|push|rotate|add-recipient   the age-encrypted secrets repo (D26)
azctl block order --type sx65-2 --locations fsn1 --count 3 [--uplink-10g] [--dry-run]
azctl node provision <server> --block b2 --slot 0 [--image-url URL] [--data-disk /dev/sdb ...]   a Robot server
azctl node provision <name> --cloud cx32 --block b9 --slot 0      creates the Hetzner Cloud server first
azctl node reset|rescue <node> | node replace <old> <server>      Robot or Cloud, found by the node's IP
azctl hetzner status | lb sync | dns rdns             (--dry-run prints the calls; tests replay iso/fixtures)
azctl release prepare v2 | sign [--offline|--dev] | publish v2 | keygen
azctl rollout start v2 [--block b1] [--dry-run] | rollout halt|resume|status;  azctl rollback v1
azctl voucher issue --tier 1TB --months 12 --count 10 --pdf vouchers.pdf
azctl bucket move <name> --to b3 [--finish];  azctl block remote-set --block b2 --endpoint ... (overflow, §7.10)
azctl overflow up --endpoint URL --bucket B --access-key K --secret-key S [--server-type cx32] | overflow drill
azctl verify --bucket d-x [--records hashes.json] [--loop];  azctl trial report
azctl incident drive <id>                           lockdowns, restores, members, revocations, events of one drive
azctl link block <link-id> [--reason ..] [--report N] | link unblock <link-id> | link list   (DSA notice and action)
azctl dev up|down|status|logs  [--fault-proxy] [--canary-release v9] [--layout 4+2 --nodes 6]
azctl test e2e [--processes] [--no-up] [--keep] [--only azdrive,metadata,multipart,token,aws,rclone]
azctl test chaos [--list] [--quick] [--scenario kill-leader] [--random --minutes 60 --seed 42] [--replay 42] [--fault-proxy]
azctl test sim --seeds 10000 [--layout 4+2]         the deterministic simulation (turmoil)
azctl build [--all|--host|--image-binaries|--kernels|--images] [--offline] [--target cloud-x86]
azctl build fetch [--only kernel|limine|zig|sqld|crates|image] [--sync]
```

Secrets `ctl` keeps in the OS keychain (macOS Keychain, Secret Service, Windows Credential Manager; an
argon2id + XSalsa20-Poly1305 file with `AZLIN_KEYCHAIN_PASSPHRASE` where no keychain exists):
`<env>/turso-token`, `<env>/jwt-seed`, `<env>/token-master`, `<env>/block/<name>/box-secret`,
`<env>/node/<name>/admin-token`, `<env>/discord-webhook`. `AZLIN_SECRET_<ENV>_<NAME>` environment variables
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
--scenario rolling-upgrade` (and `bad-release`) exercise.

## The first SX65 (trial runbook)

One server is enough to boot the image and run the suites against real hardware; a `1+0` block has no
redundancy and is for testing only (the trial block is 3 x SX65-2 with `2+1`, §7.13). The same layout
runs locally: `azctl dev up --processes --nodes 1 --layout 1+0 && azctl test e2e --processes --no-up`
passes every suite (azdrive, metadata repo, multipart, token server, aws, rclone).

1. `azctl init` (Turso URL and token, keys, the secrets repo); `azctl --env trial schema apply`.
2. `azctl block order --type sx65-2 --locations fsn1 --count 1` (Robot; `--dry-run` first), or order in the
   Robot web UI. Wait for the delivery mail.
3. `azctl build --all` on Linux (or `azctl build --image-binaries --kernels --images` in the Debian
   container on macOS): `out/sx65.img.zst`, `out/SHA256SUMS`.
4. `azctl release prepare v1 && azctl release sign --dev && azctl release publish v1` puts the images into
   the `azlin-releases` bucket (and R2 when `trial/release.r2_*` is in the secrets repo). With no block
   serving yet, pass `--image-url` to `node provision` instead: any HTTPS URL of `sx65.img.zst` works.
5. `azctl block create --name b1 --endpoint https://b1.s3.azlin.io --layout 1+0` (3 servers: `2+1`).
6. `azctl node provision <server-number> --block b1 --slot 0 [--image-url URL] [--data-disk /dev/sdb --data-disk /dev/sdc]`:
   `node add` (seed, node.toml), rescue system, `image/provision-rescue.sh` over SSH (writes the image,
   puts `node.toml` into the ESP, creates XFS on the data disks), reboot, wait for `/health`. The console
   is Robot's KVM; `init` logs to the serial console (`loglevel=5`).
7. `azctl lb sync` (Cloudflare DNS and the `b1` pool) and `azctl dns rdns`.
8. `azctl status`, `azctl disks`, then `azctl bucket create --name d-test --block b1 --quota 100GB` and
   `azctl creds --bucket d-test` for `aws s3api` / `rclone`; `azctl verify --bucket d-test` afterwards.
9. A second and third server: `node provision ... --slot 1|2` into a `2+1` block created in step 5
   (`1+0` can't grow; move the test bucket with `bucket move` instead).

## Layout

```
crates/azlin-proto   types shared with the token server and the Workers: control rows, Hrana client, credentials,
                     Raft entries, SigV4, the S3 request builder, paging rules, releases, vouchers
crates/azlin-token   the token server logic (native and Worker)
crates/azinit        the node: init (PID 1), s3d (control, store, ec, meta, raft, cluster, s3, repair, status), util
crates/azctl         the control plane: ctl, the native token server, lb and the fault proxy (dev)
schema/control.sql   the admin plane (§4.6) plus the token server's tables
image/               Dockerfile, build.sh, mkiso.sh, mkdisk.sh, mkdata.sh, limine.conf
kernel/              config fragments per target, probes/, initramfs.list
azworker/token       the production token server (workers-rs)
azworker/watcher     paging, dead-man's switch, status.json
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

| Command | What |
|---|---|
| `azctl test e2e --processes` | AzDrive profile, metadata-repo profile (1,000-attempt CAS race), multipart, the token server (signup, refresh and reuse detection, checkout rules, blind period tokens, vouchers, lockdown, restore, canary routing), `aws s3api`, `rclone` |
| `azctl test chaos --processes --quick` | the deterministic scenarios of §16.4 under load, each ending with the invariant table I1-I9; `--fault-proxy` adds partitions, latency, loss and bandwidth; `--list` prints the catalogue |
| `azctl test chaos --random --minutes 60 --seed S` | the nemesis; `--replay S` reruns a schedule |
| `azctl test sim --seeds N` | replication and data path on turmoil with the real state machine and Reed-Solomon code |
| `cargo +nightly fuzz run <target>` in `fuzz/` | SigV4, S3 XML, needles, Hrana, node.toml, credentials, SHA256SUMS, dates and vouchers |
| `azctl test kernel [--target cloud-x86]` | boots the built kernel in QEMU: image size, config as specified, DHCP, data disk, s3d, power button |
| `azctl test e2e --vms` / `test chaos --vms` | the same suites with one QEMU VM per node (`dev up --vms`) |
| `azctl test providers` | the Hetzner / Cloudflare commands against `iso/fixtures` |
| `azctl test cli` | every operator command against the dev environment (exit code + a line of output each) |
| `azctl test differential --ops 10000` | our cluster vs s3s-fs and MinIO (`azctl build fetch --only s3s-fs,minio`) |
| `azctl test s3tests` | the Ceph s3-tests subset of `tests/s3tests-subset.txt` |
| `azctl test overflow` | the remote-s3 overflow block against s3s-fs, bucket move both ways |
| `azctl test warp --duration 5m` | MinIO's warp benchmark (`azctl build fetch --only warp`) |
| `azctl test gui [--account canary]` | AzDrive's AZ_E2E flows against the cluster (needs ../azul built) |
| `azctl test release v2` | signature, bytes vs the local build, then the suites |

CI: `iso.yml` on every push (unit, e2e, quick chaos, Workers for wasm32, image binaries, kernel, macOS,
audit), `iso-nightly.yml` (an hour of random faults, 10,000 seeds, fuzzing, the established-tool checks,
the kernel check), `iso-weekly.yml` (a 12 h soak, warp, pinned inputs).

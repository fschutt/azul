# Azlin storage, server side: what it is, what works, what is open (2026-10-31, section 0 of 2026-11-04)

This is the one status document of `iso/`, `apps/azctl/` and `local/`: what the system is, what is built and
proven, what is left in order, and the design decisions it is built on. The storage design itself (the cluster
map, placement, parity, the ack rule, repair, the disk lifecycle, the on-disk layout, the growth stages, the
costs) is [architecture.md](../planning/architecture.md); its decisions beat anything older. Every open
item, row by row, is in [notes/LEDGER.md](../notes/LEDGER.md) (ids like ST-09 are its rows; ids like B01 or M33
are rows of the readiness audit [notes/audits/ENTERPRISE27.md](../notes/audits/ENTERPRISE27.md)). When this file and the code
disagree, the code wins and this file is the one to fix.

## 0. Right now (2026-11-04, evening)

**Update 2026-11-12 (16:45).** The text of this section below is the state of 2026-11-04. The round-30 fix wave has run since: lanes of reviewed fixes in both repositories, each checked by an independent read-only review, with the register `notes/audits/closeout-2026-11/ISSUES.tsv` as the one list (`python3 notes/audits/closeout-2026-11/issues_status.py --report`: 1,369 issues, 857 fixed, 420 open with no BLOCKER and 52 MAJOR, 81 waiting for the owner or a real run) and every decision taken for the owner in `notes/audits/closeout-2026-11/DECISIONS-TAKEN.md`. Green baselines were recorded at the tag `gates-green-2026-11-11`; the whole azlin-proto, azinit (dev) and azctl (dev) crates were green at the end of the lanes of 11-12 (azinit 1402, azctl 1883, azlin-proto 882 with the one expected red `rf12_pin_azul_contract`, which waits for the azul push and a re-pin), and AzDrive's tests run (775 of 775). The second architectural pass (reason witness at destroying verbs, compiler-as-sweep lints, the checkout's state table) is decided and described in `notes/audits/closeout-2026-11/arch29/ARCH29.md` section 9. What is not yet done: two clean independent review rounds in keys, money and data, the real-world runs (restore drill, power cut, soak on real hardware, a real provider in test mode), the azul push and the printpdf release, the owner's own list (`notes/USER-TODO.md`, `notes/TODO-WAITING.md`).

**There is one branch.** `main` is the only branch of this repository, here and on `origin`, and no worktree is
open. Everything the parallel lanes of waves 27 and 28 had written is on it, in three groups (`git log
--first-parent main` shows them):

1. **Gated and chaos-run**, up to `e3b022ab` (TESTROUND29): unit tests, clippy, fmt, AzCtl's tests (392 of 392),
   the Python suites, the supply-chain gates and the Linux tests were green.
2. **Merged without a gate** on 2026-11-04, one merge commit each: **CLUSTER27** (ARCH27 RF6: one `ClusterView`, the
   `cadence` module, K1-3..K1-10), **BOUND27** (RF9: every meta.db read through reader connections, K7-1..K7-10,
   keep-k, the delete pause), **TESTFIX28A** (TESTREVIEW27 money, auth, gates; the `s3d::Intervals` table) and
   **TESTFIX28B** (chaos, node, init, control findings). The lanes ran out of disk before they compiled. Where they
   met, the conflicts were resolved by hand (each merge commit's message lists them: `Node::quota_count` and
   `leader_now` are async over the reader, `status.rs` reads its counts through one reader call, the upgrade gate uses
   CLUSTER27's `rollout_blockers`, the duplicate "finish a stopped node add from the kept seed" of TESTFIX28B was
   dropped for TESTFIX28A's). **Since then they compile and their unit tests pass** (below); chaos has not run them.
3. **Written, compiled, unit-tested, not chaos-run**: TESTROUND29's fixes for the chaos reds T5-T13 (`wip(...)` commits;
   the findings are in [notes/audits/TESTROUND29.md](../notes/audits/TESTROUND29.md)).

**Checked on the merged tree (host, macOS):** `cargo check --workspace --all-targets` (also for
`x86_64-unknown-linux-gnu`), `cargo fmt --check`, `cargo clippy ... -- -D warnings` (0 errors, 0 warnings) and
`cargo test --workspace --features azctl/dev,azinit/dev`: **3,668 passed, 0 failed, 7 ignored**. The first unit round
found 11 reds, all where the lanes met (commit `0949e68b` lists them): BOUND27's `piece_missing` entry was in none of
the three pinned tables, the lanes' new raw times and sizes broke the RF8 units gate (typed now, nothing listed), a
registry-file gate matched every `remove_file(` line, and a few blind-written tests had fixture slips. **Not run since
the merges:** the Linux unit tests (colima), the AzCtl app and its tests, the regeneration of `docs/COMMANDS.md`, a
release build, the chaos catalogues and the e2e suites.

**The review loop** (the live register is `notes/audits/closeout-2026-11/ISSUES.tsv`):
the fresh review (REVIEW28) has **never run**. Product code was last reviewed at `0198acea` (REVIEW27) and `76e0a82d`
(ARCH27's class audits); since then iso and apps changed by +130k/-21k lines (the refactor wave alone +87k/-15k), so a
review today would still find MAJOR findings, mostly in code of the last 48 hours. The position: reviews done ->
refactors RF1-RF12 done (RF6 and RF9 merged on 11-04 and unit-tested since) -> test rounds TR28 and TR29 -> this unit round
-> chaos and e2e reruns -> REVIEW28. TESTREVIEW27 recorded 585 findings (317 MAJOR), 542 closed, 43 open (14 MAJOR);
ARCH27 counted 284 bugs fixed and 148 new ones. MAJOR-class backend items still open or never exercised: about 49
(14 TESTREVIEW27, 7 ARCH27 whose fixes are now built and unit-tested but not chaos-run, 13 ENTERPRISE27 backend rows, 15
chaos reds); the owner's and azul's side adds 10 BLOCKER and 43 MAJOR. REVIEW28 should run on a tested tree, scoped to
K1-K13 closure and the refactor diff.

**The last full round** (TESTROUND29 on `e3b022ab`, before groups 2 and 3): the review27 group 15 of 16 (r14 is red one
run in six by design; fixed in group 3), the store catalogue 121 runs: 43 ok, 58 ok with one cross-node check (I4) skipped
because a one-node stack has no second node, 14 red, 6 not run (3 need client-side coding, 3 are Linux-only); the block
catalogue 55 ok and 4 red; e2e 2 ok and 3 red. Three scenarios that were green in TR28 are red now: meta-ssd-full, block
corrupt-needle and block big-object-kill.

| Red | State |
|---|---|
| store: all-candidates-full, no-burn-in-record-never-in, disk-returns, expired-sessions, gc-grace, repair-budget, stale-disk-returns (its first check) | fixed in group 3, not run |
| store: stale-disk-returns "strays dropped" (4 shards of deleted objects stay on the returned disk) | open: needs a run with debug logs |
| store: repair-priority | open: a trace is in the failure message; decide between an oracle fix (load after the kill) and a node fix |
| store: dc-down-substitutes (I8: the `s3-errors` alert is still open after the heal) | open, a design call: should an outage page `s3-errors` besides `dc-loss`, or should I8 wait out look-back windows |
| store: upgrade-in-maintenance, conn-reset-mid-shard, store-big-object-kill, meta-ssd-full, r44-offsite-restore-many-objects (restore RSS 393 MiB against a limit of 256) | open, not analysed |
| block: corrupt-needle, big-object-kill | open, not analysed |
| block: latency | harness, fixed in `3b33d489`, not rerun: openraft's append timeout is the heartbeat, 150 ms under the `--fast-raft` every chaos environment ran on, and the rule's round trip was 200-298 ms, so no entry committed. The scenario's own environment now runs a release's 500 ms with the full rule; a shared test-timing environment gets 25 ms +- 10 ms, named in the check. Open: that I1-I9 hold on the release timing (a connection opened under the rule needs 2 round trips; appends share one h2 connection with the shard uploads) |
| block: tls-pin-mismatch | product, fixed in `ddbcaf72`, not rerun: a transport error counted toward the heartbeat's three-strikes drop of an event batch, so the one `tls_pin` event (raised while Turso's certificate is refused) was dropped before Turso was trusted again and the watcher paged `logs-dropped`. A send Turso did not answer (transport, 5xx) now waits; CHAOSBLOCK28's front fix was right |
| e2e: overflow | environment: `s3s-fs` is not in the tool cache (`azctl build fetch --only s3s-fs`; `state/tr29/run.sh` fetches it now); the suite fails once, naming the command (`b8991296`). The drill itself has not run |
| e2e: providers, cli | stale expectations, fixed in `5c14def8` and `c5f6ed4b`, not rerun: a plan names a hardware profile (`bdd0534c`), and `node move --dry-run` runs behind the provider the suite adds (`4515b837`) and names its data disks (M59) |

**Next, in order** (all from `iso/` unless stated; keep at least 20 GB free, one build at a time):

1. Done on 2026-11-04: clippy, the pins (`piece_missing`), `cargo test --workspace`.
2. `python3 scripts/gen_commands_md.py` (COMMANDS.md was not regenerated since the merges), then AzCtl: `cd .. &&
   AZ_LINK_PATH=<azul>/target/release/libazul.a cargo check -p AzCtl --all-targets`, then its tests.
3. The Linux tests (colima, `~/tools/state/tr29/linuxtests.sh build` then `run`): they also confirm the
   ladder digest pin, which was taken on macOS.
4. A release build, then the chaos reruns of the table above and e2e (`state/tr29/`: `chain2.sh`, `chaos.sh`, `run.sh`,
   `detach.py`; chaos wants a quiet machine and hours), then root-cause the open reds, first the ones green in TR28.
5. REVIEW28 (prompt in the archive: `tar -xzf prompts.tar.gz`; its paths are stale, `state/ARCH27.md` etc. are
   `notes/audits/*`), the AzCtl release and its screenshots (`shots/after.sh` pointed at a stale path, fixed on
   2026-11-04), this file's section 2 brought up to date.

**Two traps that cost the last wave its disks:** do not build in git worktrees (each built its own `iso/target`, 10 to
30 GB, and the disk filled: `tools/with_cargo_lock.sh` keys its lock on the shared target but never exports
`CARGO_TARGET_DIR`), and never run `cargo fmt --all` here (it also formats the path dependencies and rewrites the
azul checkout beside this one, 1905 files, twice).

## 1. What it is

Azlin Storage keeps AzDrive's files. The client (AzDrive, in the [azul](https://github.com/fschutt/azul)
repository) compresses and encrypts every file, so the servers hold ciphertext under random names only.

- **The storage node** is a bootable image: a Linux kernel whose initramfs is one static Rust binary, `azinit`.
  As PID 1 (`init`) it mounts the data disks, brings up the network and the firewall, and supervises `s3d`, the
  storage service: the S3 API, the shard store, the metadata group (Raft), ingest, repair, the disk lifecycle and
  the off-site copy. The image keeps no state; the data disks and the control database do.
- **The control plane** is a Turso database the operator owns (`schema/control.sql`). Nodes poll it and keep
  serving from a cache when it is down; customers never reach it.
- **The token server** sells drives and issues short-lived S3 credentials. It runs as a Cloudflare Worker
  (`azworker/token`) and natively as `azctl token`, from one crate (`azlin-token`). The watcher Worker
  (`azworker/watcher`) turns node health into pages and a status page.
- **`azctl`** is the operator's CLI and library: the fleet, the cluster map, disks, backups, releases, prices,
  payments, the books, the local test stack and every test suite. **AzCtl** (`apps/azctl`) is its desktop app;
  it links the azctl library and runs every command in-process.

The first stage is **one rented bare-metal server with about 12 HDDs** and a 10 Gbit/s uplink: every 4 MiB
chunk is coded 4+2 and its six shards go to six different disks, and a ciphertext copy goes to a WebDAV server
at another provider. More servers come by signing a new cluster map (section 4.1).

## 2. What works today

- **built**: the code is on `main` and its unit tests passed when it landed.
- **proven**: it ran end to end; where (process stack, QEMU VM, real hardware) is named.
- **designed only**: written down, no code.

**Nothing runs in production.** No live Turso database, no deployed Worker, no rented server; nothing has run on
real hardware. Much of the code that landed after the runs named below has been compiled but not run; the end
round (section 3.1) runs everything again.

### 2.1 Storage v1 (stage 0: one server, 4+2 over its 12 disks)

| Part | State | Code |
|---|---|---|
| Placement and the signed cluster map (16,384 placement groups, straw2, rules, the map key chain, epochs; forks and rollbacks refused) | proven on the process stack and in a VM | `crates/azlin-proto/src/placement/`, `s3d/map.rs`, `azctl map` |
| The map epoch on every request (`x-azlin-map`; 409 `map_stale` with the newer epoch) | built; the refresh's epoch proven on the stack | `s3d/s3/`, `azlin-token` |
| Servers and disks: `server add`, `server confirm`, `map plan` / `apply`, drain, `disk replace`, a pulled disk plugged back; AzCtl's Servers page and map editor | proven on the process stack and in a VM | `ctl/servers.rs`, `ctl/map.rs`, `apps/azctl/src/servers.rs`, `mapedit.rs` |
| Shard store v2 per disk (needle v2, per-disk index, receipts signed after `fdatasync`, shard RPCs) | proven | `s3d/store/shard/`, `azlin-proto` `needle.rs`, `receipt.rs` |
| Metadata group (Raft log double-written, verified snapshots, an entry applies whole or not at all), ingest (mode b), the S3 front | proven (the E2E suites on stage 0); the all-or-nothing apply (B02, 2026-10-29) is newer than those runs | `s3d/meta/`, `s3d/raft/`, `s3d/ingest.rs`, `s3d/s3/` |
| Quota on stored bytes: every commit checked; multipart parts and open sessions counted; trash and old versions count only past 1x the quota during their retention | built | `s3d/meta/`, `s3d/s3/` |
| More than one server: the map takes servers in and the metadata group grows with them (`dev up --preset cluster`, `dev node add`) | built, on the process stack only; the three-VM drills have not run | `s3d/placed.rs` |
| Repair (groups at 4 of 6 first), backfill, light and deep scrub, compaction, a liveness probe per disk, `azctl check` | proven | `s3d/pg/`, `azctl repair`, `scrub`, `check` |
| Garbage collection: the delete queues (a chunk's last reference gone, an orphaned session) drop the shards on every server | built (M31); the weekly Bloom sweep for shards a server missed is designed only | `s3d/gc.rs` |
| Disk lifecycle: admission (SMR and RAID mode refused), burn-in only on an empty disk, SMART, drain advice | proven in a VM | `s3d/burnin.rs`, `s3d/disklife.rs` |
| Off-site copy to WebDAV: copier, lag alert, single-object repair, whole-server restore | proven against the mock host's WebDAV stand-in | `s3d/offsite.rs`, `crates/azctl/src/davmock.rs`, `azctl offsite` |
| Off-site audit (read back, gaps written again) and the restore announced to clients | built, never run (ST-26, ST-27) | `s3d/offsite_audit.rs`, `s3d/offsite.rs` |
| Control database backup: the servers named in `turso_export_nodes` export it daily into the off-site copy, encrypted to the operator (B10); `azctl backup export`, `drill`, `restore`; AzCtl's Backups step | `backup` proven with a throwaway secrets repo; the server's daily export built, not run | `s3d/turso_export.rs`, `ctl/backup.rs` |
| Unpaid drives: writable 14 days, read-only 90 days, then locked (day 104); the manual archive to one offline disk and back (`azctl archive`) | built; the archive cycle has not run end to end; no AzCtl page | `azlin-token`, `ctl/archive.rs` |
| Client-side coding (mode a, P7), configurable k+m (ST-30) | designed only | architecture.md §2.6, §2.10 |

**How it was proven:**
- **Process stack, stage 0** (`azctl dev up --processes --nodes 1 --layout 4+2 --disks-per-node 12`): the E2E
  suites pass (AzDrive profile, metadata repo, multipart, token server, `aws`, `rclone`); `azctl check` is green
  apart from the NIC speed and the node firewall, which process mode cannot have.
- **The whole product on one Mac** (FULLFLOW26, 2026-10-26..28, on the built-in database and on sqld): the stack
  up 9 of 9, `check` 5 of 5, purchase 15 of 15, contract 13 of 13, money 8 of 8, and AzDrive buying, uploading
  and reading back with a 3-D Secure card.
- **One QEMU VM** with 12 virtual data disks (2026-10-17): 12 burn-ins, map epoch 1, the E2E suites, off-site
  lag 0 s, `backup export` and `drill`, all 16,384 placement groups at 6 of 6; a pulled disk failed within
  seconds and healed.
- **Review:** REVIEW27 (2026-10-29) reviewed the storage v1 code against
  [the production bar](../notes/azul-scripts/audits/server-review-bar.md); each of its findings has a regression
  test ([REVIEW27-TESTS.md](docs/REVIEW27-TESTS.md)), and all are marked fixed.
- **Chaos:** the store catalogue (`azctl test chaos --store --list`: 105 scenarios, plus 15 REVIEW27
  regressions) and the block store's ran in full on 2026-11-04 (TESTROUND29, `e3b022ab`): the store's 14 reds, the
  block's 4 and the e2e suites' 3 are in section 0.

### 2.2 The block store

The first layout, before storage v1: blocks of 3 or 6 servers, one piece per server. Proven on the process
stack; **not the production layout**. `azctl dev up` starts the cluster map unless the preset `single` or a
layout such as `--layout 2+1` asks for this one; some suites and `local/up.sh` without `--stage0` still do. It goes
once the suites run on the map (ST-09).

### 2.3 Node image, kernel, init

| Part | State |
|---|---|
| `azinit` as PID 1 (mounts, network, SNTP, disks, watchdog, supervises `s3d`, logs to Turso) | proven in QEMU |
| The node firewall (nftables, applied by init) | on by default; a release build refuses it off and refuses an empty `admin_from` |
| The admin API: TLS only, its certificate the node's own Ed25519 identity, which azctl takes only from the node's signed `nodes` row (no CA); a bearer token that lives 90 days and that azctl renews by itself (B01) | built, not run against a node |
| Hardware profiles (`qemu-arm64-v80-virtio`, `qemu-x86-v1-virtio`, `kvm-arm64-v82-virtio`; drafts `kvm-x86-v3-virtio`, `t640-x86-v4-xfs12disk`), one image per arch, each with a disk image and an ISO | the VM profiles confirmed; the ARM64 profile was read on a rented server, on which no image has been started yet; the T640 profile is a draft from the vendor's specification until a capture on the rented server |
| Signed upgrades: A/B slots on the ESP, `kexec_file_load`, the release floor enforced by init and s3d, crash-loop rollback | proven in process mode (the node re-executes itself); the real kexec has not run |
| Release images stored in Turso, pulled by the nodes, signed on the owner's computer only | built; a production image cannot be signed yet (the Developer ID, M01) and none goes live without a paired phone's approval, which needs the phone app (M02, ST-31) |

### 2.4 Token server, Workers, control plane

| Part | State |
|---|---|
| Token server (checkout, refresh with rotation, blind-signed period tokens, vouchers, lockdown, restore, recovery, the contract's version check) | proven on the process stack (FULLFLOW26) |
| The token server as a Worker (`azworker/token`) | builds for wasm32; ran end to end on the stack on 2026-10-21 (`--worker-token`), not since the LOGIC24 changes (M32) |
| Watcher Worker (alert rules, dead-man's switch, `status.json`) | built; the rules unit-tested; builds for wasm32 |
| Deploying both Workers | from AzCtl (Setup, Cloud services) through Cloudflare's API |
| Per-node TLS certificates renewed by the token server (ACME DNS-01 through a delegated challenge zone) | proven against the local ACME stand-in |
| The Turso schema (`schema/control.sql`, migrations in `schema/migrations/`) | proven against sqld and the built-in database; never applied to Turso Cloud |

### 2.5 Money: prices, payments, books

| Part | State |
|---|---|
| Price ladders (signed, versioned, price locks, the capacity gate, AzCtl's Prices page) | proven on the process stack |
| Payments without a provider: vouchers, cash by post, chargebacks and SEPA returns, refunds | proven on the process stack (money 8 of 8) |
| Credits: top-up, holds, settling, limits, refunds, the automatic top-up, the nightly check ([PRICES.md](docs/PRICES.md) §12.15) | proven against a SQLite and a Stripe in its own shapes, in process; no node or storage service asks for them yet |
| Providers (Stripe with its card page, GoCardless, dLocal, EBANX, KOMOJU), the payment sandbox, prices in the payer's currency | proven against the sandbox only; no provider's test mode was ever called (no accounts, M33) |
| Bookkeeping (SKR04 ledger, year-end, UStVA / ZM / OSS, DATEV, the asset register), sales tax abroad | built, unit-tested; never used for a real filing; ELSTER submission needs the `eric-sdk` dependency and the owner's ELSTER account |

### 2.6 Operator tools

| Part | State |
|---|---|
| `azctl`, one library for the CLI and AzCtl ([COMMANDS.md](docs/COMMANDS.md); `--json`: [AZCTL-JSON.md](docs/AZCTL-JSON.md)) | built |
| AzCtl: Setup (the go-live steps), the map editor, phone pairing, the runbooks, the Local page | built; the GUI E2E last ran on 2026-10-22 |
| The local stack (`azctl dev stack`, `azctl dev up` and its presets `single`, `stage0`, `cluster`; disks and servers added while it runs) | proven (FULLFLOW26) |
| Runbooks ([RUNBOOKS.md](docs/RUNBOOKS.md) and AzCtl's Runbooks page) | written; nothing in them has run on real hardware |

## 3. What is open, in order

The goal is about 100 paying users on one rented server ([architecture.md](../planning/architecture.md) §11); the owner's
focus is a system that works, is secure and keeps its backups.

### 3.1 Before the server, on the local stack

1. **The end round: every suite and both chaos catalogues on the final binaries** (ST-03): unit tests, `azctl
   test e2e`, `azctl test cli` (on stage 0 it covers `map`, `server`, `offsite`, `backup`, `prices` and
   `finance`), then `tests/chaos-catalogue.sh store 0 1` and `block 0 1` on release binaries, one scenario at a
   time. Root-cause the stall of backfill and drain seen in `fill-then-add-bays` and `drain-on-read-errors`.
2. **Run what is built and never ran:** the off-site audit and the announced restore (ST-26, ST-27), share
   quotas (ST-29), the server's daily control-database export (B10), the archive cycle, the admin API's TLS and
   token renewal against a node, the token Worker since LOGIC24 (M32), `azctl cert status` on a block whose nodes
   all serve their own certificate, AzCtl's GUI E2E.
3. **The VM drills on the Linux PC** (ST-12, [VM-DRILLS.md](docs/VM-DRILLS.md)): `local/vm-drills.sh` runs the
   pulled disk, EIO, throttle, latency, stage 1' with three VMs, netem, datacenter loss, the upgrade gate, the
   restore as of a time, and the x86 image booted as the T640.
4. **Delete the block store** (ST-09): make the cluster map the default of `local/up.sh` (it is that of
   `azctl dev up`), move the remaining suites onto the map, then remove the block code (architecture.md §9.1).
5. **Payments:** each adapter, and the pay site's Stripe card page (`crates/azlin-token/pages/`), against its
   provider's test mode once the accounts exist ([PRICES.md](docs/PRICES.md) §13); renewal in
   AzDrive (azul).
6. **Prices:** which ladder to sign is the owner's call; the ladder function's stage costs are placeholders
   (FT-01, FT-02, [PRICES.md](docs/PRICES.md)).
7. Smaller, in the ledger: the off-site restore's re-check under the next Raft protocol (ST-34), the CT log
   check (ST-13), the weekly pin watch (`local/pin-watch.sh --install-schedule`, the owner's call), AzDrive's
   refresh on `x-azlin-error: session_expired` (azul).

### 3.2 Needs the owner

- **The server:** ask the provider about HBA mode, the disk and SSD models, virtual media, traffic and adding
  disks (architecture.md O16), then rent it. Then capture its profile (`azctl profile capture`), the P0
  measurements ([STORE-V2-P0.md](docs/STORE-V2-P0.md)), burn-in, a soak and a restore drill on it, and the first
  real kexec (ST-11). The sequence is [RUNBOOKS.md](docs/RUNBOOKS.md) "The first server (stage 0)".
- **The off-site target:** any WebDAV server at a provider other than the server's (D-05,
  [OFFSITE.md](docs/OFFSITE.md)); put it in the secrets repo, try it with `azctl backup export --offsite`, then
  `azctl backup schedule`.
- **Accounts and deploy settings:** Turso and Cloudflare, the Cloudflare challenge zone and its token for TLS
  (`azctl cert setup`), Stripe and GoCardless test accounts; `MAP_ROOT` on the token Worker (without it
  production sells nothing). The full list is [notes/USER-TODO.md](../notes/USER-TODO.md) and LEDGER OD-06.
- **Signing:** the Developer ID for the production release key (M01) and the phone app's half of the approvals
  (M02, ST-31).
- **Confirm:** automatic draining on the disk monitor's advice; `azctl cert retire-shared` once every node serves
  its own certificate.
- Live keys wait for the first customer.

### 3.3 After the first 100 users

The GC's Bloom sweep (the rest of P6), client-side coding (mode a, P7), three datacenters (P8, stage 1'),
configurable k+m per cluster (ST-30): architecture.md §2.10, §2.16.

## 4. The design around the store

### 4.1 The model

- **The image keeps no state.** Swapping it loses nothing; state is on the data disks and in Turso.
- **No RAID.** Redundancy is the 4+2 code across the failure domain the map's rule names. A controller must be
  in HBA mode: RAID mode hides the disks the placement rule needs.
- **Turso is never in the request path.** Clients speak S3 only; nodes cache what they need and keep serving
  through a Turso outage.
- **The failure domain is what the map's rule says:** the disk at stage 0, the datacenter from stage 1'. Growing
  is a new signed map; servers move shards in the background, and chunk size, code, shard format and metadata
  never change, so no step rewrites data.

| Stage | Hardware | Rule (max per dc / server / disk) | Survives |
|---|---|---|---|
| **0** (now) | 1 server, 12 disks, plus the off-site copy | 6 / 6 / 1 | any 2 dead disks; a lost server comes back from the copy |
| 0+ | the same server, free bays filled | 6 / 6 / 1 | as stage 0 |
| 1 | 3 servers, 1 datacenter | 6 / 2 / 1 | 2 disks, or 1 server |
| 1' | 3 servers, 3 datacenters | 2 / 2 / 1 | 1 server or 1 datacenter |
| 2 | 3 datacenters x 2 servers | 2 / 1 / 1 | 1 datacenter, or any 2 servers |
| 3 | 3 datacenters x 3 servers | 2 / 1 / 1 | as stage 2; a lost server rebuilds inside its datacenter |

Two servers is skipped: 4+2 with at most two shards per server needs three. architecture.md §2.17 has the numbers.

### 4.2 Writes, reads, metadata

An object arrives as ciphertext and is cut into 4 MiB chunks; each chunk hashes to one of 16,384 placement
groups, and the map places that group's six shards on six disks (positions 0-3 data, 4-5 parity). In mode (b),
the default and the only one plain S3 clients get, a node takes the upload and codes it. **A write is
acknowledged when five of six shards are fsynced** (signed receipts), never at four; the sixth follows or goes to
a substitute. A read needs any four shards. One Raft group per block holds the S3 view (bucket and key to chunk
ids, conditional writes, quotas, deletes); its state machine and its log are two SQLite files. Customer metadata
is not there: it lives client-encrypted in the bucket as the drive index (D18).

### 4.3 The control plane and what a node trusts

Turso holds only the operator's rows: nodes and their configuration, the signed cluster maps, buckets with their
quotas and states, access keys, revocations, release images, the disk ledger, node health and events, and the
payment and account tables. Nodes poll it every 30 s (2 s in dev), cache it on the first data disk, and refuse
writes once the cache is a day old. **Every row a node trusts for authorization or routing is signed** by a
token-master generation; token families and recovery keys carry a MAC. A row that would grant something is
refused unless it verifies; a row that only takes access away counts only when signed too, and the operator is told of one that is not. Whoever can
write the control database can stop things and choose among signed releases, but cannot grant access, undo a
revocation or install software.

### 4.4 Keys

- **Block secrets** derive from the token master per epoch; nodes get the sealed current, previous and next
  epoch. An access key id carries the block, the epoch and a nonce; its secret is an HMAC of the epoch secret,
  so a node verifies a credential with no state. Credentials live 12 hours.
- **Generations:** the token master's generation sits in the epoch word, signed rows name their generation, and
  a vouch chain links one generation to the next; nodes anchor on `master_keys` in node.toml. Rotating it, and
  the nodes' admin tokens, is [RUNBOOKS.md](docs/RUNBOOKS.md) "Rotating keys".
- **The drive token** is spent once: a refresh rotates it, and a rotated token presented again revokes the family.
- **Node TLS:** each node makes its own key and publishes a signing request; the token server drives ACME with
  DNS-01 in a delegated challenge zone. No TLS private key is in the control plane.
- **Ports:** S3 to anyone; the cluster port to the block's servers (a link of `libs/mesh`: both ends prove the keys
  whose id stands in their signed rows, and every request asks the list again); the admin port 9100 to
  `admin_from` only (TLS with the node's own key, a 90-day bearer token).

### 4.5 Deletes, retention, unpaid drives, privacy

- **Deletes** (D48): flagged for 72 hours (hidden, restorable at once), then cold until the retention ends (14
  days included, 60 and 90 days as an add-on), then purged. No API purges early. A cancelled drive's bucket is
  purged 30 days after the cancellation. Deleted and overwritten data inside its retention counts against the
  quota only past 1x the quota.
- **Unpaid drives:** writable 14 days, read-only 90 days, then locked (day 104) and moved to one offline copy;
  paying restores them ([AZDRIVE-INTEGRATION.md](docs/AZDRIVE-INTEGRATION.md) has the client's side).
- **Privacy** (D37): the payment side and the drive side are never joined. The token server learns only that a
  checkout paid and issues blind-signed tokens for the months; the drive side redeems them and cannot tell which
  checkout bought them. Stored times are day starts; no name, email or address, only the VAT country. Nodes store
  no client address in the control plane and keep request logs in RAM; object keys are random and error ids
  carry no file information; logs are scrubbed before they leave the machine.

### 4.6 Decisions

A change needs the owner's decision and a line here. Code and docs cite these numbers.

| # | Decision |
|---|---|
| D1 | The image is stateless; all state lives on data disks and in Turso |
| D2 | One image per arch (`generic-x86-v1`, `generic-arm64-v80`) carrying every hardware profile of its arch (`kernel/profiles/`); a profile is captured from the real machine (`kernel/probes/capture.sh`) ([RELEASES.md](docs/RELEASES.md)) |
| D3 | The control-plane URL is compiled into the image; a per-node token lives outside it |
| D4 | No RAID; 4+2 erasure coding across the failure domain the map's rule names; 4 MiB chunks, 16,384 placement groups, six shards |
| D5 | Upgrades: signed kexec driven from the control plane, with automatic rollback; every release passes the end-to-end suites |
| D6 | The local stack runs the whole system on one machine: process or VM nodes, the built-in database or sqld standing in for Turso, the Workers under `wrangler dev` or azctl's native token server |
| D7 | Object metadata is one Raft group per block (openraft), one voter per datacenter |
| D8 | One XFS per disk; append-only volume files hold every shard |
| D9 | The S3 protocol is `s3s`; the storage engine behind it is ours |
| D10 | No SSH, no shell, no package manager in the image; health and admin over TLS with a token |
| D11 | Node secrets in the control plane are sealed to each node's key |
| D12 | CPU mitigations stay on everywhere (a guard test refuses `mitigations=off`); this replaced "off on bare metal" |
| D13 | Path-style S3. Each node has its own certificate, renewed by the token server; a shared wildcard per environment covers the rest until every node has one |
| D14 | Three programs, one shared core: `azinit` (`init` and `s3d`), `azctl` (the operator's tool, the native token server, the local stack and the suites; it links `azinit`) and `azworker` (the Workers) |
| D15 | tokio for networking; one plain thread per disk for writes; no io_uring, no kTLS |
| D16 | Faster transfers come from parallel multipart uploads and ranged downloads; device-to-device sync over iroh later |
| D17 | Compression and encryption on the client only, on by default: whole-file transforms, then per-1-MiB-segment compression, then XChaCha20-Poly1305 with a random key per file and random object keys. Savings are advertised per file type and per user, never as a general factor |
| D18 | Each bucket holds an encrypted metadata repository (a write-ahead log updated by compare-and-swap); devices sync it with conditional GETs. No List, no server logic |
| D19 | Payment methods come from the registry per country (azul `libs/pay-methods`, [PRICES.md](docs/PRICES.md)): cards, SEPA direct debit, local methods, vouchers, cash by post. Payment details are entered on the provider's own page or fields, never in our code |
| D20 | Credentials live in `drives.json` (nothing secret) and the OS keyring (the secrets) |
| D21 | No caching of drive objects at the edge; public links get their own proxied hostname |
| D22 | No customer-facing database; clients use S3 only |
| D23 | Search runs on the device only; the server never indexes anything |
| D24 | Every file shows a sync state; per-drive settings control downloads and local copies |
| D25 | Devices hold no long-lived S3 secret: a drive token, rotated on every use, buys S3 credentials valid 12 hours, which nodes verify statelessly |
| D26 | Node secrets stay sealed in the control plane; back-office secrets live in an age-encrypted git repository (`azctl secrets`) that nodes never read |
| D27 | The control plane holds the release images themselves (a signed manifest and 1 MiB chunks); nodes pull them from there only |
| D28 | The quota counts stored (compressed) bytes, so compression benefits the customer |
| D29 | No on-call: only loss of redundancy pages; everything else waits for the daily report ([ALERTS-2026-10.md](docs/ALERTS-2026-10.md)) |
| D30 | Uploads, deletes and copies can be cancelled at any time; unfinished data becomes garbage at once and is never visible |
| D31 | A provider is configuration: a name, a provider type and that type's fields ([PROVIDERS.md](docs/PROVIDERS.md)); a type with an API has an adapter; a server without one (type `manual`) is ordered by hand and `server add` records it |
| D32 | Overflow for sudden growth: a block of cloud VMs running the same `s3d` against a remote S3 backend; `bucket move` moves buckets back later |
| D33 | Errors reach users as localised, actionable messages: a stable code, a request id and a retry hint on every server error |
| D34 | Releases are signed: CI builds the images unsigned, the owner's computer reproduces, signs and uploads them, and a paired phone approves before one goes live ([RELEASES.md](docs/RELEASES.md)) |
| D35 | Failover has four layers: the DNS load balancer, alternative endpoints in refusals, the client's node list, cached node addresses |
| D36 | A DNS or edge outage must not stop storage: clients cache node addresses, nodes resolve with fallbacks, paging has a dead-man's switch outside the edge |
| D37 | Payer and drive are unlinkable (section 4.5) |
| D38 | Deleted and overwritten data stay recoverable for 14 days |
| D39 | Keychain hardening on the client: an Azlin-only service, device-only items, no plaintext fallback |
| D40 | One signing chain for everything shipped; the release key stays on the owner's computer (D60); a manifest is signed and expires |
| D41 | The legal baseline (data-processing record, privacy notice, content reports, authority requests, VAT evidence) waits for the first customer (the owner, 2026-10-29) |
| D42 | Guards against a hacked user: ransomware-like bursts pause the client, nodes throttle deletes per drive, a recovery-code takeover waits 48 hours |
| D43 | Bad updates are survivable: staged rollouts halt on error signals, formats are versioned, fixes go forward, never a downgrade |
| D44 | Chaos testing is part of every release: faults against fixed invariants, random schedules, deterministic simulation ([STORAGE-TESTS.md](docs/STORAGE-TESTS.md)) |
| D45 | One guided "I was hacked" flow: lock down, revoke devices, rotate keys, revoke links, restore as of before |
| D46 | Environments `trial` and `live` (and the local `dev`), each with its own database and keys, chosen by `azctl --env` |
| D47 | A remote-S3 backend stays on standby for snapshots and an overflow block |
| D48 | Deletes have a cool-off: flag for 72 hours, then cold, then purge after the retention (section 4.5) |
| D49 | Correctness is checked against established tools: differential tests against other S3 implementations, Ceph's s3-tests, an independent Reed-Solomon implementation, `azctl verify` |
| D50 | The business database has fields for every legal process (content reports, authority requests, chargebacks and returns), none linking payers to drives |
| D51 | Recovery without security questions: at least two independent methods per drive |
| D52 | Conflicts are caught before upload: keep mine, take theirs, keep both, or merge |
| D53 | Canary routing: nodes advertise their release; test drives get the newest nodes first |
| D54 | The token server runs as a Cloudflare Worker, its logic shared with `azctl token`; in an edge outage only signups and refreshes pause |
| D55 | Paging and the dead-man's switch go to a webhook; an external cron watches the watcher |
| D56 | Redundancy add-ons are named by what they protect against: geo-redundancy and political redundancy |
| D57 | Prepaid periods of 1, 3, 6, 12 or 24 months; vouchers through channels; cash by post with an activation code |
| D58 | Retention: 14 days free, 60 and 90 days as an add-on, a year and more in cold storage |
| D59 | Every build runs locally first (`azctl build`); a release's decisions are committed with its tag (`releases/<tag>/release.toml`), and an image is signed only when the local build of the tag gives CI's bytes (`azctl image reproduce`) |
| D60 | Building and signing work without GitHub: every input is cached (`azctl build --offline`); the release key is in the owner's Keychain, never in CI or the secrets repo |
| D61 | The block store's fleet: sites decide placement and a block never spans sites; migrations move buckets, never a node across sites |
| D62 | The node's own firewall is on: there is no provider firewall in front, so the nftables ruleset is the only filter; `admin_from` names the operator's addresses |

Testing is [docs/TESTING.md](docs/TESTING.md) and [docs/STORAGE-TESTS.md](docs/STORAGE-TESTS.md); operating it is
[docs/RUNBOOKS.md](docs/RUNBOOKS.md); what the apps need from the server is
[docs/AZDRIVE-INTEGRATION.md](docs/AZDRIVE-INTEGRATION.md).

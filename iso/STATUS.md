# Azlin server side: what is built, what is proven (2026-10-29)

The state of `iso/`, `apps/azctl/` and `local/` on `main`, area by area. The open work is
[notes/LEDGER.md](../notes/LEDGER.md) (and [NEXT.md](NEXT.md) for its order). The design is
[monetization5.md](../planning/monetization5.md) (storage v1); [PLAN.md](PLAN.md) is the design around it.

- **built**: the code is on `main` and its unit tests pass.
- **proven**: it ran end to end; where (process stack, QEMU VM, real hardware) is named.
- **designed only**: written down, no code.

Ids like B01 or M33 are rows of the readiness audit `~/tools/state/ENTERPRISE27.md`; ids like ST-26
are the ledger's.

**Nothing runs in production.** No live Turso database, no live Worker, no rented server; nothing has run on
real hardware. Everything below is proven on this Mac (process stack, or QEMU) at best.

## 1. Storage v1 (stage 0: one server, 4+2 over its 12 disks)

| Part | State | Where |
|---|---|---|
| Placement library and the signed cluster map (placement groups, straw2, rules, map key chain, epochs) | built, proven on the process stack and a VM | `crates/azlin-proto/src/placement/`, `s3d/map.rs`, `azctl map` |
| The map epoch on every request (`x-azlin-map`; 409 `map_stale` with the newer epoch) | built; the refresh's epoch proven on the stack (TESTAPPS24) | `s3d/s3/`, `azlin-token` refresh |
| Operator flow for servers and disks (`server add`, `server confirm`, `map plan` / `apply`, drain, `disk replace`, a pulled disk plugged back) and AzCtl's Servers page with the visual map editor | built, proven on the process stack and a VM | `ctl/servers.rs`, `ctl/map.rs`, `apps/azctl/src/servers.rs`, `mapedit.rs` |
| Shard store v2 per disk (needle v2, per-disk index, signed receipts after `fdatasync`, shard RPCs) | built, proven | `s3d/store/shard/`, `azlin-proto` `needle.rs`, `receipt.rs` |
| Metadata group (Raft, log double-written, verified snapshots), ingest coding, the S3 front | built, proven (E2E suites on stage 0). An entry that fails half-way is still committed (ENTERPRISE27 B02, lane META27) | `s3d/meta/`, `s3d/ingest.rs` |
| Quota: every commit checked, multipart parts and open uploads counted | built (AU-17) | `s3d/meta/`, `s3d/s3/` |
| Off-site copy to WebDAV (copier, lag alert, single-object repair, whole-server restore) | built, proven against `local/mockdav.py` | `s3d/offsite.rs`, `azctl offsite` |
| Off-site copy audit (read back, gaps written again) and an announced restore | built, never run (LEDGER ST-26, ST-27) | `s3d/offsite_audit.rs` |
| Placement-group engine: repair (4 of 6 first), backfill, scrub, compaction, a liveness probe per disk | built, proven | `s3d/pg/`, `azctl repair`, `scrub`, `check` |
| Disk lifecycle: admission (SMR refused), burn-in, SMART, drain advice, read timeouts reach the monitor | built, proven in a VM | `s3d/burnin.rs`, `s3d/disklife.rs` |
| Control database backup (`backup export`, `schedule`, `drill`, `restore`; AzCtl Setup / Backups) | built, proven with a throwaway secrets repo. The daily export runs only on the operator's computer (lane BACKUPDR27 moves it to the servers) | `ctl/backup.rs` |
| Unpaid drives: writable 14 days, read-only 90 days, then locked (day 104); the manual archive to one offline disk and back (`azctl archive`) | built; the archive cycle has not run end to end (lane BACKUPDR27). No AzCtl page yet | `azlin-token`, `ctl/archive.rs` |
| Garbage collection (P6), client-side coding (P7), growth past one server (P8) | designed only | monetization5 §8.6, §3.2, §9 |

**How it was proven:**
- **Process stack, stage 0** (`azctl dev up --processes --nodes 1 --layout 4+2 --disks-per-node 12`): the E2E suites pass (AzDrive profile, metadata repo,
  multipart, token server, `aws`, `rclone`); `azctl check` is green apart from the NIC speed and the node firewall,
  which process mode cannot have.
- **The whole product on this Mac** (FULLFLOW26, 2026-10-26..28, on the built-in database and on sqld): the stack
  up 9 of 9, `check` 5 of 5, purchase 15 of 15, contract 13 of 13, money 8 of 8, and AzDrive buying, uploading and
  reading back with a 3-D Secure card.
- **One QEMU VM** with 12 virtual data disks (2026-10-17): 12 burn-ins, map epoch 1, the E2E suites, off-site lag 0 s,
  `backup export` and `drill`, all 16,384 placement groups at 6 of 6; a pulled disk failed within seconds and healed.
- **Chaos:** the store catalogue on the final binary is 29 of 95 run with 4 failing (2026-10-28); lanes VERIFY26
  and CHAOS27 are on it. The full block catalogue last passed 52 of 53.

**Not proven yet:** anything on the real server (the P0 measurements of [STORE-V2-P0.md](docs/STORE-V2-P0.md)),
the restore drill against a real WebDAV provider, three VMs as three datacenters, the network drills.

## 2. The block store (2+1 and 4+2 blocks over whole servers)

The first layout, before storage v1. Built and proven on the process stack; **not the production layout**. It is
still the default of `azctl dev up` without a preset and of `local/up.sh`; it is to be deleted once the suites run
on the map (LEDGER ST-09).

## 3. Node image, kernel, init

| Part | State |
|---|---|
| `azinit` as PID 1 (mounts, network, SNTP, disks, watchdog, supervises `s3d`, logs to Turso) | built, proven in QEMU |
| The node firewall | on by default; provisioning requires `admin_from` (`7f281898`) |
| The admin API | TLS only, with the node's own Ed25519 identity as its certificate; azctl takes only the key of the node's signed `nodes` row (no CA). The bearer token lives 90 days and azctl renews it by itself; behind the firewall's `admin_from` (ENTERPRISE27 B01, `b5376546`). Written, not yet run |
| Hardware profiles (`qemu-arm64-v80-virtio`, `qemu-x86-v1-virtio`, drafts `kvm-x86-v3-virtio` and `t640-x86-v4-xfs12disk`), one image per arch | written; the T640 profile is a draft from Dell's specification until a capture on the rented server |
| Signed upgrades: A/B slots, the release floor enforced by init and s3d, crash-loop rollback | built, proven in process mode (the node re-executes itself); the real kexec has not run |
| Release images stored in Turso, pulled by the nodes, signed on the operator's computer only | built; a production image cannot be signed yet (the Developer ID, ENTERPRISE27 M01) and none activates without a paired phone's approval, which needs the phone app (M02) |

## 4. Token server, Workers, control plane

| Part | State |
|---|---|
| Token server (checkout, refresh with rotation, blind-signed period tokens, vouchers, lockdown, restore, recovery, the contract's version check) | built, proven on the process stack (FULLFLOW26) |
| The token server as a Cloudflare Worker (`iso/azworker/token`) | builds for wasm32; ran end to end on the stack on 2026-10-21 (`--worker-token`), not since the LOGIC24 changes (ENTERPRISE27 M32) |
| Watcher Worker (alerts, dead-man's switch, `status.json`) | built; compiles for wasm32 |
| Deploying both Workers | AzCtl Setup / Cloud services, through Cloudflare's API; CI deploys only `--env trial` (`iso-release.yml`, manual) |
| Per-node TLS certificates renewed by the token Worker (DNS-01 through a delegated challenge zone) | built, proven against the local ACME stand-in |
| Turso schema (`schema/control.sql`) | built, proven against sqld; never applied to Turso Cloud |
| AzMeet's meetings Worker (`cf-workers/meet`) | built, runs locally; not hosted |

## 5. Money: prices, payments, books

| Part | State |
|---|---|
| Price ladders (signed, versioned, price locks, the capacity gate, AzCtl Prices) | built, proven on the process stack; the pricing explorer's rules are not in `ladder.rs` yet (LEDGER FT-01) |
| Payments without a provider: the fake provider, vouchers, cash by post, chargebacks and SEPA returns, refunds | built, proven on the process stack (money 8 of 8) |
| Real providers (Stripe with its card page, GoCardless, dLocal, EBANX, KOMOJU), the payment sandbox, prices in the payer's currency | built, proven against the sandbox only; no provider's test mode was ever called (no accounts, ENTERPRISE27 M33) |
| Bookkeeping (SKR04 ledger, year-end, E-Bilanz, UStVA / ZM / OSS, DATEV, the asset register) | built, unit-tested; never used for a real filing. ELSTER submission needs the `eric-sdk` dependency and the owner's ELSTER account |
| Sales tax abroad (thresholds and registrations per jurisdiction, sanctioned destinations blocked) | built, unit-tested |

## 6. Operator tools

| Part | State |
|---|---|
| `azctl`, one library for the CLI and AzCtl (every command: [COMMANDS.md](docs/COMMANDS.md); `--json`: [AZCTL-JSON.md](docs/AZCTL-JSON.md)) | built |
| AzCtl, the desktop app: links `azctl` in-process; Setup (the go-live screens), the map editor, pairing, the runbooks | built; its unit tests pass; the GUI E2E has not run since 2026-10-22 |
| The local environment (`azctl dev up`, its presets `single`, `stage0`, `cluster`, adding disks and nodes while it runs) | built; the stack itself proven (FULLFLOW26) |
| CI workflows (`.github/workflows/*.yml`) | written, all manual (`workflow_dispatch`); every suite runs locally |
| Operator runbooks: [docs/RUNBOOKS.md](docs/RUNBOOKS.md) and AzCtl's Runbooks page | written; nothing in them has run on real hardware |

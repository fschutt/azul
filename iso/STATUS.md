# Azlin server side: what is built, what is proven (2026-10-17)

The state of `iso/`, `apps/azctl/` and `local/` on `main` (which holds `local/infra15` and, since 2026-10-17, the
payment branches), area by area. What is left, in
order, is [NEXT.md](NEXT.md). The design is [monetization5.md](../planning/monetization5.md) (storage v1);
[PLAN.md](PLAN.md) is the design around it (control plane, S3 front, token server, upgrades, security).

- **built**: the code is on `main` and its unit tests pass.
- **proven**: it ran end to end; where (process stack, QEMU VM, real hardware) is named.
- **designed only**: written down, no code.

Nothing runs in production: no Turso database, no Worker, no server has been set up, and nothing has run on
real hardware yet.

## 1. Storage v1 (stage 0: one server, 4+2 over its 12 disks)

| Part | State | Where |
|---|---|---|
| Placement library and the signed cluster map (placement groups, straw2, rules, map key chain, epochs) | built, proven on the process stack and a VM | `crates/azlin-proto/src/placement/`, `s3d/map.rs`, `azctl map` |
| Operator flow for a new server (`server add`, hardware report, `server confirm`, `map plan` / `apply`, drain, `disk replace`) and the AzCtl Servers page | built, proven on the process stack and a VM | `ctl/servers.rs`, `ctl/map.rs`, `apps/azctl/src/servers.rs` |
| Shard store v2 per disk (needle v2, per-disk index on the SSD, signed receipts after `fdatasync`, shard RPCs) | built, proven | `s3d/store/shard/`, `azlin-proto` `needle.rs`, `receipt.rs`, `shard.rs` |
| Metadata group (Raft, log double-written, verified snapshots), ingest coding (mode b), the S3 front on placement | built, proven: the six E2E suites pass on stage 0 | `s3d/meta/`, `s3d/ingest.rs`, `s3d/placed.rs` |
| Off-site copy to a WebDAV target (copier, lag alert, single-chunk repair, whole-server restore) | built, proven against the WebDAV stand-in `local/mockdav.py` | `s3d/offsite.rs`, `azctl offsite` |
| Placement-group engine: repair (4 of 6 before 5 of 6), backfill, light and deep scrub, maintenance compaction, a liveness probe per disk | built, proven | `s3d/pg/`, `azctl repair`, `scrub`, `disk compact`, `check` |
| Disk lifecycle: admission (SMR refused), burn-in only on an empty disk, signed burn-in record, SMART monitoring, drain advice, a blank disk formatted by the node | built, proven in a VM (a hot-plugged blank disk formatted, burned in and taken into map epoch 2) | `s3d/burnin.rs`, `s3d/disklife.rs`, `init/format.rs`, `azctl disk` |
| Turso backup (`backup export`, `drill`, `restore`) | built, proven with a throwaway secrets repo | `ctl/backup.rs` |
| Garbage collection (P6) | designed only | monetization5 §8.6 |
| Client-side coding (mode a, P7) | designed only | monetization5 §3.2 |
| Growth past one server (stage 1', P8) and its drills | designed only; the simulator covers stages 0-3 | monetization5 §9, `local/drills/growth.sh` |
| The map epoch on every request (`x-azlin-map`, a 409 with the newer epoch), `map apply` refusing a third unsettled epoch | designed only | monetization5 §2.2 |

**How it was proven:**
- **Process stack, stage 0** (`azctl dev up --processes --nodes 1 --layout 4+2 --disks-per-node 12`): all six
  E2E suites pass (AzDrive profile, metadata repo, multipart, token server, `aws`, `rclone`), `azctl check` is green apart from the
  NIC speed and the node firewall, which process mode cannot have.
- **One QEMU VM** booting `iso/out/qemu-arm64.Image` with the v1 `azinit` and 12 virtual data disks (2026-10-17):
  12 burn-ins passed, map epoch 1 signed and applied, E2E 6 of 6 suites, off-site lag 0 s, `backup export` and
  `backup drill` passed, `azctl check` exit 0 with all 16,384 placement groups at 6 of 6. A pulled disk is failed by
  the probe within 1-13 s without a crash, every group heals back to 6 of 6, and a 25-minute soak afterwards had no
  failed operation.
- **Simulator** (`azctl test sim --store`): stages 0, 1 and 2 with 10 seeds each, stage 3 with seeds 1-6.
- **Chaos** (`azctl test chaos --store --processes`, 84 scenarios): 41 passed at the integration of 2026-10-15;
  the fixes of 2026-10-17 made these pass as well: repair-priority, maintenance-compaction, drain-on-smart-5 / 197 /
  198, drain-on-read-errors, drain-on-scrub-errors, offsite-restore-drill, offsite-lag, offsite-target-down,
  offsite-target-full, turso-restore-drill, and the four TLS scenarios. The whole catalogue has not been rerun on
  the final binaries. Failing or pending, with the cause, in [NEXT.md](NEXT.md).
- **Linux unit tests** of `azinit` (in a colima VM): 549 passed, 2 ignored.

**Not proven yet:** anything on the real server (the P0 measurements of [STORE-V2-P0.md](docs/STORE-V2-P0.md));
three VMs as three datacenters (`azctl dev add-server` does not exist); network drills (they need root on the
Mac); a pulled disk plugged back in (not taken back yet, a known bug).

## 2. The block store (2+1 and 4+2 blocks over whole servers)

The first storage layout (PLAN.md D4: blocks of 3 or 6 Hetzner servers, one piece per server). **Built and
proven on the process stack** (2026-10-05 to 2026-10-10: E2E 6 of 6, `azctl test cli`, the block chaos catalogue).
It is **no longer the production layout**: Hetzner has no 12-HDD servers, and storage v1 replaces blocks with the
cluster map. It is still the default of `azctl dev up` (2+1 on three nodes) and of `local/up.sh`; monetization5
§11.4 plans to delete it once the local stack and the suites run on the map.

## 3. Node image, kernel, init

| Part | State |
|---|---|
| `azinit` as PID 1 (mounts, network, SNTP, disks, watchdog, supervises `s3d`, logs to Turso) | built, proven in QEMU |
| Hardware profiles (`iso/kernel/profiles/`: `qemu-arm64-v80-virtio`, `qemu-x86-v1-virtio`, drafts `hcloud-x86-v3-virtio` and `t640-x86-v4-xfs12disk`) and one image per arch (`generic-x86-v1`, `generic-arm64-v80`) | written 2026-10-22; the images not built with them yet (the Linux round) |
| `qemu-arm64` kernel | built, boots under HVF on the Mac (rebuilt 2026-10-17 with the v1 `azinit` and a static `mkfs.xfs`), before the profiles |
| `cloud-x86` kernel | built, booted under QEMU TCG (2026-10-05), before the profiles |
| The stage-0 server's drivers (Rack Rental's Dell T640) | a draft profile from Dell's specification with its microcode; confirmed by a capture once rented |
| Signed kexec upgrades with rollback | built, proven in process mode only (the node re-executes itself); the real kexec has not run |
| Release images stored in Turso only, pulled by the nodes (no bucket, no R2 mirror) | written 2026-10-22, not run yet: `azctl image ...`, the signed manifest `azlin-image-v1`, the node's checks 1-7, the tables with their triggers, `iso-image.yml` (manual only); the bucket, the R2 path and the URL fallback are gone. Only the dev key exists until the Developer ID; no release image installs without a paired phone's approval |

## 4. Token server, Workers, control plane

| Part | State |
|---|---|
| Token server (signup, refresh with rotation, blind-signed period tokens, vouchers, lockdown, restore, recovery) | built, proven on the process stack; the Worker build (`iso/azworker/token`) compiles for wasm32 |
| Watcher (paging, dead-man's switch, `status.json`) | built; the Worker compiles for wasm32 |
| Per-node TLS certificates renewed by the token Worker's cron (DNS-01 through a delegated challenge zone) | built, proven against the local ACME stand-in (`azctl acme-mock`) |
| Turso schema (`schema/control.sql`) | built, proven against sqld; never applied to Turso Cloud |
| AzMeet's meetings Worker (`cf-workers/meet`) | built, runs locally; not hosted (AzMeet defaults to "on this device") |

## 5. Money: prices, payments, books

| Part | State |
|---|---|
| Price ladders: signed, versioned rows in Turso, price locks on renewal, the capacity gate, `azctl prices`, the AzCtl Prices page, the pricing explorer | built, proven on the process stack. The default seed still sells 1 TB and 2 TB at the same 8.99 a month (the explorer's rules are not in `ladder.rs` yet) |
| Payments without a provider: the fake provider, vouchers, cash by post, chargebacks and SEPA returns | built, proven on the process stack |
| Real providers (Stripe, GoCardless, local methods by country, dLocal, EBANX, KOMOJU), the payment sandbox `azul-pay-sandbox`, the methods registry `azul-pay-methods`, prices and checkouts in the payer's currency | built, unit-tested (2026-10-19), the token Worker compiles for wasm32 with them. The local-stack runs of 2026-10-17 (`azctl test purchase`, the sandbox's browser flows, `azctl test contract` against the native token server and the Worker) came before the shared-build-folder fix, so they count again only after the integration round; no real provider was called (no account exists). Docs: [PAYMENT-METHODS.md](docs/PAYMENT-METHODS.md), [PAYMENTS-SETUP.md](docs/PAYMENTS-SETUP.md) |
| Refunds by the operator (`azctl payments refund`), a declined payment's reason, a timeout per provider, the hosts of live payment pages as a setting, EBANX's RSA-signed notifications and JWS requests, dLocal's and EBANX's settlement reports (`azctl payments import-settlement`), no sale in a currency without an official rate until the tax office allowed it | built, unit-tested (2026-10-19); the money flows on the stack (`azctl test money`) are written and have not run yet; the settlement reports' columns and KOMOJU's API version need test accounts to confirm |
| The real card page for the app's popover (Stripe's Payment Element on the pay site) | not built: Stripe is offered on its hosted page and in the browser only |
| Bookkeeping without a tax adviser: SKR04 ledger, year-end, E-Bilanz, UStVA / ZM / OSS, DATEV export, the cost model, the asset register | built, unit-tested; never used for a real filing |
| Direct submission to ELSTER through ERiC | built behind the `eric` feature; the `eric-sdk` dependency is not added and needs the user's ELSTER developer account |
| Sales tax abroad: every jurisdiction's thresholds and registrations (`azlin-tax/data/jurisdictions.toml`), only sanctioned destinations blocked | built, unit-tested |

## 6. Operator tools

| Part | State |
|---|---|
| `azctl` (every command: [COMMANDS.md](docs/COMMANDS.md); `--json`: [AZCTL-JSON.md](docs/AZCTL-JSON.md)) | built; `azctl test cli` covers the block-store commands |
| AzCtl, the desktop app over `azctl --json` (17 pages) | built; its GUI E2E passes against the fake `azctl` (`apps/azctl/e2e/`) |
| The local stack (`local/`) | built, proven with three VMs in block mode; stage 0 runs through `azctl dev up` directly |
| CI workflows (`.github/workflows/iso*.yml`) | written, manual only; azul-apps runs no CI, every suite runs locally |

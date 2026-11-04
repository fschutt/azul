# Azlin Storage: the server side

Everything under `iso/` is the storage node (a bootable image whose one program is `azinit`), the operator's
tool `azctl` (CLI and library), the token server and the Cloudflare Workers. Servers with about 12 HDDs boot the
image; a signed cluster map places every chunk's 4+2 shards across their disks; the first stage is one server
with an off-site copy. What it is, what works, what is open and the design decisions: [STATUS.md](STATUS.md).
The storage design: [monetization5.md](../planning/monetization5.md).

| Program | Built as | What |
|---|---|---|
| `azinit` (`init`) | the image's PID 1 (musl, static) | mounts, network, firewall, disks (formats a blank one), watchdog, logs; supervises `s3d` |
| `azinit s3d` | in the image; on a host `azctl s3d` | the storage node: the map, the shard store, the metadata group, ingest, repair, the off-site copy, the S3 API |
| `azctl <command>` | host (Linux, macOS, Windows) | the operator CLI over the azctl library, which AzCtl (`../apps/azctl`) links in-process |
| `azctl token` | host | the token server, natively (production runs the same code as the Worker) |
| `azctl dev-lb`, `proxy`, `acme-mock`, `pay-sandbox`, `local-db`, `mock-host` | host, `dev` feature | the local stack's balancer, fault proxy, ACME CA, payment sandbox, database, and the WebDAV stand-in |
| `azworker/token`, `azworker/watcher` | wasm32 (`worker-build`) | the Workers: the token server; alerts, dead-man's switch and `status.json` |

## Layout

```
AZUL_CONTRACT        the azul contract revision these services are built for (a pin, docs/TESTING.md "Pins")
Cargo.toml           the workspace (the crates below; the Workers and fuzz/ build on their own)
rust-toolchain.toml  the pinned Rust and its targets; deny.toml: cargo-deny's policy
crates/azlin-proto   the types every side shares: control rows, the cluster map and placement, needles, receipts, Raft entries, SigV4, alerts, prices
crates/azlin-token   the token server's logic (native and Worker): drives, tokens, checkouts, providers, vouchers, TLS renewal
crates/azlin-tax     the books: VAT, OSS, jurisdictions, the SKR04 ledger, year-end, ELSTER and DATEV files
crates/azinit        the node: init (PID 1) and s3d (map, store, meta, ingest, pg, gc, offsite, burn-in, s3, status)
crates/azctl         the operator tool: ctl (every command), the native token server, the local stack, the test suites
crates/azlin-client  what AzDrive links: signup, credentials, S3 with failover, CAS, parallel transfers, iroh
crates/azlin-pair    pairing a phone with a computer and the phone's approvals
azworker/            the Cloudflare Workers: token/ (the production token server), watcher/ (paging, status page)
image/               the image build: Dockerfile, build.sh, mkiso.sh, mkdisk.sh, mkdata.sh, mkxfs.sh, limine.conf
kernel/              config fragments per arch, profiles/ (one per hardware model), drivers.toml, probes/
schema/              control.sql (the control plane's tables), tax.sql (the books'), migrations/
scripts/             gen_commands_md.py (docs/COMMANDS.md from --help), supply-chain/ checks
supply-chain/        cargo-vet's audits and exemptions
tests/               chaos-catalogue.sh (a chaos catalogue in shares), s3tests-subset.txt
fixtures/            recorded provider and Cloudflare answers for `azctl test providers`
fuzz/                cargo-fuzz targets for every parser that sees untrusted bytes
docs/                the documents below
releases/<tag>/      a release's decisions (release.toml), committed by `azctl release prepare` (none yet)
dev/, out/           local state and build artifacts (ignored, never committed)
```

## Build and check

```sh
cd iso
cargo build -p azctl -p azinit --features azctl/dev,azinit/dev   # target/debug/azctl, target/debug/azinit
cargo test --workspace --features azctl/dev,azinit/dev           # unit tests
```

Before a change lands, three checks must be green (the landing gate runs them,
`~/tools/tools/azul_apps_gate.sh <worktree>`):

```sh
cargo check --workspace --all-targets --features azctl/dev,azinit/dev                 # the host
cargo-zigbuild check --target x86_64-unknown-linux-gnu --workspace --all-targets \
  --features azctl/dev,azinit/dev                                                      # Linux (init is Linux-only)
cd .. && AZ_LINK_PATH=<azul>/target/release/libazul.a cargo check -p AzCtl --all-targets   # when apps/ changed
```

The Linux check takes the pinned Zig and cargo-zigbuild from azctl's build cache (`azctl build
--image-binaries` puts both there). Also:
`python3 scripts/gen_commands_md.py --check target/debug/azctl` (docs/COMMANDS.md is current),
`cargo fmt --check` (never `cargo fmt --all`: it also formats the path dependencies, and rewrites the azul
checkout beside this one), and `UPDATE_PINS=1 cargo test --workspace --features azctl/dev,azinit/dev -- rf12_pin_`
regenerates the pins.

`azctl build` is the one entry point for artifacts: `azctl build fetch` fills the pinned input cache
(`~/.cache/azlin/build`), `azctl build --all` builds every artifact into `out/` (`--offline` from the cache). On
macOS the kernels and images build inside the pinned Debian container (`image/Dockerfile`). Every input is pinned
by version and SHA-256 in `crates/azctl/src/ctl/build.rs`; `azctl build check-inputs` reports newer releases and
kernel CVEs. The CI workflows (`../.github/workflows/iso*.yml`) are manual; every suite runs locally.

## Run it locally

```sh
./target/debug/azctl dev stack up          # every service, storage at stage 0 (one server, 4+2 over 12 disks)
./target/debug/azctl dev stack check       # a test purchase through the payment sandbox, a file in and out
./target/debug/azctl --env dev check       # "is everything OK?"; every operator command takes --env dev
./target/debug/azctl dev stack down        # stop, keep the data (`azctl --yes dev stack wipe` deletes it)
```

`azctl dev up --processes --preset stage0` starts the storage and its services alone (`--vms` boots the image in
QEMU from `out/`). Without a preset or a one-node 4+2 layout, `dev up` still starts the older block store. The
control database is azctl's built-in stand-in for Turso unless `AZLIN_DEV_DB=sqld`. State lives in `dev/state/`.
AzCtl's Local page does the same with buttons. More: [docs/GETTING-STARTED.md](docs/GETTING-STARTED.md),
[../local/README.md](../local/README.md), the whole product with AzDrive: [docs/FULLSIM.md](docs/FULLSIM.md).

## Tests

```sh
azctl test e2e --processes --no-up                       # the acceptance suites against the running stack
azctl test cli                                           # every operator command (on stage 0: map, server, offsite, backup, prices, finance)
azctl test purchase | money | contract                   # the money flows through the payment sandbox
azctl test chaos --store --processes --scenario <name>   # one v1 scenario (--list prints the catalogue)
tests/chaos-catalogue.sh store 0 1                       # the whole v1 catalogue on the release build, a fresh stack each
azctl test sim --store --stage 0 --seeds 50              # the deterministic simulation of the v1 store
azctl test kernel                                        # boots the built image in QEMU
local/vm-drills.sh                                       # (repo root, Linux with KVM) the VM drills
```

Every suite: [docs/TESTING.md](docs/TESTING.md); the v1 store's catalogue: [docs/STORAGE-TESTS.md](docs/STORAGE-TESTS.md).

## Docs

| Document | What |
|---|---|
| [STATUS.md](STATUS.md) | what it is, what works, what is open in order, the design decisions (D1-D62) |
| [GETTING-STARTED.md](docs/GETTING-STARTED.md) | build, the local environment, the fully local stack for the apps, first-time setup |
| [COMMANDS.md](docs/COMMANDS.md) | every `azctl` command and flag (generated from `--help`) |
| [AZCTL-JSON.md](docs/AZCTL-JSON.md) | `azctl --json`: the documents AzCtl reads (the contract) |
| [AZDRIVE-INTEGRATION.md](docs/AZDRIVE-INTEGRATION.md) | what AzDrive needs from the server: routes, refusals, credentials, failover, S3 over iroh |
| [RUNBOOKS.md](docs/RUNBOOKS.md) | operating it: the first server, disks, backups, keys, outages |
| [ALERTS-2026-10.md](docs/ALERTS-2026-10.md) | the watcher's alert rules and what each notice means |
| [RELEASES.md](docs/RELEASES.md) | hardware profiles, images, signing, activation, rollout |
| [KERNEL-SERIES.md](docs/KERNEL-SERIES.md) | the kernel series question: 7.2 stable or 6.18 longterm |
| [PROVIDERS.md](docs/PROVIDERS.md) | provider types and their fields |
| [OFFSITE.md](docs/OFFSITE.md) | the off-site copy on any WebDAV server, and the daily control-database export |
| [TESTING.md](docs/TESTING.md) | every test suite, the block store's chaos catalogue, pins, CI |
| [STORAGE-TESTS.md](docs/STORAGE-TESTS.md) | the v1 store's tests layer by layer, its chaos catalogue |
| [VM-DRILLS.md](docs/VM-DRILLS.md) | the VM drills on the Linux PC |
| [STORE-V2-P0.md](docs/STORE-V2-P0.md) | what to measure on the real server before the store's defaults are fixed |
| [FULLSIM.md](docs/FULLSIM.md) | the whole product on one machine: buying, storing and reading back with AzDrive |
| [HARDCODED.md](docs/HARDCODED.md) | values fixed in code, and what replaces them on the local stack |
| [PRICES.md](docs/PRICES.md) | signed price ladders, price locks, the capacity gate |
| [CHECKOUT-PLAN.md](docs/CHECKOUT-PLAN.md) | payment providers, the in-app checkout, the provider adapters |
| [PAYMENT-METHODS.md](docs/PAYMENT-METHODS.md) | payment methods per country and the methods registry |
| [PAYMENTS-SETUP.md](docs/PAYMENTS-SETUP.md) | setting up the payment providers: sandbox, test mode, live |
| [TAX-PLAN.md](docs/TAX-PLAN.md) | VAT, returns and bookkeeping without a merchant of record |
| [TAX-COUNTRIES.md](docs/TAX-COUNTRIES.md) | the tax rules per jurisdiction behind `jurisdictions.toml` |
| [REVIEW27-TESTS.md](docs/REVIEW27-TESTS.md) | the storage v1 review's findings and their regression tests |
| [REVIEW-2026-10.md](docs/REVIEW-2026-10.md) | the October security and privacy review (F1-F37), each finding with its fix |
| [REVIEW-AZCTL-2026-10.md](docs/REVIEW-AZCTL-2026-10.md) | the October review of azctl and the workspace's duplications |
| [REVIEW-CONTROL-2026-10.md](docs/REVIEW-CONTROL-2026-10.md) | the October review of the control plane's trust in Turso |
| [REVIEW-INIT-2026-10.md](docs/REVIEW-INIT-2026-10.md) | the October review of init, PID 1 |

The Workers: [azworker/token](azworker/token/README.md), [azworker/watcher](azworker/watcher/README.md). Open
work row by row: [notes/LEDGER.md](../notes/LEDGER.md).

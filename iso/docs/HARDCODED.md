# Hard-coded values (azul-apps)

An audit (HARDCODE15, 2026-10-08) of every value fixed in code that matters when a **fully local
stack** has to stand in for production - sqld as Turso on `http://127.0.0.1:8080`, the token server
on `http://127.0.0.1:8081`, the S3 balancer on `http://127.0.0.1:9000` over three nodes (QEMU VMs or
processes), the meet Worker on `http://127.0.0.1:8790`, an iroh relay on `http://127.0.0.1:3340` -
or when another operator, provider or site runs Azlin. The apps' side (azul) is in azul's
`docs/HARDCODED.md`. How to run the local stack: [GETTING-STARTED.md](GETTING-STARTED.md), "The
fully local stack".

Line numbers are those of branch `local/hardcode15`. Test-only constants (`#[cfg(test)]`, fixture
files) are left out; the `azctl test ...` suites, which run against live stacks, are summed up in
one section.

## Where a value comes from (server side)

| Program | Order, most specific first |
|---|---|
| `azctl` (operator CLI) | its flag > an `AZLIN_*` variable (`AZLIN_TURSO_URL`, `AZLIN_TURSO_TOKEN`, `AZLIN_DOMAIN`, `AZLIN_SECRET_<ENV>_<FILE>_<KEY>`, `AZLIN_PROVIDER_API`, ...) > `~/.config/azlin/ctl.toml` (`AZLIN_CONFIG_DIR` names the folder; `azctl config set envs.<env>.<key> <value>`) > the secrets repo / keychain (secrets only) > the built-in default |
| the node (`azinit`: `init` + `s3d`) | the kernel command line (`azlin.slot=`, `azlin.soak=`, `azlin.target=`) > `node.toml` (fw_cfg, the ESP, Hetzner's metadata service; `control_url` and the `[dev]` knobs only in dev builds or builds without a compiled-in URL) > compile-time `AZLIN_CONTROL_URL` / `AZLIN_RELEASE_PUBKEY` > the built-in default; `s3d` flags in process mode only |
| the token server | native `azctl token --listen --state --control-url --control-token --token-master --base-url --issuer-year --dev --long-lived` (> its `token.json`); the Worker: wrangler `[vars]` of the environment (`BASE_URL`, `DEV`, `LONG_LIVED`, `ISSUER_YEAR`) and secrets (`CONTROL_URL`, `CONTROL_TOKEN`, `TOKEN_MASTER`, `ISSUER_KEYS`) |
| the Workers | `wrangler.toml` `[env.<name>].vars` (**not inherited** from the top-level `[vars]`: every environment names all of them) > the code's default; secrets with `wrangler secret put` or `.dev.vars` for `wrangler dev` |
| the `dev` environment | `azctl dev up` flags (`--processes`/`--vms`, `--nodes`, `--layout`, `--fault-proxy`, `--canary-release`, ...), `AZLIN_DEV_STATE`, `AZLIN_SQLD`, `AZLIN_AZINIT`; the ports are constants (see 1.2) and recorded in `dev/state/dev.json` |

Status: **FIXED** `<commit>` on `local/hardcode15` - **LEAD** fixed or being fixed on the lead's
`local/infra15` - **OPEN** not fixed, the key it should come from is given - **DESIGN** fixed on
purpose (a contract, a pinned input) - **USER** needs a decision - **AZMEET15** owned by the AzMeet
agent.

## 1. `azctl` (iso/crates/azctl)

### 1.1 Production hosts, domains, providers

| file:line | value | what it is | risk | config key | status |
|---|---|---|---|---|---|
| ctl/config.rs:147-221 (was fleet.rs:287, overflow.rs:57, providers.rs:505/749, config.rs:268) | `s3.azlin.io` for every env in `node provision` / `overflow up` / `dns rdns` / the `init` prompt, `s3-trial.azlin.io` for non-live in `lb sync` | public domain of blocks and nodes (`b1.<domain>`, `n1.<domain>`) | high: a trial node was registered as `https://n1.s3.azlin.io` and its PTR pointed into the live zone while its DNS record was made under s3-trial | `AZLIN_DOMAIN` > `envs.<env>.domain` > live `s3.azlin.io` / else `s3-trial.azlin.io` | FIXED 478864f / 3a26f9e |
| ctl/providers.rs:25-31 | `https://robot-ws.your-server.de`, `https://api.hetzner.cloud/v1`, `https://dns.hetzner.com/api/v1`, `https://api.cloudflare.com/client/v4` | provider API bases | high: no local mock could stand in for Robot / Cloud / DNS / Cloudflare (the dev env only dry-runs) | `AZLIN_PROVIDER_API=<base>`: every call to `<base>/<fixture folder><path>`, also for `--env dev`; fixtures and `--dry-run` win | FIXED d4ec1fb / 65f6a43 (a per-provider base is OPEN: `AZLIN_<PROVIDER>_API_URL`) |
| ctl/providers.rs:207 | the dry run prints `p.base()` | dry-run output | low: shows the production host even with a stand-in named | print `call_url` | OPEN |
| ctl/providers.rs:550-559 | zone `"zone"`, account `"account"` when unset | Cloudflare zone / account ids | med: live calls go to `/zones/zone/...` instead of failing with "not configured" | secrets `cloudflare.zone_id` > `envs.<env>.cloudflare_zone`; account: secrets only - add `envs.<env>.cloudflare_account` and fail when missing | OPEN |
| ctl/providers.rs:744-752 | secret `hetzner.failover_zone_id`; display fallback `azlin-dns-failover.com` | failover zone at Hetzner DNS | med: `secrets init` puts `failover_zone_id` into the cloudflare.yaml template (secrets.rs:190), so filling the template never turns failover on; `envs.<env>.failover_domain` only feeds the printed plan | move the template key to hetzner.yaml; `envs.<env>.failover_zone_id` | OPEN |
| ctl/providers.rs:583, 600, 626-628, 658, 678-683, 771-777 | monitor `https` `/health` every 60 s, 2 retries, 5 s; `per_page=500` without paging; pool `azlin-<env>-<block>`; LB TTL 30, `steering random`; node A/AAAA TTL 86400 | Cloudflare load balancing and DNS | med: >500 records are re-created and stale ones kept; a 1-day TTL slows `node move` | `envs.<env>.lb_ttl`, `envs.<env>.dns_ttl`, `envs.<env>.lb_monitor.*`; paginate | OPEN |
| ctl/fleet.rs:46 | `ubuntu-24.04` | image for `--cloud` server create | low/med | `--cloud-image` | OPEN |
| ctl/fleet.rs:76-88, 388-401; ctl/sites.rs:743 | `eth0`, `<ip>/32`, `<v6>/64`, gateway = first address of the /26, `fe80::1` | static network of every provisioned or moved node | high for `--provider own` sites and other providers (Hetzner's point-to-point setup only) | per-site network config | OPEN |
| ctl/fleet.rs:97-103 | `/dev/sdb,/dev/sdc,/dev/sdd` (Robot), `/dev/sdb` (Cloud) | default data disks the script formats | high: other hardware (NVMe) gets the wrong disks wiped, or none | `--data-disk` exists; per-site/target `data_disks` | OPEN |
| image/provision-rescue.sh:10 with ctl/fleet.rs:128-176 | `BOOT_DISK=/dev/sda`, never set by azctl | target of the destructive `dd` of the image | high: on a machine whose boot disk is not `sda` the image lands on a data disk | `node provision/move --boot-disk` passing `BOOT_DISK=` | OPEN |
| ctl/fleet.rs:116-123 | `releases.target = '<t>.img'`; fallback `<endpoint>/azlin-releases/current/<t>.img.zst` | image URL for flashing | high: `release publish` writes neither the row shape nor `current/`, and the bucket needs signed requests, so `--image-url` is effectively required | `envs.<env>.image_base_url`; record `.img.zst` rows | OPEN |
| ctl/fleet.rs:141-176, 403-417 | `ssh/scp root@<ip>`, `StrictHostKeyChecking=no`, `/tmp/node.toml`, port 22, 3 s / 5 s | provisioning transport | med: host keys never verified | `--ssh-user`, `--ssh-port` | OPEN |
| ctl/fleet.rs:155, 378-381; ctl/sites.rs:795 | 600 s | wait for SSH and `/health` after provision / move | med | `--wait-secs` | OPEN |
| ctl/fleet.rs:324, 329; ctl/sites.rs:767, 774 | `<ip>:7000`, `Ports::default()` (9000 / 7000 / 9100) | cluster address and node.toml ports of a provisioned node | med: ignores `envs.<env>.admin_port` (ops.rs reads it) | `envs.<env>.ports` | OPEN |
| ctl/fleet.rs:325, 377-380; ctl/overflow.rs:86 | `https://<name>.<domain>` | node public URL, health URL, overflow endpoint | med: https forced | `envs.<env>.node_url_template` | OPEN |
| ctl/fleet.rs:336-338 (was `185.12.64.1`, `185.12.64.2`); ctl/control.rs:281 (was ntp1-3.hetzner) | Hetzner's resolvers and NTP servers in every node.toml | node DNS / NTP | high: Hetzner's resolvers answer inside Hetzner's network only | `envs.<env>.dns`, `envs.<env>.ntp` (comma-separated; `off` for no NTP); node_add writes no NTP (the node's defaults) | FIXED a36c4a7 / 16c84e5 |
| ctl/fleet.rs:516-519 | `cloud: None`, `location: "fsn1"` | `node replace` | med: cannot replace onto Cloud or another location | `node replace --location --cloud` | OPEN |
| ctl/mod.rs:453-455, 503-511, 535-537, 598-602, 623, 657 | `cx32`, `fsn1`, `hetzner-robot`, `sx65`, `sx65-2` x 3, weights 100 / 200 / 50 | flag defaults (overflow, sites, block order, node provision / move) | low | the flags; `envs.<env>.default_location` | DESIGN (flag defaults) |
| ctl/inputs.rs:50-59 | UA `azctl/<ver> (+https://azlin.io)` | user agent of input checks | low | - | DESIGN |
| ctl/build.rs:22-64; ctl/inputs.rs:64-498 | kernel.org, GitHub (limine, libsql, warp), ziglang.org, static.rust-lang.org, hub.docker.com, lore.kernel.org | pinned build inputs and their freshness checks | low (MinIO `@latest` and s3-tests at HEAD are not pinned) | `build.mirror` | DESIGN; build.rs is LEAD (zig per host, cargo-zigbuild pinned) |
| ctl/build.rs:465-470 | the shell's `AZLIN_CONTROL_URL` is passed into image builds | control URL compiled into the node | high: an image built in a shell that exported it ignores node.toml's `control_url` (s3d/mod.rs:755) | `azctl build --control-url` | LEAD (build.rs) |

### 1.2 The `dev` environment (the local stack itself)

| file:line | value | what it is | risk | config key | status |
|---|---|---|---|---|---|
| ctl/dev.rs:15, 1087-1089 | env name `dev` | magic environment: dev.json control plane, dry-run providers, 30 s down threshold, dev admin URLs | med: a local stack under any other name gets none of it; one stack per state dir | `envs.<env>.kind = "local"` | OPEN |
| ctl/dev.rs:16, 120-121 | `SQLD_PORT 8080`, `libsql://127.0.0.1:8080?tls=0` | dev sqld and the control URL of every dev node | med: cannot attach to an already running sqld or move it | `dev up --control-url` / `dev.control_url` | OPEN |
| ctl/dev.rs:17, 500 | `TOKEN_PORT 8081` | dev token URL (dev.json, `--base-url`, the suites) | med: a Worker under `wrangler dev` must sit on exactly this port to replace it | `dev up --token-url` (or read `envs.dev.token_server`) | OPEN |
| ctl/dev.rs:18-19, 70-71, 400, 541-543 | LB `9000`, LB admin `9090`, proxy admin `9095`, proxy listeners `18001+i` | balancer and fault proxy | med: 9000 is MinIO's default, 9090 Prometheus' | `dev up --port-base` | OPEN |
| ctl/dev.rs:421-423, 624, 655-657, 735, 749-751 | node ports `9001+i` (S3), `17001+i` (cluster), `9101+i` (admin), copied in three places | dev nodes | med: no second stack beside the first; the bases are repeated | one `dev.port_base` | OPEN |
| ctl/dev.rs:124-146 | `/opt/sqld/...`, `<cache>/sqld/sqld`, then `PATH` | sqld lookup | low (`AZLIN_SQLD` first; the doc line says PATH second) | `AZLIN_SQLD` | DESIGN |
| ctl/dev.rs:317-321 | `AZLIN_KEYCHAIN=file`, `AZLIN_CONFIG_DIR=<state>/config`, passphrase `dev`, process-wide `set_var` | dev secrets | med: overwrites the operator's config dir for the rest of the process - later `CtlConfig::load()` (build cache, s3tests, differential) read the dev state's empty ctl.toml | pass the folders explicitly | OPEN |
| ctl/dev.rs:429-433; ctl/vm.rs:12 | `10.0.2.2` | the host as QEMU guests see it (slirp) | med: no tap / bridge, no VMs on another host | `dev up --vm-host-addr` | OPEN |
| ctl/dev.rs:451-452, 471, 664-680, 758-774 | public URL `http://127.0.0.1:<s3>`, ipv4 `127.0.0.1`, `bind = 127.0.0.1` | dev node addresses (also what the token server hands out) | med: unreachable from containers or other hosts | `dev up --advertise-host --bind` | OPEN |
| ctl/dev.rs:473-475 | VM nodes: `ntp = []`, which `init` read as Hetzner + pool.ntp.org | NTP of the QEMU nodes | med: an offline laptop waited 90 s at every VM boot | node.toml `ntp = ["off"]` (`azlin_proto::node_toml::ntp_servers`); dev VMs write it | FIXED 4ba3759 / c43960e |
| ctl/dev.rs:489-499, 515-517 | `d-devtest`, `d-devcanary` (14 d), `azlin-ops` (365 d), `azlin-releases` (3650 d, 100 GB; release.rs makes it 50 GB) | dev buckets | low/med: the names are repeated in ops / release / tests | `dev.test_bucket` | OPEN |
| ctl/dev.rs:556-567 | 600 s (VMs) / 90 s (processes); the message always says 90 s | per-node health wait | med: slow TCG VMs | `dev up --health-timeout` | OPEN |
| ctl/dev.rs:805, 824-835 | `RUST_LOG=warn`, `--max-volume-bytes 256 MiB`, `AZLIN_TEST_HOOKS=1`, `AZLIN_DISK_TOTAL=64 GiB` | dev node process environment | low/med: test hooks always on in a local stack | `dev up --node-arg`, `--no-test-hooks` (`UpOpts.extra_node_args` is always empty, mod.rs:1562) | OPEN |
| ctl/dev.rs:841-857 | VM target `cloud-x86` when dev.json has none (`dev up` picks `Target::native()`); forwards 9000 / 7000 / 9100; 1024 MB, 2 vCPU | QEMU spec | med: VM memory and CPUs fixed | `dev up --vm-memory-mb --vm-cpus` | OPEN |
| ctl/dev.rs:862-879 | the token server got no `--base-url` | `dev up`'s token server | high: `pay_url` was `/v1/pay/<id>`, `account_url` empty | `--base-url <dev.token_url>` | FIXED af5b954 / d268677 (token_native.rs is now LEAD) |
| ctl/vm.rs:60-187 | cmdline `console=ttyS0,115200 panic=10 loglevel=5 azlin.slot=a`; CPU `max` / `cortex-a72` (TCG) / `host`; `cache=unsafe`; `hostfwd=tcp:127.0.0.1:...` | QEMU machine | med: TCP and loopback only (no UDP for iroh); `cortex-a72` lacks the LSE atomics `target-cpu=neoverse-n1` (iso/.cargo/config.toml:8) emits - an arm64 image under TCG can SIGILL | `dev up --kernel-append --vm-net`; `AZLIN_TARGET_CPU` | OPEN |
| lb.rs:44-45, 112-140; proxy.rs:39, 72, 125 | `127.0.0.1:9000` / `:9090`, 2 s health checks; proxy `127.0.0.1:9095` | `azctl lb`, `azctl proxy` defaults (copies of dev.rs) | low | `--listen --admin` exist | DESIGN |

### 1.3 Operating a stack

| file:line | value | what it is | risk | config key | status |
|---|---|---|---|---|---|
| ctl/config.rs:12-20 | `$HOME/.config/azlin` | ctl's config folder | low | `AZLIN_CONFIG_DIR` | DESIGN |
| ctl/config.rs:39-41 | `trial` | default environment | low | ctl.toml `env`, `--env` | DESIGN |
| ctl/config.rs:135-145 | `AZLIN_TURSO_URL`, `AZLIN_TURSO_TOKEN`, `AZLIN_DOMAIN`, `AZLIN_DISCORD_WEBHOOK` apply to every env | overrides | med: a CI or local value also redirects `--env live` | env-scoped names (`AZLIN_<ENV>_TURSO_URL`) | OPEN |
| ctl/config.rs:274-278 | `init` accepts `trial` or `live` only | first-time setup | med: a `local` environment never gets its jwt-seed / token-master | allow any name | OPEN |
| ctl/config.rs:58-60 (`token_server`), 55 (`hetzner_project`) | ctl.toml keys nothing reads | dead configuration | low: `azctl init` prompts for the token server URL and nothing uses it | wire into `azctl test e2e --env <x>` / `voucher`, or drop | OPEN |
| ctl/ops.rs:39-43 | down after 30 s (dev) / 120 s | heartbeat threshold | med: release VM images heartbeat every 30 s (s3d/status.rs:431), so dev-env VMs flap; a local stack under another env name uses 120 s | `envs.<env>.down_secs` | OPEN |
| ctl/ops.rs:54-77 | `http://<public_url host>:<admin_port or 9100>` | admin endpoint (non-dev) | high for a single-host stack (per-node admin ports) | per-node admin URL / `envs.<env>.admin_urls` | OPEN |
| ctl/keychain.rs:11 | `io.azlin.ctl` | OS keychain service | low: two operators or stacks on one machine share it | `AZLIN_KEYCHAIN_SERVICE` | OPEN |
| ctl/secrets.rs:176, 188-194, 334 | `["trial", "live"]`, templates only for trial | secrets repo layout | med: another environment's files keep their old recipients | iterate `cfg.envs` | OPEN |
| ctl/secrets.rs:364-401 | `npx wrangler secret put` in `iso/workers/token` (gone since the azworker split) | `secrets push token-server` | high: the push spawned in a missing folder | `iso/azworker/token` | FIXED bfb9180 / b598161 (also on LEAD's branch) |
| ctl/secrets.rs:364-398 | `--env <azctl env>` as the wrangler env | push target | med: wrangler env names must equal azctl's | `envs.<env>.wrangler_env` | OPEN |
| ctl/release.rs:22-46 | `AZLIN_RELEASE_PUBKEY` (build time) plus the dev key in the state dir, always trusted | release keys | med: every build trusts the dev key found locally | gate the dev key on the `dev` feature | OPEN |
| ctl/release.rs:185-200, 289-292, 418-423 | `azlin-releases`, `r2://azlin-releases/<tag>`, 50 GB, 3650 d | releases bucket (anonymous reads: azinit s3/auth.rs:64) | med: another operator cannot rename it; any bucket with this name is world-readable | `envs.<env>.releases_bucket` / `node_config.releases_bucket` | OPEN |
| ctl/release.rs:203-207; ctl/overflow.rs:171-175; ctl/fleet.rs:683 | 3 s (dev) / 20 s; 3 s | waits for nodes to see a new bucket | med: shorter than the 30 s production poll | derive from the poll interval | OPEN |
| ctl/voucher.rs:94-112 | `EUR`, `azlin://voucher/<code>`, A4 | voucher PDF | low/med | `voucher issue --currency` | OPEN |
| ctl/testing/mod.rs:153-159 | 120 s timeout | the one HTTP client, also for providers, ops, release uploads, verify | med: large uploads on slow links | `AZLIN_HTTP_TIMEOUT_SECS` | OPEN |
| ctl/mod.rs:1800-1829 | `AZLIN_IROH_ADDR=127.0.0.1:<port>`, no relay | `azctl test client --iroh` | med: the local relay (:3340) is never used | `--iroh-relay` | LEAD (iroh relay) |
| ctl/testing/gui.rs:28-50, 148 | `../azul/target/{release,debug}/azdrive`, tests in `../azul/apps/azdrive/e2e`, `AZLIN_TOKEN_SERVER` | `azctl test gui` | med: the binary is `AzDrive` (only a case-insensitive file system finds it), the test folder does not exist, and the variable is called `AZLIN_TOKEN_URL` everywhere else | `AZDRIVE`, `--azdrive`, `--tests`; one variable name | OPEN |

`azctl test ...` suites (TEST): their timings, ports and keys (`differential` on 9301-9303 with static
keys, `s3tests` from `ceph/s3-tests` at HEAD, `warp` 1 MiB x 16, `kernel` on 9199, the e2e token-flow
prices / test cards / IBAN / `AZLIN-TEST-1M`, `us-east-1` for aws / rclone, 2 s dev poll assumed by
the revocation waits) are test constants and fine as such; the e2e token-flow expectations fail
against a token server with other prices (read `/v1/tiers` instead) - OPEN.

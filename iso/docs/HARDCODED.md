# Hard-coded values (the servers)

An audit (HARDCODE15, 2026-10-08) of every value fixed in code that matters when a **fully local
stack** has to stand in for production - sqld as Turso on `http://127.0.0.1:8080`, the token server
on `http://127.0.0.1:8081`, the S3 balancer on `http://127.0.0.1:9000` over three nodes (QEMU VMs or
processes), the meet Worker on `http://127.0.0.1:8790`, an iroh relay on `http://127.0.0.1:3340` -
or when another operator, provider or site runs Azlin. The apps' side is in
[HARDCODED-APPS.md](HARDCODED-APPS.md). How to run the local stack: [GETTING-STARTED.md](GETTING-STARTED.md), "The
fully local stack".

Line numbers are those of branch `local/hardcode15` on 2026-10-08 and have moved since; the statuses of
the rows that later reviews fixed were checked again on 2026-10-17. The audit covers the block-store code:
the values storage v1 added (the cluster name `eu1`, the off-site target, burn-in, the price ladder, the
payment providers) are not in it yet. Test-only constants (`#[cfg(test)]`, fixture files) are left out;
the `azctl test ...` suites, which run against live stacks, are summed up in one section.

## Where a value comes from (server side)

| Program | Order, most specific first |
|---|---|
| `azctl` (operator CLI) | its flag > an `AZLIN_*` variable (`AZLIN_TURSO_URL`, `AZLIN_TURSO_TOKEN`, `AZLIN_DOMAIN`, `AZLIN_SECRET_<ENV>_<FILE>_<KEY>`, `AZLIN_PROVIDER_API`, ...; live takes none of the stand-ins (`ctl/env.rs` `VARS`, the registry of every variable azctl names, the refused ones by `live_refused()`: the `AZLIN_TURSO_*`, `AZLIN_PROVIDER_API`/`_FIXTURES`, `AZLIN_DOMAIN`, `AZLIN_ADOPT_ROWS`, the alert channels, `AZLIN_OFFSITE_*`, `AZLIN_SECRET_LIVE_*`; `AZLIN_CONFIG_DIR` and `AZLIN_SECRETS_REPO` are locations live takes) and refuses a run that has one set, ENTERPRISE27 n10, ARCH27 K10, REVIEW28 X-AR4-23) > `~/.config/azlin/ctl.toml` (`AZLIN_CONFIG_DIR` names the folder; `azctl config set envs.<env>.<key> <value>`) > the secrets repo / keychain (secrets only) > the built-in default |
| the node (`azinit`: `init` + `s3d`) | the kernel command line (`azlin.slot=`, `azlin.soak=`) > `node.toml` (fw_cfg, the ESP, the metadata service at `169.254.169.254`; `control_url` and the `[dev]` knobs only in dev builds or builds without a compiled-in URL) > compile-time `AZLIN_CONTROL_URL` / `AZLIN_RELEASE_PUBKEY` > the built-in default; `s3d` flags in process mode only |
| the token server | native `azctl token --listen --state --control-url --control-token --token-master --webhook-secret --base-url --issuer-year --issuer-keys --dev --long-lived` (> its `token.json`); the Worker: wrangler `[vars]` of the environment (`BASE_URL`, `DEV`, `LONG_LIVED`, `ISSUER_YEAR`) and secrets (`CONTROL_URL`, `CONTROL_TOKEN`, `TOKEN_MASTER`, `ISSUER_KEYS`, `WEBHOOK_SECRET`) |
| the Workers | `wrangler.toml` `[env.<name>].vars` (**not inherited** from the top-level `[vars]`: every environment names all of them) > the code's default; secrets with `wrangler secret put` or `.dev.vars` for `wrangler dev` |
| the `dev` environment | `azctl dev up` flags (`--processes`/`--vms`, `--nodes`, `--layout`, `--fault-proxy`, `--canary-release`, ...), `AZLIN_DEV_STATE`, `AZLIN_SQLD`, `AZLIN_AZINIT`, `AZLIN_DEV_PORT_BASE` (the control plane's port, 8080 by default; every other port keeps its distance to it, so a test harness's stack runs beside another; `dev up` records it in the state dir; see 1.2); the ports are recorded in `dev/state/dev.json` |

Status: **FIXED** `<commit>` on `local/hardcode15` - **LEAD** fixed or being fixed on the lead's
`local/infra15` - **OPEN** not fixed, the key it should come from is given - **DESIGN** fixed on
purpose (a contract, a pinned input) - **USER** needs a decision - **AZMEET15** owned by the AzMeet
agent.

## 1. `azctl` (iso/crates/azctl)

### 1.1 Production hosts, domains, providers

| file:line | value | what it is | risk | config key | status |
|---|---|---|---|---|---|
| ctl/config.rs:147-221 (was fleet.rs:287, overflow.rs:57, providers.rs:505/749, config.rs:268) | `s3.azlin.io` for every env in `node provision` / `overflow up` / `dns rdns` / the `init` prompt, `s3-trial.azlin.io` for non-live in `lb sync` | public domain of blocks and nodes (`b1.<domain>`, `n1.<domain>`) | high: a trial node was registered as `https://n1.s3.azlin.io` and its PTR pointed into the live zone while its DNS record was made under s3-trial | `AZLIN_DOMAIN` > `envs.<env>.domain` > live `s3.azlin.io` / the local stack's `nodes.azlin.test` / else `s3-trial.azlin.io` | FIXED 478864f / 3a26f9e |
| ctl/providers/adapters/ (one per provider type with an API), ctl/providers.rs (Cloudflare) | each type's API base in its adapter module (none elsewhere), `https://api.cloudflare.com/client/v4` | provider API bases | high: no local mock could stand in for a provider's API or Cloudflare (the dev env only dry-runs) | `AZLIN_PROVIDER_API=<base>`: every call to `<base>/<fixture folder><path>`, also for `--env dev`; fixtures and `--dry-run` win; the base must be on this computer (`localhost` or a loopback address: the stand-in is sent the environment's credentials, a call to one elsewhere is a usage error, REVIEW28 C2-11); the Worker upload is one of these calls | FIXED d4ec1fb / 65f6a43 (a per-provider base is OPEN: `AZLIN_<PROVIDER>_API_URL`) |
| ctl/providers.rs:207 | the dry run prints `p.base()` | dry-run output | low: shows the production host even with a stand-in named | print `call_url` | OPEN |
| ctl/providers.rs:550-559 | zone `"zone"`, account `"account"` when unset | Cloudflare zone / account ids | med: live calls go to `/zones/zone/...` instead of failing with "not configured" | secrets `cloudflare.zone_id` > `envs.<env>.cloudflare_zone`; account: secrets only | FIXED (REVIEW28 C2-14): `lb sync` refuses a missing zone or account with `not_configured` before a call; the account stays a secret, no `cloudflare_account` setting |
| ctl/providers.rs `failover_dns`, `failover_zone`, `DEFAULT_FAILOVER_DOMAIN` | the zone id was a secret of one provider's file; display fallback `azlin-dns-failover.com` | failover zone at the failover domain's DNS provider | med: `secrets init` put `failover_zone_id` into the cloudflare.yaml template (secrets.rs:190), so filling the template never turned failover on; `envs.<env>.failover_domain` only feeds the printed plan | `envs.<env>.failover_dns` (else the environment's only provider that keeps DNS records), the zone its field `zone_id` | FIXED: the failover domain's DNS provider is a configured provider and the zone one of its fields; several DNS providers and none named is an error that asks to name one |
| ctl/providers.rs:583, 600, 626-628, 658, 678-683, 771-777 | monitor `https` `/health` every 60 s, 2 retries, 5 s; `per_page=500` (every list is read to its last page: `cf_list`, `Api::list`, at most 100 pages); pool `azlin-<env>-<block>`; LB TTL 30, `steering random`; node A/AAAA TTL 86400 | Cloudflare load balancing and DNS | med: a 1-day TTL slows `node move` | `envs.<env>.lb_ttl`, `envs.<env>.dns_ttl`, `envs.<env>.lb_monitor.*` | OPEN |
| ctl/fleet.rs:46 | `ubuntu-24.04` | image for `--cloud` server create | low/med | `--cloud-image` | OPEN |
| ctl/fleet.rs:76-88, 388-401; ctl/sites.rs:743 | `eth0`, `<ip>/32`, `<v6>/64`, gateway = first address of the /26, `fe80::1` | static network of every provisioned or moved node | high for `--provider own` sites and other providers (one provider's point-to-point setup only) | per-site network config | OPEN |
| ctl/fleet.rs `default_data_disks` | `/dev/sdb,/dev/sdc,/dev/sdd` (dedicated), `/dev/sdb` (virtual) | default data disks the script formats | high: other hardware (NVMe) gets the wrong disks wiped, or none | `--data-disk` (`node provision`, `node move`, `node replace`) | FIXED (OPSEC27 M59): a dedicated server has no default, its disks are named or the run refuses; a virtual server keeps `/dev/sdb` |
| image/provision-rescue.sh:10 with ctl/fleet.rs:128-176 | `BOOT_DISK=/dev/sda`, never set by azctl | target of the destructive `dd` of the image | high: on a machine whose boot disk is not `sda` the image lands on a data disk | `node provision/move --boot-disk` passing `BOOT_DISK=` | OPEN |
| ctl/fleet.rs `image_ref` | the newest active image covering the server's profile | the disk image a new server gets | none: no URL and no fallback; the image is read from the control database, checked against its signed manifest and copied over SSH | - | GONE (2026-10-22): the unpinned `azlin-releases/current` fallback and `--image-url` |
| ctl/fleet.rs:141-176, 403-417 | `ssh/scp root@<ip>`, `StrictHostKeyChecking=no`, `/tmp/node.toml`, port 22, 3 s / 5 s | provisioning transport | med: host keys never verified | `--ssh-user`, `--ssh-port` | PARTLY: the rescue system's host keys the provider's API names (a dedicated-server type's `rescue.host_key`) are the only ones the session takes (`StrictHostKeyChecking=yes`, a different key refused, ENTERPRISE27 n10); a provider that names none (a cloud type, or an empty answer): the first key holds for the run (`accept-new`), and before node.toml goes over it must be the fingerprint `--host-key` names (read in the provider's console), or the operator confirms it at the terminal; AzCtl's provisioning form has the field (Rescue host key); a run that cannot ask (`--yes`, `--json`, AzCtl with the field empty) goes on and answers with the unconfirmed fingerprint as a warning (ARCH27 C43); `--ssh-user` / `--ssh-port` OPEN |
| ctl/fleet.rs:155, 378-381; ctl/sites.rs:795 | 600 s | wait for SSH and `/health` after provision / move | med | `--wait-secs` | OPEN |
| ctl/fleet.rs:324, 329; ctl/sites.rs:767, 774 | `<ip>:7000`, `Ports::default()` (9000 / 7000 / 9100) | cluster address and node.toml ports of a provisioned node | med: ignores `envs.<env>.admin_port` (ops.rs reads it) | `envs.<env>.ports` | OPEN |
| ctl/fleet.rs:325, 377-380; ctl/overflow.rs:86 | `https://<name>.<domain>` | node public URL, health URL, overflow endpoint | med: https forced | `envs.<env>.node_url_template` | OPEN |
| ctl/fleet.rs:336-338 (was `185.12.64.1`, `185.12.64.2`); ctl/control.rs:281 (was three NTP hosts of one provider); ctl/config.rs `DEFAULT_NODE_DNS` | one provider's resolvers and NTP servers in every node.toml; now `9.9.9.9`, `1.1.1.1`, `8.8.8.8` and no NTP (the node's `pool.ntp.org` default) | node DNS / NTP | high: that provider's resolvers answered inside its own network only | `envs.<env>.dns`, `envs.<env>.ntp` (comma-separated; `off` for no NTP); node_add writes no NTP (the node's defaults) | FIXED a36c4a7 / 16c84e5 |
| ctl/fleet.rs `replace` | a dedicated server at the provider `--provider` names (else the only one with servers), `create: None`, `location: None` | `node replace` | med: cannot replace onto a virtual server | `node replace --create <type> --location` | OPEN |
| ctl/mod.rs (overflow, sites, block order, node provision / move) | weights 100 / 200 / 50; no server type, location or provider type (the overflow servers' type and location come from `--server-type` / `--location` or the provider's fields `server_type` / `location`, a site's `provider` defaults to empty, the provider is the only one able when `--provider` names none; the bare-metal image and server type are no longer defaults: `--target` and `--type` are named) | flag defaults | low | the flags; the provider's fields | DESIGN (flag defaults) |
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
| ctl/dev.rs:473-475 | VM nodes: `ntp = []`, which `init` read as one provider's NTP hosts + pool.ntp.org | NTP of the QEMU nodes | med: an offline laptop waited 90 s at every VM boot | node.toml `ntp = ["off"]` (`azlin_proto::node_toml::ntp_servers`); dev VMs write it | FIXED 4ba3759 / c43960e |
| ctl/dev.rs:489-499, 515-517 | `d-devtest`, `d-devcanary` (14 d), `azlin-ops` (365 d) | dev buckets | low/med: the names are repeated in ops / tests | `dev.test_bucket` | OPEN (the `azlin-releases` bucket is gone, 2026-10-22) |
| ctl/dev.rs:556-567 | 600 s (VMs) / 90 s (processes); the message always says 90 s | per-node health wait | med: slow TCG VMs | `dev up --health-timeout` | OPEN |
| ctl/dev.rs:805, 824-835 | `RUST_LOG=warn`, `--max-volume-bytes 256 MiB`, `AZLIN_TEST_HOOKS=1`, `AZLIN_DISK_TOTAL=64 GiB` | dev node process environment | low/med: test hooks always on in a local stack | `dev up --node-arg`, `--no-test-hooks` (`UpOpts.extra_node_args` is always empty, mod.rs:1562) | OPEN |
| ctl/dev.rs:841-857 | the VM profile of this machine's arch when dev.json names none (`Target::native()`); forwards 9000 / 7000 / 9100; 1024 MB, 2 vCPU | QEMU spec | med: VM memory and CPUs fixed | `AZLIN_VM_MEMORY_MB`, `AZLIN_VM_CPUS` (kept in dev.json) | LEAD (memory / CPUs) |
| ctl/dev.rs:862-879 | the token server got no `--base-url` | `dev up`'s token server | high: `pay_url` was `/v1/pay/<id>`, `account_url` empty | `--base-url <dev.token_url>` | FIXED af5b954 / d268677 (token_native.rs is now LEAD) |
| ctl/vm.rs:60-187 | cmdline `console=ttyS0,115200 panic=10 loglevel=5 azlin.slot=a`; CPU `max` / `cortex-a72` (TCG) / `host`; `cache=unsafe`; `hostfwd=tcp:127.0.0.1:...` | QEMU machine | med: TCP and loopback only (no UDP for iroh); `cortex-a72` lacks the LSE atomics `target-cpu=neoverse-n1` (iso/.cargo/config.toml:8) emits - an arm64 image under TCG can SIGILL | `dev up --kernel-append --vm-net`; `AZLIN_TARGET_CPU` | OPEN |
| lb.rs:44-45, 112-140; proxy.rs:39, 72, 125 | `127.0.0.1:9000` / `:9090`, 2 s health checks; proxy `127.0.0.1:9095` | `azctl lb`, `azctl proxy` defaults (copies of dev.rs) | low | `--listen --admin` exist | DESIGN |

### 1.3 Operating a stack

| file:line | value | what it is | risk | config key | status |
|---|---|---|---|---|---|
| ctl/config.rs:12-20 | `$HOME/.config/azlin` | ctl's config folder | low | `AZLIN_CONFIG_DIR` | DESIGN |
| ctl/config.rs:39-41 | `trial` | default environment | low | ctl.toml `env`, `--env` | DESIGN |
| ctl/env.rs `VARS` (`live_refused()`) | `AZLIN_TURSO_URL`, `AZLIN_TURSO_TOKEN`, `AZLIN_DOMAIN`, `AZLIN_DISCORD_WEBHOOK`, ... apply to every env but live | overrides | none for live: a live run that finds one set refuses before it acts, and no reader hands one to live (ARCH27 K10-2..K10-6) | - | FIXED (ENV27) |
| ctl/config.rs:274-278 | `init` accepts `trial` or `live` only | first-time setup | med: a `local` environment never gets its jwt-seed / token-master | allow any name | OPEN |
| ctl/config.rs:154, 360, 565 (`token_server`; a provider project key at 55 is gone) | ctl.toml keys nothing reads | dead configuration | low: `azctl init` prompts for the token server URL and nothing uses it | wire into `azctl test e2e --env <x>` / `voucher`, or drop | OPEN |
| ctl/ops.rs:39-43 | down after 30 s (dev) / 120 s | heartbeat threshold | med: release VM images heartbeat every 30 s (s3d/status.rs:431), so dev-env VMs flap; a local stack under another env name uses 120 s | `envs.<env>.down_secs` | OPEN |
| ctl/ops.rs `admin_url` | `https://<public_url host>:<admin_port or 9100>` (TLS only since ENTERPRISE27 B01; the certificate is the node's identity key, pinned to its signed `nodes` row) | admin endpoint (non-dev) | high for a single-host stack (per-node admin ports) | per-node admin URL / `envs.<env>.admin_urls` | OPEN (the address); the plain HTTP is GONE |
| ctl/keychain.rs:11 | `io.azlin.ctl` | OS keychain service | low: two operators or stacks on one machine share it | `AZLIN_KEYCHAIN_SERVICE` | OPEN |
| ctl/secrets.rs:176, 188-194, 334 | `["trial", "live"]`, templates only for trial | secrets repo layout | med: another environment's files keep their old recipients | iterate `cfg.envs` | OPEN |
| ctl/secrets.rs:364-401 | `npx wrangler secret put` in `iso/workers/token` (gone since the azworker split) | `secrets push token-server` | high: the push spawned in a missing folder | `iso/azworker/token` | FIXED bfb9180 / b598161 (also on LEAD's branch) |
| ctl/secrets.rs:364-398 | `--env <azctl env>` as the wrangler env | push target | med: wrangler env names must equal azctl's | `envs.<env>.wrangler_env` | OPEN |
| ctl/release.rs:22-46 | `AZLIN_RELEASE_PUBKEY` (build time) plus the dev key in the state dir, always trusted | release keys | med: every build trusts the dev key found locally | gate the dev key on the `dev` feature | FIXED (`trusted_keys_from`: only a `dev` build trusts or makes the dev key) |
| ctl/release.rs (old publish) | `azlin-releases`, `r2://azlin-releases/<tag>` | releases bucket | - | - | GONE (2026-10-22): images live in the control database only (`azctl image ...`) |
| ctl/release.rs:203-207; ctl/overflow.rs:171-175; ctl/fleet.rs:683 | 3 s (dev) / 20 s; 3 s | waits for nodes to see a new bucket | med: shorter than the 30 s production poll | derive from the poll interval | OPEN |
| ctl/voucher.rs:94-112 | `EUR`, `azlin://voucher/<code>`, A4 | voucher PDF | low/med | `voucher issue --currency` | OPEN |
| ctl/testing/mod.rs:153-159 | 120 s timeout | the one HTTP client, also for providers, ops, release uploads, verify | med: large uploads on slow links | `AZLIN_HTTP_TIMEOUT_SECS` | OPEN |
| ctl/mod.rs:1800-1829 | `AZLIN_IROH_ADDR=127.0.0.1:<port>`, no relay | `azctl test client --iroh` | med: the local relay (:3340) is never used | `--iroh-relay` | LEAD (iroh relay) |
| ctl/testing/gui.rs:28-50, 148 | `../azul/target/{release,debug}/azdrive`, tests in `../azul/apps/azdrive/e2e`, `AZLIN_TOKEN_SERVER` | `azctl test gui` | med: the binary is `AzDrive` (only a case-insensitive file system finds it), the test folder does not exist, and the variable is called `AZLIN_TOKEN_URL` everywhere else | `AZDRIVE`, `--azdrive`, `--tests`; one variable name | FIXED (LEAD): `test gui` runs azul's own suites (`--azul`, `$AZUL_DIR`) with the environment's `AZLIN_TOKEN_URL` |

`azctl test ...` suites (TEST): their timings, ports and keys (`differential` on 9301-9303 with static
keys, `s3tests` from `ceph/s3-tests` at HEAD, `warp` 1 MiB x 16, `kernel` on 9199, the e2e token-flow
prices / test cards / IBAN / `AZLIN-TEST-1M`, `us-east-1` for aws / rclone, 2 s dev poll assumed by
the revocation waits) are test constants and fine as such; the e2e token-flow expectations fail
against a token server with other prices (read `/v1/tiers` instead) - OPEN.

## 2. The node (iso/crates/azinit)

| file:line | value | what it is | risk | config key | status |
|---|---|---|---|---|---|
| s3d/mod.rs:47, 753-761; ctl/build.rs:465-470 | `option_env!("AZLIN_CONTROL_URL")` wins over node.toml's `control_url` in release builds | the control plane (Turso) of a node | high: a release image built in a shell that exported it ignores the local sqld | `azctl build --control-url`; log which URL won | DESIGN (D3: the image names its Turso) + LEAD (build.rs) |
| init/sntp.rs:36-46 (was the list), init/mod.rs:164-174 | three NTP hosts of one provider, then `pool.ntp.org` when node.toml names none (now `0-3.pool.ntp.org`); 90 s boot wait; resync every 1800 s | SNTP | med: offline VMs waited 90 s; no way to say "no NTP" | node.toml `ntp` (`azlin_proto::node_toml::DEFAULT_NTP`, `["off"]` = none) | FIXED 4ba3759 / c43960e |
| init/net.rs `DEFAULT_RESOLVER`, `PUBLIC_RESOLVERS`; util/dns.rs `PUBLIC` | `8.8.8.8` first when node.toml and DHCP give none (was one provider's `185.12.64.1`), then `9.9.9.9`, `1.1.1.1` in resolv.conf; s3d's fallback tiers Quad9 / Cloudflare (DoT, DoH, UDP) | resolvers | med: a provider's own resolvers only answer inside its network and sometimes fail | node.toml `dns`, `dns_fallback` (`["off"]`) | DESIGN (PLAN §4.8 "DNS", DNS17); ctl writes `envs.<env>.dns`, default `9.9.9.9, 1.1.1.1, 8.8.8.8` (`DEFAULT_NODE_DNS`) |
| init/config.rs:10-13, 29-55 | fw_cfg `opt/azlin/node.toml`, ESP label `AZLINESP`, `169.254.169.254:80` `GET /latest/user-data` (`METADATA_URL`, `METADATA_PATH`; was one provider's own path) | where node.toml comes from | high for clouds without the EC2-style path (AWS IMDSv2 wants a token header, GCP another path and header) | cmdline `azlin.metadata_url=` (not read by this release) | DESIGN (the EC2-style path, no provider's own) / OPEN for other clouds |
| init/supervisor.rs:12, 80-119 | uid 1000, `env_clear()`, `PATH=/`, `HOME=/run/azlin`, `AZLIN_LOG=info`; only `--node-toml` / `--data-dir` passed | s3d under init | med: `AZLIN_LOG`, `AZLIN_TEST_HOOKS`, `AZLIN_DISK_TOTAL`, `--fast-raft`, `--max-volume-bytes` never reach s3d in an image | node.toml `log_level`, `dev.fast_raft`, `dev.max_volume_bytes` | OPEN |
| s3d/store/mod.rs:380-390 | `AZLIN_DISK_TOTAL`, else `used x 8` | disk total reported to node_status and placement | high: an image node (environment cleared) reports 8x its use, so fill and capacity thresholds mean nothing | `statvfs`, or node.toml `disk_total_bytes` | OPEN |
| s3d/mod.rs:1008-1013; azlin-client/src/lib.rs:21, 274-277 | `iroh::endpoint::presets::N0`, UDP port 7001 (`[iroh] port`, DNS17; was random); ALPN `azlin/s3/1` written twice | S3 over iroh: n0's public relays and discovery | high: the local relay on :3340 cannot be used, VMs need the Internet, ids are published to n0 | node.toml `iroh.relay_url`, `iroh.port`; client `AZLIN_IROH_RELAY` | LEAD |
| s3d/status.rs:431 | heartbeat 10 s (dev feature) / 30 s | node_status heartbeat | med: release VM images in the `dev` env (30 s threshold) flap | node.toml `heartbeat_secs` | OPEN |
| s3d/status.rs:123-126, 239, 321; s3d/s3/auth.rs:58-61 | `/admin/*` open when `admin_token_sha256` is unset; `AZLIN_TEST_HOOKS` turns on fault injection, a wildcard key and CreateBucket in release builds | admin / test hooks | med (security): a node started by hand without a token exposes admin on 0.0.0.0 | require the token; hooks only with the `dev` feature | FIXED (REVIEW-2026-10 F26: without `admin_token_sha256` every admin request is refused, and s3d warns at start) |
| s3d/upgrade.rs:33-41; s3d/repair.rs:118-129; azlin-proto node_toml.rs `Dev` | `dev.release_pubkeys`, `dev.delete_purge_secs`, ... honoured by release builds | "dev-only" knobs | med (security): node.toml can add trusted signing keys or cut retention below 14 days on a production node | gate the `[dev]` table on the `dev` feature | FIXED 06ec722 / 5c420cb (AZLINSEC17 F27: a release build, its control URL compiled in, drops the whole table at start and logs it; `AZLIN_TEST_HOOKS` likewise only in such dev builds) |
| s3d/s3/auth.rs | (anonymous reads of `azlin-releases`) | - | - | - | GONE (2026-10-22): no bucket is public |
| s3d/compaction.rs:84-114; s3d/coldexport.rs:76-91 | writes through `node.public_url()` | archive / cold-export self-calls | med: inside QEMU the public URL is a host address | loopback `s3_addr` / node.toml `self_url` | OPEN |
| azlin-proto/src/s3req.rs:34, 46 (used by s3d/remote.rs:40, coldexport.rs:67) | region `us-east-1`, no caller sets it | SigV4 region of outgoing S3 requests (overflow, cold export) | high for B2 (`us-west-00x`), R2 (`auto`) and region-checking MinIO | `node_config remote_s3:<block>:region`, `cold_export_region` | OPEN |
| s3d/mod.rs:858; util/http.rs:26-27, 59 | 60 s total timeout for node HTTP (kernels, overflow chunks, 256 MiB bundles); UA `azctl/<ver>` on node traffic | node HTTP client | med: a 256 MiB bundle needs > 4.3 MB/s | node.toml `http.timeout_secs`; UA `azinit/<ver>` | OPEN |
| s3d/cluster/mod.rs:134-243; s3d/raft/mod.rs:46-58 | RPC 5 s / 10 s, Raft heartbeat 500 ms, election 1.5-3 s (`--fast-raft` 150 / 450-900 ms) | cluster timing | med: elections flap on loaded TCG VMs | node.toml `[raft]`, `cluster.rpc_timeout_secs` | OPEN |
| init/upgrade.rs:126-137 | probe `127.0.0.1:<admin>/health` | slot promotion health check | med: with node.toml `bind` set elsewhere promotion never happens | probe the `bind` address | LEAD (init/upgrade.rs) |
| init/disks.rs:90-132 | `/data/<label>`, `azlin-data*`, `mq-deadline`, `read_ahead_kb 4096` | data disks | low/med: NVMe wants `none` | node.toml `disks.scheduler` | OPEN |
| init/net.rs:25-34, 220, 363-366 | DHCP on the first interface in `read_dir` order; DHCP hostname `azlin` | network defaults | med: multi-NIC hosts | node.toml `[[net]]` (not applied on the metadata path) | OPEN |
| init/mod.rs:30-31, upgrade.rs:18, s3d/upgrade.rs:25, s3d/disks.rs:19, ... | `/run/azlin/*`, `/sys/firmware/qemu_fw_cfg/...`, `/dev/kmsg`, `/etc/resolv.conf` | image-internal paths between init and s3d | low (guarded by `is_dir()` in process mode) | - | DESIGN |
| s3d/mod.rs:768; azlin-proto node_toml.rs `Dev::poll_interval_secs` | control poll 10 s (the doc says 30 s in production) | Turso poll | low/med | node.toml `control.poll_secs` | OPEN |

### 2.x The network extras (NETOPS17)

| Where | Value | What | Change it with |
|---|---|---|---|
| init/firewall.rs | table `inet azlin`, set `peers4`, `RETRY_SECS` 60, `MAX_PEERS` 256, `MAX_ADMIN_FROM` 16 | the node firewall | node.toml `[firewall]` (`enabled`, `admin_from`, `peers`) |
| azlin-proto/node_toml.rs | `Firewall.enabled` defaults to `true`; `Firewall::policy` | **decided otherwise** (D62, OD6): the firewall is on by default and the local stack turns it off explicitly. There is no provider firewall on a 10 Gbit/s uplink, so this is the only network filter. A release build keeps it on whatever `enabled` says and opens the admin port only to `admin_from` (to nobody when empty); `POST /admin/firewall` refuses both there, and `node provision` writes no empty `admin_from` outside dev (ENTERPRISE27 n10). The listeners bind 0.0.0.0 behind it | dev builds only: `enabled = false`, an empty `admin_from` (anyone) |
| init/firewall.rs | UDP 67 -> 68 accepted, ICMP and ICMPv6 accepted | DHCP replies, path MTU, IPv6 neighbour discovery | code |
| s3d/netops.rs | `/run/azlin/firewall/peers.json`, `/run/azlin/netx.json` | s3d -> init peers, init -> s3d status | code |
| init/vlan.rs | `vlan<id>`, `RETRY_SECS` 60 | the vSwitch link | node.toml `[vswitch]` |
| azlin-proto node_toml.rs | `DEFAULT_VSWITCH_MTU` 1400 | the smallest private VLAN MTU of the providers | node.toml `[vswitch] mtu`, `vswitch set --mtu` |
| azlin-proto netops.rs | `vswitch_addr:<id>`, `dns_forget:<name>`, `FORGET_MAX_AGE_SECS` 7 days, `MAX_FORGETS` 64 | Turso node_config keys | `azctl vswitch set`, `azctl dns forget` |
| azctl ctl/providers/adapters/ (the DNS adapter) | a second API base for zones, in the adapter module | a provider whose zones moved to its cloud API | `AZLIN_PROVIDER_API`; the provider's field `api` (`legacy` / `cloud`; was a ctl.toml key) |
| azctl ctl/providers/adapters/ (the DNS adapter) | `CLOUD_PER_PAGE` 50, `MAX_PAGES` 40 | record listings | code |

## 3. Shared crates (azlin-proto, azlin-client)

| file:line | value | what it is | risk | config key | status |
|---|---|---|---|---|---|
| azlin-proto/src/node_toml.rs `Ports::default` | ports 9000 / 7000 / 9100 | node listeners | low | node.toml `ports` | DESIGN |
| azlin-proto/src/creds.rs:18-21, 105, 110 | 12 h credentials, 30-day epochs, 7-day lead; epoch base 2026-01-01 written twice | credential lifetimes | med: a stack nobody rotates (`azctl` writes the sealed rows) stops accepting credentials after about two epochs | token `temp_lifetime_secs`; automatic rotation | OPEN |
| azlin-proto/src/control.rs:444-447 | fill target 0.80, warn 0.40, order 0.50, stop 0.85 | capacity policy | low/med | `node_config` | OPEN |
| azlin-proto/src/paging.rs:16 | 120 s | heartbeat age counted as down | low | Worker `DOWN_SECS` | DESIGN |
| azlin-client/src/lib.rs:156 vs azlin-token/src/lib.rs:279 | `POST /v1/drives/{id}/refresh`; the server routes `/credentials` | credential refresh | high: every refresh 404s (found by AZCLOUD15) | - (a bug) | FIXED: the client posts to `/v1/drives/{id}/credentials` |
| azlin-client/src/lib.rs:133-255 | token client 30 s, S3 120 s total, iroh connect 20 s, Host fallback `azlin` | client timeouts | low/med | `TokenServer::with_client` | OPEN |
| azlin-client/examples/azdrive.rs:10 | `http://127.0.0.1:8081` | the example's token URL | low (argv[1] wins) | `AZLIN_TOKEN_URL`, as tests/vm.rs | OPEN |

## 4. The token server (azlin-token, native and Worker) and the Workers

| file:line | value | what it is | risk | config key | status |
|---|---|---|---|---|---|
| azlin-token/src/lib.rs:108-110, 142 with payments.rs:121, drives.rs:401 | `base_url` empty natively | `pay_url` and a drive's `account_url` | high: relative `pay_url`, empty `account_url` | `azctl token --base-url` (default `http://<listen>`), Worker `BASE_URL` | FIXED af5b954 / d268677 (native) |
| azworker/token/wrangler.toml `[env.live]`; azworker/watcher/wrangler.toml `[env.trial]`, `[env.live]` | no `vars` (wrangler does not inherit them) | Worker settings | high: `wrangler deploy --env live` ran with an empty BASE_URL and the code's DEV / LONG_LIVED / ISSUER_YEAR | every `[env.*]` names every var (azctl's test checks it); `[env.local]` for `wrangler dev` | FIXED dee8de5 / 3d32112 / 1824fc3 |
| azlin-token/src/lib.rs:119-121; azworker/token/src/lib.rs:67; blind.rs:51, 225-232 | issuer year `2026`; the accepted window [year-3, year] follows the config, not the clock | blind-RSA issuer keys | high: goes stale on 2027-01-01 - new keys stay 2026, a client using the current year is rejected | native `--issuer-year` (d268677), Worker `ISSUER_YEAR`; the clock as the default | FIXED 85830a1 / cf4ba96 (AZLINSEC17 F31: `Config::issuer_year` follows the clock unless set; a Worker without this year's `ISSUER_KEYS` keeps issuing with the newest earlier year's and logs it; redemption accepts the clock's year too; `ISSUER_YEAR = "0"` everywhere) |
| azworker/token/src/lib.rs:5 vs blind.rs:51 | docs `"<tier>-<year>"`, code `"{tier}/{year}"`; no `azctl token keys` | ISSUER_KEYS format and generator | high: a missing key made each isolate mint its own issuer | `azctl token keys --file F --year Y`; the Worker refuses to start without one key per tier | FIXED: `azctl token keys --file F --year Y` writes `ISSUER_KEYS` |
| azlin-token/src/lib.rs:238-248; schema/control.sql:181-182 | 20 signups / 600 s per IP, in memory; `token_rate_limits` unused | signup rate limit | med: per isolate in the Worker | `SIGNUP_RATE_LIMIT`, `SIGNUP_RATE_WINDOW_SECS`, kept in the table | OPEN |
| azlin-token/src/payments.rs:87-152, 207-228; tiers.rs:13-75 | months {1,3,6,12,24}; a VAT table; EUR; tier prices; test cards / IBAN / vouchers in dev mode | billing policy | med: operator- and law-specific, goes stale | `TIERS` / `VAT_RATES` vars or tables | USER |
| azlin-token/src/drives.rs:13-16, 391, 409, 435-477, 507 | family idle 90 d, lockdown 48 h, long-lived keys 366 d, region `us-east-1`, bucket `d-<id>`, tier `100GB`, name `Azlin Storage`, 14 d grace | account policy and drive defaults | low/med | token config | OPEN |
| azworker/token/wrangler.toml routes; azworker/watcher/wrangler.toml routes | `token-trial.azlin.io`, `token.azlin.io`, `status-trial.azlin.io`, `status.azlin.io` | custom-domain routes | med: another operator edits wrangler.toml; a plain `wrangler deploy` has no route and `workers_dev = false` | generate from `AZLIN_DOMAIN` / `envs.<env>.domain` | OPEN |
| azworker/token/wrangler.toml, azworker/watcher/wrangler.toml `[triggers]` | cron `*/5 * * * *` (the native tick runs every 5 s) | `Service::tick` cadence | low/med: "approves after 5 s" takes up to 5 min in the Worker | - | DESIGN |
| azworker/watcher/src/lib.rs:93, 125-126 | the Discord body and username, `max-age=60`, CORS `*` | paging / status.json | low | `WEBHOOK_FORMAT` | OPEN |

## 5. The meet Worker (cf-workers/meet) - AZMEET15

| file:line | value | what it is | risk | config key | status |
|---|---|---|---|---|---|
| cf-workers/meet/src/db/libsql-http.js:39-42 | `libsql://` -> `https://` always | DB URL mapping | med: `libsql://127.0.0.1:8080?tls=0` (the dev sqld) becomes `https://127.0.0.1:8080?tls=0/v2/pipeline` | honour `?tls=0` as azlin-proto's hrana.rs does | AZMEET15 |
| cf-workers/meet/dev-server.mjs:23-32; README.md:77-108 | port 8787, `.meet-dev.sqlite` | the local mock | low: the stack runs it on 8790 (`--port` / `PORT`) | `PORT=8790` | AZMEET15 (DESIGN) |
| cf-workers/meet/src/handler.js:53-54; wrangler.toml:35 | `https://azul.rs/`, `azlin://meet/` | download link (`DOWNLOAD_URL`), deep-link prefix (no var) | low/med: no staging scheme | `APP_LINK_PREFIX` var | AZMEET15 |
| cf-workers/meet/wrangler.toml:3-15 | `LIBSQL_URL` / `LIBSQL_AUTH_TOKEN` | secret names | low: the other Workers say `CONTROL_URL` / `CONTROL_TOKEN` | align the names | AZMEET15 |

## 6. Image, build configuration, shared code

| file:line | value | what it is | risk | config key | status |
|---|---|---|---|---|---|
| iso/.cargo/config.toml:5, 8 | `target-cpu=x86-64-v3`, `target-cpu=neoverse-n1` | ISA baseline of the image binaries | high under TCG: `azctl` runs arm64 VMs as `-cpu cortex-a72` (Armv8.0, no LSE); x86-64-v3 needs AVX2 / BMI2 | `AZLIN_TARGET_CPU` read by `azctl build` | OPEN (LEAD owns build.rs) |
| iso/image/build.sh:121-123; limine.conf:11-16 | `console=ttyAMA0` / `ttyS0,115200`, `panic=10`, `loglevel=5`, `mitigations=off` (the removed provider-named target) | built-in kernel command line | med: other consoles need a rebuild | `AZLIN_KERNEL_CMDLINE_EXTRA` | LEAD (build.sh) |
| iso/image/mkdata.sh:7-12; mkdisk.sh:13-26 | 2 x 8 GiB data disks, ESP 256 MiB, 300 MiB image | image geometry | low | `DATA_DISKS`, `DATA_DISK_SIZE` | OPEN |
| .github/workflows/iso-release.yml:140-141 | `npx wrangler deploy` without a version | the Workers' deploy | high: whatever npm serves; wrangler 4.15's workerd silently falls back from compatibility_date 2026-09-01 to 2025-05-08 | `wrangler@4.148.0`, pinned | FIXED: `npx --yes wrangler@4.148.0` |
| iso/azworker/*/wrangler.toml `[build]` | `cargo install -q worker-build` (unpinned) | the Worker build | med: a new worker-build changes the build | `worker-build 0.8.7` | FIXED: `cargo install worker-build --version 0.8.7 --locked` |
| iso/kernel/common.config | no `CONFIG_FILE_LOCKING` (EXPERT + allnoconfig turn it off) | kernel of every image | high: s3d could never open raft.db / meta.db ("database is locked") on any image, bare metal included | `CONFIG_FILE_LOCKING=y` | FIXED: `CONFIG_FILE_LOCKING=y` (a found bug, not a setting) |
| iso/image/build.sh:7-23; Dockerfile:4-17 | the build cache, pinned kernel / limine / Debian snapshot / zig | pinned inputs | low | `AZLIN_BUILD_CACHE`, `AZLIN_BUILD_WORK` | DESIGN / LEAD |
| shared/azlin-kit/src/harness.rs:156-176 | `~/Library/Application Support/Azlin/<app>`, `%APPDATA%\Azlin`, `$XDG_DATA_HOME/azlin` | the harness apps' data folder | low (`--data-dir` wins; the folder's case differs per OS) | - | DESIGN |
| apps/notes/src/lib.rs:424-426; model.rs:272 | sample library epoch 2026-09-14, twice | `--sample` data | low (stable screenshots) | one const | DESIGN |

## 7. Bugs found while tracing (not configuration)

- **Native vs Worker token server**: pending approvals and the rate limiter live in memory, so in the
  Worker they exist per isolate; a delayed approval fires only if a later request hits the same
  isolate. The payment webhook (payments.rs:390-424) checks no signature although its doc names an
  HMAC under `token-webhook-secret`; nothing configures that secret. FIXED (AZLINSEC17): HMAC-SHA256
  of the raw body in `x-provider-signature`, `--webhook-secret` / `WEBHOOK_SECRET`, event ids once,
  a 7-day window (iso/docs/REVIEW-2026-10.md F1).
- **The trial Worker runs `DEV=1`**: unpaid signups, test vouchers, the mock `/pay` page, `/v1/dev/*`
  and an unauthenticated `set_read_only` (drives.rs:909-911) are reachable on a public URL - fine only
  while the trial stays private. `GET /v1/pay/<id>` is served even with dev mode off (lib.rs:272).
  FIXED (AZLINSEC17 F28): the trial Worker runs `DEV = "0"`, and the token server turns the dev
  switches off whatever `DEV` / `--dev` says unless its `BASE_URL` is a loopback address
  (`azlin_token::dev_allowed`).
- **azlin-client**: `refresh()` posted to a route the server does not have (FIXED: `/credentials`);
  `signup()` uses the dev-only `POST /v1/drives`, so the client only works against dev token servers.
- **`dev up` message**: waits 600 s for VMs but always prints "NOT healthy after 90 s" (dev.rs:563).
- **Releases bucket**: gone (2026-10-22); images live in the control database.
- **Retention interval** is read once at start (repair.rs:200-206) although control.sql says
  `node_config` is read on each poll.
- **Docs vs code**: secrets.rs's doc says "repo first, then `AZLIN_SECRET_...`" but the variable
  wins; `build.cache_endpoint` beats `AZLIN_CACHE_ENDPOINT` while `AZLIN_BUILD_CACHE` beats
  `build.cache_dir`.

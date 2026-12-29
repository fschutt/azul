# Getting started

Everything here runs from `iso/` of `fschutt/azul-apps`. The programs are described in
[../README.md](../README.md); the storage design is [architecture.md](../../planning/architecture.md), what
is built and proven [../STATUS.md](../STATUS.md). Commands are listed in full in [COMMANDS.md](COMMANDS.md).

## 1. Build

Requirements: Rust 1.100.1 (`rust-toolchain.toml` pins it), a C toolchain (for `aws-lc-sys` and `rusqlite`),
and for the images Linux with the packages in `image/Dockerfile` (or Docker on macOS).

```sh
cd iso
cargo build -p azctl -p azinit --features azctl/dev,azinit/dev   # target/debug/azctl and target/debug/azinit
cargo test --workspace --features azctl/dev,azinit/dev           # unit tests (proto, token, azinit, azctl)
```

`azctl` is the control plane you run on your laptop; `azinit` is the node binary (`init` as PID 1 of the
image, `s3d` as the S3 server). `azctl` links the node's code, so `azctl dev up --processes` runs each node as
`azctl s3d`; `AZLIN_AZINIT` names an `azinit` build to run instead. `azctl build --host` builds both and
copies them into `out/`.

## 2. The local environment

azctl's built-in database stands in for Turso (`azctl local-db`: Turso's HTTP protocol, SQLite underneath).
`AZLIN_DEV_DB=sqld` takes `sqld`, Turso's own server, instead: `azctl build fetch --only sqld` (x86-64 Linux),
or point `AZLIN_SQLD` at a binary. `azctl dev stack up` starts every other service beside the storage
([../../local/README.md](../../local/README.md)).

**Stage 0**, the production layout of storage v1: one node, 4+2 over 12 disks (directories in process mode;
`--preset stage0` is the same with 1 GiB directory disks).
`dev up` burns every disk in, signs a one-server cluster map with a dev map key, applies it, and starts the
WebDAV stand-in (on a thread of `azctl mock-host`) on `:8797` as the off-site target (`AZLIN_DEV_DAV` names another one):

```sh
./target/debug/azctl dev up --processes --nodes 1 --layout 4+2 --disks-per-node 12
./target/debug/azctl dev status
./target/debug/azctl --env dev check               # every operator command works against it with --env dev
./target/debug/azctl --env dev map show
./target/debug/azctl test e2e --processes --no-up  # the acceptance suites against the running node
./target/debug/azctl dev logs --node n1
./target/debug/azctl dev down --wipe               # stop and delete iso/dev/state
```

**Three servers** (what `dev up` starts without a preset): `./target/debug/azctl dev up --processes` starts three
servers with three disks each on the cluster map. Every chunk lies as 4+2 pieces on six different disks, at most two
of them in one server, so one server may fail. `--nodes N` starts another number. Each node also answers `azlin/1` over UDP on `127.0.0.1:12611`, the
second on `:12612`, and so on; `dev/state/dev.json` has the address and the id of its key.

**The block store** (the older layout, until it is removed): `./target/debug/azctl dev up --processes --layout 2+1`
starts three nodes as one 2+1 block.

Flags worth knowing: `--vms` (one QEMU per node from `iso/out/`, `azctl build --kernels --images` first;
`--target` picks the kernel), `--fault-proxy` (partitions and latency through `azctl proxy`),
`--canary-release v9` (the last node reports another release), `--dry-run` (what would start on which
port). A second `dev up` after a plain `dev down` starts clean.

S3 clients talk to `http://127.0.0.1:9000` (the balancer) with credentials from `azctl --env dev creds
--bucket d-devtest`, from the token server (`curl -X POST 127.0.0.1:8081/v1/drives -d '{"tier":"100GB"}'`),
or a long-lived key from `azctl --env dev key create --bucket d-devtest`. For a server that makes
backups, `azctl key create --bucket <bucket> --perms wo --prefix backups/web1 --backup-host ./web1`
writes the two files `azdrive login` reads (`drive.json`, `credentials.json`); the key in them only adds
new objects. `aws s3api`, `rclone` and
`s3cmd` work with path-style addressing and SigV4.

## 3. The fully local stack

Everything production talks to, on this machine: the apps, `azctl` and the test scripts run against it
without Turso, a server provider or Cloudflare. [HARDCODED.md](HARDCODED.md) (and [HARDCODED-APPS.md](HARDCODED-APPS.md) for the apps)
lists every value that used to point elsewhere and what replaces it.

| Service | Address | Started by |
|---|---|---|
| the control database (Turso's stand-in: the built-in one, or sqld; JWT auth) | `http://127.0.0.1:8080` (`libsql://127.0.0.1:8080?tls=0`) | `azctl dev up` |
| token server (native `azctl token`) | `http://127.0.0.1:8081` (its `pay_url` / `account_url` say so: `--base-url`) | `azctl dev up` |
| S3 load balancer over the nodes | `http://127.0.0.1:9000` (admin `:9090`; node n at `:900n`, its admin at `:910n`) | `azctl dev up --processes`, or `--vms --target <t>` for QEMU nodes (`ntp = ["off"]`: they keep the host's clock) |
| the off-site target of stage 0 (WebDAV stand-in) | `http://127.0.0.1:8797/` (fault admin `:8798`) | `azctl dev up` at stage 0 (the mock host) |
| Let's Encrypt and the challenge zone (ACME stand-in) | `http://127.0.0.1:8785` | `azctl dev up` (`azctl acme-mock`) |
| meet Worker (AzMeet's rooms) | `http://127.0.0.1:8790` | `cd cf-workers/meet && node dev-server.mjs --port 8790` (or `npx wrangler dev --port 8790`) |
| iroh relay | `http://127.0.0.1:3340` | `iroh-relay --dev` |
| the token Worker build in place of the native one (optional) | `:8081` | `azctl dev up --no-token`, then `cd iso/azworker/token && npx wrangler dev --env local --port 8081` (secrets in `.dev.vars`, see the `[env.local]` comments); the watcher: `cd iso/azworker/watcher && npx wrangler dev --env local --port 8788` |
| a stand-in for the providers' APIs and Cloudflare (optional) | e.g. `http://127.0.0.1:8099` | any HTTP mock answering `/<fixture folder><path>` (`fixtures/README.md`); `AZLIN_PROVIDER_API` sends `ctl`'s provider calls there |
| a tile server (optional) | e.g. `http://127.0.0.1:8099/{z}/{x}/{y}.pbf` | AzMaps reads it from `--tiles`, `AZMAPS_TILES` or `endpoints.tiles` |

Then make the profile and load it into the shell that starts the apps and the scripts:

```sh
python3 local/mkprofile.py --dir /tmp/azlin-local    # from the repository root; --meet-port etc. for other ports
. /tmp/azlin-local/azlin-local.env
```

`mkprofile.py` writes `/tmp/azlin-local/azlin-config.json` - the shared Azlin config every app reads
(`AZLIN_CONFIG` names it): its `endpoints` section (`profile`, `token`, `s3`, `meet`, `relay`, and
`tiles` with `--tiles`); the apps write the look they are given back into it, never into
`~/.azlin/config.json` - and `azlin-local.env`, which sets

- the same addresses as variables, which outrank the file: `AZLIN_TOKEN_URL` / `AZLIN_TOKEN_SERVER`,
  `AZLIN_S3_URL`, `AZMEET_WORKER`, `AZMEET_RELAY`, `AZLIN_PROFILE=local`;
- every data folder under `/tmp/azlin-local`, so a run never touches the user's: `AZLIN_DATA` (the
  Azlin root), `AZTASKS_DATA`, `AZCAL_DATA` (AzCalendar does not read `AZLIN_DATA` for its events),
  `AZMAIL_DATA` (without it AzMail moves the user's `<data dir>/AzMail` into the root once),
  `AZDRIVE_HOME`, `AZDRIVE_DOWNLOADS`, `AZUL_DRIVES`;
- `AZ_E2E_ALLOW_HTTP=http://127.0.0.1:*,http://localhost:*` (a scripted `AZ_E2E` run refuses every
  other unmocked request), `NO_PROXY`, `AZ_TELEMETRY=off`.

`local/azlin-local.env` in the repository is the same file for `/tmp/azlin-local`.

The order every app weighs a setting in: its switch (`--worker`, `--tiles`, `--data-dir`, ...) > the
environment variable > the shared config the profile wrote > the profile's built-in addresses > the
app's default. AzMeet and AzCalendar keep the meeting server last chosen in the app (their settings
file) above `AZMEET_WORKER`; pass `--worker` to override it for one run. Operator commands need nothing
of this: `azctl --env dev ...` reads `iso/dev/state/dev.json`.

What the profile cannot redirect (yet): the OS keyring (every app's secrets are entries of one service;
run headless or with `AZ_E2E_TEST` to get the in-memory store); AzMail's sending route (per account,
`sending.json`: the default is direct delivery to the recipients' mail servers); the iroh endpoints of
the nodes (n0's public relays, being made configurable); the engine's own folders
(`~/.azul`, the shader cache) - point `HOME` at a temporary folder to re-root those too.

## 4. First-time setup for a real environment

```sh
azctl init                       # asks for the Turso URL and token, creates the keys, stores them in the OS keychain
azctl config set secrets.repo git@github.com:you/azlin-secrets.git   # or a local path / USB stick
azctl secrets init               # your age identity (keychain + printed backup), the repo layout trial/ live/
azctl --env trial providers add dc1 --type <type> --set ...   # a server provider (docs/PROVIDERS.md); RUNBOOKS.md "Secrets" lists the rest
azctl secrets set trial/token-server.turso_api_token ...   # node tokens: Turso Cloud takes only its own
azctl --env trial schema apply   # schema/control.sql
azctl --env trial map key init --root-file <file>   # the map key, which signs every cluster map and price ladder, and the root key that vouches for it
```

Node tokens for Turso Cloud are minted at Turso's Platform API (`<env>/token-server.turso_api_token`,
`turso_org`, `turso_database`; a token scoped to the environment's group and `db:mint-token`), never
from the JWT seed, which serves a local sqld only.

Secrets `azctl` keeps in the OS keychain: `<env>/turso-token`, `<env>/jwt-seed`, `<env>/token-master`
(`g<N>:<key>`: its generation, [../STATUS.md](../STATUS.md) §4.4), `<env>/map-key`, `<env>/inventory-key`, `<env>/block/<name>/box-secret`,
`<env>/node/<name>/admin-token`, `<env>/discord-webhook`, `<env>/alert-webhook`, `<env>/healthchecks-ping`, `secrets/age-identity`; while a rotation runs
(or after one was interrupted) also `<env>/token-master-next` and `<env>/node/<name>/admin-token-next`
(the next run of the same `secrets rotate` finishes it). On a machine without a keychain (CI, a
container) an argon2id-encrypted file with `AZLIN_KEYCHAIN_PASSPHRASE` is used;
`AZLIN_SECRET_<ENV>_<NAME>` environment variables override any entry.

## 5. The first server

See [RUNBOOKS.md](RUNBOOKS.md) "The first server (stage 0)" for the full sequence: accounts, a release,
`server add`, the virtual-media boot, burn-in, `map apply`, TLS, the token Worker, prices. It has not run
on real hardware yet.

## 6. Where things are

The layout of `iso/` is in [../README.md](../README.md) "Layout"; `../local/` holds the `local` profile
(mkprofile.py, the config template, the environment file) and the stack scripts ([local/README.md](../../local/README.md)).

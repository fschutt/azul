# Getting started

Everything here runs from `iso/` of `fschutt/azul-apps`. The three programs are described in
[../README.md](../README.md); the design is [../PLAN.md](../PLAN.md). Commands are listed in full in
[COMMANDS.md](COMMANDS.md).

## 1. Build

Requirements: Rust 1.99.0 (`rust-toolchain.toml` pins it), a C toolchain (for `aws-lc-sys` and `rusqlite`),
and for the images Linux with the packages in `image/Dockerfile` (or Docker on macOS).

```sh
cd iso
cargo build -p azctl -p azinit --features azctl/dev,azinit/dev   # target/debug/azctl and target/debug/azinit
cargo test --workspace --features azctl/dev,azinit/dev           # unit tests (proto, token, azinit, azctl)
```

`azctl` is the control plane you run on your laptop; `azinit` is the node binary (`init` as PID 1 of the
image, `s3d` as the S3 server). `azctl dev up` starts `azinit s3d` processes next to itself, so both must be
built. `azctl build --host` does this for you and copies the binaries into `out/`.

## 2. The local environment

`sqld` (Turso's server) stands in for Turso. Get it with `azctl build fetch --only sqld`, or point
`AZLIN_SQLD` at a binary.

```sh
./target/debug/azctl dev up --processes            # sqld, 3 x azinit s3d (2+1), the token server, the load balancer
./target/debug/azctl dev status
./target/debug/azctl --env dev status              # every operator command works against it with --env dev
./target/debug/azctl test e2e --processes --no-up  # the acceptance suites against the running cluster
./target/debug/azctl dev logs --node n2
./target/debug/azctl dev down --wipe               # stop and delete iso/dev/state
```

Flags worth knowing: `--layout 4+2 --nodes 6`, `--fault-proxy` (partitions and latency through `azctl proxy`),
`--canary-release v9` (the last node reports another release), `--vms --target cloud-x86` (one QEMU per node,
needs `azctl build --kernels --images` first). A second `dev up` after a plain `dev down` starts clean.

S3 clients talk to `http://127.0.0.1:9000` (the balancer) with credentials from `azctl --env dev creds
--bucket d-devtest`, from the token server (`curl -X POST 127.0.0.1:8081/v1/drives -d '{"tier":"100GB"}'`),
or a long-lived key from `azctl --env dev key create --bucket d-devtest`. `aws s3api`, `rclone` and
`s3cmd` work with path-style addressing and SigV4.

## 3. The fully local stack

Everything production talks to, on this machine: the apps, `azctl` and the test scripts run against it
without Turso, Hetzner or Cloudflare. [HARDCODED.md](HARDCODED.md) (and azul's `docs/HARDCODED.md`)
lists every value that used to point elsewhere and what replaces it.

| Service | Address | Started by |
|---|---|---|
| sqld (Turso's stand-in, JWT auth) | `http://127.0.0.1:8080` (`libsql://127.0.0.1:8080?tls=0`) | `azctl dev up` |
| token server (native `azctl token`) | `http://127.0.0.1:8081` (its `pay_url` / `account_url` say so: `--base-url`) | `azctl dev up` |
| S3 load balancer over n1..n3 | `http://127.0.0.1:9000` (admin `:9090`; nodes `:9001-9003`, admin `:9101-9103`) | `azctl dev up --processes`, or `--vms --target <t>` for three QEMU nodes (`ntp = ["off"]`: they keep the host's clock) |
| meet Worker (AzMeet's rooms) | `http://127.0.0.1:8790` | `cd cf-workers/meet && node dev-server.mjs --port 8790` (or `npx wrangler dev --port 8790`) |
| iroh relay | `http://127.0.0.1:3340` | `iroh-relay --dev` |
| the token Worker build in place of the native one (optional) | `:8081` | `azctl dev up --no-token`, then `cd iso/azworker/token && npx wrangler dev --env local --port 8081` (secrets in `.dev.vars`, see the `[env.local]` comments); the watcher: `cd iso/azworker/watcher && npx wrangler dev --env local --port 8788` |
| a Hetzner / Cloudflare stand-in (optional) | e.g. `http://127.0.0.1:8099` | any HTTP mock answering `/<fixture folder><path>` (`fixtures/README.md`); `AZLIN_PROVIDER_API` sends `ctl`'s provider calls there |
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
the nodes and of azlin-client (n0's public relays, being made configurable); the engine's own folders
(`~/.azul`, the shader cache) - point `HOME` at a temporary folder to re-root those too.

## 4. First-time setup for a real environment

```sh
azctl init                       # asks for the Turso URL and token, creates the keys, stores them in the OS keychain
azctl config set secrets.repo git@github.com:you/azlin-secrets.git   # or a local path / USB stick
azctl secrets init               # your age identity (keychain + printed backup), the repo layout trial/ live/
azctl secrets set trial/hetzner.robot_user ...   # see RUNBOOKS.md "Secrets" for the full list
azctl secrets set trial/token-server.turso_api_token ...   # node tokens: Turso Cloud takes only its own
azctl --env trial schema apply   # schema/control.sql
azctl --env trial cert issue     # the block certificate, once a block exists (RUNBOOKS "The first SX65")
```

Node tokens for Turso Cloud are minted at Turso's Platform API (`<env>/token-server.turso_api_token`,
`turso_org`, `turso_database`; a token scoped to the environment's group and `db:mint-token`), never
from the JWT seed, which serves a local sqld only.

Secrets `azctl` keeps in the OS keychain: `<env>/turso-token`, `<env>/jwt-seed`, `<env>/token-master`
(`g<N>:<key>`: its generation, PLAN.md §4.9), `<env>/block/<name>/box-secret`,
`<env>/node/<name>/admin-token`, `<env>/discord-webhook`, `<env>/alert-webhook`, `<env>/healthchecks-ping`, `secrets/age-identity`; while a rotation runs
(or after one was interrupted) also `<env>/token-master-next` and `<env>/node/<name>/admin-token-next`
(the next run of the same `secrets rotate` finishes it). On a machine without a keychain (CI, a
container) an argon2id-encrypted file with `AZLIN_KEYCHAIN_PASSPHRASE` is used;
`AZLIN_SECRET_<ENV>_<NAME>` environment variables override any entry.

## 5. The first server

See [RUNBOOKS.md](RUNBOOKS.md) "The first SX65" for the full sequence: order, build the image, publish a
release, create the block, provision, `lb sync`, create a bucket, run `aws s3api` and `azctl verify`.

## 6. Where things are

```
crates/azlin-proto   types shared with the token server, the Workers and the client
crates/azlin-token   the token server logic (native and Worker)
crates/azinit        the node: init (PID 1), s3d, util
crates/azctl         the control plane: ctl, the native token server, lb and the fault proxy
crates/azlin-client  the AzDrive client crate (docs/AZDRIVE-INTEGRATION.md)
schema/control.sql   the admin plane plus the token server's tables
image/               Dockerfile, build.sh, mkiso.sh, mkdisk.sh, mkdata.sh, limine.conf, provision-rescue.sh
kernel/              config fragments per target, probes/, initramfs.list
azworker/token       the production token server (workers-rs)
azworker/watcher     paging, dead-man's switch, status.json
fixtures/            recorded Hetzner / Cloudflare answers for `azctl test providers`
releases/<tag>/      SHA256SUMS of every prepared release (committed)
dev/state/           local state (ignored);  out/  build artifacts (ignored)
docs/                this folder
../local/            the `local` profile: mkprofile.py, the config template, the environment file
```

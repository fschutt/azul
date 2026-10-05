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

## 3. First-time setup for a real environment

```sh
azctl init                       # asks for the Turso URL and token, creates the keys, stores them in the OS keychain
azctl config set secrets.repo git@github.com:you/azlin-secrets.git   # or a local path / USB stick
azctl secrets init               # your age identity (keychain + printed backup), the repo layout trial/ live/
azctl secrets set trial/hetzner.robot_user ...   # see RUNBOOKS.md "Secrets" for the full list
azctl --env trial schema apply   # schema/control.sql
```

Secrets `azctl` keeps in the OS keychain: `<env>/turso-token`, `<env>/jwt-seed`, `<env>/token-master`,
`<env>/block/<name>/box-secret`, `<env>/node/<name>/admin-token`, `<env>/discord-webhook`,
`secrets/age-identity`. On a machine without a keychain (CI, a container) an argon2id-encrypted file with
`AZLIN_KEYCHAIN_PASSPHRASE` is used; `AZLIN_SECRET_<ENV>_<NAME>` environment variables override any entry.

## 4. The first server

See [RUNBOOKS.md](RUNBOOKS.md) "The first SX65" for the full sequence: order, build the image, publish a
release, create the block, provision, `lb sync`, create a bucket, run `aws s3api` and `azctl verify`.

## 5. Where things are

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
```

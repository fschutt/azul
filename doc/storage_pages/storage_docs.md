# Storage Server

## Overview

Storage Server turns servers and disks into an encrypted storage cluster managed by AzCtl. Servers store unreadable ciphertext only:

- Host files on designated servers.
- Sell fixed-quota encrypted drives to customers.
- Embed encrypted storage into applications.

Two binaries operate the stack: AzCtl manages the cluster (servers, disks, drives, pricing), while `azdrive` provides the server CLI for file transfers, database backups, schedules, devices, and restores.

Quick start on a backup host with the link file and the credentials file of a drive:

```bash
azdrive keygen backups
azdrive login --from-link ./drive.json --credentials ./credentials.json --recipient ./backups.pub
azdrive put report.pdf reports/
azdrive ls reports/ --long
```

## Downloads

<!-- insert:downloads -->

Releases are unsigned. Verify SHA-256 checksums before use:

```bash
sha256sum --check --ignore-missing SHA256SUMS
```

On macOS, run `shasum -a 256 -c SHA256SUMS`. Kernel configs and ISO package manifests are listed above.

## Install and set up

**1. Install AzCtl.** AzCtl packages the desktop UI and CLI into a single standalone binary. On Linux, extract and launch:

```bash
tar -xzf AzCtl-linux-x86_64.tar.gz
sudo install AzCtl /usr/local/bin/azctl
azctl
```

On first launch, AzCtl presents a Setup checklist linking to each configuration screen.

**2. Try it on one computer.** Spin up a local test cluster with sample drives and a billing sandbox to test reads and writes:

```bash
azctl dev up --processes
azctl dev status
azctl dev down --wipe
```

<!-- insert:figure:local -->

**3. Add a server.** Register a server via the Servers workflow (Details, Costs, Register and start, Check and confirm) or CLI:

```bash
azctl server add --name <name> --dc <datacenter> --profile <profile>
```

**4. Boot from the ISO.** Boot the host from the Storage Server ISO via virtual media or rescue mode, then confirm the hardware report in AzCtl to start disk burn-in.

<!-- insert:figure:wizard -->

## Guides

- [Try it on one computer](/storage/docs/try-locally): start a test cluster with test drives, and point AzDrive at it.
- [Install the first server](/storage/docs/install): the Setup checklist, the boot media, the first boot, the first cluster map.
- [Add servers](/storage/docs/add-servers): grow the cluster, preview a change, apply it, take a server out.
- [Disks and health](/storage/docs/disks-and-health): read disk health, run the check, replace a disk, follow repairs, handle alerts.
- [Updates](/storage/docs/updates): sign a server image, roll it out one server at a time, roll back.
- [Backups](/storage/docs/backups): the off-site copy, the daily export of the control database, restore, and `azdrive` backups on your own servers.
- [Selling storage](/storage/docs/selling-storage): prices, drives, connections, the capacity stop and unpaid drives.
- [Keys and security](/storage/docs/keys-and-security): what stays on user devices, and the keys you keep as operator.
- [Buckets and the interface](/storage/docs/buckets-and-interface): buckets, access keys and the operations the servers answer.


## AzCtl

Each AzCtl screen maps directly to an `azctl <command>`. Paid, destructive, or cluster-wide operations preview impact first and wait for confirmation. Screenshots show sample data.

**Overview.** Fleet-wide server health, role, and running OS image version.

<!-- insert:figure:overview -->

```bash
azctl status
```

**Connections.** Active drives, signups, cancellations, connected devices, and drive pool slots.

<!-- insert:figure:drives -->

```bash
azctl connections
```

**Disks.** Per-server disk status filterable by alerts, tests, or draining state, with per-file disk lookup.

<!-- insert:figure:disks -->

```bash
azctl disks
```

Example output (sample data):

```text
n2    azlin-data4    UNHEALTHY pending 12     realloc 31     temp 47   hours 30412   io errors 4     at 2026-12-10T08:00:00Z
n2    azlin-data2    ok       pending 0      realloc 2      temp 41   hours 30410   io errors 0     at 2026-12-10T08:00:00Z
n1    azlin-data1    ok       pending 0      realloc 0      temp 38   hours 8760    io errors 0     at 2026-12-10T08:00:00Z
```

**Capacity.** Pool utilization against alert thresholds, plus a Plan preview for cluster expansion.

<!-- insert:figure:capacity -->

```bash
azctl capacity
```

**Health.** End-to-end read integrity, redundancy, SMART health, and off-site replica verification with remediation actions.

<!-- insert:figure:health -->

```bash
azctl check
```

**Servers.** Four-step onboarding and topology-change previews displaying data movement, duration, and fault tolerance.

<!-- insert:figure:preview -->

```bash
azctl server list
azctl map plan
```

**Images.** Stateless OS images by architecture with approval status and signing keys.

<!-- insert:figure:images -->

```bash
azctl image list
```

**Releases.** Canary-first rolling OS upgrades across servers with rollback support.

<!-- insert:figure:releases -->

```bash
azctl rollout start v1.0.0 --dry-run
azctl rollout status
```

**Runbooks.** Operational and outage checklists docked beside any view.

<!-- insert:figure:runbooks -->

**Prices.** Signed monthly and annual drive pricing tiers for new signups.

<!-- insert:figure:prices -->

```bash
azctl prices show
```

## Commands

`azctl` exposes the same actions as the desktop app from the terminal:

- `status`: Fleet blocks, nodes, health, repair progress, capacity, and releases.
- `check`: Cluster-wide health verdict and findings without moving data off servers.
- `disks`: SMART status table across all disks, worst first.
- `capacity`: Storage utilization against thresholds and projected order dates.
- `connections`: Active drives, members, devices, and open connections.
- `selftest`: Timed write, read, and delete probe on a synthetic object.
- `locate object <bucket> <key>`: List exact disks, servers, and datacenters storing an object.
- `map show`, `map plan`, `map apply`: Inspect the cluster map, preview changes, or apply a signed map.
- `server add`, `server list`: Register a server or inspect servers and disks.
- `repair status`: Remaining repair work and estimated completion time.
- `rollout start <version>`, `rollout status`, `rollout halt`: Manage rolling OS updates across servers.
- `image list`: List OS images, newest first, with approval metadata.
- `prices show`: Show live pricing tiers and signed drafts.
- `alerts list`: List active alerts and recommended fixes.
- `dev up`, `dev status`, `dev down`: Run or tear down a local single-machine test cluster.

Global flags accepted by every subcommand:

- `--env`: Target environment (such as `trial` or `live`).
- `--json`: Output machine-readable JSON.
- `--yes`: Answer confirmations.

Paid and destructive commands also take `--dry-run`, which shows the plan and changes nothing.

## Data protection

Files are erasure-coded into 4 data shards and 2 parity shards across six disks (`1.5x` raw capacity overhead). Any 4 shards reconstruct the object according to a signed cluster map.

<!-- insert:figure:protection -->

- One server with 12 disks: survives any 2 failed disks.
- Three servers in one datacenter: survives 2 failed disks or 1 server.
- Three servers across three datacenters: survives 1 server, 1 datacenter, or 2 disks.
- Three datacenters with two servers each: survives 1 datacenter or any 2 servers.

There is no two-server layout; scaling beyond one server moves to three.

Failed disks rebuild automatically onto remaining capacity from ciphertext shards without decryption keys or spare waiting. Redundancy is temporarily degraded until rebuild completes.

Clusters can optionally maintain an encrypted off-site replica for full-site recovery and alert when replication lags.

## Security and keys

Client applications encrypt files on-device prior to upload; servers store ciphertext only and hold no keys.

Servers boot only signed stateless OS images, rolled out to one canary host first and then one node at a time.

![Device provisioning and revocation flow: join codes authorize new devices, and lockdown revokes all other devices, keys, and public links immediately](/docs-flow/storage/devices.svg)

Drives authorize additional devices via single-use join codes carrying the drive key sealed specifically for the joining device:

- `azdrive cloud invite [--member NAME] [--out FILE]`: Generate a single-use join code for another device.
- `azdrive cloud join --code-file FILE`: Join a drive using a code file (`-` reads standard input).
- `azdrive cloud lockdown --yes`: Revoke every other device, key, and public link immediately, rotating local credentials; other devices must rejoin.
- `azdrive cloud lockdown-cancel --code-file FILE`: Cancel a lockdown using a code signed by the recovery key.
- `azdrive cloud rotate --yes`: Run lockdown, then generate a new drive key and recovery code; run `azdrive cloud reencrypt` afterward.

## Backups from the command line

`azdrive` is a standalone CLI for scripts, cron, CI, and sidecars that encrypts files and database dumps on-device before upload.

**Who can read a backup.** Backup hosts need only a public encryption key so they can upload encrypted backups without decrypting existing ones. Restore requires the secret key kept off backup hosts. Loss of the secret key permanently prevents recovery.

Because a compromised backup host retains its storage credentials, configure write-only credentials with bucket versioning enabled and run pruning from a separate trusted machine.

![Database backup and restore flow: dumps are sealed with the public key on the host, uploaded to backups/, pruned by retention rules, and verified or restored on the host holding the secret key](/docs-flow/storage/backup.svg)

**1. Create keys and save login on the host.** Generate keys offline, keep `backups.key` off servers, copy `backups.pub` to each backup host, and configure mode `0600` credentials:

```bash
azdrive keygen backups
azdrive login --from-link ./drive.json --credentials ./credentials.json --recipient ./backups.pub
azdrive whoami
```

**2. Back up a database.** `azdrive backup db` invokes the installed database dump binary and streams encrypted output. Supply database passwords through `.pgpass` or engine config files rather than CLI flags.

```bash
azdrive backup db postgres shop --user shop --keep-daily 7 --keep-weekly 4
azdrive backup list postgres-shop
azdrive backup verify postgres-shop --secret-file backups.key
azdrive backup prune postgres-shop --keep-last 1 --dry-run
```

Run `backup verify` on a host holding `backups.key` to check every chunk's size and SHA-256 checksum. `backup prune` only deletes backups created by `azdrive`; use `--dry-run` to preview deletions.

**3. Restore into a new database.** `restore db` verifies every chunk before loading and refuses to overwrite an existing database (exit code `73`) unless `--overwrite-confirm <name>` is supplied. The SQL of a backup runs with the rights of the database user, so `restore db` refuses a user that reaches other databases (exit code `2`) unless `--with-access-to-other-databases` is supplied.

```bash
azdrive restore db postgres postgres-shop --to shop_sample --user restorer --secret-file backups.key
```

Re-running without `--overwrite-confirm` prints `azdrive: postgres database shop_sample is there already. Nothing is overwritten. To restore into it anyway, add --overwrite-confirm shop_sample`.

**4. Detect databases and schedule backups.** `azdrive backup detect` suggests ready-to-run commands for locally running databases. `azdrive hook install` configures `systemd`, `cron`, or `launchd` jobs (pass `--yes` to write unit/crontab files).

```bash
azdrive backup detect
azdrive hook install nightly --at 03:15 -- backup db postgres shop --keep-daily 7
sudo azdrive hook install nightly --run-as postgres --yes -- backup db postgres shop
azdrive hook status
```

**Supported.**

- Tested in CI: PostgreSQL 14, MySQL 8.0, MariaDB 11, MongoDB 7, Redis 6, and SQLite. `restore db` supports all of them, and `backup verify --restore-test` puts a backup back into a scratch copy, counts it, and removes it. Other databases use `azdrive backup command`.
- Folders: `azdrive backup dir /srv/www` uploads new and changed files, and `azdrive restore dir <set> --to <path>` makes the folder again.
- Real scheduler integration tests cover `systemd`, `cron`, and macOS 15 `launchd`; `azdrive hook print` output for Kubernetes, Compose, and `docker run` is unit-tested as templates only.
- Static Linux binaries (`x86_64` and `aarch64`) ship with server tools; build from source on macOS.

## Files and retention

`azdrive` uploads, downloads, lists, and removes individual objects, encrypting data locally to a public key before transmission.

```bash
pg_dump mydb | azdrive put - backups/mydb/$(date +%F).dump
azdrive get backups/mydb/2026-12-09.dump --secret-file backups.key mydb.dump
azdrive ls backups/ --long
azdrive rm backups/old/ --yes
```

- `azdrive put <path|-> <remote>`: Upload a local file or standard input (`-`). `--plain` skips encryption; `--compress none|deflate` defaults to `deflate`; `--create-only` exits `12` if the remote object already exists.
- `azdrive get <remote> [<path|->]`: Download and decrypt using `--secret-file`. Truncated, modified, or reordered streams fail with exit code `65`; `--force` overwrites an existing local destination.
- `azdrive ls [<prefix>] [--long] [--recursive]`: List remote objects.
- `azdrive rm <remote>...`: Delete objects. Trailing `/` or `--recursive` deletes prefixes recursively (requires `--yes`). Missing targets exit `66` unless `--force` is passed.

Object keys starting with `.azlin/` are reserved and rejected.

**Keep rules.** `backup db`, `backup command`, and `backup prune` take retention flags, and `backup prune` needs at least one: `--keep-last N`, `--keep-daily N`, `--keep-weekly N`, `--keep-monthly N`, or `--keep-yearly N`. The newest backup is always preserved. Non-backup objects in the prefix are untouched, and `--dry-run` previews deletions.

**On the drive.** Deleted files remain in trash for 30 days. Plain drive history is retained for 14 days. An encrypted drive keeps old versions and deleted files for 90 days; then they leave it and their space is free again. What a share link opens stays as long as the link.

- `azdrive cloud restore <prefix> --as-of TIME`: Queue point-in-time restoration of a prefix using an RFC 3339 timestamp and print a job ID (`azdrive cloud restore-status <id>` queries progress).
- `azdrive cloud leaving [--keep | --go-on | --clean]`: List the old versions and deleted files that leave an encrypted drive in the next week. `--keep` keeps everything for 90 days more, `--go-on` takes that back, `--clean` deletes what is past its 90 days now. An idle AzDrive does this every day; on a server run `--clean` once a day.
- `azdrive cloud gc <prefix> | --azlin [--grace-hours H] [--dry-run]`: Remove unreferenced blobs older than `--grace-hours` (default `24`).

## Integrity checks

`azdrive backup verify` streams and decrypts every chunk of a backup, validating sizes and SHA-256 digests against the sealed trailer while checking that backup set name and timestamp match the signed envelope to catch renamed or swapped archives. Passing only a set name checks the latest backup read-only using the secret key.

```bash
azdrive backup verify postgres-shop --secret-file backups.key
```

Verification failures exit with code `65`. Run on the machine storing the secret key.

`azdrive get` performs the same per-chunk validation during downloads. For cluster storage verification, `azctl check` reports cluster health findings and `azctl selftest` times an end-to-end write/read/delete probe.

## Git remote

`git-remote-azlin` provides read-only `git clone` and `git fetch` access to drive history for `azlin::` URLs:

```bash
git clone azlin::drive://d_1234 my-index
git clone azlin::folder:///srv/bucket my-index
```

To fetch history into an existing SHA-256 repository (`git init --object-format=sha256`), add the drive as a remote:

```bash
git remote add drive azlin::drive://d_1234
git fetch drive
git log drive/main
```

- `azlin::drive://ID`: Access an account drive (an empty ID targets the active drive; invokes `azdrive cloud git-remote`, requiring `azdrive` on `PATH` and signed in).
- `azlin::folder://PATH`: Access a bucket stored in a directory, reading the 64-hex-digit drive key from `AZLIN_DRIVE_KEY_FILE`.

The remote exposes a single read-only `main` branch over SHA-256 git object format matching drive commit history; pushes are rejected.

## Interface and buckets

Client apps and S3 tools perform object operations, multipart uploads, conditional writes, and presigned downloads. Buckets are provisioned by purchasing drives rather than S3 `CreateBucket` calls.

**Interface.**

- S3: Versioning, object lock, bucket policies, ACLs, lifecycle rules.
- Storage Server: Put, get, head, delete, copy, list, multipart upload.

**Keys.**

- S3: Server-managed encryption by default, optional client keys.
- Storage Server: Azlin apps encrypt locally before upload; servers hold no keys.

**Servers.**

- S3: Multi-AZ AWS cloud storage within a region.
- Storage Server: Self-operated servers laid out across six disks by AzCtl rules.

**Bill.**

- S3: Metered per-GB storage, API requests, and egress beyond free tiers.
- Storage Server: Fixed drive sizes and tier pricing with zero request or egress charges.

## Selling storage

Expose fixed-capacity drives up to available cluster capacity. AzCtl tracks active drives, signups, and cancellations, reserving full tier capacity so sold-out sizes display a waitlist.

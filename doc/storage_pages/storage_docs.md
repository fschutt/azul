# Storage Server

## Overview

Storage Server turns servers and disks into an encrypted storage cluster managed from AzCtl. Servers store only unreadable ciphertext.

- Host files on chosen servers.
- Sell fixed-size encrypted drives to customers.
- Build encrypted storage into apps.

Two programs work with it. AzCtl runs the cluster: servers, disks, drives and prices. `azdrive` is the command line of a drive on a server: files, database backups, schedules, devices and restores.

Quick start for a backup host, with a drive link and credentials from AzCtl:

```bash
azdrive keygen backups
azdrive login --from-link ./drive.json --credentials ./credentials.json --recipient ./backups.pub
azdrive put report.pdf reports/
azdrive ls reports/ --long
```

## Downloads

<!-- insert:downloads -->

These builds are not signed yet. Check each download against its SHA-256 before use:

```bash
sha256sum --check --ignore-missing SHA256SUMS
```

On macOS, run `shasum -a 256 -c SHA256SUMS`. Kernel config and ISO source lists are in the table above.

## Install and set up

**1. Install AzCtl.** AzCtl combines the desktop app and CLI in one standalone executable. On Linux, unpack and run:

```bash
tar -xzf AzCtl-linux-x86_64.tar.gz
./AzCtl
```

On first launch, AzCtl opens a Setup checklist linking to each configuration screen.

**2. Try it on one computer.** Start a local test cluster with test drives and a billing sandbox, then verify reads and writes in AzCtl or the terminal:

```bash
azctl dev up --processes
azctl dev status
azctl dev down --wipe
```

<!-- insert:figure:local -->

**3. Add a server.** Register the server on the Servers screen (Details, Costs, Register and start, Check and confirm) or in the terminal:

```bash
azctl server add --name <name> --dc <datacenter> --profile <profile>
```

**4. Boot from the ISO.** Boot the server from the Storage Server ISO via virtual media or rescue mode. Confirm the hardware report in AzCtl to start disk burn-in.

<!-- insert:figure:wizard -->

## AzCtl

AzCtl gives each task its own screen and matching `azctl <command>`. Paid, destructive, or cluster-wide actions preview first and wait for confirmation. Screenshots use sample data.

**Overview.** Every server with its state, role, and release.

<!-- insert:figure:overview -->

```bash
azctl status
```

**Connections.** Active drives, signups, cancellations, devices, and drive pool slots.

<!-- insert:figure:drives -->

```bash
azctl connections
```

**Disks.** Drives grouped by server, filtered by alerts, tests, or draining, plus per-file disk lookup.

<!-- insert:figure:disks -->

```bash
azctl disks
```

Sample output with made-up data:

```text
3 disks, worst first
NODE  DISK  WAITING  REPLACED  TEMP   HOURS  ERRORS
n2    sdd   12       31        47 C   30412  4
n2    sdb   0        2         41 C   30410  0
n1    sda   0        0         38 C   8760   0
```

**Capacity.** Cluster fill against thresholds, with a Plan button to preview expansion.

<!-- insert:figure:capacity -->

```bash
azctl capacity
```

**Health.** End-to-end data reads, redundancy, disk health, and off-site copy checks with per-finding fixes.

<!-- insert:figure:health -->

```bash
azctl check
```

**Servers.** Four-step server setup and change preview showing data moved, duration, and fault tolerance.

<!-- insert:figure:preview -->

```bash
azctl server list
azctl map plan
```

**Images.** Stateless OS images by architecture, with status, signing key, and approvals.

<!-- insert:figure:images -->

```bash
azctl image list
```

**Releases.** Canary-first OS updates across one server at a time, with rollback.

<!-- insert:figure:releases -->

```bash
azctl rollout start v1.0.0 --dry-run
azctl rollout status
```

**Runbooks.** Daily and outage checklists docked beside any screen.

<!-- insert:figure:runbooks -->

**Prices.** Signed monthly and yearly tiers for new customers.

<!-- insert:figure:prices -->

```bash
azctl prices show
```

## Commands

AzCtl runs the same commands in the terminal with the same output as the desktop app.

- `status`: Fleet blocks, nodes, health, repair, capacity, and releases.
- `check`: Cluster-wide health verdict and findings. No data leaves servers.
- `disks`: SMART table for every disk, worst first.
- `capacity`: Block usage against thresholds and next order date.
- `connections`: Active drives, members, devices, and open connections.
- `selftest`: Timed put, read, and delete check on a test object.
- `locate object <bucket> <key>`: Exact disks, servers, and datacenters holding an object.
- `map show`, `map plan`, `map apply`: View cluster map, preview changes, or apply a signed change.
- `server add`, `server list`: Register a server or list servers and disks.
- `repair status`: Remaining repair work and time estimate.
- `rollout start <version>`, `rollout status`, `rollout halt`: Start, monitor, or halt a server-by-server rollout.
- `image list`: Server images, newest first, with approvals.
- `prices show`: Active price ladder and signed drafts.
- `alerts list`: Open alerts with suggested fixes.
- `dev up`, `dev status`, `dev down`: Local test cluster on one computer.

Global options on every command:

- `--env`: target environment, such as `trial` or `live`.
- `--dry-run`: preview a paid or destructive command without applying it.
- `--json`: print JSON instead of text.

## Data protection

Every file splits into 4 data parts and 2 parity parts across six disks (1.5x raw storage). Any 4 parts rebuild it, placed by a signed cluster map.

<!-- insert:figure:protection -->

- One server with 12 disks: survives any 2 dead disks.
- Three servers, one datacenter: survives 2 dead disks, or 1 server.
- Three servers, three datacenters: survives 1 server, 1 datacenter or 2 disks.
- Three datacenters with two servers each: survives 1 datacenter, or any 2 servers.

There is no two-server layout; the next step after one server is three.

Failed disks rebuild automatically from encrypted data without keys or waiting for a spare. Until rebuild finishes, losing another disk can lose data.

Clusters can keep an encrypted off-site copy for full-server recovery, with alerts when it falls behind.

## Security and keys

Azlin apps encrypt files on the device before upload, so servers hold only encrypted data and no keys.

Servers boot only signed images, rolled out one test server first and then one machine at a time.

![A device invites a new device with a join code, and a lockdown revokes every other device](/docs-flow/storage/devices.svg)

A drive is shared between devices with join codes. The code is a secret: whoever has it joins the drive once. It carries the key of an encrypted drive, sealed for the device that joins.

- `azdrive cloud invite [--member NAME] [--out FILE]`: Make a join code for another device.
- `azdrive cloud join --code-file FILE`: Join a drive with a code. `-` reads it from standard input.
- `azdrive cloud lockdown --yes`: Revoke every other device, key and public link of the drive at once. This device goes on with new credentials. Every other device must join again.
- `azdrive cloud lockdown-cancel --code-file FILE`: Cancel a lockdown that was made with the recovery key. The recovery code signs the cancel.
- `azdrive cloud rotate --yes`: Lock down, then make a new drive key and recovery code. Run `azdrive cloud reencrypt` afterwards.

## Backups from the command line

`azdrive` is a standalone server CLI for scripts, cron, CI, and sidecars. It encrypts files and database dumps locally before upload.

**Who can read a backup.** A backup host holds only a public key, so it can write backups without reading them. Restoring requires the private key, which is kept off the backup host. If the key is lost, backups cannot be decrypted or recovered.

A compromised backup host cannot read old backups, though it can still use its storage credentials. Give it write-only credentials, enable bucket versioning, and prune from another machine.

![A database is dumped and sealed on the host, kept on the drive, verified and restored where the secret key lives](/docs-flow/storage/backup.svg)

**1. Create keys and save login on the host.** Generate the key pair on a local computer, keep `backups.key` off servers, and copy `backups.pub` to each backup host. Store the drive link and mode `0600` credentials on the host:

```bash
azdrive keygen backups
azdrive login --from-link ./drive.json --credentials ./credentials.json --recipient ./backups.pub
azdrive whoami
```

**2. Back up a database.** `azdrive backup db` calls the host's installed dump tool and uploads the stream. Pass passwords via file or tool config (such as `.pgpass`), never on the command line.

```bash
azdrive backup db postgres shop --user shop --keep-daily 7 --keep-weekly 4
azdrive backup list postgres-shop
azdrive backup verify postgres-shop --secret-file backups.key
azdrive backup prune postgres-shop --keep-last 1 --dry-run
```

`backup verify` runs where `backups.key` lives, checking every chunk's SHA-256 and size. `backup prune` removes only `azdrive` backups; `--dry-run` previews deletions.

**3. Restore into a new database.** Restores verify every chunk first and refuse to overwrite an existing database (exit status 73) unless `--overwrite-confirm <name>` is passed.

```bash
azdrive restore db postgres postgres-shop --to shop_sample --secret-file backups.key
```

Running it again prints `azdrive: postgres database shop_sample is there already. Nothing is overwritten. To restore into it anyway, add --overwrite-confirm shop_sample`.

**4. Detect databases and schedule backups.** `azdrive backup detect` prints ready commands for databases found on the host. `azdrive hook install` sets up launchd (macOS), systemd, or cron; add `--yes` to write files.

```bash
azdrive backup detect
azdrive hook install nightly --at 03:15 -- backup db postgres shop --keep-daily 7
sudo azdrive hook install nightly --run-as postgres --yes -- backup db postgres shop
azdrive hook status
```

**Supported.**

- PostgreSQL 14, MySQL 8.0, MariaDB 11, MongoDB 7, Redis 6, and SQLite are tested in CI. Restore works for PostgreSQL, MySQL, MariaDB, SQLite, and Redis; MongoDB restores via `azdrive get BACKUP - --secret-file KEY | mongorestore --archive`. Other databases use `azdrive backup command`.
- systemd, cron, and macOS 15 launchd are tested with real schedulers. Kubernetes, Compose, and `docker run` outputs from `azdrive hook print` are unit-tested templates only.
- Static Linux binaries (`x86_64` and `aarch64`) ship with server tools. Build from source on macOS.

## Files and retention

`azdrive` puts, lists and deletes single objects. Data is sealed on this computer to a public key before it leaves. The secret key that opens it stays with the owner.

```bash
pg_dump mydb | azdrive put - backups/mydb/$(date +%F).dump
azdrive get backups/mydb/2026-12-09.dump --secret-file backups.key mydb.dump
azdrive ls backups/ --long
azdrive rm backups/old/ --yes
```

- `azdrive put <path|-> <remote>`: Upload a file, or standard input with `-`. `--plain` stores the bytes as they are. `--compress none|deflate` defaults to deflate. `--create-only` fails with code 12 when the object is there.
- `azdrive get <remote> [<path|->]`: Download and open an object with `--secret-file`. A cut, changed or reordered stream is refused with code 65. `--force` replaces an existing file.
- `azdrive ls [<prefix>] [--long] [--recursive]`: List objects.
- `azdrive rm <remote>...`: Delete objects. A name that ends in `/`, or `--recursive`, deletes everything below it and needs `--yes`. A missing object ends with code 66; `--force` goes on.

Names that start with `.azlin/` are refused: the drive keeps its own files there.

**Keep rules.** `backup db`, `backup command` and `backup prune` take keep rules. `--keep-last N` keeps the newest N. `--keep-daily N`, `--keep-weekly N`, `--keep-monthly N` and `--keep-yearly N` keep the newest backup of each of the last N days, ISO weeks, months or years that has one. The newest backup always stays. At least one rule is needed. Only backup objects of `azdrive` are removed; other files in the folder stay. `--dry-run` shows what would go.

**On the drive.** Deleted files stay in the trash for 30 days. The history of a plain drive is kept for 14 days. File versions of an encrypted drive are kept for 90 days and do not count toward the quota.

- `azdrive cloud restore <prefix> --as-of TIME`: Restore the objects under a prefix as they were at a time, in RFC 3339. The request is queued and its id is printed. `azdrive cloud restore-status <id>` shows how far it is.
- `azdrive cloud gc <prefix> | --azlin [--grace-hours H] [--dry-run]`: Delete the blobs outside every sync index that are older than the grace time, 24 hours by default.

## Integrity checks

`azdrive backup verify` reads a backup to the end and opens every chunk. It compares the size and the SHA-256 with the sealed trailer, and checks that the set and the time in the name match the sealed envelope, so an old backup renamed as a new one is caught. A set name takes the newest backup. It needs the secret key and changes nothing.

```bash
azdrive backup verify postgres-shop --secret-file backups.key
```

A failed check ends with exit code 65. Run it on the machine that holds the secret key.

`azdrive get` checks every chunk the same way while it downloads. On the cluster, `azctl check` gives a health verdict with findings, and `azctl selftest` times a put, a read and a delete of a test object.

## Git remote

`git-remote-azlin` lets git clone and fetch the history of a drive. Git starts it for addresses that begin with `azlin::`.

```bash
git clone azlin::drive://d_1234 my-index
git clone azlin::folder:///srv/bucket my-index
```

To fetch into a repository you have, add the drive as a remote:

```bash
git remote add drive azlin::drive://d_1234
git fetch drive
git log drive/main
```

- `azlin::drive://ID`: A drive of your account. An empty id is the current drive. The helper runs `azdrive cloud git-remote`, so `azdrive` must be on the PATH and signed in.
- `azlin::folder://PATH`: A bucket in a folder. The drive key comes from the file that `AZLIN_DRIVE_KEY_FILE` names: 64 hexadecimal digits.

The remote has one branch, `main`. Fetch brings the objects as one pack. The object format is sha256, and the commit ids are the ones of the drive history. The remote is read-only: git cannot push to it.

## Interface and buckets

Apps and S3 tools use objects, listing, multipart uploads, conditional writes, and presigned downloads. Buckets are created by buying a drive, not via S3 calls.

**Interface.**

- S3: Versioning, object lock, bucket policies, ACLs, lifecycle rules.
- Storage Server: Put, get, head, delete, copy, list, multipart upload.

**Keys.**

- S3: Managed server-side keys by default, optional client encryption.
- Storage Server: Azlin apps encrypt locally first; servers hold no keys.

**Servers.**

- S3: Amazon's servers across three Availability Zones in a region.
- Storage Server: Own servers, placed across six disks by AzCtl rules.

**Bill.**

- S3: Billed for storage, requests, and downloads past free tiers.
- Storage Server: Fixed drive sizes and prices; no request or download fees.

## Selling storage

Sell fixed-size drives up to the usable disk capacity. AzCtl tracks drives, signups, and cancellations, reserving full space per tier so sold-out sizes show a waiting list.

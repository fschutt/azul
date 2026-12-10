# Storage Server

## Overview

Storage Server turns your servers and disks into an encrypted storage cluster managed from AzCtl. Servers store only unreadable ciphertext.

- Host files on servers you choose.
- Sell fixed-size encrypted drives to customers.
- Build encrypted storage into your apps.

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

| Command | What it does |
|---|---|
| `status` | Fleet blocks, nodes, health, repair, capacity, and releases. |
| `check` | Cluster-wide health verdict and findings. No data leaves servers. |
| `disks` | SMART table for every disk, worst first. |
| `capacity` | Block usage against thresholds and next order date. |
| `connections` | Active drives, members, devices, and open connections. |
| `selftest` | Timed put, read, and delete check on a test object. |
| `locate object <bucket> <key>` | Exact disks, servers, and datacenters holding an object. |
| `map show`, `map plan`, `map apply` | View cluster map, preview changes, or apply a signed change. |
| `server add`, `server list` | Register a server or list servers and disks. |
| `repair status` | Remaining repair work and time estimate. |
| `rollout start <version>`, `rollout status`, `rollout halt` | Start, monitor, or halt a server-by-server rollout. |
| `image list` | Server images, newest first, with approvals. |
| `prices show` | Active price ladder and signed drafts. |
| `alerts list` | Open alerts with suggested fixes. |
| `dev up`, `dev status`, `dev down` | Local test cluster on your computer. |

Global options on every command:

- `--env`: target environment, such as `trial` or `live`.
- `--dry-run`: preview a paid or destructive command without applying it.
- `--json`: print JSON instead of text.

## Data protection

Every file splits into 4 data parts and 2 parity parts across six disks (1.5x raw storage). Any 4 parts rebuild it, placed by a signed cluster map.

<!-- insert:figure:protection -->

| Layout | What it survives |
|---|---|
| One server with 12 disks | Any 2 dead disks |
| Three servers, one datacenter | 2 dead disks, or 1 server |
| Three servers, three datacenters | 1 server, 1 datacenter or 2 disks |
| Three datacenters with two servers each | 1 datacenter, or any 2 servers |

There is no two-server layout; the next step after one server is three.

Failed disks rebuild automatically from encrypted data without keys or waiting for a spare. Until rebuild finishes, losing another disk can lose data.

Clusters can keep an encrypted off-site copy for full-server recovery, with alerts when it falls behind.

## Security and keys

Azlin apps encrypt files on your device before upload, so servers hold only encrypted data and no keys.

Servers boot only signed images, rolled out one test server first and then one machine at a time.

## Backups from the command line

`azdrive` is a standalone server CLI for scripts, cron, CI, and sidecars. It encrypts files and database dumps locally before upload.

**Who can read a backup.** A backup host holds only a public key, so it can write backups without reading them. Restoring requires the private key kept on your own computer; if you lose it, backups cannot be decrypted or recovered.

A compromised backup host cannot read old backups, though it can still use its storage credentials. Give it write-only credentials, enable bucket versioning, and prune from another machine (test beds do not verify this, because their S3 mock lacks versioning and access policies).

**1. Create keys and save login on the host.** Generate the key pair on your computer, keep `backups.key` off servers, and copy `backups.pub` to each backup host. Store the drive link and mode `0600` credentials on the host:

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

**3. Restore into a new database.** Restores verify every chunk first and refuse to overwrite an existing database (exit status 73) unless you pass `--overwrite-confirm <name>`.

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

**What works today.**

- PostgreSQL 14, MySQL 8.0, MariaDB 11, MongoDB 7, Redis 6, and SQLite are tested in CI. Restore works for PostgreSQL, MySQL, MariaDB, SQLite, and Redis; MongoDB restores via `azdrive get BACKUP - --secret-file KEY | mongorestore --archive`. Other databases use `azdrive backup command`.
- systemd, cron, and macOS 15 launchd are tested with real schedulers. Kubernetes, Compose, and `docker run` outputs from `azdrive hook print` are unit-tested templates only.
- Static Linux binaries (`x86_64` and `aarch64`) ship with server tools. Build from source on macOS; there is no Windows build.

**What is not there yet.** Folder backup and restore, `login --pairing`, `login --device-code`, `link`, WAL/binlog hooks, native ClickHouse/Elasticsearch/etcd engines (use `azdrive backup command`), Windows Task Scheduler, and `backup verify --restore-test` (`backup verify` checks chunks; restore into a new database name to test restores).

**What the tests cover.** Automated tests run against a local `versitygw` S3 server with 5,000-row fixtures rather than live Azlin storage, with no throughput benchmarks quoted here.

## Interface and buckets

Apps and S3 tools use objects, listing, multipart uploads, conditional writes, and presigned downloads. Buckets are created by buying a drive, not via S3 calls.

| | S3 | Storage Server |
|---|---|---|
| Interface | Versioning, object lock, bucket policies, ACLs, lifecycle rules. | Put, get, head, delete, copy, list, multipart upload. |
| Keys | Managed server-side keys by default, optional client encryption. | Azlin apps encrypt locally first; servers hold no keys. |
| Servers | Amazon's servers across three Availability Zones in a region. | Your own servers, placed across six disks by AzCtl rules. |
| Bill | Billed for storage, requests, and downloads past free tiers. | Fixed drive sizes and prices; no request or download fees. |

## Selling storage

Sell fixed-size drives up to your usable disk capacity. AzCtl tracks drives, signups, and cancellations, reserving full space per tier so sold-out sizes show a waiting list.

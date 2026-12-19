# Storage Server

## Overview

Storage Server turns servers and disks into an encrypted storage cluster managed from AzCtl. Servers store only unreadable ciphertext.

- Host files on chosen servers.
- Sell fixed-size encrypted drives to customers.
- Build encrypted storage into apps.

You work with three parts:

- The Storage Server ISO: the boot image of a storage server. It keeps no state of its own. The disks and the control database hold everything.
- Azlin Control (AzCtl, `azctl`): the operator app. It opens as a window, and the same program runs every command in a terminal.
- Azlin apps such as AzDrive: they encrypt files on the user's device and upload them to your servers.

## Downloads

<!-- insert:downloads -->

Check each download against its SHA-256 before use:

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

On first launch, AzCtl opens a Setup checklist linking to each configuration screen. The same executable runs one command without a window when the first argument is a command, for example `AzCtl status`.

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

Steps 2 to 4 are explained in [Try it on one computer](/storage/docs/try-locally), [Install the first server](/storage/docs/install) and [Add servers](/storage/docs/add-servers).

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

**Runbooks.** Daily and outage checklists docked beside any screen. Start a runbook and its steps stay in a column beside every screen. Tick a step when it is done, use Go to open the screen it names, and Close to end it.

<!-- insert:figure:runbooks -->

**Prices.** Signed monthly and yearly tiers for new customers.

<!-- insert:figure:prices -->

```bash
azctl prices show
```

**Other screens.** Network (name, server and endpoint checks, speed), Alerts, Logs, Customers, Keys and secrets, Finance, Settings and Help. The window has an environment switch: dev is the local test cluster on this computer, trial and live are real servers. On live the window shows LIVE in red wherever an action reaches the servers.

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

- `--env`: target environment: `trial` or `live`. Local test commands use their own `dev` environment, and AzCtl also offers `dev` in its environment switch.
- `--json`: print one JSON document instead of text.
- `--yes`: answer confirmations with yes, for scripts.

Commands that change something take `--dry-run` to preview the change without applying it. Every command and flag is listed by `azctl --help` and `azctl <command> --help`.

## Data protection

Every file splits into 4 data parts and 2 parity parts across six disks (1.5x raw storage). Any 4 parts rebuild it, placed by a signed cluster map.

<!-- insert:figure:protection -->

- One server with 12 disks: survives any 2 dead disks.
- Three servers, one datacenter: survives 2 dead disks, or 1 server.
- Three servers, three datacenters: survives 1 server, 1 datacenter or 2 disks.
- Three datacenters with two servers each: survives 1 datacenter, or any 2 servers.

After one server, the next layout is three servers. Plan the step with `azctl map plan`.

Failed disks rebuild automatically from encrypted data without keys or waiting for a spare. Until rebuild finishes, losing another disk can lose data. See [Disks and health](/storage/docs/disks-and-health).

Clusters keep an encrypted off-site copy for full-server recovery, with alerts when it falls behind. See [Backups](/storage/docs/backups).

## Security and keys

Azlin apps encrypt files on the device before upload, so servers hold only encrypted data and no keys.

Servers boot only signed images, rolled out one test server first and then one machine at a time. A paired phone approves each release image.

See [Keys and security](/storage/docs/keys-and-security) for the keys you keep as operator.

## Backups from the command line

`azdrive` is a standalone server CLI for scripts, cron, CI, and sidecars. It encrypts files and database dumps locally before upload, and a backup host holds only a public key, so it writes backups without reading them. Restoring needs the private key, which stays off the backup host.

```bash
azdrive keygen backups
azdrive backup db postgres shop --keep-daily 7 --keep-weekly 4
azdrive restore db postgres postgres-shop --to shop_sample --secret-file backups.key
```

The full workflow, the supported databases, schedules and restore steps are in [Backups](/storage/docs/backups).

## Interface and buckets

Apps and S3 tools use objects, listing, multipart uploads, conditional writes, and presigned downloads. Buckets are created by buying a drive.

- Storage Server operations: put, get, head, delete, copy, list, multipart upload.
- Keys: Azlin apps encrypt locally first; servers hold no keys.
- Servers: your own servers, placed across six disks by AzCtl rules.
- Bill: fixed drive sizes and prices; no request or download fees.

See [Buckets and the interface](/storage/docs/buckets-and-interface).

## Selling storage

Sell fixed-size drives up to the usable disk capacity. AzCtl tracks drives, signups, and cancellations, reserving full space per tier so sold-out sizes show a waiting list. See [Selling storage](/storage/docs/selling-storage).

## Works with

- [AzDrive](/apps/drive): the app that stores encrypted files on a Storage Server drive.
- [AzDrive for servers](/apps/drive/server): the `azdrive` program for backups from your own servers.
- [Azlin Control](/storage/ctl): the download page of AzCtl.
- [Sync SDK](/sdk/docs): build encrypted storage into your own apps against a drive of your servers.
- [Azlin CI](/ci/docs): `azci` machines can run beside your servers, with their own docs.

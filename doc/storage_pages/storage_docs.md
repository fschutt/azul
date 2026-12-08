# Storage Server documentation

## Overview

Storage Server turns your servers and disks into a storage cluster that holds only encrypted data. You run it from one operator app, AzCtl, and can sell the space.

It is for people who run their own storage and want servers that hold nothing readable.

- A company that wants its files on servers it chooses, in places it chooses.
- A host that sells encrypted storage in fixed sizes to its own customers.
- A developer who builds encrypted storage into an app.

Parts under Planned are not built yet.

## Downloads

<!-- insert:downloads -->

The files are built from one release and published together. These builds are not signed yet, so check each download against its SHA-256 before you use it.

On Linux, run this in the folder with the files:

```bash
sha256sum --check --ignore-missing SHA256SUMS
```

On macOS, use `shasum -a 256 -c SHA256SUMS`. The ISO holds the Linux kernel and other free software. Its kernel configuration and the list of its sources are in the table above.

## Install and set up

**1. Install AzCtl.** AzCtl is one program, the window and the command line together. It is one executable and needs nothing else. On Linux, unpack it and start it:

```bash
tar -xzf AzCtl-linux-x86_64.tar.gz
./AzCtl
```

On its first start, AzCtl opens the Setup page. It is a checklist of everything a new environment needs, in order, and each line has a button to the screen that does it.

**2. Try it on one computer.** AzCtl starts a complete test cluster on your own computer, with test drives and a payment sandbox. One button checks that a file goes in and comes back. The same from a terminal:

```bash
azctl dev up --processes
azctl dev status
azctl dev down --wipe
```

<!-- insert:figure:local -->

**3. Add a server.** Register the server in AzCtl first, on the Servers page. The form has four steps: Details, Costs, Register and start, Check and confirm. AzCtl writes the settings of the server and the instructions to boot it.

```bash
azctl server add --name <name> --dc <datacenter> --profile <profile>
```

**4. Boot it from the ISO.** Boot the server from the Storage Server ISO, by virtual media or in the rescue mode of your provider. The server reports its hardware, and AzCtl checks the report. When you confirm, the disks of the server go into burn-in.

<!-- insert:figure:wizard -->

## AzCtl

AzCtl is one window with a page for each job. Each page runs a command, and you can run the same command in a terminal as `azctl <command>`. Anything that costs money, deletes something or changes the fleet shows its plan first, and runs only after you confirm. The pictures show made-up data.

**Overview.** The whole fleet in one place: every server with its state, role and release.

<!-- insert:figure:overview -->

```bash
azctl status
```

**Connections.** Who is connected: active drives with signups and cancellations, devices in use, open connections and the drive pool.

<!-- insert:figure:drives -->

```bash
azctl connections
```

**Disks.** Every disk is a colored box, grouped by server. Filters show problems, disks being tested and disks being emptied. A file lookup shows on which disks and servers its parts lie.

<!-- insert:figure:disks -->

```bash
azctl disks
```

A sample of what it prints, with made-up data:

```text
3 disks, worst first
NODE  DISK  WAITING  REPLACED  TEMP   HOURS  ERRORS
n2    sdd   12       31        47 C   30412  4
n2    sdb   0        2         41 C   30410  0
n1    sda   0        0         38 C   8760   0
```

**Capacity.** How full the cluster is against its thresholds, and the next step AzCtl proposes. A Plan button shows what that step does before you confirm it.

<!-- insert:figure:capacity -->

```bash
azctl capacity
```

**Health.** One check reads data back from every server and verifies it. It also checks redundancy, disk health and the off-site copy. The verdict has a row for each finding, and each finding comes with a fix.

<!-- insert:figure:health -->

```bash
azctl check
```

**Servers.** Add a server in four steps. Before you apply a change, AzCtl shows the data that moves, the time it takes, and what the cluster survives before, during and after.

<!-- insert:figure:preview -->

```bash
azctl server list
azctl map plan
```

**Images.** Every server boots the same signed image for its processor type. The image keeps no state, so swapping it loses nothing. The page lists the versions of an image with their state, key and approvals.

<!-- insert:figure:images -->

```bash
azctl image list
```

**Releases.** Servers run only images that you signed. A release reaches one test server first, then one server at a time, with rollback.

<!-- insert:figure:releases -->

```bash
azctl rollout start v1.0.0 --dry-run
azctl rollout status
```

**Runbooks.** AzCtl comes with runbooks for daily work and for outages. A runbook stays in a column beside every page while you tick its steps.

<!-- insert:figure:runbooks -->

**Prices.** The ladder that new customers buy from, with each size's price by the month and by the year. A draft of a new ladder is signed with your key before it applies to new customers.

<!-- insert:figure:prices -->

```bash
azctl prices show
```

## Commands

AzCtl is also the command line. It is the same program with the same commands, so what the window shows, a command prints. Give it a command in a terminal.

| Command | What it does |
|---|---|
| `status` | The fleet: blocks, nodes, health, repair, capacity and releases. |
| `check` | One verdict for the whole cluster, with its reasons. No data leaves the servers. |
| `disks` | The SMART table of every disk, worst first. |
| `capacity` | How full each block is against its thresholds, and the date to order the next block. |
| `connections` | Who is connected: drives, members, devices and open connections. |
| `selftest` | A test object from put to delete, with every step timed. |
| `locate object <bucket> <key>` | On which disk, server and datacenter each part of an object lies. |
| `map show`, `map plan`, `map apply` | The cluster map, the dry run of a change, and the signed change. |
| `server add`, `server list` | Register a new server, and list the servers with their disks. |
| `repair status` | What repair has left to do, and how long it takes. |
| `rollout start <version>`, `rollout status`, `rollout halt` | Roll out a release one server at a time, see where it stands, and stop it. |
| `image list` | The server images, newest first, with their state and approvals. |
| `prices show` | The active price ladder and every signed version. |
| `alerts list` | The open alerts, with what to do. |
| `dev up`, `dev status`, `dev down` | The test cluster on your own computer. |

Three options work with every command:

- `--env` names the environment, for example `trial` or `live`.
- `--dry-run` shows the plan of a paid or destructive command and changes nothing.
- `--json` prints one JSON document instead of text.

## Data protection

Every piece of data is split into 4 data parts and 2 parity parts on six different disks. Any 4 of the 6 rebuild it, so the cluster stores 1.5 bytes for each byte of data.

A signed cluster map limits how many parts of one piece may share a disk, a server or a datacenter. That rule sets what the cluster survives.

<!-- insert:figure:protection -->

| Layout | What it survives |
|---|---|
| One server with 12 disks | Any 2 dead disks |
| Three servers, one datacenter | 2 dead disks, or 1 server |
| Three servers, three datacenters | 1 server, 1 datacenter or 2 disks |
| Three datacenters with two servers each | 1 datacenter, or any 2 servers |

There is no two-server layout. The next step after one server is three.

When a disk fails, the cluster rebuilds its parts from the other disks, with no replacement needed first. Repair works on encrypted data, so no server needs a key.

Until a rebuild ends, one more lost disk can lose data.

A cluster can keep an encrypted copy of all its data at another provider. A lost server is restored from that copy, and AzCtl alerts when the copy falls behind.

## Security and keys

The Azlin apps encrypt every file on your computer before it uploads, and your devices keep the keys. Servers store only encrypted pieces and hold no key.

Servers run only images that you signed. A release reaches one test server first, then one server at a time.

## Interface and buckets

Apps and S3 tools reach the cluster today through a part of the S3 interface. It covers objects, listing, multipart uploads and conditional writes. Presigned downloads work. Common S3 tools ran against it in tests, within these limits.

Buckets come with a purchase, not with an S3 call. AzDrive can buy a drive from a cluster, encrypt files on the computer, upload them and read them back.

S3 is Amazon's storage service, and many products copy its HTTP interface. Storage Server answers a smaller part of it.

| | S3 | Storage Server |
|---|---|---|
| Interface | Versioning, object lock, bucket policies, ACLs and lifecycle rules. | Put, get, head, delete, copy, list and multipart upload. |
| Keys | New objects are encrypted at rest with keys that S3 manages, and you may encrypt on the client. | The Azlin apps always encrypt first, and the cluster holds no key. |
| Servers | Amazon's servers, in the region you pick. S3 Standard keeps objects in at least three Availability Zones of one region. | Servers you choose and operate. Six parts of each piece are placed by a rule that AzCtl shows. |
| Bill | Storage, requests and data sent to the internet, after a free monthly allowance. | Fixed sizes at a fixed price, with no charge for requests or downloads. |

## Selling storage

Sell storage in fixed sizes to your own customers, up to what your disks hold. AzCtl counts active drives, signups and cancellations. Every size you sell reserves its full space, so nothing is oversold. When a size no longer fits, it shows as temporarily unavailable, with a waiting list.

## Planned

These parts are not built yet.

- **Sync SDK and command line.** The [Sync SDK](/sdk/docs) will let your own app or service store encrypted data in the cluster. A command-line client with the same login is planned too.
- **White label.** Offer Azlin's apps under your own name and domain, with the storage behind them.
- **AzCtl for macOS.** A build for Apple silicon.
- **A home PC.** One PC with a few disks, set up from a USB stick.
- **Tape for large, cold data.** The cluster moves the coldest files to tape by itself and copies a file back to disk when someone reads it.

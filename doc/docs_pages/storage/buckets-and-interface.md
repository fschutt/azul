# Buckets and the interface

## What it is

Every drive that a customer buys is one bucket on your servers. Apps and S3 tools read and write objects in it through an S3-style interface. You create buckets for your own use and give tools long-lived access keys.

## How it works

Buying a drive creates its bucket, with the size of the drive as quota. A customer's app gets short-lived credentials from the token server and talks to the servers directly. The servers answer these operations:

- Put, get, head, delete, copy and list.
- Multipart upload, with parallel parts and parallel ranged downloads for big files.
- Conditional writes: create only if absent, update only if the version matches. Apps use them to keep a shared index of a drive consistent.
- Presigned downloads, for share links.

S3 tools such as `aws s3api`, `rclone` and `s3cmd` work with path-style addressing and signature version 4. Requests that are safe or conditional are repeated by the client after a failure.

The quota counts stored bytes. Every commit is checked, parts of an unfinished multipart upload count, and the trash and old versions count when they pass the quota during their retention.

A bucket can be read-only for a reason that the app shows: the drive is unpaid, a lockdown is active, you froze it, or a bucket move is in progress.

Compared to a public cloud storage service:

- Interface: put, get, head, delete, copy, list and multipart upload. Versioning, object lock, bucket policies, ACLs and lifecycle rules of larger services are handled by the app on top of the drive.
- Keys: Azlin apps encrypt locally first, and servers hold no keys.
- Servers: your own servers, with parts placed across six disks by the rules you set in AzCtl.
- Bill: fixed drive sizes and prices. There are no request or download fees.

## Set up

Create a bucket for your own use:

```bash
azctl bucket create --name backups-main --quota 100GB --retention-days 14
```

Without `--block` the placement rule picks the block with the most free space. `--retention-days` sets how long deleted objects and old versions are kept.

Make a long-lived access key for one bucket, for a tool that cannot use short-lived credentials:

```bash
azctl key create --bucket backups-main --perms rw --expires 365d
```

`--perms` takes `rw` by default. Revoke a key:

```bash
azctl key revoke <id>
```

Make temporary credentials for a bucket, for a test with `curl` or a script:

```bash
azctl creds --bucket backups-main --perms rw
```

## Use it

List buckets and change their flags:

```bash
azctl bucket list
azctl bucket set backups-main --quota 200GB --retention-days 30
azctl bucket set backups-main --read-only true
```

Test the whole path with one object. The command puts, reads, lists and deletes it and shows the time of each step:

```bash
azctl selftest
```

Find where an object lies:

```bash
azctl locate object backups-main reports/2026-12.pdf
```

Move a bucket to another block. The bucket is copied, switched and redirected. `--finish` deletes the old copy after 7 days or the bucket's version retention, whichever is longer:

```bash
azctl bucket move backups-main --to <block> --dry-run
azctl bucket move backups-main --to <block>
azctl bucket move backups-main --to <block> --finish
```

Verify a bucket. Every object is read end to end and compared with its recorded hash:

```bash
azctl verify --bucket backups-main
```

A tool reads the bucket through the address of your cluster. The test cluster prints it with `azctl dev keys`.

<!-- scene: buckets-s3-tool -->

## Reference

- `bucket create --name <n> [--block <b>] [--quota <size>] [--retention-days N] [--canary]`, `bucket list`, `bucket set <name> [--quota <size>] [--retention-days N] [--read-only true|false] [--canary true|false]`, `bucket delete`, `bucket move <name> --to <block> [--finish] [--dry-run]`, `bucket sweep <name>`.
- `key create --bucket <b> [--perms rw] [--expires 365d]`, `key revoke <id>`.
- `creds --bucket <b> [--perms rw] [--drive <id>]`.
- `selftest`, `verify --bucket <b> [--rate <r>] [--loop]`, `locate object|chunk|disk`.

## Limits

- Buckets come from buying a drive or from `azctl bucket create`. S3 calls create no buckets.
- A write to a read-only bucket is refused with the reason: `read_only_unpaid`, `read_only_lockdown`, `read_only_operator` or `read_only_moving`. The owner can still delete.
- A bucket moves only between two blocks that are not in one cluster, and a bucket with long-lived access keys is refused until you revoke its keys.
- Writes above the quota are refused.

## Works with

- [Selling storage](/storage/docs/selling-storage): drives and quotas.
- [Backups](/storage/docs/backups): `azdrive` writes to a drive.
- [Sync SDK](/sdk/docs): apps that store encrypted data in a drive.

## More

Back to the [Storage Server documentation](/storage/docs).

# Sync SDK

## Overview

The Sync SDK is one C library that gives an app encrypted backups, multi-device file sync, and ordered logs, with storage plans behind it. It has bindings for many languages and no UI dependencies.

What can be built:

- Nightly database backups.
- Two-way synced folders across machines.
- Ordered service logs.
- Versioned app databases.
- Large files fetched by byte range.
- Per-customer isolated storage spaces.
- Fleet-wide device settings.
- Persistent agent working folders.

## Start in five minutes

Link the library, connect with a login, open a space, and upload a file. The full walk-through with a complete C program is in [Quick start](/sdk/docs/quick-start).

1. Link `azlin_sync` and include `azlin_sync.h`.
2. Call `SyncClient.connect` with the service (`storage.azlin.io`) and your login.
3. Call `open_space` for the space you want, or `create_space` for a new one.
4. Call `put_file` to upload, or `add_sync_folder` to keep a folder in sync.

Every call blocks and returns a result. A failing call returns a `SyncError` with a `kind` and a plain `message`.

## Guides

- [Quick start](/sdk/docs/quick-start): link the library, log in, first upload.
- [Sync folders](/sdk/docs/sync-folders): two-way sync, background sync, preview, pause and resume.
- [Conflicts and errors](/sdk/docs/conflicts-and-errors): answer conflicts, read problems, handle error kinds.
- [Backups](/sdk/docs/backups): back up a folder or a database dump, and verify it.
- [Files](/sdk/docs/files): download, byte ranges, list, move, copy, delete.
- [Spaces and teams](/sdk/docs/spaces-and-teams): one space per customer, adding devices, sharing.
- [Keys and encryption](/sdk/docs/keys-and-encryption): what is encrypted where, lockdown, recovery.
- [Plans and payment](/sdk/docs/plans-and-payment): check quota, buy storage.
- [Own server](/sdk/docs/own-server): point the SDK at your own Storage Server or a local test folder.

## Use cases

<!-- insert:use-cases -->

## Login and storage

The SDK shares the same account as AzDrive and the `azlin` CLI: a profile (cluster and account), device keys (system keychain, or file/secret store on servers), and a paper recovery code.

Azlin storage and a self-hosted cluster work the same; only the profile differs. Examples use `storage.azlin.io` with a fictional sample login.

## Encryption and keys

Files encrypt on the device before upload, with no unencrypted upload call. Keys stay on member devices, so servers hold only unreadable chunks.

One call replaces a leaked login: it rotates space keys, revokes the old device, and issues a new device key. Data already downloaded stays on that machine.

- Give each server its own login so one leaked host can be revoked alone.
- Use the recovery code or a second device to revoke all devices.

More in [Keys and encryption](/sdk/docs/keys-and-encryption).

## Spaces and teams

Each space has its own keys, members, groups, and quota, managed with audit and retention in AzWorkspace.

- Roles: reader, writer, and admin.
- Grant access to a person, group, or single app per space.
- Removing a member blocks future access and writes with new keys.
- Single sign-on and group sync from an identity provider.

More in [Spaces and teams](/sdk/docs/spaces-and-teams).

## Sync and versions

Only changed parts of a file upload and download, running in parallel and resuming after interruptions.

The app gets an event when a sync pass plans its work, when it starts, and when it ends. Two-way sync never overwrites conflicts: one copy keeps its name, the other gets the device name and date, and edits beat deletes.

Every change keeps version history according to the plan, so one file or an entire space can be restored.

More in [Sync folders](/sdk/docs/sync-folders) and [Conflicts and errors](/sdk/docs/conflicts-and-errors).

## Sharing

Share links put the decryption key after `#` in the URL, so servers never see it.

- Open to anyone, signed-in users, space members, or named people.
- Optional password, expiry, and view or download limits.
- Preview-only or download-only modes where supported by the viewing app.
- Rotating a link key revokes the old link at once.
- Each setting labels whether keys, the server, or the viewer enforces it.

## API

Every call is listed below. Failing calls return a `SyncError` with `kind` and a plain `message`; unsupported calls return kind `Unsupported`.

A type ending in `?` is optional. `strings` is a list of strings. `bytes` is a byte buffer. Timestamps are whole Unix seconds since 1970-01-01. A result followed by `or SyncError` can fail. `nothing` means the call has no result.

<!-- insert:api -->

## Payment

Credits are prepaid and never billed after use, using the same fixed storage tiers as AzDrive.

- Pay by card, online methods, or prepaid cash by post, with optional auto top-ups.
- Zero-balance accounts move through a grace period, read-only mode, and archive storage, never deleted without notice.

See [Plans and payment](/sdk/docs/plans-and-payment).

## Works with

- [AzDrive](/apps/drive): same account, same storage plans, same device keys.
- [AzWorkspace](/apps/workspace): manages members, groups, audit, and retention of spaces.
- [Storage Server](/storage): the server behind a space; run your own and point the SDK at it ([Own server](/sdk/docs/own-server)).
- [Azlin CI](/ci): CI credits are bought next to storage and use the same account.

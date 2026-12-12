# Sync SDK

## Overview

Add encrypted backups, multi-device file sync, and ordered logs to apps and servers from one C library with bindings for many languages and no UI dependencies.

What can be built:

- Nightly database backups.
- Two-way synced folders across machines.
- Ordered service logs.
- Versioned app databases.
- Large files fetched by byte range.
- Per-customer isolated storage spaces.
- Fleet-wide device settings.
- Persistent agent working folders.

## Use cases

<!-- insert:use-cases -->

## Login and storage

The SDK shares the same account as AzDrive and the `azlin` CLI: a profile (cluster and account), device keys (system keychain, or file/secret store on servers), and a paper recovery code.

Azlin storage and a self-hosted cluster work the same; only the profile differs. Examples below use `storage.azlin.io` with a fictional sample login.

## Encryption and keys

Files encrypt on the device before upload, with no unencrypted upload call. Keys stay on member devices, so servers hold only unreadable chunks.

One call replaces a leaked login: it rotates space keys, revokes the old device, and issues a new device key. Data already downloaded stays on that machine.

- Give each server its own login so one leaked host can be revoked alone.
- Use the recovery code or a second device to revoke all devices.

## Spaces and teams

Each space has its own keys, members, groups, and quota, managed with audit and retention in AzWorkspace.

- Roles: manager, editor, viewer, and uploader.
- Grant access to a person, group, or single app per space.
- Removing a member blocks future access and writes with new keys.
- Single sign-on and group sync from an identity provider.

## Sync and versions

Only changed parts of a file upload and download, running in parallel and resuming after interruptions.

The app gets an event when a sync pass plans its work, when it starts, and when it ends. Two-way sync never overwrites conflicts: one copy keeps its name, the other gets the device name and date, and edits beat deletes.

Every change keeps version history according to the plan, so one file or an entire space can be restored.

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

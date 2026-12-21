# Sync SDK

## Overview

Sync SDK is a standalone C library with bindings across multiple languages and no UI dependencies. It adds encrypted backups, multi-device file sync, and ordered logs to applications and services:

- Nightly database backups.
- Two-way synced folders across machines.
- Ordered service logs.
- Versioned app databases.
- Byte-range reads for large files.
- Per-customer isolated storage spaces.
- Fleet-wide device settings.
- Persistent agent working folders.

## Quick start

Connect, open or create a space, register a sync folder, run an initial pass, and enable background sync:

```
let client = SyncClient.connect(service, login)
let space = client.create_space("notes")
let folder = space.add_sync_folder("/home/user/Notes", "notes", SyncMode.TwoWay)
let report = folder.sync_now()
folder.start()
```

`create_space` creates the space or opens it if it already exists. `sync_now` executes a synchronous pass and returns `StorageSyncReport`, while `start` schedules background passes until `stop`.

![Sync folder lifecycle: connect with SyncClient, open a StorageSpace, attach a SyncFolder, run background passes emitting events, and resolve reported problems or conflicts](/docs-flow/sdk/sync.svg)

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

The SDK shares authentication with AzDrive and the `azdrive` CLI: a profile (cluster endpoint and account), per-device keys (system keychain, or file/secret store on servers), and a paper recovery code.

Both hosted Azlin storage and self-hosted clusters expose the same API, selected by profile. Examples use `storage.azlin.io` with sample credentials.

## Encryption and keys

Data encrypts on-device before upload, with no unencrypted upload path. Encryption keys stay on member devices, so servers store only unreadable chunks.

Provision each server with its own device credentials. If a host is compromised, calling `lockdown()` immediately revokes access for all other devices (files already downloaded locally remain on disk).

## Spaces and devices

A space is a named encrypted store with its own keys. One account can hold multiple spaces.

- `create_space(name)`: Create a space or open an existing one. Names must be a single path segment (`<= 255` bytes, no `/`, `\`, `.`, or `..`).
- `open_space(name)`: Open an existing space, failing with `SyncErrorKind.NotFound` if absent.
- `list_spaces()`: Return the names of accessible spaces.
- `invite()`: Generate a single-use secret join code for provisioning another device.
- `SyncClient.join(service, join_code)`: Enroll a new device using a join code.
- `lockdown()`: Revoke all other devices until lifted via `lockdown_cancel(recovery_code)`.
- `info()`: Return account metadata including `locked_down` status.

Each space maintains separate members, groups, quotas, audit logs, and retention policies managed in AzWorkspace. Members hold one of four roles: `manager`, `editor`, `viewer`, or `uploader`. `grant` assigns a role to a user, group, or application; `revoke` removes access and rotates space encryption keys so removed members cannot read future writes. Single sign-on and group sync integrate through AzWorkspace, and `open_log` reads the space audit log.

## Sync folders

`add_sync_folder(local_path, path, mode)` binds a local directory to a space prefix; `add_sync_folder_with` also accepts `StorageSyncConfig`. `estimate` previews transfer counts and bytes without transferring data.

- `SyncMode.TwoWay`: Sync changes bidirectionally, creating `local_path` if missing.
- `SyncMode.UploadOnly`: One-way backup mode requiring `local_path` to exist.

Configuration fields on `StorageSyncConfig`:

- `exclude`: Exclusion patterns (up to `10,000` rules).
- `parallel`: Maximum concurrent transfers (`0` uses the default; hard cap `64`).
- `dry_run`: Compute transfer plan without uploading or downloading.
- `paused`: Initialize the folder paused.
- `transfer_limit_bytes`: Cap bytes moved in a single pass.

Folder execution methods:

- `start()`: Run background sync passes every `15` seconds (no-op if already running).
- `stop()`: Stop background passes.
- `sync_now()`: Execute one pass synchronously, returning `SyncErrorKind.Conflict` if another pass is active (`sync_now_with(cancel)` accepts a `StorageCancel` token).
- `cancel()`: Abort the active pass after its current file.
- `pause()` and `resume()`: Pause or resume scheduled background passes after any active pass finishes; `sync_now` still runs while paused.
- `status()`: Return local `SyncStatus` (`Idle`, `Syncing`, `Paused`, `Stopped`, `NeedsAttention`), pending counts, conflict count, and last sync timestamp without network I/O.
- `verify()`: Compare local files against the space and heal damaged copies from intact replicas.

Transfers send changed chunks in parallel and resume across interruptions. `set_on_event` emits pass planning updates (`Planned` with file/byte totals) and per-file `Started` and `Finished` events.

## Files on demand

Two-way folders track each file locally or in the space. `files()` reports `StorageFileStateKind`: `CloudOnly`, `Downloading`, `Uploading`, `OnDevice`, `OnDeviceEncrypted`, `Pinned`, `Conflict`, or `Error`.

![Files-on-demand transitions: free_up moves synced local files to CloudOnly, fetch restores CloudOnly files, and pin keeps files on-device](/docs-flow/sdk/on-demand.svg)

- `free_up(paths)`: Evict local file data while retaining it in the space, returning freed paths. Unsynced files and contents of pinned folders remain local; freeing a pinned path unpins it first.
- `pin(paths, true)`: Keep matching files resident locally and download `CloudOnly` entries on the next pass (`pin(paths, false)` unpins; folder paths end in `/`; up to `100,000` paths).
- `fetch(path)`: Synchronously download a single `CloudOnly` file and return its local path.

## Problems and conflicts

Two-way sync preserves conflicting edits without overwriting either copy until resolved by the application.

- `conflicts()`: Return `StorageHeldConflict` entries detailing local metadata, remote metadata, size, and originating device.
- `resolve(path, choice)`: Schedule resolution using `KeepMine`, `TakeTheirs`, or `KeepBoth` (which gives the copy of this device a conflict suffix on the next pass).
- `problems()`: Return `SyncProblem` diagnostics sorted by severity (`Error` or `Warning`) with path, message, timestamp, and `more` count of suppressed duplicates. Built-in problem codes include `SymlinkSkipped`, `BadName`, `NameCollision`, `Unreadable`, `ChangedDuringSync`, `Locked`, `TooLarge`, and `DiskReserve`.
- `answer_mass_delete(delete_too)`: Confirm or reject remote deletion after a large batch of local deletes triggers a safeguard prompt.
- `answer_burst()`: Acknowledge a large local change burst so sync proceeds.

A folder enters `SyncFolderState.NeedsAttention` whenever unresolved conflicts, prompts, blocked files, or pass errors exist.

## Versions

File modifications retain historical versions according to plan retention so individual files or folders can be restored.

- `versions(path)`: List `StorageFileVersion` records for a path, newest first, with `version_id`.
- `restore_version(path, version_id)`: Restore a specific `version_id` as the current version.
- `restore_as_of(path, time)`: Restore a file or folder to its state at Unix timestamp `time`.

Restores create a new revision, leaving the superseded version in history.

## Sharing

Share links place the decryption key in the URL fragment after `#` so servers never see it.

- `create_link(path, access)`: Create a link for a file or folder with `StorageLinkAccess.ReadOnly` or `StorageLinkAccess.ReadWrite`, returning link ID, URL, access mode, and expiry.
- `links()`: List active links in the space.
- `revoke_link(id)`: Revoke a share link immediately.

Additional link policies configured in AzDrive or AzWorkspace include:

- Audience restrictions: public, authenticated users, space members, named groups, named individuals, or explicit approval required.
- Optional link password verified without revealing it to the server.
- Expiration controls: start/end window, TTL from first open, inactivity timeout, single-use limit, max downloads, max bytes, and max distinct devices.
- Permission toggles for preview-only vs download, upload, edit, comment, resharing, and watermarking.
- Access notifications to the owner and an open audit log.

Each policy states whether it is enforced cryptographically by keys, by the server, or by the client viewer.

## API

Full generated API reference below. Failures return `SyncError` with a `SyncErrorKind` and human-readable `message` (unsupported operations return `SyncErrorKind.Unsupported`).

A trailing `?` marks optional types. `strings` is a string list, `bytes` is a byte buffer, and timestamps are whole Unix seconds since `1970-01-01`. Return types ending in `or SyncError` may fail; `nothing` indicates a void return.

<!-- insert:api -->

## Payment

Storage uses prepaid credits tied to the same fixed storage tiers as AzDrive, never post-usage metering:

- Top up via card, online payment methods, or prepaid cash by post, with optional auto top-ups.
- Depleted accounts enter a grace period, then read-only mode, then archival storage without silent deletion.

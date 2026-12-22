# Sync SDK documentation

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

An account consists of members, each with one or more devices. Every device has its own keys in the system keyring. A server without a keyring names a key file with the `AZLIN_KEY_FILE` variable. A paper recovery code cancels a lockdown.

The first `connect` to an empty service makes the account, with `login` as the name of its first member. Every further device joins with a code.

Both hosted Azlin storage and self-hosted clusters expose the same API, selected by profile. Examples use `storage.azlin.io` with sample credentials.

## Encryption and keys

Files in a space of an account encrypt on-device before upload. Encryption keys stay on member devices, so servers store only unreadable chunks. A `StorageDrive` over your own folder or S3 bucket stores files as they are.

Join each server as a device of its own. If a host is compromised, `lockdown()` refuses all other devices and gives every space you manage a new key (files already downloaded locally remain on disk).

## Spaces and devices

A space is a named encrypted store with its own keys. One account can hold multiple spaces.

- `create_space(name)`: Create a space or open an existing one. Owners of the account create spaces. Names must be a single path segment (`<= 255` bytes, no `/`, `\`, `.`, or `..`).
- `open_space(name)`: Open an existing space, failing with `SyncErrorKind.NotFound` if absent.
- `list_spaces()`: Return the names of accessible spaces.
- `invite()`: Generate a single-use secret join code, valid for 7 days, for another device of this member.
- `invite_member(name)`: Generate a join code for a new member of the account. The member sees a space once it has a role there.
- `SyncClient.join(service, join_code)`: Enroll a new device using a join code.
- `invitations()`: List the join codes nobody has used yet. `withdraw_invitation(id)` takes one back.
- `remove_member(name, at_once)`: Remove a member and its devices from the account, with new keys for every space it could read. Returns the names of the spaces that get their new key from another manager, the next time one opens them. If files would be lost, the call fails and names the spaces; `at_once` skips that check.
- `devices()`: List the devices of the account. `remove_device(id, at_once)` takes one out the same way; pass `at_once` for a stolen one. The only device of a member stays.
- `create_recovery_code()`: Return a new recovery code, shown once. It counts after `confirm_recovery_code(code, old_code)`, with the code as the user typed it. Replacing a code takes the old one.
- `lockdown()`: Refuse all other devices until lifted via `lockdown_cancel(recovery_code)`. The account needs a recovery code first. Returns the names of the spaces that wait for one of their managers.
- `info()`: Return account metadata including `locked_down` status.

Each space has its own members, with one of four roles:

- `Manager`: read, write, and manage members.
- `Editor`: read and write.
- `Viewer`: read.
- `Uploader`: add files without reading any. Uploads are sealed to the space and appear on the next access by a manager or editor.

`grant(principal, role)` assigns a role to a member and `members()` lists them. `revoke(principal)` ends the role, ends the links the member made, and gives the space a new encryption key, so the member cannot read future writes. Files the member already had stay readable to it.

`open_log(name)` opens an append-only log: `append(line)` adds a line of up to 64 KiB, `read(from, count)` returns numbered lines in one order for every device. The log named `audit` lists who changed members and keys and who made links, and when the service saw a link opened or ended.

Single sign-on, groups, quotas, and retention policies are managed in AzWorkspace.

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

- `versions(path)`: List `StorageFileVersion` records for a file, newest first, with `version_id`. Deletes are listed too, and a deleted file can be restored.
- `restore_version(path, version_id)`: Restore a specific `version_id` as the current version.
- `restore_as_of(path, time)`: Restore a file, or a folder ending in `/`, to its state at Unix timestamp `time`. Files added to the folder since are removed.

Restores create a new revision, leaving the superseded version in history.

## Sharing

Share links place the decryption key in the URL fragment after `#` so servers never see it.

- `create_link(path, access)`: Create a link for a file or folder with `StorageLinkAccess.ReadOnly` or `StorageLinkAccess.ReadWrite` (visitors add files, or a new version of a single file). A folder link holds the files present at creation.
- `create_link_with(path, options)`: Create a link with `StorageLinkOptions`.
- `links()`: List active links in the space with URL, downloads, and waiting members.
- `revoke_link(id)`: Revoke a share link immediately.
- `StorageSharedLink.open(url, password, agree_to_log)`: Open a link without an account, then `files()`, `get(name)`, `get_file(name, local_path)`, or `put_file(local_path, name)`.
- `SyncClient.open_link(url, password, agree_to_log)`: Open a link as a member.

Options enforced by keys:

- `password`: at least 4 characters, verified without revealing it to the server.
- `audience` `People` (named members) and `Approval` (members approved with `approve_link` after `ask_for_link`): the URL alone opens nothing.
- `title` and `message`: readable to visitors only.

Options enforced by the service:

- The number of wrong passwords: 5 per hour. In a shared folder the visitor has the folder, so give a link there a long password.
- `audience` `SignedIn` and `SpaceMembers`.
- `not_before`, `expires`, `expires_after_open_seconds`, and `idle_seconds`.
- `one_time`, `max_downloads`, `max_bytes`, and `max_devices`.
- `notify` and `open_log`: record openings in the `audit` log, with the visitor's name for signed-in audiences.

Options followed by the visitor's program:

- `preview_only`, `allow_reshare`, and `watermark`.

## API

Full generated API reference below. Failures return `SyncError` with a `SyncErrorKind` and human-readable `message` (unsupported operations return `SyncErrorKind.Unsupported`).

A trailing `?` marks optional types. `strings` is a string list, `bytes` is a byte buffer, and timestamps are whole Unix seconds since `1970-01-01`. Return types ending in `or SyncError` may fail; `nothing` indicates a void return.

<!-- insert:api -->

## Payment

Storage uses prepaid credits tied to the same fixed storage tiers as AzDrive, never post-usage metering:

- Top up via card, online payment methods, or prepaid cash by post, with optional auto top-ups.
- Depleted accounts enter a grace period, then read-only mode, then archival storage without silent deletion.

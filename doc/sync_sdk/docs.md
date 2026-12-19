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

## Quick start

Connect, open a space, add a folder and sync it once:

```
let client = SyncClient.connect(service, login)
let space = client.create_space("notes")
let folder = space.add_sync_folder("/home/user/Notes", "notes", SyncMode.TwoWay)
let report = folder.sync_now()
folder.start()
```

`create_space` makes the space, or opens it when it is there. `sync_now` runs one pass and waits for it. `start` runs passes in the background until `stop`.

![The app connects, opens a space, adds a folder, and passes send events and leave problems for the app to resolve](/docs-flow/sdk/sync.svg)

## Use cases

<!-- insert:use-cases -->

## Login and storage

The SDK shares the same account as AzDrive and the `azlin` CLI: a profile (cluster and account), device keys (system keychain, or file/secret store on servers), and a paper recovery code.

Azlin storage and a self-hosted cluster work the same; only the profile differs. Examples below use `storage.azlin.io` with a fictional sample login.

## Encryption and keys

Files encrypt on the device before upload, with no unencrypted upload call. Keys stay on member devices, so servers hold only unreadable chunks.

Give each server its own login. After a leak, `lockdown()` refuses every other device at once. Data already downloaded stays on that machine.

## Spaces and devices

A space is a named store with its own keys. One account holds many spaces.

- `create_space(name)`: Make a space, or open it when it is there. The name is one word, at most 255 bytes, with no `/`, `\`, `.` or `..`.
- `open_space(name)`: Open a space. `NotFound` when it is not there.
- `list_spaces()`: The names of the spaces.
- `invite()`: Make a join code for another device. The code is a secret and works once.
- `SyncClient.join(service, join_code)`: Join with a code on the new device.
- `lockdown()`: Refuse every other device until the lockdown is cancelled. `lockdown_cancel(recovery_code)` ends it with the recovery code.
- `info()`: The account, with `locked_down`.

Each space has its own members, groups and quota, managed with audit and retention in AzWorkspace. A member has one of four roles: manager, editor, viewer or uploader. `grant` gives a person, a group or a single app a role in a space, and `revoke` takes it back. A removed member is blocked from future reads and writes: the space gets new keys. Single sign-on and group sync come from your identity provider, through AzWorkspace. `open_log` reads the audit log of a space.

## Sync folders

`add_sync_folder(local_path, path, mode)` ties a folder on the device to a path in the space. `add_sync_folder_with` takes a `StorageSyncConfig` too. `estimate` says what a first pass would move and moves nothing.

- `SyncMode.TwoWay`: Changes go both ways. The local folder is made when it is missing.
- `SyncMode.UploadOnly`: A backup. The local folder must be there.

The config:

- `exclude`: Rules for paths to leave out, at most 10,000.
- `parallel`: Transfers at once. 0 picks the default; at most 64.
- `dry_run`: Plan and move nothing.
- `paused`: Start paused.
- `transfer_limit_bytes`: The most bytes one pass moves.

A folder runs passes:

- `start()`: Run a pass in the background, then again after each wait of 15 seconds. A second `start` does nothing.
- `stop()`: End the background passes.
- `sync_now()`: Run one pass and wait for it. `Conflict` when a pass is running. `sync_now_with(cancel)` takes a `StorageCancel`.
- `cancel()`: Stop the current pass at its next file.
- `pause()` and `resume()`: Hold back the background passes, and let them go on. A running pass finishes first. `sync_now` still runs while paused.
- `status()`: The state (`Idle`, `Syncing`, `Paused`, `Stopped`, `NeedsAttention`), the pending changes, the conflicts and the last sync. It reads only local data.
- `verify()`: Read the files again and compare them with the space. A damaged copy is healed from the good side.

Only changed parts of a file move, in parallel, and a pass resumes after an interruption. `set_on_event` gives the app an event when a pass plans its work (`Planned`, with files and bytes each way), when a file starts (`Started`) and when it ends (`Finished`).

## Files on demand

A file of a two-way folder is on the device or only in the space. `files()` lists each file with its state: `CloudOnly`, `Downloading`, `Uploading`, `OnDevice`, `OnDeviceEncrypted`, `Pinned`, `Conflict` or `Error`.

![free_up moves a file to cloud only, fetch brings it back, pin keeps it on the device](/docs-flow/sdk/on-demand.svg)

- `free_up(paths)`: Remove the bytes from the device; the space keeps them. It returns the paths it freed. A file with changes that are not synced stays, and so does a file inside a pinned folder. Freeing a pinned path unpins it.
- `pin(paths, true)`: Keep files on the device. A pinned file is never freed, and the next pass downloads it when it is cloud only. `pin(paths, false)` unpins. A folder path ends in `/`. At most 100,000 paths.
- `fetch(path)`: Bring one cloud-only file down now, and return its local path.

## Problems and conflicts

Two-way sync never overwrites a conflict. A file changed on both sides is held until the app decides.

- `conflicts()`: The held files, each with this side, the other side, its size and the device it came from.
- `resolve(path, choice)`: `KeepMine`, `TakeTheirs` or `KeepBoth`. `KeepBoth` gives the other file a conflict name. The next pass carries it out.
- `problems()`: The files a pass could not sync, worst first, each with a code, a severity (`Error` or `Warning`), the path, a detail and `more`, the number of problems of the same kind left out. Codes include `SymlinkSkipped`, `BadName`, `NameCollision`, `Unreadable`, `ChangedDuringSync`, `Locked`, `TooLarge` and `DiskReserve`.
- `answer_mass_delete(delete_too)`: Answer the question a pass asks when many files were deleted at once: delete them in the space too, or not.
- `answer_burst()`: Confirm that a burst of changes is your own.

The state of the folder is `NeedsAttention` while there is a conflict, a question, a file that cannot sync, or an error.

## Versions

Every change keeps a version, for as long as the plan keeps them, so one file or a whole folder can be restored.

- `versions(path)`: The versions of a file, newest first, each with its `version_id`.
- `restore_version(path, version_id)`: Make that version the current one.
- `restore_as_of(path, time)`: Restore a file or a folder as it was at a time, in Unix seconds.

A restore is a new change: the version it replaces stays in the history.

## Sharing

A share link puts the key after `#` in the address, so servers never see it.

- `create_link(path, access)`: Make a link to a file or a folder. `access` is `ReadOnly` or `ReadWrite`. It returns the id, the address, the access and the end of the link.
- `links()`: The links of the space.
- `revoke_link(id)`: End a link at once.

A link has options, each set in AzDrive or AzWorkspace:

- Who may open it: anyone, signed-in users, members of the space, members of named groups, or named people. A link can also wait for approval.
- A password, checked without the server learning it.
- When it starts and ends, an end after the first open, an end after a time without use, one use only, a number of downloads, a number of bytes and a number of devices.
- Download, or preview only. Upload, edit, comment and share again can be allowed one by one, and a watermark added.
- A note to the owner on each open, and a log of who opened it.

Each setting says whether the keys, the server or the viewing app enforces it.

## API

Every call is listed below. Failing calls return a `SyncError` with `kind` and a plain `message`; unsupported calls return kind `Unsupported`.

A type ending in `?` is optional. `strings` is a list of strings. `bytes` is a byte buffer. Timestamps are whole Unix seconds since 1970-01-01. A result followed by `or SyncError` can fail. `nothing` means the call has no result.

<!-- insert:api -->

## Payment

Credits are prepaid and never billed after use, using the same fixed storage tiers as AzDrive.

- Pay by card, online methods, or prepaid cash by post, with optional auto top-ups.
- Zero-balance accounts move through a grace period, read-only mode, and archive storage, never deleted without notice.

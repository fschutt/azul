# Sync folders

## What it is

A synced folder pairs a folder on this computer with a folder in a space. Changes on either side move to the other side. Only changed parts of a file transfer, in parallel, and a transfer that was interrupted resumes.

## How it works

`add_sync_folder` makes the pairing and returns a `SyncFolder`. The mode is `TwoWay` (changes go both ways) or `UploadOnly` (this computer only sends).

A pass scans both sides, merges, uploads, and downloads. You run one pass yourself with `sync_now`, or call `start` and the folder runs a pass now and another every 15 seconds until you call `stop`. `pause` holds back the passes of `start`; `resume` lets them run again. A `sync_now` call runs even while the folder is paused.

`status` shows where the folder stands (`Idle`, `Syncing`, `Paused`, `Stopped`, `NeedsAttention`) without asking the network.

## Set up

1. Connect and open a space as in [Quick start](/sdk/docs/quick-start).
2. Pair a folder and run one pass.

```c
AzResultSyncFolderSyncError folder_r = AzStorageSpace_addSyncFolder(
    space, AZ_STR("/home/user/Notes"), AZ_STR("notes"), AzSyncMode_TwoWay);
const AzSyncFolder* folder;
AZ_LET_OK(AzResultSyncFolderSyncError, &folder_r, folder, return 1);
AzResultStorageSyncReportSyncError report_r = AzSyncFolder_syncNow(folder);
const AzStorageSyncReport* report;
AZ_LET_OK(AzResultStorageSyncReportSyncError, &report_r, report, return 1);
printf("sent %" PRIu64 " files\n", report->files_up);
```

The folder on the second device uses the same space and the same space path, for example `notes`. Its first pass prints how many files and bytes came down.

## Use it

<!-- scene: sync-two-devices -->

Run in the background and ask for the state:

```c
AzResultVoidSyncError start_r = AzSyncFolder_start(folder);
if (start_r.Err.tag == AzResultVoidSyncError_Tag_Err)
    return 1;
AzResultVoidSyncError_delete(&start_r);
AzSyncStatus status = AzSyncFolder_status(folder);
printf("waiting: %" PRIu64 " files\n", status.pending);
```

Pause and resume:

```c
AzSyncFolder_pause(folder);
AzSyncFolder_resume(folder);
AzSyncFolder_stop(folder);
```

Preview what a pass would do. Nothing moves on either side:

```c
AzResultStorageSyncReportSyncError plan_r =
    AzStorageSpace_estimate(space, AZ_STR("/home/user/Notes"), AZ_STR("notes"), AzSyncMode_TwoWay);
const AzStorageSyncReport* plan;
AZ_LET_OK(AzResultStorageSyncReportSyncError, &plan_r, plan, return 1);
printf("looked at %" PRIu64 " files\n", plan->scanned);
```

`AzSyncFolder_estimate(folder)` gives the same plan for a folder you already paired. `AzSyncFolder_cancel(folder)` stops the running pass at its next file; `sync_now_with` takes a `StorageCancel` you set from another thread.

List the files of the folder and their state:

```c
AzStorageFileEntryVec entries = AzSyncFolder_files(folder);
for (size_t i = 0; i < entries.len; i++) {
    const AzStorageFileEntry* entry = &entries.ptr[i];
    printf("%" PRIu64 " bytes\n", entry->size);
}
```

Each entry has a state: `CloudOnly`, `Downloading`, `Uploading`, `OnDevice`, `OnDeviceEncrypted`, `Pinned`, `Conflict`, `Error`. `pin` keeps paths on this device; `free_up` takes the bytes off this device and the space keeps them; `fetch` brings one file down.

## Reference

```
Space.add_sync_folder(local_path: string, path: string, mode: SyncMode) -> SyncFolder or SyncError
Space.add_sync_folder_with(local_path, path, mode, config: StorageSyncConfig) -> SyncFolder or SyncError
Space.estimate(local_path: string, path: string, mode: SyncMode) -> StorageSyncReport or SyncError
SyncFolder.status() -> SyncStatus
SyncFolder.sync_now() -> StorageSyncReport or SyncError
SyncFolder.sync_now_with(cancel: StorageCancel) -> StorageSyncReport or SyncError
SyncFolder.estimate() -> StorageSyncReport or SyncError
SyncFolder.start() -> nothing or SyncError
SyncFolder.stop() / pause() / resume() / cancel() -> nothing
SyncFolder.files() -> list StorageFileEntry
SyncFolder.pin(paths: strings, on: bool) -> nothing or SyncError
SyncFolder.free_up(paths: strings) -> strings or SyncError
SyncFolder.fetch(path: string) -> string or SyncError
```

`StorageSyncConfig` fields: `exclude` (strings, rule syntax of an ignore file), `parallel` (files at once; 0 is the default), `dry_run`, `paused` (start paused), `transfer_limit_bytes` (most bytes one pass moves).

`StorageSyncReport` fields: `dry_run`, `cancelled`, `scanned`, `files_up`, `bytes_up`, `files_down`, `bytes_down`, `deleted_here`, `deleted_there`, `unchanged`, `folders_made`, `folders_removed`, `conflicts`, `errors`, `notes`.

## Limits

- At most 64 files move at the same time, whatever `parallel` says.
- At most 10,000 exclude rules per folder, and a rule is at most 1024 bytes.
- At most 100,000 paths in one `pin` or `free_up` call.
- A second `sync_now` while a pass of the same folder runs returns kind `Conflict`. Wait for the pass, or call `cancel`.
- A folder in a space is a path without a leading slash, for example `notes`.

## Works with

- [Conflicts and errors](/sdk/docs/conflicts-and-errors): what to do when both sides changed.
- [Backups](/sdk/docs/backups): upload-only folders.
- [Spaces and teams](/sdk/docs/spaces-and-teams): the space the folder lives in.

## More

Back to the [Sync SDK docs](/sdk/docs).

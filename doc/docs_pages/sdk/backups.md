# Backups

## What it is

Back up a database dump, a single file, or a whole folder into a space. Every file encrypts on the device before it leaves it. A backup folder keeps the history your plan allows.

## How it works

Two ways to back up:

- A file: `put_file` uploads one local file under a path in the space.
- A folder: `add_sync_folder` with mode `UploadOnly` sends new and changed files and never brings changes back down. Run `sync_now` from a scheduler such as cron.

`verify` reads the files again and compares them with what the space says they are.

## Set up

1. Connect and open a space as in [Quick start](/sdk/docs/quick-start). Use `create_space` once to make a space such as `backups`.
2. Call `put_file` for a dump, or pair a folder with `UploadOnly`.

Back up a database dump:

```c
AzResultStorageObjectInfoSyncError stored_r =
    AzStorageSpace_putFile(space, AZ_STR("/var/backups/app.dump"), AZ_STR("db/app.dump"));
const AzStorageObjectInfo* stored;
AZ_LET_OK(AzResultStorageObjectInfoSyncError, &stored_r, stored, return 1);
printf("stored %" PRIu64 " bytes\n", stored->size);
```

Back up a folder:

```c
AzResultSyncFolderSyncError folder_r = AzStorageSpace_addSyncFolder(
    space, AZ_STR("/var/www/uploads"), AZ_STR("www"), AzSyncMode_UploadOnly);
const AzSyncFolder* folder;
AZ_LET_OK(AzResultSyncFolderSyncError, &folder_r, folder, return 1);
AzResultStorageSyncReportSyncError report_r = AzSyncFolder_syncNow(folder);
const AzStorageSyncReport* report;
AZ_LET_OK(AzResultStorageSyncReportSyncError, &report_r, report, return 1);
printf("uploaded %" PRIu64 " files, %" PRIu64 " bytes\n", report->files_up, report->bytes_up);
```

## Use it

<!-- scene: nightly-backup -->

Check that what is stored is what is on disk:

```c
AzResultStorageVerifyReportSyncError check_r = AzSyncFolder_verify(folder);
const AzStorageVerifyReport* check;
AZ_LET_OK(AzResultStorageVerifyReportSyncError, &check_r, check, return 1);
printf("checked %" PRIu64 " files\n", check->checked);
```

The report lists `mismatched`, `healed`, `unread`, and `changed` paths. A path in `mismatched` differs from the stored copy; run `sync_now` again. Preview a backup first with `estimate`; nothing is sent.

Keep large dumps out of memory: use `put_file`, which streams from disk. `put` takes bytes in memory.

## Reference

```
StorageSpace.put_file(local_path: string, path: string) -> StorageObjectInfo or SyncError
StorageSpace.put_file_with(local_path: string, path: string, options: StoragePutOptions, cancel: StorageCancel) -> StorageObjectInfo or SyncError
StorageSpace.put(path: string, data: bytes) -> StorageObjectInfo or SyncError
SyncFolder.verify() -> StorageVerifyReport or SyncError
```

`StoragePutOptions`: `create_only` (do not replace an existing file; returns `Conflict` if it exists), `if_match` (replace only when the stored etag matches).

## Limits

- `put` moves at most 256 MiB through memory. Use `put_file` for more.
- A path in the space is at most 1024 bytes.
- An upload that exceeds the quota of the account returns an error; see [Plans and payment](/sdk/docs/plans-and-payment).

## Works with

- [Sync folders](/sdk/docs/sync-folders)
- [Files](/sdk/docs/files): get a backup back.

## More

Back to the [Sync SDK docs](/sdk/docs).

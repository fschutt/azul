# Files

## What it is

A space holds files under paths like `2026/report.csv`. These calls download, list, move, copy, and delete them. A folder path ends with `/`.

## How it works

Each call acts on one `StorageSpace`. Calls return `StorageObjectInfo` (path, size, modified, etag, is_folder) for single files and a list for listings. A big file is read in pieces with `read_range`, so a viewer can fetch only the part it needs.

## Set up

Connect and open a space as in [Quick start](/sdk/docs/quick-start). The examples below use the `space` variable from there.

## Use it

Download a file to disk. A folder as the local path takes the file under its name; an existing local file is not replaced:

```c
AzResultStorageGetReportSyncError saved_r =
    AzStorageSpace_getFile(space, AZ_STR("2026/report.csv"), AZ_STR("/home/user/report.csv"));
const AzStorageGetReport* saved;
AZ_LET_OK(AzResultStorageGetReportSyncError, &saved_r, saved, return 1);
printf("saved %" PRIu64 " bytes\n", saved->bytes);
```

Read a byte range. A range that ends past the end of the file is cut to it:

```c
AzResultStorageBytesSyncError part_r =
    AzStorageSpace_readRange(space, AZ_STR("images.tar"), 0, 1048576);
const AzStorageBytes* part;
AZ_LET_OK(AzResultStorageBytesSyncError, &part_r, part, return 1);
printf("read %" PRIu64 " bytes\n", part->size);
```

Check the size without downloading:

```c
AzResultStorageObjectInfoSyncError info_r = AzStorageSpace_head(space, AZ_STR("launch/intro.mp4"));
const AzStorageObjectInfo* info;
AZ_LET_OK(AzResultStorageObjectInfoSyncError, &info_r, info, return 1);
printf("%" PRIu64 " bytes\n", info->size);
```

List by prefix:

```c
AzResultStorageObjectInfoVecSyncError items_r = AzStorageSpace_list(space, AZ_STR("2026/"));
const AzStorageObjectInfoVec* items;
AZ_LET_OK(AzResultStorageObjectInfoVecSyncError, &items_r, items, return 1);
for (size_t i = 0; i < items->len; i++)
    printf("%" PRIu64 " bytes\n", items->ptr[i].size);
```

Move, copy, make a folder, delete:

```c
AzResultVoidSyncError c = AzStorageSpace_copy(space, AZ_STR("drafts/plan.md"), AZ_STR("archive/plan.md"));
if (c.Err.tag == AzResultVoidSyncError_Tag_Err)
    return 1;
AzResultVoidSyncError_delete(&c);
AzResultVoidSyncError m = AzStorageSpace_rename(space, AZ_STR("drafts/plan.md"), AZ_STR("final/plan.md"));
if (m.Err.tag == AzResultVoidSyncError_Tag_Err)
    return 1;
AzResultVoidSyncError_delete(&m);
AzResultStorageRemoveReportSyncError gone_r = AzStorageSpace_deleteFolder(space, AZ_STR("tmp/"));
const AzStorageRemoveReport* gone;
AZ_LET_OK(AzResultStorageRemoveReportSyncError, &gone_r, gone, return 1);
printf("removed %" PRIu64 " files\n", gone->removed);
```

Page through a big folder with `list_page`: pass `none` as `continuation` for the first page, then the `next` of the page before.

## Reference

```
StorageSpace.get(path: string) -> StorageBytes or SyncError
StorageSpace.get_file(path: string, local_path: string) -> StorageGetReport or SyncError
StorageSpace.read_range(path: string, offset: u64, length: u64) -> StorageBytes or SyncError
StorageSpace.head(path: string) -> StorageObjectInfo or SyncError
StorageSpace.list(prefix: string) -> list StorageObjectInfo or SyncError
StorageSpace.list_page(prefix: string, continuation: string?, max_keys: u32) -> StorageListPage or SyncError
StorageSpace.copy(from: string, to: string) -> nothing or SyncError
StorageSpace.rename(from: string, to: string) -> nothing or SyncError
StorageSpace.create_folder(path: string) -> nothing or SyncError
StorageSpace.delete_file(path: string) -> nothing or SyncError
StorageSpace.delete_folder(path: string) -> StorageRemoveReport or SyncError
```

`list` returns every file below the prefix at any depth. `list_page` returns the folders and files directly below the prefix; a `max_keys` of 0 is the default page size.

`delete_folder` removes the folder and everything below it. A file that could not be deleted is named in `failed` and the rest goes on.

## Limits

- `get` and `read_range` return at most 256 MiB. Use `get_file` or smaller ranges for more.
- `list` returns at most 1,000,000 entries. A bigger listing returns `LimitExceeded`; use `list_page`.
- `read_range` with an offset outside the file returns `InvalidRange`.
- `rename` returns `Conflict` when the target exists. `get_file` returns `Conflict` when the local file exists.
- `delete_file` returns `NotFound` for a file that is not there. `delete_folder` refuses the root of the space.

## Works with

- [Backups](/sdk/docs/backups): upload.
- [Sync folders](/sdk/docs/sync-folders): keep a folder instead of single files.

## More

Back to the [Sync SDK docs](/sdk/docs).

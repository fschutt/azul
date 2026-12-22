# Quick start

## What it is

The Sync SDK is a C library, `azlin_sync`. In five steps you link it, connect with a login, open a space, and upload a file. Everything you upload to a space is encrypted on your device first.

## How it works

A `SyncClient` is your connection to the service. A client opens a `StorageSpace`, which is one named bucket of files with its own keys and quota. A space uploads and downloads files, and pairs a folder on this computer with a folder in the space (`SyncFolder`).

Every call blocks and returns a result. A result that can fail carries a `SyncError` with a `kind` and a `message`. The C names are `Az` plus the class, an underscore, and the method in camel case: `SyncClient.open_space` is `AzSyncClient_openSpace`.

## Set up

1. Link `azlin_sync` and put `azlin_sync.h` on the include path.
2. Get a login from your Azlin account. The SDK shares the account with AzDrive and the `azdrive` CLI.
3. Connect, open a space, and upload.

```c
#include "azlin_sync.h"
#include <inttypes.h>
#include <stdio.h>

int main(void) {
    AzResultSyncClientSyncError client_r =
        AzSyncClient_connect(AZ_STR("storage.azlin.io"), AZ_STR("demo-0000-0000"));
    const AzSyncClient* client;
    AZ_LET_OK(AzResultSyncClientSyncError, &client_r, client, return 1);
    AzResultStorageSpaceSyncError space_r = AzSyncClient_openSpace(client, AZ_STR("backups"));
    const AzStorageSpace* space;
    AZ_LET_OK(AzResultStorageSpaceSyncError, &space_r, space, return 1);
    AzResultStorageObjectInfoSyncError stored_r =
        AzStorageSpace_putFile(space, AZ_STR("/var/backups/app.dump"), AZ_STR("db/app.dump"));
    const AzStorageObjectInfo* stored;
    AZ_LET_OK(AzResultStorageObjectInfoSyncError, &stored_r, stored, return 1);
    printf("stored %" PRIu64 " bytes\n", stored->size);
    AzResultStorageObjectInfoSyncError_delete(&stored_r);
    AzResultStorageSpaceSyncError_delete(&space_r);
    AzResultSyncClientSyncError_delete(&client_r);
    return 0;
}
```

The program prints one line with the size of the stored file.

## Use it

- Make a new space: `SyncClient.create_space`. It opens the space when it exists.
- List the spaces of the account: `SyncClient.list_spaces`.
- Keep a folder in sync: see [Sync folders](/sdk/docs/sync-folders).
- Back up a file or folder: see [Backups](/sdk/docs/backups).

## Reference

```
SyncClient.connect(service: string, login: string) -> SyncClient or SyncError
SyncClient.open_space(name: string) -> StorageSpace or SyncError
SyncClient.create_space(name: string) -> StorageSpace or SyncError
SyncClient.list_spaces() -> strings or SyncError
StorageSpace.put_file(local_path: string, path: string) -> StorageObjectInfo or SyncError
```

A space name is one word: no slash, and not `.` or `..`.

## Limits

- A path in a space is at most 1024 bytes. A local path is at most 4096 bytes.
- A service name or login is at most 4096 bytes.
- A call that is over a cap returns kind `LimitExceeded`; the message names the cap. Shorten the argument and call again.
- A space that does not exist returns kind `NotFound` from `open_space`; call `create_space` instead.

## Works with

- [Files](/sdk/docs/files): download, list, move, delete.
- [Spaces and teams](/sdk/docs/spaces-and-teams): one space per customer.
- [Own server](/sdk/docs/own-server): connect to your own cluster.

## More

Back to the [Sync SDK docs](/sdk/docs).

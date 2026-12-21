# Spaces and teams

## What it is

A space is a named store of files with its own keys and quota. Make one space per customer, per project, or per device group. Several devices join one account with an invite code.

## How it works

A space name is one word. `create_space` makes the space, or opens it when it exists. `open_space` opens an existing one and returns `NotFound` otherwise. `list_spaces` names every space of the account.

To add a device, the first device calls `invite` and shows the code. The new device calls `join` with the service and the code. The new device then holds its own device key.

Members, groups, roles (manager, editor, viewer, uploader), audit, and retention of a space are managed in [AzWorkspace](/apps/workspace). Removing a member blocks future access and writes with new keys.

## Set up

One space per customer:

```c
AzResultStorageSpaceSyncError space_r = AzSyncClient_createSpace(client, AZ_STR("customer-4711"));
const AzStorageSpace* space;
AZ_LET_OK(AzResultStorageSpaceSyncError, &space_r, space, return 1);
AzResultStorageObjectInfoSyncError stored_r = AzStorageSpace_putFile(
    space, AZ_STR("/var/exports/report.csv"), AZ_STR("reports/report.csv"));
const AzStorageObjectInfo* stored;
AZ_LET_OK(AzResultStorageObjectInfoSyncError, &stored_r, stored, return 1);
printf("stored %" PRIu64 " bytes for customer-4711\n", stored->size);
```

Add a second device:

```c
AzResultStringSyncError code_r = AzSyncClient_invite(client);
const AzString* code;
AZ_LET_OK(AzResultStringSyncError, &code_r, code, return 1);
```

On the new device, pass that code to `SyncClient.join(service, join_code)`; it returns a `SyncClient` for the same account.

## Use it

<!-- scene: customer-space -->

- List spaces: `AzSyncClient_listSpaces(client)`.
- Give each customer their own space, so a customer's files, keys, and quota stay apart.
- Give each server its own login, so one lost server can be revoked alone ([Keys and encryption](/sdk/docs/keys-and-encryption)).
- Limit what a part of your program can touch with `StorageDrive.scoped(prefix, read_only)`: a read-only scope refuses every write.

## Reference

```
SyncClient.join(service: string, join_code: string) -> SyncClient or SyncError
SyncClient.invite() -> string or SyncError
SyncClient.create_space(name: string) -> StorageSpace or SyncError
SyncClient.open_space(name: string) -> StorageSpace or SyncError
SyncClient.list_spaces() -> strings or SyncError
StorageDrive.scoped(prefix: string, read_only: bool) -> StorageDrive
StorageDrive.space(name: string) -> StorageSpace or SyncError
```

Sharing a file by link: `StorageSpace.create_link(path, access)` returns a `StorageLink` (id, url, access, expires); `links` lists them and `revoke_link(id)` ends one. `access` is `ReadOnly` or `ReadWrite`. The key is in the part of the URL after `#`.

## Limits

- A space name is at most 255 bytes and has no slash, and is not `.` or `..`. A name that fails returns `InvalidName`.
- `invite`, `create_link`, and `links` return `Unsupported` on a service or space that has no account behind it, such as a local test folder.
- A join code that is not a code returns `InvalidConfig`.

## Works with

- [AzWorkspace](/apps/workspace): members, groups, audit, retention.
- [Plans and payment](/sdk/docs/plans-and-payment): quota per space.
- [Own server](/sdk/docs/own-server)

## More

Back to the [Sync SDK docs](/sdk/docs).

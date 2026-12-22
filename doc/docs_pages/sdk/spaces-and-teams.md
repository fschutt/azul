# Spaces and teams

## What it is

A space is a named store of files with its own keys and quota. Make one space per customer, per project, or per device group. Several devices and members join one account with invite codes.

## How it works

A space name is one word. `create_space` makes the space, or opens it when it exists. `open_space` opens an existing one and returns `NotFound` otherwise. `list_spaces` names every space this member has a role in.

To add a device, the first device calls `invite` and shows the code. The new device calls `join` with the service and the code. The new device then holds its own device key. `invitations` lists the codes nobody has used yet, and `withdraw_invitation` takes one back.

To add a person, an owner calls `invite_member` with a name and passes the code on. A manager of a space then gives the member a role with `grant`: `Viewer` reads, `Editor` reads and writes, `Manager` also manages members, `Uploader` adds files and reads none.

`revoke` ends a role and gives the space a new key: what is written afterwards stays closed to the removed member. `remove_member` does that in every space and takes the devices of the member out of the account. It answers the names of the spaces that get the new key when one of their managers opens them; until then nobody writes there. Groups, single sign-on, and retention are managed in [AzWorkspace](/apps/workspace).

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
- Join each server as its own member, so one lost server can be removed alone with `remove_member` ([Keys and encryption](/sdk/docs/keys-and-encryption)).
- Give a backup or scan station the role `Uploader`: it holds no key that opens your files.
- Read who changed what with `open_log("audit")`.
- Look at `held_files()` after you removed somebody: files of theirs that may have arrived too late wait there. Take one in with `take_held_file` or delete it with `refuse_held_file`. The sender may not send files here any more, and only the sender says when the file was sent, so ask before you take one in.
- Limit what a part of your program can touch with `StorageDrive.scoped(prefix, read_only)`: a read-only scope refuses every write.

## Reference

```
SyncClient.join(service: string, join_code: string) -> SyncClient or SyncError
SyncClient.invite() -> string or SyncError
SyncClient.invite_member(name: string) -> string or SyncError
SyncClient.invitations() -> list StorageInvitation or SyncError
SyncClient.withdraw_invitation(id: string) -> strings or SyncError
SyncClient.remove_member(name: string, at_once: bool) -> strings or SyncError
SyncClient.create_space(name: string) -> StorageSpace or SyncError
SyncClient.open_space(name: string) -> StorageSpace or SyncError
SyncClient.list_spaces() -> strings or SyncError
StorageSpace.members() -> list StorageSpaceMember or SyncError
StorageSpace.grant(principal: string, role: StorageSpaceRole) -> nothing or SyncError
StorageSpace.revoke(principal: string) -> nothing or SyncError
StorageSpace.held_files() -> list StorageHeldFile or SyncError
StorageSpace.take_held_file(id: string) -> StorageObjectInfo or SyncError
StorageSpace.refuse_held_file(id: string) -> nothing or SyncError
StorageSpace.open_log(name: string) -> StorageLog or SyncError
StorageDrive.scoped(prefix: string, read_only: bool) -> StorageDrive
StorageDrive.space(name: string) -> StorageSpace or SyncError
```

Sharing a file by link: `StorageSpace.create_link(path, access)` returns a `StorageLink` (id, url, access, expires); `links` lists them and `revoke_link(id)` ends one. `access` is `ReadOnly` or `ReadWrite`. The key is in the part of the URL after `#`. `create_link_with` adds options: a password, named people, an end date, a download limit ([Sharing](/sdk/docs#sharing)).

## Limits

- A space name is at most 255 bytes and has no slash, and is not `.` or `..`. A name that fails returns `InvalidName`.
- `versions`, links, logs, and roles return `Unsupported` on a space opened with `StorageDrive.space`, which is a plain folder of a drive.
- A join code works once, for 7 days. A used or expired code returns `Denied`; a text that is not a code returns `InvalidConfig`.

## Works with

- [AzWorkspace](/apps/workspace): members, groups, audit, retention.
- [Plans and payment](/sdk/docs/plans-and-payment): quota per space.
- [Own server](/sdk/docs/own-server)

## More

Back to the [Sync SDK docs](/sdk/docs).

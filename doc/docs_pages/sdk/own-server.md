# Own server

## What it is

The SDK talks to Azlin storage at `storage.azlin.io`, or to your own Storage Server. Only the profile (cluster and account) differs; your code stays the same. For tests, a folder on your computer can stand in for the service.

## How it works

`SyncClient.connect` takes a service name and a login. A service is a host name, or `folder:<path>` for a folder that stands in for the service. The first connection makes an account in it, and everything in the folder is encrypted. A local test folder needs no network.

`StorageDrive.local(path)` is a drive over one folder of this computer; `StorageDrive.space(name)` opens a space in it.

## Set up

Run your own cluster with the [Storage Server](/storage) ([docs](/storage/docs)). Then connect with its host name and a login from that cluster:

```c
AzResultSyncClientSyncError client_r =
    AzSyncClient_connect(AZ_STR("storage.example.com"), AZ_STR("demo-0000-0000"));
const AzSyncClient* client;
AZ_LET_OK(AzResultSyncClientSyncError, &client_r, client, return 1);
```

For a local test, connect to a folder:

```c
AzResultSyncClientSyncError client_r =
    AzSyncClient_connect(AZ_STR("folder:/tmp/azlin-test"), AZ_STR("test-login"));
const AzSyncClient* client;
AZ_LET_OK(AzResultSyncClientSyncError, &client_r, client, return 1);
```

## Use it

Every call of the SDK works on a folder service: spaces, files, synced folders, versions, roles, links, logs, and `lockdown`. A second device joins with a code from `invite`. A shared folder lets several computers use one account; dates and limits of links hold for visitors who open them through the SDK. Run your tests against `folder:` and your program against the cluster with the same code.

## Reference

```
SyncClient.connect(service: string, login: string) -> SyncClient or SyncError
StorageDrive.local(path: string) -> StorageDrive or SyncError
StorageDrive.space(name: string) -> StorageSpace or SyncError
```

The keys of a device are kept in the system keyring. On a server without a keyring, set `AZLIN_KEY_FILE` to a file that only the service user can read. The sync state of each synced folder is kept under the data root the Azlin apps share (`AZLIN_DATA`, else the Azlin folder in the system data folder).

## Limits

- On a folder service `info` reports tier `folder` and a quota of 0.
- A service name or login of more than 4096 bytes returns `LimitExceeded`; an empty one returns `InvalidConfig`.

## Works with

- [Storage Server](/storage): the server to run.
- [Quick start](/sdk/docs/quick-start)
- [Plans and payment](/sdk/docs/plans-and-payment)

## More

Back to the [Sync SDK docs](/sdk/docs).

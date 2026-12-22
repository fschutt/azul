# Own server

## What it is

The SDK talks to Azlin storage at `storage.azlin.io`, or to your own Storage Server. Only the profile (cluster and account) differs; your code stays the same. For tests, a folder on your computer can stand in for the service.

## How it works

`SyncClient.connect` takes a service name and a login. A service is a host name, or `folder:<path>` for a folder that stands in for the service. The first connection makes an account in it. Contents, names and paths in the folder are encrypted; the options of links and who has which role, by id, are readable. A local test folder needs no network.

`StorageDrive.local(path)` is a drive over one folder of this computer, and `StorageDrive.s3(config)` one over a bucket of any S3 server. `StorageDrive.space(name)` opens a space in it: the files below `name/`, stored as they are, so your other S3 tools read them. A space of a `SyncClient` is encrypted.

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

For a bucket of your own, make a drive from its address and an access key:

```c
AzStorageS3Config config = AzStorageS3Config_create(
    AZ_STR("https://s3.eu-central-1.amazonaws.com"), AZ_STR("eu-central-1"), AZ_STR("app-files"),
    AZ_STR("your-key-id"), AZ_STR("your-secret-key"));
AzResultStorageDriveSyncError drive_r = AzStorageDrive_s3(config);
const AzStorageDrive* drive;
AZ_LET_OK(AzResultStorageDriveSyncError, &drive_r, drive, return 1);
AzResultStorageSpaceSyncError space_r = AzStorageDrive_space(drive, AZ_STR("exports"));
const AzStorageSpace* space;
AZ_LET_OK(AzResultStorageSpaceSyncError, &space_r, space, return 1);
AzResultStorageObjectInfoSyncError stored_r =
    AzStorageSpace_putFile(space, AZ_STR("/var/exports/report.csv"), AZ_STR("report.csv"));
const AzStorageObjectInfo* stored;
AZ_LET_OK(AzResultStorageObjectInfoSyncError, &stored_r, stored, return 1);
printf("stored %" PRIu64 " bytes\n", stored->size);
```

For a server that has no host name for each bucket, such as MinIO on your computer, add `with_path_style(true)` to the settings.

## Use it

Every call of the SDK works on a folder service: spaces, files, synced folders, versions, roles, links, logs, and `lockdown`. A second device joins with a code from `invite`. A shared folder lets several computers use one account; dates, limits and the count of wrong passwords of links hold for visitors who open them through the SDK, so give a link there a long password. Run your tests against `folder:` and your program against the cluster with the same code.

## Reference

```
SyncClient.connect(service: string, login: string) -> SyncClient or SyncError
StorageDrive.local(path: string) -> StorageDrive or SyncError
StorageDrive.s3(config: StorageS3Config) -> StorageDrive or SyncError
StorageDrive.space(name: string) -> StorageSpace or SyncError
StorageS3Config.create(endpoint: string, region: string, bucket: string, access_key_id: string, secret_access_key: string) -> StorageS3Config
StorageS3Config.with_path_style(path_style: bool) -> StorageS3Config
StorageS3Config.with_session_token(token: string) -> StorageS3Config
```

The keys of a device are kept in the system keyring. On a server without a keyring, set `AZLIN_KEY_FILE` to a file that only the service user can read. The sync state of each synced folder is kept under the data root the Azlin apps share (`AZLIN_DATA`, else the Azlin folder in the system data folder).

## Limits

- An S3 server needs TLS with a hybrid post-quantum key exchange. The error names a server without one. `http://` works for a server on your own computer.
- On a folder service `info` reports tier `folder` and a quota of 0.
- A service name or login of more than 4096 bytes returns `LimitExceeded`; an empty one returns `InvalidConfig`.

## Works with

- [Storage Server](/storage): the server to run.
- [Quick start](/sdk/docs/quick-start)
- [Plans and payment](/sdk/docs/plans-and-payment)

## More

Back to the [Sync SDK docs](/sdk/docs).

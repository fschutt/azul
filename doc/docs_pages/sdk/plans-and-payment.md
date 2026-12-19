# Plans and payment

## What it is

Storage is a plan: one size for one monthly price. You prepay credits and the plan draws on them. The SDK shows how much of the plan you use.

## How it works

The plans of `storage.azlin.io` are the same fixed tiers as AzDrive. The sizes and prices are on the [Sync SDK page](/sdk). Credits are prepaid and never billed after use. Pay by card, online methods, or prepaid cash by post, with optional auto top-ups.

A zero-balance account moves through a grace period, read-only mode, and archive storage. Nothing is deleted without notice.

## Set up

1. Open the [Sync SDK page](/sdk) and choose "Buy storage".
2. Pick a plan and a payment method.
3. Turn on auto top-up if you want the balance refilled by itself.

## Use it

Read the plan and the usage from code:

```c
AzResultStorageAccountInfoSyncError info_r = AzSyncClient_info(client);
const AzStorageAccountInfo* info;
AZ_LET_OK(AzResultStorageAccountInfoSyncError, &info_r, info, return 1);
printf("%" PRIu64 " of %" PRIu64 " bytes used\n", info->bytes_used, info->bytes_quota);
```

`StorageAccountInfo` fields: `drive_id`, `name`, `tier`, `bytes_used`, `bytes_quota`, `member`, `locked_down`.

Check the quota before a big backup and shorten the job, or buy a bigger plan, when `bytes_used` is close to `bytes_quota`.

## Reference

```
SyncClient.info() -> StorageAccountInfo or SyncError
```

## Limits

- An upload past the quota fails with an error from the service; buy a bigger plan and call again.
- The two largest sizes are on request only.
- A local test folder reports `tier` `folder` and a quota of 0.

## Works with

- [Spaces and teams](/sdk/docs/spaces-and-teams)
- [Azlin CI](/ci): CI credits are bought in the same place.

## More

Back to the [Sync SDK docs](/sdk/docs).

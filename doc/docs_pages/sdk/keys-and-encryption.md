# Keys and encryption

## What it is

Every file is encrypted on your device before it is uploaded. The SDK has no unencrypted upload call. Keys stay on the devices of the members, so the servers hold only unreadable chunks.

## How it works

What is encrypted where:

- On your device: file contents are encrypted before they leave it. A downloaded file is decrypted on your device.
- On the server: only encrypted chunks. The server cannot read the contents of a space.
- In a share link: the decryption key is in the part of the URL after `#`, which a browser does not send to a server.

Each space has its own keys. A device gets a key for a space when it joins the account. A device without a key for a space gets kind `Locked`; a device whose key does not open the space gets `KeyRefused`.

Two things identify you: the keys of your device (in the system keyring, or in the file `AZLIN_KEY_FILE` names on a server) and a paper recovery code.

## Set up

1. Join each server as its own member with `invite_member`, so one leaked host can be removed alone.
2. Call `create_recovery_code` once, write the code down, and keep it on paper, away from your devices. It is shown once.
3. Add devices with `invite` and `join` ([Spaces and teams](/sdk/docs/spaces-and-teams)).

## Use it

If a login leaks, lock the account down from a device you trust. Every other device is refused, and every space gets a new key, until you cancel the lockdown with the recovery code:

```c
AzResultVoidSyncError r = AzSyncClient_lockdown(client);
if (r.Err.tag == AzResultVoidSyncError_Tag_Err)
    return 1;
AzResultVoidSyncError_delete(&r);
```

Cancel it with the recovery code:

```c
AzResultVoidSyncError c = AzSyncClient_lockdownCancel(client, AZ_STR("your-recovery-code"));
if (c.Err.tag == AzResultVoidSyncError_Tag_Err)
    return 1;
AzResultVoidSyncError_delete(&c);
```

`info` shows `locked_down` for the account. A locked-out device can cancel the lockdown with the recovery code too. Data a revoked device already downloaded stays on that machine. A device that must sign in again gets kind `SignInAgain`: join with a new code.

## Reference

```
SyncClient.create_recovery_code(old_code: string?) -> string or SyncError
SyncClient.lockdown() -> nothing or SyncError
SyncClient.lockdown_cancel(recovery_code: string) -> nothing or SyncError
SyncClient.info() -> StorageAccountInfo or SyncError
```

Related error kinds: `Locked`, `KeyRefused`, `Denied`, `SignInAgain`.

## Limits

- The recovery code is at most 4096 bytes.
- `lockdown` returns `Denied` on an account without a recovery code: only the code cancels a lockdown.

## Works with

- [Spaces and teams](/sdk/docs/spaces-and-teams)
- [Conflicts and errors](/sdk/docs/conflicts-and-errors): error kinds.
- [AzDrive](/apps/drive): the same account and keys.

## More

Back to the [Sync SDK docs](/sdk/docs).

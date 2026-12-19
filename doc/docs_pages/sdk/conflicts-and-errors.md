# Conflicts and errors

## What it is

When a file changed on two devices, two-way sync never overwrites one copy with the other. The SDK keeps both and waits for an answer. When something goes wrong, a call returns a `SyncError` with a kind you can branch on.

## How it works

One copy keeps its name. The other gets the device name and the date. Edits beat deletes: a file that was deleted on one side and edited on the other stays.

Two guards pause a folder and ask you:

- A mass delete: a pass that would empty most of a folder waits for `answer_mass_delete`.
- A burst: more than 200 rewrites or deletes of existing files within five minutes, or 10 or more text-like files rewritten into random-looking bytes, pause the uploads of the folder. New files are no burst. `answer_burst` says the changes are yours and uploads go on.

While a guard waits, `status` shows `NeedsAttention` or `Paused`, and what changed in the space keeps coming down.

## Set up

Nothing to set up. Conflicts and problems are read from the folder you already have, as in [Sync folders](/sdk/docs/sync-folders).

## Use it

<!-- scene: resolve-conflict -->

List the files that changed on both sides and answer each:

```c
AzStorageHeldConflictVec held = AzSyncFolder_conflicts(folder);
for (size_t i = 0; i < held.len; i++) {
    const AzStorageHeldConflict* c = &held.ptr[i];
    printf("also changed on another device, %" PRIu64 " bytes there\n", c->there_size);
}
AzResultVoidSyncError r = AzSyncFolder_resolve(folder, AZ_STR("todo.txt"), AzSyncResolution_KeepBoth);
if (r.Err.tag == AzResultVoidSyncError_Tag_Err)
    return 1;
AzResultVoidSyncError_delete(&r);
```

The choices are `KeepMine`, `TakeTheirs`, and `KeepBoth`.

Read the problems of the folder, worst first:

```c
AzSyncProblemVec problems = AzSyncFolder_problems(folder);
for (size_t i = 0; i < problems.len; i++) {
    const AzSyncProblem* p = &problems.ptr[i];
    printf("severity %d, since %" PRId64 "\n", (int)p->severity, p->since);
}
```

Answer a guard:

```c
AzResultVoidSyncError a = AzSyncFolder_answerMassDelete(folder, 1);
if (a.Err.tag == AzResultVoidSyncError_Tag_Err)
    return 1;
AzResultVoidSyncError_delete(&a);
```

Pass `true` to delete the files on the other side too, `false` to keep them.

## Reference

```
SyncFolder.problems() -> list SyncProblem
SyncFolder.conflicts() -> list StorageHeldConflict
SyncFolder.resolve(path: string, choice: SyncResolution) -> nothing or SyncError
SyncFolder.answer_mass_delete(delete_too: bool) -> nothing or SyncError
SyncFolder.answer_burst() -> nothing or SyncError
```

Error kinds: `InvalidName`, `NotFound`, `InvalidRange`, `Denied`, `Locked`, `KeyRefused`, `Service`, `Transport`, `Io`, `Protocol`, `Unsupported`, `InvalidConfig`, `Conflict`, `Corrupt`, `Cancelled`, `LimitExceeded`, `SignInAgain`, `Other`.

What to do for the common kinds:

- `Transport`: the network failed. Call again later; `retry_after_seconds` on the error says how long to wait when the service gave a time.
- `Denied`: the login does not allow the call.
- `Locked`: this device has no key for the space yet. Join with a code from a device that has one.
- `KeyRefused`: this device's key does not open the space.
- `SignInAgain`: make the login again by joining with a new code.
- `Conflict`: someone else changed the file, a file exists and was not to be replaced, or a pass already runs.
- `Corrupt`: what came back is not what was stored.
- `LimitExceeded`: an argument is over its cap; the message names it.

`SyncError` fields: `kind`, `message`, `status`, `code`, `retry_after_seconds`.

## Limits

- `resolve` returns `NotFound` for a file that is not in conflict.
- `answer_mass_delete` returns `Conflict` while a pass runs that would save over the answer. Answer after the pass ends.

## Works with

- [Sync folders](/sdk/docs/sync-folders)
- [Keys and encryption](/sdk/docs/keys-and-encryption): the `Locked` and `KeyRefused` kinds.

## More

Back to the [Sync SDK docs](/sdk/docs).

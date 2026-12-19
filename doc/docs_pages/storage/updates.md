# Updates

## What it is

A server runs a signed system image. An update is a new image that you import, check, sign, upload, verify and activate on your computer. A rollout then moves the servers to it one at a time, a test server first. You can halt a rollout, or roll every server back to an earlier release at once.

## How it works

The image keeps no state. Servers read the active image of their hardware type from the control database and refuse an image that is not signed. An image has a state: uploaded, verified, active or retired. Nothing activates by itself. Activating a release image needs the approval of a paired phone.

A rollout sets the new release on one server first, the canary, and waits until the server runs it and stays healthy for the soak time. Then it moves to the next server. If a server does not report the new release in time, the rollout stops.

## Set up

1. Pair a phone that approves releases. In the terminal:

   ```bash
   azctl pair
   azctl approvers add <device id>
   ```

   `azctl pair` shows a QR code. Scan it with the phone and compare the six digits on both screens. Pairing alone gives no rights, `approvers add` does.

2. Make the release key and its shares with `azctl release key`. The Images screen, Key and approvers, shows what this computer holds. See [Keys and security](/storage/docs/keys-and-security).

## Use it

Prepare an image, step by step. On the Images screen each row shows the button of its next step. In the terminal:

```bash
azctl image import-ci <image> <version> --run <id>
azctl image reproduce <image> <version>
azctl image sign <image> <version>
azctl image upload <image> <version>
azctl image verify <image> <version>
azctl image activate <image> <version> --ask-phone --confirm <version>
```

- `import-ci` takes a build into a staging folder and checks it: checksums, manifest, version order, hardware types and sizes. `--dir <path>` imports a folder instead of a CI run.
- `reproduce` builds the same tag on your computer and compares every byte with the imported build.
- `sign` repeats every check and signs the image on this computer.
- `upload` stores the signed image in the control database, `verify` reads it back as a server does.
- `activate` makes it live. `--ask-phone` asks a paired phone now and waits two minutes. `--approval <file>` takes a saved approval. `--confirm <version>` repeats the version to avoid a mistake.

Roll out the release:

```bash
azctl rollout start v1.4.0 --dry-run
azctl rollout start v1.4.0
azctl rollout status
```

`rollout status` shows the wanted and running release of each server, the halt flag and the recent actions, for example `rollout v1.4.0: step 2 of 6, not halted, rollback v1.3.2 ready`.

<!-- scene: updates-rollout -->

Stop a rollout that looks wrong, then lift the halt when it is fixed:

```bash
azctl rollout halt --reason "latency up on canary"
azctl rollout resume
```

Roll every server back to a published release at once:

```bash
azctl rollback v1.3.2 --dry-run
azctl rollback v1.3.2
```

Fix a bad release with a higher version. A downgrade below the lowest allowed version of a server needs a signed downgrade permission: `azctl release allow-downgrade`, then `azctl rollback <version> --permission <file>`.

Retire an image so that no server is told to run it:

```bash
azctl image retire <image> <version>
```

## Reference

- `image list`: images newest first with state and approvals.
- `image import-ci | reproduce | sign | upload | verify | activate | push | media | retire | gc`.
- `image push <image> <version> --node <n>`: send a signed image straight to one server, for a fix while the control database is down.
- `rollout start <version> [--block <b>] [--dry-run] [--wait-secs N] [--soak-secs N] [--no-wait]`: defaults are 1800 seconds to wait for a server and 600 seconds of soak.
- `rollout halt [--reason <text>]`, `rollout resume`, `rollout status`.
- `rollback <version> [--block <b>] [--dry-run] [--permission <file>]`.
- `release prepare <tag> --floor <v> --min-from <v>`: commit the release decisions of a tag.
- `pair`, `pair list`, `pair forget <device id>`, `approvers list|add|remove|replace`.

## Limits

- A release image goes live only with a phone approval. Pair and add an approver before the first release.
- A rollout waits for each server. A server that does not report the new release within the wait time stops the rollout. Check that server, then start again.
- A halt freezes every rollout until `rollout resume`, and `rollout start` refuses to run while it is set.

## Works with

- [Install the first server](/storage/docs/install): the Setup checklist needs one active image.
- [Disks and health](/storage/docs/disks-and-health): `azctl check` before and after a rollout.
- [Keys and security](/storage/docs/keys-and-security).

## More

Back to the [Storage Server documentation](/storage/docs).

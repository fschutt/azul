# Sync SDK

## Overview

Use the Sync SDK to add encrypted backup, multi-device file sync, and ordered logs to your apps and servers.

It provides a small C library and bindings for many languages, with no window or graphics dependencies.

Here is what you can build:

- Back up a database dump every night.
- Keep a folder in sync between machines.
- Store the logs of a service, in order.
- Keep the database file of an app, with versions.
- Publish a large file once, and fetch only the changes.
- Give each customer a space with its own keys.
- Send settings to a fleet of devices.
- Keep the working folder of an agent between runs.

## Use cases

<!-- insert:use-cases -->

## Login and storage

The SDK uses the same account as AzDrive and the azlin command line. A login consists of a profile, device keys, and a recovery code.

- The profile names the cluster and the account.
- Device keys sit in the system keychain.
- On a server, a file or a secret store holds them.
- The recovery code is a paper key.

Buy storage from Azlin or run your own cluster. The SDK and the login work the same with both, and only the profile differs.

The examples below connect to storage.azlin.io with a sample login configured in advance. The login ID shown in them is fictional.

## Encryption and keys

The library encrypts every file locally before upload. There is no unencrypted upload call, so servers store only encrypted data.

Keys are generated on the devices of space members. Azlin servers store only encrypted chunks and cannot decrypt your files.

One call replaces a leaked login. It makes a new device key, revokes the old device and changes the keys of the spaces it could read. Data that was already downloaded stays downloaded.

- Every server gets its own device login.
- A leaked server is revoked alone.
- The recovery code or a second device can revoke all devices.

## Spaces and teams

Each space has its own keys, members, groups and roles. Audit, retention and offboarding come with it, managed in AzWorkspace.

- Roles: manager, editor, viewer and uploader.
- Access for a person, a group or one app, limited to one space.
- One space for each customer, with its own keys and quota.
- Removing a member ends access at once, and new data uses a new key.
- Single sign-on and group sync from your identity provider.

## Sync and versions

Only modified chunks are uploaded when a file changes, and other devices download only what they are missing.

- Large files are split into chunks.
- Edits in the middle update only the affected chunks.
- Small files are packed together.
- Identical chunks in the same space are stored only once.
- Uploads run in parallel and resume after interruption.

Your app gets an event when a local file changes and when a change arrives from another device. Your app picks the spaces it wants events for.

Sync works both ways. When two devices modify the same file offline, the saved version keeps its filename and the other becomes a conflict copy named with the device name and date.

- Conflicts never overwrite a file.
- Edits take precedence over deletes regardless of clock time.
- The first sync between two non-empty folders merges files without deleting anything.

Every change is saved in version history, with retention determined by your plan. Restore a single file or a whole space to any earlier state.

## Sharing

A link shares a file, selection, or folder. Its decryption key sits after the `#` fragment in the URL, so servers never see or store it.

- Who can open it: anyone, signed-in users, space members, or named people.
- Optional password, expiration date, or open and download limits.
- Download-only or preview-only modes where supported by the viewing app.
- Rotating the link key revokes the previous address immediately.
- Each option shows what enforces it: encryption keys, the server, or the viewing app.

## API

The tables list every call in the SDK. Calls that can fail return a `SyncError`, where `kind` identifies the error category and `message` explains it in plain language.

Calls unsupported by a drive return a `SyncError` of kind `Unsupported`.

A type ending in `?` is optional. `strings` is a list of strings. `bytes` is a byte buffer. Timestamps are whole Unix seconds since 1970-01-01.

<!-- insert:api -->

## How you pay

Credits are prepaid and never billed after use.

- Plans use the same fixed storage sizes as AzDrive.
- Your account holds a prepaid credit balance.
- Pay by card, other online methods, or prepaid cash by post.
- Optional automatic top-ups add credits at each billing interval.
- Accounts at zero balance enter a grace period, then read-only mode, then archive storage.
- Files are never deleted without prior notice.

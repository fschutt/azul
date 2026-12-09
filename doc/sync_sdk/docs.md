# Sync SDK

## Overview

Use the Sync SDK for backups, for sync between devices, and for files and logs that leave a server.

The library has a C interface and bindings for many languages. It is small and links no window or graphics code.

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

The SDK signs in with the same account as AzDrive and the azlin command line. A login is a profile, device keys and a recovery code.

- The profile names the cluster and the account.
- Device keys sit in the system keychain.
- On a server, a file or a secret store holds them.
- The recovery code is a paper key.

Buy storage from Azlin or run your own cluster. The SDK and the login work the same with both, and only the profile differs.

The examples connect to storage.azlin.io with a login that is already set up. The login ID shown in them is made up.

## Encryption and keys

The library encrypts every file on the machine. It has no call that uploads plain bytes, and the servers store only encrypted data.

Keys are made on the devices of the members of a space. Azlin's servers store only encrypted pieces and cannot open them.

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

A new version of a file uploads only the chunks that changed, and other devices fetch only what they miss.

- A large file is cut into chunks.
- A change in the middle touches only the chunks around it.
- Small files are packed together.
- Equal chunks in one space are stored once.
- Uploads run in parallel and resume after a stop.

Your app gets an event when a local file changes and when a change arrives from another device. Your app picks the spaces it wants events for.

Sync works both ways. When two devices change the same file, the saved version keeps its name, and the other becomes a copy named with the device and the date.

- A conflict never overwrites a file.
- An edit beats a delete, and time never decides.
- A first sync of two non-empty sides deletes nothing.

Every change is kept as a version, and how far back you can go depends on the plan. Bring back a file, or a whole space, as it was at an earlier time.

## Sharing

A link opens one file, a selection or a folder. Its key sits after the # sign, so no server sees it, and Azlin never holds it.

- Who may open it: anyone, signed-in users, members or named people.
- A password, an end date, or a limit on opens and downloads.
- Download or preview only, where the app can hold to it.
- Changing the key of the link stops the old address at once.
- Each option shows who enforces it: the keys, the server or the app.

## API

The tables list the calls of the SDK. A call that can fail returns a `SyncError`. Its `kind` says what went wrong, and its `message` says it in a sentence.

A call that a drive does not offer returns a `SyncError` of the kind `Unsupported`.

A type that ends in `?` may be missing. `strings` is a list of strings. `bytes` is a block of bytes. A time is a whole number of seconds since 1 January 1970.

<!-- insert:api -->

## How you pay

Credits are bought ahead and never billed afterward.

- Plans are the same fixed sizes as in AzDrive.
- An account holds a balance of credits.
- Buy by card, other methods, or prepaid cash by post.
- An optional auto top-up buys credits each period.
- At zero: a grace period, then read-only, then archive.
- Nothing is deleted without notice.

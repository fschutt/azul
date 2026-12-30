# azdrive: the contract

One plain Rust program (no libazul, static musl on Linux) runs on the user's own mail server next to Stalwart. It is ONE file, `/usr/local/bin/azdrive`, with two sides that run as two systemd units under two users:

- `azdrive deliver` (the unit `azlin-deliver.service`, the user `azlin-deliver`) reads new mail from Stalwart over JMAP, seals each message to the public key of a file request, and signs it. It sees the plain mail and holds the Stalwart passwords. It holds no key for the storage and cannot reach the network (`IPAddressDeny=any`, `IPAddressAllow=localhost`), although the TLS code of the other side is linked into the file.
- `azdrive sync` (the unit `azlin-sync.service`, the user `azlin-sync`) brings the sealed files into the storage of the team, and back comes what the servers of the storage have signed. It holds the key with which this server signs in at the storage, and sees only sealed bytes. It cannot read the Stalwart passwords, the rule file or the journal.

**A mail is deleted on the server only when enough different servers of the storage have signed that they hold it.** `azdrive deliver` checks these signatures itself, without the network. So a sync side that somebody has taken over can hold mails back. It cannot make the other side delete one.

The separation that matters is the privilege, and it is made by the two units and their users, not by two files. One file costs one download, one checksum and one install step, and the two sides of the hand-over cannot be of different versions.

Crates: `libs/drop` (the sealed file), `libs/deliver` (a library: the deliver side), `apps/drive-cli` (the library of the sync side and the one `[[bin]]`, `azdrive`). There is no other entry and no alias: `azdrive` is the only name of the program.
Written 2026-12-09, changed the same day to one program. Everything here is agreed with the backend lane before code (`Deliver`, `Drive`, `SyncRule` steps of brief section 9.8).

## 1. What the install step puts on the server

| What | Where | Owner and mode |
|---|---|---|
| the program | `/usr/local/bin/azdrive` | root, 0755 |
| two units, written, not started | `/etc/systemd/system/azlin-deliver.service`, `azlin-sync.service` | root, 0644 |
| the users | system users `azlin-deliver` and `azlin-sync`, no login, and the group `azlin` that both are members of | |
| the folders | `/etc/azlin` (0755, root), `/etc/azlin/mailboxes` (0711, root), `/var/lib/azlin` (0755, root), `/var/lib/azlin/spool` (2770, `azlin-deliver:azlin`), `/var/lib/azlin/state` (0700, `azlin-deliver`), `/var/lib/azlin/sync` (0700, `azlin-sync`) | |
| the mailbox secrets | `/etc/azlin/mailboxes/<address>.secret` (the `Mailbox` step) | `azlin-deliver`, 0600 |
| the rule file | `/etc/azlin/rules.json` (the `SyncRule` step) | `azlin-deliver`, 0600 |
| where the mails go | `/etc/azlin/drop.json` (the `Drive` step): the storage, the space, the file request and its PUBLIC key | `azlin-deliver`, 0600 |
| the way to the storage | `/etc/azlin/drive.json` (the `Drive` step): its address and the space, no secret | `azlin-sync`, 0600 |
| the key of this server | `/etc/azlin/drive.credentials.json`: the key with which it signs in at the storage, SEALED with `systemd-creds` (never plain) | root, 0600 |
| the lines that open it | `/etc/systemd/system/azlin-sync.service.d/azlin-key.conf`: `LoadCredentialEncrypted=` for the sync unit | root, 0644 |

The step `Deliver` is one signed order to `azlin-root` (`drive-bring`), with the program as its file. The server compares the hash, asks the new program for its version with an account that owns nothing, makes the accounts and folders of this table, and writes the units. A newer `azdrive` that is there already stays. Given again, the order changes nothing. The text of each unit is `azlin_metrics::units::DELIVER` and `SYNC`; `azdrive deliver print-unit` and `azdrive sync print-unit` print the same.
`azlin-deliver.service` starts only when `/etc/azlin/drop.json` is there, `azlin-sync.service` only when `/etc/azlin/drive.json` is there. The `Drive` step writes both files together, and starts the units only when the server has its key for the storage, so a server without storage never starts either unit. Without storage the program and the units are installed and nothing runs.
Every flag below has a default that is the path in this table; tests pass their own.

The sandbox of the two units (the units say it; a test in `azlin-drive-cli` pins the words):

| | `azlin-deliver.service` | `azlin-sync.service` |
|---|---|---|
| user | `azlin-deliver`, group `azlin-deliver`, supplementary group `azlin` | `azlin-sync`, group `azlin-sync`, supplementary group `azlin` |
| network | `IPAddressDeny=any`, `IPAddressAllow=localhost`, `RestrictAddressFamilies=AF_INET AF_INET6` | `RestrictAddressFamilies=AF_INET AF_INET6` (the storage) |
| writes | `/var/lib/azlin/spool`, `/var/lib/azlin/state` | `/var/lib/azlin/spool`, `/var/lib/azlin/sync` |
| cannot see | `/etc/azlin/drive.json`, `/etc/azlin/drive.credentials.json`, `/var/lib/azlin/sync` (`InaccessiblePaths`) | `/etc/azlin/mailboxes`, `/etc/azlin/rules.json`, `/var/lib/azlin/state`, and the settings and data of Stalwart (`/etc/stalwart`, `/var/lib/stalwart`) |
| both | `NoNewPrivileges`, empty `CapabilityBoundingSet` and `AmbientCapabilities`, `SystemCallFilter=@system-service`, `MemoryDenyWriteExecute`, `ProtectSystem=strict`, `ProtectHome`, `PrivateTmp`, `PrivateDevices`, the `ProtectKernel*`, `ProtectControlGroups`, `ProtectClock`, `RestrictNamespaces`, `RestrictSUIDSGID`, `LockPersonality`, `UMask=0027`, `/etc/azlin` read-only | |

The CI job `server-tools` prints `systemd-analyze security` for both unit files (its summary shows the exposure level). The units are not started there.

## 2. Commands, output, exit codes

```text
azdrive deliver run | once      [--rules F] [--drop F] [--spool D] [--state D]     run forever / one pass
azdrive deliver check           [--rules F] [--drop F] [--online]                  look at the files (and, online, at Stalwart)
azdrive deliver status          [--state D] [--json]                               counts, as the Mail page shows them
azdrive deliver journal         [--state D] [--tail N] [--all]                     the log lines (default the last 50)
azdrive deliver backlog         [--rules F] [--mailbox ADDRESS]                    what is on the server now (JSON line)
azdrive deliver hold | release  [--state D] [--mailbox ADDRESS]                    "Stop deleting" and back
azdrive deliver restore --mailbox ADDRESS [--rules F] [--state D]                  messages from stdin back into the mailbox (section 7.1)
azdrive deliver key             [--state D]                                        the public key with which this server signs the mails
azdrive deliver print-unit

azdrive sync run | once         [--link F] [--spool D] [--state D]
azdrive sync check              [--link F] [--online] [--key F]   with --key the key of that file is tried and not the one in use
azdrive sync status             [--state D] [--json]
azdrive sync print-unit

azdrive monitor sample          [--state D] [--spool D] [--mail] [--unit NAME]...  one look at this server into the ring file (the timer runs it once a minute)
azdrive monitor dump            [--state D] [--since SECONDS] [--bytes N]          the points since a time, one JSON line each (azlin-root reads them for the app)
azdrive monitor check           [--state D]                                        STATE=ok, stale or none; exit 2 when the timer is not alive
azdrive monitor print-unit | print-timer

azdrive version
```

- Output is `KEY=value` lines on stdout. Diagnostics for an operator go to stderr as `azdrive deliver: <sentence>` or `azdrive sync: <sentence>`. The app never shows stderr: it maps `AZ-ERROR` codes to its own words.
- `azdrive version` prints the name and the version (first line, for example `azdrive 0.5.0`), then `SUITES=<the kind of key it seals to>`, `RULES=1`, `DROP_FILE=2` (the deliver side) and `LINK=2` (the sync side). The first line carries the version of the one file; the app compares it with the pinned one.
- `status --json` prints the status object of that side (`null` before the first pass). The app asks both sides.
- Exit: `0` done. `1` failed while running. `2` a file is refused (nothing changed). `64` usage. `75` try later (the storage or Stalwart did not answer; `once` only).
- `run` never exits because a file is missing or refused. The units start before `rules.json` exists, so waiting is the normal first minute: the status says `waiting` and the code, and the program looks again after the poll time (20 seconds).
- `once` prints `NOTICED SEALED VERIFIED DELETED SKIPPED` for `deliver` and `ACKED FAILED` for `sync`, and then `AZ-WAITING=<code>` or one `AZ-ERROR=<code>` per problem.
- `status` prints `STATE=none` before the first pass. The keys of a mailbox are `MBX.<mbx8>.<KEY>`.
- `sync check` prints `STORAGE=<name of the storage>` and `SPACE=<id>`, and with `--online` also `SIGNED_IN=yes` when the storage lets this server in.
- `check` ends with one of `AZ-STATE=unchanged` (files valid, and with `--online` everything answers), `AZ-STATE=needed` (the file is not there) or `AZ-STATE=drift` followed by one `AZ-DRIFT=<code>` line per problem. Exit `0` for `unchanged`, `2` otherwise.
- `check` prints `AZ-MISSING=<code>` for every file that is not there yet, then the verdict. A file that is there and wrong is `drift`, even when another file is missing.
- A word that is no command of its side (`azdrive deliver version`, `azdrive run`) is a usage error, exit 64.
- Codes (stable, the app owns the words). `<mbx>` is the first 8 hex digits of SHA-256 of the address: the journal and the codes never hold an address.

| About | Codes |
|---|---|
| files of the deliver side | `rules-missing`, `rules-too-big`, `rules-bad:<field>`, `delete-without-rule`, `drop-file-missing`, `drop-file-bad:<field>`, `drop-suite-unknown:<n>` |
| its keys | `sender-key-bad`, `sender-key-write` (the key that signs), `request-key-changed`, `request-key-file-unreadable`, `request-key-file-write` (section 3) |
| Stalwart | `jmap-down:<mbx>`, `jmap-denied:<mbx>`, `jmap-refused:<mbx>:<type>`, `jmap-protocol:<why>:<mbx>`, `password-missing:<mbx>`, `password-bad:<mbx>`, `download-failed:<mbx>`, `download-size:<mbx>`, `message-too-large` |
| what the servers have signed | `ack-unreadable`, `ack-bad`, `ack-mismatch`, `ack-too-few`, `map-not-signed`, `map-old`, `map-two-with-one-number`, `map-needs-update`, `map-file-unreadable`, `map-file-write` |
| files of the sync side | `link-missing`, `link-bad:<field>`, `key-missing`, `key-unreadable`, `key-bad` |
| the storage | `storage-down`, `storage-denied`, `storage-other`, `storage-full`, `storage-readonly`, `program-too-old`, `request-missing`, `request-full`, `request-over`, `other-sender`, `too-few-receipts`, `first-missing`, `upload-failed`, `object-taken`, `file-changed` |
| the disk | `spool-full`, `spool-unusable`, `spool-read`, `spool-write`, `disk-low`, `journal-write`, `journal-rotate`, `state-unusable`, `status-write` |

## 3. The two files of the drive: `/etc/azlin/drive.json` and `/etc/azlin/drop.json` (the `Drive` step writes both)

The drive is two files, so that each side reads only what it needs. The sync side cannot read the rules, and it cannot write `drop.json`: so it cannot say whose storage counts.

`drop.json` (read by `azdrive deliver`, owner `azlin-deliver`, 0600; it holds nothing secret):

```json
{ "version": 2,
  "storage": { "root": "<96 digits: the root key of the storage>", "cluster": "eu1" },
  "space": "<32 digits>", "request": "<32 digits>",
  "key": "<base64: the public key of the request>" }
```

`drive.json` (read by `azdrive sync`, owner `azlin-sync`, 0600; no secret either):

```json
{ "version": 2,
  "storage": "azlin://203.0.113.7:12611/<key of a server>?map=<name of the root key>",
  "cluster": "eu1",
  "space": "<32 digits>",
  "key": "/run/credentials/azlin-sync.service/drive-key" }
```

The file that `key` names (0600, sealed with `systemd-creds`; systemd opens it in memory for the user `azlin-sync`):

```json
{ "version": 2, "account": "<32 digits>", "member": "<32 digits>", "key": "<132 digits>" }
```

### 3.1 How a server gets them

1. `azdrive deliver key` prints the public key with which this server signs the mails. It makes the key when there is none (`sender.key` in the state folder), and the key stays the same from then on. The page of AzWorkspace shows it (the order `ShowSender`).
2. A computer of the team runs `azdrive cloud mail-server FILE`, or the same step of an app. It makes a file request in the space of the team that takes files of this one key, lets the server in as an app of the team, and gives the app one right: to put files into this request.
3. Back comes one line, `azlin-mail-copy-1:...` (`azlin_deliver::setup`). It is a secret, for the key with which the server signs in is part of it. A person brings it to AzWorkspace, which writes the files with the orders `SetDrive` and `GiveKey`.

So the public key of the request comes from a computer of the team, over the person. No server of the storage can put a key of its own in its place.

A second time for the same server gives it a new key for signing in and takes the old one out. The request stays: the mails that wait on the server are sealed for it already.

### 3.2 Rules

- **A request keeps its key for life.** The deliver side writes down which key a request had with the first mail (`request-keys.json`). When `drop.json` later names another key for the same request, somebody wants to read the mails: the program seals nothing, deletes nothing, and says `request-key-changed`. A new key comes with a new request.
- Somebody who breaks into the server reads the mails that come from then on. He can read nothing that is in the storage, and he can put files into this one request until an admin takes the app out.
- A new key for signing in is tried before it is in use: sealed into a new file, opened by systemd for the unit `azlin-key-try`, looked at with `check --online --key`. Only then it is moved into place and the units start with it. `/run/azlin-key.lock` (root) is held by whoever changes the key or stops the units.
- The storage lets the server in with a credential that is good for some hours. `azdrive sync` asks for the next one with its key and keeps it in memory. When the storage refuses the key, the program says `storage-denied`, and it reads the file again before the next try.
- A `version` that the build does not know is refused (`link-bad:version`, `drop-file-bad:version`, `rules-bad:version`). The program does not guess.
- A kind of key that the program does not know is `drop-suite-unknown:<n>`: `azdrive deliver` seals nothing and deletes nothing then.

## 4. `/etc/azlin/rules.json` (the `SyncRule` step writes it)

```json
{ "version": 1,
  "jmap": "http://127.0.0.1:8080",
  "poll_seconds": 20,
  "spool_max_bytes": 1073741824,
  "min_free_bytes": 536870912,
  "max_message_bytes": 52428800,
  "mailboxes": [
    { "address": "anna@example.org",
      "login": "anna@example.org",
      "password_file": "/etc/azlin/mailboxes/anna@example.org.secret",
      "delete_after_sync": true,
      "delay_seconds": 86400,
      "backlog": "undecided" } ] }
```

- `jmap` must be a loopback address (`127.0.0.0/8`, `::1`, `localhost`) over plain HTTP. Anything else is `rules-bad:jmap`.
- `delete_after_sync`: default `true` when the drive is linked (the app writes it). `delay_seconds`: 0 to 30 days; more is cut to 30 days and `status` says so. The delay counts from the moment when the storage has the mail (`verified`).
- `backlog`: `undecided` (old mail is neither copied nor deleted), `copy` (old mail is copied, kept on the server), `copy_delete` (copied, then deleted like new mail; needs `delete_after_sync: true`, else `delete-without-rule`). The app asks once and writes the answer. New mail follows `delete_after_sync` at once.
- Which mail: every folder except the drafts and the trash (JMAP roles `drafts`, `trash`, and what is inside them). `delete_after_sync` acts on mail that arrived in the Inbox or the Junk folder and is in no other folder at the moment of the deletion (`Email/set` with `ifInState`, so a move in between makes Stalwart refuse); the other folders keep theirs. A message that comes into sight later than it arrived (a draft that is sent, one taken out of the trash) is copied and stays. Moves and flag changes made after the copy are not in the copy.
- `backlog` as the app writes it is `copy` from the start: old mail is copied and stays. `copy_delete` is the user's choice.
- `password_file` holds one line. A trailing line break is not part of the password. The file is read before every connection.
- Caps (a value over its cap is cut with `status` saying so, never a crash): file 1 MiB, mailboxes 1000, `poll_seconds` 5 to 3600, `spool_max_bytes` 16 MiB to 1 TiB, `max_message_bytes` up to 64 MiB less 4096 bytes (the sealed file is capped at 64 MiB). A message over `max_message_bytes` stays on the server and is counted as `skipped`.

## 5. The hand-over: the spool

The deliver side writes, the sync side brings it to the storage, the deliver side deletes. A message is cut into pieces of at most 4 MiB, and each piece is a file of its own. Files in `/var/lib/azlin/spool/` (owner `azlin-deliver`, group `azlin`, mode 2770, so every file is of the group `azlin`: both users can read and remove each other's files and nobody else can see them), `<name>` is 32 lowercase hex digits (128 random bits, also the id of the piece in the request):

| File | Written by | Meaning |
|---|---|---|
| `<name>.azx` | deliver (temp file, fsync, rename; mode 0640) | one sealed piece, the format of `azlin-requests` |
| `<name>.ask` | deliver (the same) | the question `request_upload` to the storage: the request, the piece, its hash and its length, signed with the key of this server |
| `<name>.ack` | sync (mode 0640) | what the storage answered: its signed map, and the receipts of the servers that hold the piece |
| `<name>.err` | sync (mode 0640) | JSON `{"code","at","tries"}`: why it is not done (informational) |

- Both sides write in this folder, so each of them reads it as a folder that somebody else fills (`azlin_deliver::spool`, one code for both). A side opens the folder once per pass and reaches every file from there. A link is never followed: a link named `<name>.azx` is not uploaded, and a new note or ack takes the place of a link and leaves the file behind it as it was. A new file is written under a random name (`.tmp-` and 16 digits) that must not exist yet, flushed, and renamed.
- The sync side never deletes a `.azx`. The deliver side reads an `.ack` and lets the client of the storage check it: the map is signed by the root key of `drop.json`, it is not older than the newest one that this program has seen (`map.json` in the state folder), and enough different servers of that map have signed for this piece with the hash that stands in the journal. Then `stored` goes into the journal, with the last piece `verified`, and only then the files are removed.
- An ack that proves less is not believed: it is removed, the sync side asks again, and the code says why (`ack-too-few`, `ack-mismatch`, `map-old`, ...).
- The journal holds the hash of each sealed piece from before its file is written (`p` of the `sealing` line). A `.azx` with another hash is not the piece: `file-changed` is reported and the message is sealed again under new names.
- The storage takes a later piece only when the first one is there, so the sync side brings the first pieces first. A half message is in no folder: a device files a message when it has all pieces.
- `object-taken` in a note: the storage has another piece of that name, or a device has taken the piece out before the sync side had a paper for it (the answer got lost). There is no paper for it any more, and the word of the storage alone deletes nothing. The deliver side seals the message again under new names, at most three times in one run (then `object-taken:<mbx>`).
- A message is deleted from Stalwart only if: the journal shows `verified`, the delay since then has passed, the rule says so (the backlog rule for old mail), no `hold` flag is set, and `drop.json` still names a request, a storage and a kind of key that count here. A message that is not verified is never deleted.
- Without `delete_after_sync` a verified message stays on the server and counts as `kept`. When the user turns the rule on later, the messages that are already verified are deleted after their delay.
- A sealed file that the journal knows and the spool lost (someone removed it) is sealed again under a new name when the program starts. An ack that no journal line knows is counted (`foreign_acks`) and removed after 7 days.
- The same message sealed twice (a lost journal) gets two names; the device files both under the same name (`<received>-<hash>.eml`), so there is no duplicate in the mail folder.
- Limits: the spool is capped by `spool_max_bytes` and by `min_free_bytes` of free disk. At the cap the deliver side stops reading and the mail stays in Stalwart (`spool-full` / `disk-low` in `status`). Both sides sweep temp files older than one day.

## 6. State files (read by the app over SSH, with sudo)

- `/var/lib/azlin/state/journal.jsonl` (the deliver side, 0600): one line per step of a message (and, for a mailbox, `account`, `baseline`, `cursor`, `bpos`, `bdone`): `{"t":unix,"m":"<mbx8>","e":"<jmap id>","h":"<hash8>","s":"seen|sealing|sealed|stored|verified|deleted|kept|skipped|failed","p":[{"o":"<name>","v":"<hash>"}]}`, with the pieces `p` on `sealing`. No subject, no address. Rotates at 32 MiB (the old file is kept as `journal-<unix>.jsonl`, the new one starts with the open items).
- `drive` holds 16 digits that stand for the storage and the space of the copies (`storage` and `space` of `drop.json`). When it changes, no message is in the new storage: the journal forgets them all, what was sealed for the storage before is taken out of the spool, and everything on the server is old mail (copied, kept). Another request of the same space changes nothing.
- A line about a message repeats its marks `b` (old mail) and `k` (stays), so that a line lost with the power does not make old mail into mail that may be deleted. A line that was cut is ended before the next one is written.
- `account` holds the JMAP account id of the mailbox. When it changes, the mailbox was deleted and made again, and everything the journal knew of it is forgotten: Stalwart gives the messages of the new one the same ids and states as the old one had, so an old `verified` would stand for a new message and delete it before it was copied.
- `/var/lib/azlin/state/deliver-status.json` and `/var/lib/azlin/sync/sync-status.json`, each rewritten every pass by its own side: counts per mailbox (deliver: `seen sealed verified deleted kept skipped failed`: `verified` waits for its delay, `kept` is verified and stays), `spool_files`, `spool_bytes`, `oldest_unverified_age`, `next_delete_at`, `held`, `jmap` (`ok|denied|down`), `drop_suite`, `drop_key_id`; sync: `space`, `pending_files`, `pending_bytes`, `oldest_pending_age`, `acked`, `failed_files`, `unreachable_since` (the storage); both: `last_error` (a code). `azdrive deliver status --json` and `azdrive sync status --json` print them. The Health line "storage not reachable for N hours" is `now - unreachable_since`.
- `sender.key` (the key that signs the mails), `map.json` (number and hash of the newest map of the storage) and `request-keys.json` (which key a request had first) are the memory of the deliver side about the storage. When one of the last two cannot be read, the program deletes nothing until somebody has looked at it.
- `hold` (all mailboxes) or `hold.<mbx8>` in the state folder of the deliver side: while the file exists nothing is deleted. `azdrive deliver hold` and `release` make and remove it.

## 7. The device side: the mails come into the folders

The program on the server never opens a sealed mail. A device of the team does (AzMail, the Bridge), with `azmail_core::mail_in` and `mail_in_space`.

- The secret key of the request is made from the key of the space, so every device that reads the space has it, and nobody stores it.
- The storage is not believed about what lies in the request. The signed list of the space names the one key that may sign files for it, and a piece counts only with that signature. A storage that was taken over can hide a mail. It cannot put one into the inbox.
- A device opens all pieces of a message, writes it as `mail/<Inbox|Spam|...>/<received>-<hash>.eml` into the encrypted drive, writes the flags `$seen`, `$flagged` and `$answered` as the state markers `mail/.state/<id>/<flag>`, and deletes the pieces with one signed order. Filing twice gives the same name, so a stop in between loses and duplicates nothing.
- What does not open, or lacks a piece, stays in the request, and the program says why (`Stays`). `FalseKey` is an alarm: the mail server signed this mail and sealed it to a key that is not the one of the request. Somebody has changed `drop.json` on the server and may read the new mails.

### 7.1 A mailbox back on the server

- The plain text of a sealed mail names the mailbox (`mailbox`) and, for a folder other than the two, the folder (`place`: `Sent`, `Archive`, `Kunden/2026`; a `/` in a name is `%2F`, a leading dot `%2E`). The device files the message in that folder and writes the marker `mail/.state/<id>/box/<address, percent-encoded>`. A device of an earlier version files by `folder` and ignores the rest.
- `azmail_core::mail_restore` finds the messages of an address by the marker and writes them as frames: `{"len":N,"meta":{...}}`, a line feed, N bytes. `azworkspace_core::mail_back` sends them over SSH.
- `azdrive deliver restore` reads the frames, looks for each message by its second and its bytes, imports the ones that are not there (JMAP upload and `Email/import`, folders are made), and writes `kept` for each into the journal: the copy program neither copies it again nor deletes it. It holds the lock of the state folder, so the unit is stopped for it (`busy`, exit 75, otherwise). It prints `RESTORED`, `PRESENT`, `FAILED`.
- Only the mail server signs for the request. Whoever has its two keys (the root of the server) can add a message to the drive for any mailbox and any folder of the mail but the drafts and the trash, and "Bring mail back" puts it on the server like the others. He cannot read, change or take away one that is there. `mailbox` and `place` are what the server says, no proof.
- The size: Stalwart takes in by SMTP what it would refuse as an upload (`maxSizeUpload` of the JMAP session, 50,000,000 bytes). A message over it is copied and never deleted from the server, because it could not be put back.
- The journal keeps the JMAP account id of each mailbox (`account`). When it changes, the mailbox was deleted and made again: everything the journal knew of it is forgotten, because the ids of the new one may be the same.

## 8. What the loopback tests and the end-to-end prove

`azlin-drop`, `azlin-deliver` and `azlin-drive-cli` (the three crates of the program) have unit tests and a loopback test (a JMAP stand-in on a TCP port, a storage of signed maps and receipts in memory, the real HTTP client, the real engine). The real server run (steps 3 to 16 twice, hashes equal) is WS-20.

## 9. Where the program comes from

`build-server-binaries.sh <commit> <out-dir>` builds `azdrive` as a static musl program, once for `x86_64-unknown-linux-musl` and once for `aarch64-unknown-linux-musl`, and writes `built.txt`: the commit, the version, the compilers, and the SHA-256 and size of each file. The files have no debug information and no symbols. There are two files, one per CPU; `azlin-deliver` is no file of its own any more. Two hosts that build the same commit make the same bytes: the compiler of the C code, the headers of musl and the linker are pinned, and no path of the host is in the files.

`server_binaries.py` writes `server-binaries.json` from that folder. `binaries` in it is a list in the shape of `ServerBinary` in `azlin-workspace-core`: `name` (always `azdrive`), `version`, `target`, `url`, `sha256`, `size`, and for the local path mode `local_path`. AzWorkspace takes a list with a program of another name for a bad one. Neither script publishes anything.

### 9.1 The published files

A new version is published in these steps:

1. Raise the version of the crate `azlin-drive-cli`. A file on a release is never replaced: the apps that pinned its hash would refuse the new one.
2. Run `build-server-binaries.sh` for one commit of master on two hosts, and `check-server-binaries.sh` and `check-monitor.sh` on one of them.
3. `server_binaries.py publish <out-dir> <built.txt of the other host>` compares the two and writes the list. It writes none when the two differ.
4. Upload the two files and the list to the PRERELEASE `server-tools-<version>` of `fschutt/azul` with `scripts/ci/release_upload.py`. The release is its own: it is not an Azul release, it is not the latest release, and it changes no Azul version.
5. Commit the list as `libs/deliver/server-binaries.json`. AzWorkspace and the page `/apps/drive/server` have it built in, so both are built after that commit.

There is no signature: the app pins the SHA-256 of each file and refuses a file that differs. The `url` of an entry is `https://github.com/fschutt/azul/releases/download/server-tools-<version>/azdrive-<target>`.

The workflow `.github/workflows/server-tools.yml` tries the program on a machine with systemd: the two unit files as `systemd-analyze verify` and `systemd-analyze security` read them, and the timer of `azdrive monitor` with the steps of `azlin-root` for the order `SetTimer`. The unit runs once under the user `azlin-monitor`, the history it wrote is read back as that user, and the timer must make a second look by itself.

A server that has a newer `azdrive` than the list of an AzWorkspace keeps it: the answer to the order is `newer` with its version, and AzWorkspace says that it has to be updated first. An older one is replaced, and the side that runs is started again with the new program. An `azdrive` whose `version` says `DROP_FILE=1` or `LINK=1` cannot read the files of section 3 and refuses them with `:version`; the step `Deliver` has to be run again first.

### 9.2 The local path mode (no publication)

For a test on a local VM, the file need not be published. An entry with `local_path` and no `url` is a file on the machine of the app; a relative path is read from the folder of the list. `server_binaries.py local <out-dir>` writes such a list. The app compares the size and the SHA-256 with the entry, as it does with a download, and sends the file with the same order. A file that differs is refused (`azworkspace-deliver-binary-bad`, field `local_path`), and nothing is sent. When an entry has both, the local path wins.

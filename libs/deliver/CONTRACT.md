# azdrive: the contract

One plain Rust program (no libazul, static musl on Linux) runs on the user's own mail server next to Stalwart. It is ONE file, `/usr/local/bin/azdrive`, with two sides that run as two systemd units under two users:

- `azdrive deliver` (the unit `azlin-deliver.service`, the user `azlin-deliver`) reads new mail from Stalwart over JMAP and seals each message. It sees the plain mail and holds the Stalwart passwords. It holds no storage credential and cannot reach the network (`IPAddressDeny=any`, `IPAddressAllow=localhost`), although the TLS code of the other side is linked into the file.
- `azdrive sync` (the unit `azlin-sync.service`, the user `azlin-sync`) uploads the sealed files to the team drive and reads them back. It holds the storage credentials and sees only sealed bytes. It cannot read the Stalwart passwords, the rule file or the journal.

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
| the drop key file | `/etc/azlin/drop.json` (the `Drive` step): the drive's PUBLIC drop key | `azlin-deliver`, 0600 |
| the drive link | `/etc/azlin/drive.json` (the `Drive` step): endpoint and bucket, no secret | `azlin-sync`, 0600 |
| the upload key | `/etc/azlin/drive.credentials.json`: the key, SEALED with `systemd-creds` (never plain) | root, 0600 |
| the lines that open it | `/etc/systemd/system/azlin-sync.service.d/azlin-key.conf`: `LoadCredentialEncrypted=` for the sync unit | root, 0644 |

The step `Deliver` is one signed order to `azlin-root` (`drive-bring`), with the program as its file. The server compares the hash, asks the new program for its version with an account that owns nothing, makes the accounts and folders of this table, and writes the units. A newer `azdrive` that is there already stays. Given again, the order changes nothing. The text of each unit is `azlin_metrics::units::DELIVER` and `SYNC`; `azdrive deliver print-unit` and `azdrive sync print-unit` print the same.
`azlin-deliver.service` starts only when `/etc/azlin/drop.json` is there, `azlin-sync.service` only when `/etc/azlin/drive.json` is there. The `Drive` step writes both files together, and starts the units only when the server has its upload key, so a server without storage never starts either unit. Without storage the program and the units are installed and nothing runs.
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
- `azdrive version` prints the name and the version (first line, for example `azdrive 0.5.0`), then `SUITES=5`, `RULES=1`, `DROP_FILE=1` (the deliver side) and `LINK=1` (the sync side). The first line carries the version of the one file; the app compares it with the pinned one.
- `status --json` prints the status object of that side (`null` before the first pass). The app asks both sides.
- Exit: `0` done. `1` failed while running. `2` a file is refused (nothing changed). `64` usage. `75` try later (the storage or Stalwart did not answer; `once` only).
- `run` never exits because a file is missing or refused. The units start before `rules.json` exists, so waiting is the normal first minute: the status says `waiting` and the code, and the program looks again after the poll time (20 seconds).
- `once` prints `NOTICED SEALED VERIFIED DELETED SKIPPED` for `deliver` and `UPLOADED ACKED FAILED` for `sync`, and then `AZ-WAITING=<code>` or one `AZ-ERROR=<code>` per problem.
- `status` prints `STATE=none` before the first pass. The keys of a mailbox are `MBX.<mbx8>.<KEY>`.
- `sync check --online` prints `KEY_REACH=drop` or `KEY_REACH=wide` (section 3). The app keeps no wide key.
- `check` ends with one of `AZ-STATE=unchanged` (files valid, and with `--online` everything answers), `AZ-STATE=needed` (the file is not there) or `AZ-STATE=drift` followed by one `AZ-DRIFT=<code>` line per problem. Exit `0` for `unchanged`, `2` otherwise.
- `check` prints `AZ-MISSING=<code>` for every file that is not there yet, then the verdict. A file that is there and wrong is `drift`, even when another file is missing.
- A word that is no command of its side (`azdrive deliver version`, `azdrive run`) is a usage error, exit 64.
- Codes (stable, the app owns the words). Files of the deliver side: `rules-missing`, `rules-too-big`, `rules-bad:<field>`, `drop-file-missing`, `drop-file-bad:<field>`, `drop-suite-unknown:<n>`, `drop-key-bad`, `delete-without-rule`. Files of the sync side: `link-missing`, `link-bad:<field>`, `credentials-missing`, `credentials-expired`. Stalwart: `jmap-down:<mbx>`, `jmap-denied:<mbx>`, `jmap-refused:<mbx>:<type>`, `jmap-protocol:<why>:<mbx>`, `password-missing:<mbx>`, `password-bad:<mbx>`. Storage: `storage-down`, `storage-denied`, `storage-full`, `storage-readonly`, `clock-skew`. Files of the spool: `readback-mismatch`, `readback-size`, `readback-denied`, `etag-unproven`, `object-taken`, `file-too-large`, `file-empty`, `spool-read`, `spool-write`, `ack-bad:<name>`, `ack-mismatch:<name>`, `ack-without-file:<name>`, `file-changed:<name>`. Limits: `spool-full`, `disk-low`, `message-too-large`, `download-failed:<mbx>`, `download-size:<mbx>`. `<mbx>` is the first 8 hex digits of SHA-256 of the address (the journal and the codes never hold an address).

## 3. The two files of the drive: `/etc/azlin/drive.json` and `/etc/azlin/drop.json` (the `Drive` step writes both)

The drive is two files, so that each side reads only what it needs. The storage credentials are in the file of the sync side; the deliver side reads only the public drop key.

`drive.json` (read by `azdrive sync`, owner `azlin-sync`, 0600):

```json
{ "version": 1,
  "drive": "d_1234",
  "endpoint": "https://storage.azlin.io", "region": "auto", "bucket": "d-1234", "path_style": true,
  "credentials": { "access_key_id": "...", "secret_access_key": "...", "session_token": null },
  "credentials_file": null,
  "credentials_expire": 1765324800 }
```

`drop.json` (read by `azdrive deliver`, owner `azlin-deliver`, 0600; it holds nothing secret):

```json
{ "version": 1,
  "drive": "d_1234",
  "store": "https://storage.azlin.io/d-1234",
  "drop": { "suite": 5, "key_id": "<32 hex>", "public": "<base64 of the 1600-byte public bundle>" } }
```

- `drop` is the drive's PUBLIC drop key (the audit's header, suite 5 today). The server never holds the secret half and never holds the team key. `key_id` is the first 16 bytes of SHA-384 over the suite id (2 bytes, big endian) and the bundle. A file with another `key_id` is refused (`drop-file-bad:drop.key_id`).
- The app writes `credentials: null` and `credentials_file: "/run/credentials/azlin-sync.service/drive-key"`: systemd opens the sealed key there for the unit, in memory, for the user `azlin-sync`. A new key is a new sealed file and a restart of the unit.
- The key needs one right: PutObject (and AbortMultipartUpload) under `.azlin/drop/`. The program never writes over an object (`If-None-Match: *`). When the key cannot read, an ack is written only if the ETag of each answer is the MD5 of what was sent. A bucket that answers another ETag (S3 with SSE-KMS) proves nothing: `check --online` says `etag-unproven`, and a file that went up all the same stays `readback-denied`. `object-taken` in a note: there is another object of that name, and the deliver side seals the message again under a new one, at most three times in one run (then `object-taken:<mbx>`).
- `check --online` prints `KEY_REACH=drop` only when the storage refused everything else it asked: to look at `.azlin/keys/_drop-hybrid.key` and at a mail, to list the drive, `mail/` and `.azlin/`, to begin an upload under `mail/` and `.azlin/keys/`, to delete a name no object has. One answer that is no refusal makes it `wide`. It leaves nothing in the bucket. It cannot see: other buckets of the account, a right to read that names a folder and no list right, and whether a plain PUT writes over an object (the condition is the program's own; on Amazon S3 the policy of the app makes it a rule of the key).
- A new key is tried before it is in use: sealed into `drive.credentials.json.new`, opened by systemd for the unit `azlin-key-try`, looked at with `check --online --key`. Only then it is moved into place and the units start with it. `/run/azlin-key.lock` (root) is held by whoever changes the key or stops the units.
- The credential is the drive's own. `credentials` may be `null` when `credentials_file` is set. The file has the shape of `credentials` and may carry its own `expire`. It is read again before every pass, so whoever refreshes the 12 hour credentials rewrites one file (owner `azlin-sync`). `expire` of the file, else `credentials_expire`, makes `status` and `check` say `credentials-expired` before the storage does. `azdrive sync` then waits and goes on when the file is new.
- `endpoint` is `https://...`, or `http://` on this computer (tests). Anything else is `link-bad:endpoint`: a signed request never goes over plain text.
- A `version` above what the build reads is refused (`link-bad:version`, `drop-file-bad:version`, `rules-bad:version`). The program does not guess.
- Unknown keys are kept by the app and ignored by the program. A suite the program does not know is `drop-suite-unknown:<n>`: `azdrive deliver` seals nothing and deletes nothing (fail closed).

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
- `delete_after_sync`: default `true` when the drive is linked (the app writes it). `delay_seconds`: 0 to 30 days; more is cut to 30 days and `status` says so. The delay counts from the read-back.
- `backlog`: `undecided` (old mail is neither copied nor deleted), `copy` (old mail is copied, kept on the server), `copy_delete` (copied, then deleted like new mail; needs `delete_after_sync: true`, else `delete-without-rule`). The app asks once and writes the answer. New mail follows `delete_after_sync` at once.
- Which mail: every folder except the drafts and the trash (JMAP roles `drafts`, `trash`, and what is inside them). `delete_after_sync` acts on mail that arrived in the Inbox or the Junk folder and is in no other folder at the moment of the deletion (`Email/set` with `ifInState`, so a move in between makes Stalwart refuse); the other folders keep theirs. A message that comes into sight later than it arrived (a draft that is sent, one taken out of the trash) is copied and stays. Moves and flag changes made after the copy are not in the copy.
- `backlog` as the app writes it is `copy` from the start: old mail is copied and stays. `copy_delete` is the user's choice.
- `password_file` holds one line. A trailing line break is not part of the password. The file is read before every connection.
- Caps (a value over its cap is cut with `status` saying so, never a crash): file 1 MiB, mailboxes 1000, `poll_seconds` 5 to 3600, `spool_max_bytes` 16 MiB to 1 TiB, `max_message_bytes` up to 64 MiB less 4096 bytes (the sealed file is capped at 64 MiB). A message over `max_message_bytes` stays on the server and is counted as `skipped`.

## 5. The hand-over: the spool

The deliver side writes, the sync side uploads, the deliver side deletes. Files in `/var/lib/azlin/spool/` (owner `azlin-deliver`, group `azlin`, mode 2770, so every file is of the group `azlin`: both users can read and remove each other's files and nobody else can see them), `<name>` is 32 lowercase hex digits (128 random bits, also the object name):

| File | Written by | Meaning |
|---|---|---|
| `<name>.azx` | deliver (temp file, fsync, rename; mode 0640) | one sealed message, the format of `azlin-drop` |
| `<name>.ack` | sync (mode 0640) | JSON `{"object","size","sha256","at"}`: uploaded to `.azlin/drop/<name>` and READ BACK, the hash of what was read equals the hash of the file |
| `<name>.err` | sync (mode 0640) | JSON `{"code","at","tries"}`: why it is not done (informational) |

- Both sides write in this folder, so each of them reads it as a folder that somebody else fills (`azlin_deliver::spool`, one code for both). A side opens the folder once per pass and reaches every file from there. A link is never followed: a link named `<name>.azx` is not uploaded, and a new note or ack takes the place of a link and leaves the file behind it as it was. A new file is written under a random name (`.tmp-` and 16 digits) that must not exist yet, flushed, and renamed.
- The sync side never deletes a `.azx`. The deliver side reads an `.ack`, hashes its own `.azx` again, compares size and sha256, writes `verified` to the journal and only then removes both files.
- An ack whose hash or size differs from the program's own hash of its file is not believed: the ack is removed, the sync side uploads and checks again, and `ack-mismatch` is reported.
- The journal holds the SHA-256 of each sealed file from before the file is written (`v` of the `sealing` line). A `.azx` with another hash is not the message, whatever the ack says: `file-changed` is reported and the message is sealed again under a new name.
- A message is deleted from Stalwart only if: the journal shows `verified`, the delay since then has passed, the rule says so (the backlog rule for old mail), no `hold` flag is set, and `drive.json` still names a suite this version knows. A message that is not verified is never deleted.
- Without `delete_after_sync` a verified message stays on the server and counts as `kept`. When the user turns the rule on later, the messages that are already verified are deleted after their delay.
- A sealed file that the journal knows and the spool lost (someone removed it) is sealed again under a new name when the program starts. An ack that no journal line knows is counted (`foreign_acks`) and removed after 7 days.
- The same message sealed twice (a lost journal) gets two names; the device files both under the same name (`<received>-<hash>.eml`), so there is no duplicate in the mail folder.
- Limits: the spool is capped by `spool_max_bytes` and by `min_free_bytes` of free disk. At the cap the deliver side stops reading and the mail stays in Stalwart (`spool-full` / `disk-low` in `status`). The sync side skips a file over 64 MiB (`.err`) and sweeps temp files older than one day.

## 6. State files (read by the app over SSH, with sudo)

- `/var/lib/azlin/state/journal.jsonl` (the deliver side, 0600): one line per step of a message (and, for a mailbox, `account`, `baseline`, `cursor`, `bpos`, `bdone`): `{"t":unix,"m":"<mbx8>","e":"<jmap id>","h":"<hash8>","s":"seen|sealing|sealed|verified|deleted|skipped|failed","o":"<name>","v":"<sha256 of the sealed file, on sealing>"}`. No subject, no address. Rotates at 32 MiB (the old file is kept as `journal-<unix>.jsonl`, the new one starts with the open items).
- `drive` holds 16 digits that stand for the storage of the copies (`drive` and `store` of `drop.json`). When it changes, no message is in the new storage: the journal forgets them all, what was sealed for the storage before is taken out of the spool, and everything on the server is old mail (copied, kept). Another key of the same drive changes nothing.
- A line about a message repeats its marks `b` (old mail) and `k` (stays), so that a line lost with the power does not make old mail into mail that may be deleted. A line that was cut is ended before the next one is written.
- `account` holds the JMAP account id of the mailbox. When it changes, the mailbox was deleted and made again, and everything the journal knew of it is forgotten: Stalwart gives the messages of the new one the same ids and states as the old one had, so an old `verified` would stand for a new message and delete it before it was copied.
- `/var/lib/azlin/state/deliver-status.json` and `/var/lib/azlin/sync/sync-status.json`, each rewritten every pass by its own side: counts per mailbox (deliver: `seen sealed verified deleted kept skipped failed`: `verified` waits for its delay, `kept` is verified and stays), `spool_files`, `spool_bytes`, `oldest_unverified_age`, `next_delete_at`, `held`, `jmap` (`ok|denied|down`), `drop_suite`, `drop_key_id`; sync: `unreachable_since` (storage), `credentials_expire`; both: `last_error` (a code). `azdrive deliver status --json` and `azdrive sync status --json` print them. The Health line "storage not reachable for N hours" is `now - unreachable_since`.
- `hold` (all mailboxes) or `hold.<mbx8>` in the state folder of the deliver side: while the file exists nothing is deleted. `azdrive deliver hold` and `release` make and remove it.

## 7. The device side: opening the drops

The program on the server never opens a drop. A device of the drive does (AzMail, the bridge), with code in `azlin-storage` (`crypto::hybrid_drop`) and `azlin-mail-core` (`mail_drive::file_drops`).

- The key pair is made by `Account::enable_server_mail_drop` (azlin-cloud-kit). It returns the `drop` record for `drive.json`. The secret half stays in the bucket as `.azlin/keys/_drop-hybrid.key`, sealed under a key derived from the drive key. `Account::server_mail_drop_record` reads the record again.
- A drive-key change ("I was hacked: new keys") makes a NEW pair. The old pair is kept, sealed under the new drive key, as `_drop-hybrid-previous.key` (up to 8 pairs). The `Drive` step must write the new `drop` record into `drive.json` after such a change. Until it does, new mail is sealed to the old public half, and the device still opens it through the previous keys.
- A key file sealed under another drive key than the device holds is never written over (`KeyRefused`). The mail waits in the bucket and nothing is deleted.
- `file_drops` opens every `AZX` drop in `.azlin/drop/`, files the message as `mail/<Inbox|Spam>/<received>-<hash>.eml`, writes the flags `$seen`, `$flagged` and `$answered` as the state markers `mail/.state/<id>/<flag>`, and deletes the drop. Filing twice gives the same name, so a stop in between loses and duplicates nothing.
- A drop that does not open stays in the bucket. `wrong-key` is a drop for an older pair, `auth` is a drop that was changed or moved to another name, `truncated` is too short to be one. Drops of the Cloudflare Worker (`AZD1`) are not touched by this opener, and the Worker's opener does not touch these.
- The context of a drop is `drop:<name>`. A drop copied to another name does not open.

### 7.1 A mailbox back on the server

- The plain text of a drop names the mailbox (`mailbox`) and, for a folder other than the two, the folder (`place`: `Sent`, `Archive`, `Kunden/2026`; a `/` in a name is `%2F`, a leading dot `%2E`). The device files the message in that folder and writes the marker `mail/.state/<id>/box/<address, percent-encoded>`. A device of an earlier version files by `folder` and ignores the rest.
- `azmail_core::mail_restore` finds the messages of an address by the marker and writes them as frames: `{"len":N,"meta":{...}}`, a line feed, N bytes. `azworkspace_core::mail_back` sends them over SSH.
- `azdrive deliver restore` reads the frames, looks for each message by its second and its bytes, imports the ones that are not there (JMAP upload and `Email/import`, folders are made), and writes `kept` for each into the journal: the copy program neither copies it again nor deletes it. It holds the lock of the state folder, so the unit is stopped for it (`busy`, exit 75, otherwise). It prints `RESTORED`, `PRESENT`, `FAILED`.
- A drop is sealed to a public key and signed by nobody. Whoever has the upload key can add a message to the drive for any mailbox and any folder of the mail but the drafts and the trash, and "Bring mail back" puts it on the server like the others. He cannot read, change or take away one that is there. `mailbox` and `place` are what the sender says, no proof.
- The size: Stalwart takes in by SMTP what it would refuse as an upload (`maxSizeUpload` of the JMAP session, 50,000,000 bytes). A message over it is copied and never deleted from the server, because it could not be put back.
- The journal keeps the JMAP account id of each mailbox (`account`). When it changes, the mailbox was deleted and made again: everything the journal knew of it is forgotten, because the ids of the new one may be the same.

## 8. What the loopback tests and the end-to-end prove

`azlin-drop`, `azlin-deliver` and `azlin-drive-cli` (the three crates of the program) have unit tests and a loopback test (a JMAP stand-in on a TCP port, an S3 stand-in on a TCP port, the real HTTP clients, the real engine). The real server run (steps 3 to 16 twice, hashes equal) is WS-20.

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

A server that has a newer `azdrive` than the list of an AzWorkspace keeps it: the step ends with `AZ-ERROR=program-newer:<version>`, and AzWorkspace says that it has to be updated first. An older one is replaced, and the side that runs is started again with the new program. An `azdrive` before 0.5.0 does not say how far an upload key reaches (`KEY_REACH`); AzWorkspace does not leave a key on such a server and asks for the steps to be run again.

### 9.2 The local path mode (no publication)

For a test on a local VM, the file need not be published. An entry with `local_path` and no `url` is installed like this:

1. `local_path` is a file on the machine of the app. A relative path is read from the folder of the list. `server_binaries.py local <out-dir>` writes such a list, with the file name as `local_path`.
2. The app reads the file and compares its size and its sha256 with the entry. A file that differs is refused (`azworkspace-deliver-binary-bad`, field `local_path`), and nothing is sent.
3. The app copies the file with `scp` to a new folder on the server (`/tmp/azlin-stage.<random>`, mode 0700, owned by the login user).
4. The `Deliver` script gets `file:<that path on the server>` where it gets the https address otherwise. Its `fetch_program` copies that file instead of calling curl, and then compares the sha256 again with the pinned one before it installs. A file that differs ends the script with `AZ-ERROR=checksum:<name>` (exit 21), as for a download.
5. The folder is removed at the end of the step, also when the step fails.

When an entry has both `local_path` and `url`, the local path wins. The check mode of the step needs no file: it compares the installed binary with the pinned sha256, as before.

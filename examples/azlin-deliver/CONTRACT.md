# azlin-deliver and azdrive: the contract

Two plain Rust programs (no libazul, static musl on Linux) that run next to Stalwart on the user's server.
`azlin-deliver` reads new mail from Stalwart over JMAP and seals each message. `azdrive` uploads the sealed files to the team drive and reads them back.
Crates: `examples/azlin-drop` (the sealed file), `examples/azlin-deliver` (lib + bin `azlin-deliver`), `examples/azdrive-cli` (lib + bin `azdrive`).
Written 2026-12-09. Everything here is agreed with the backend lane before code (`Deliver`, `Drive`, `SyncRule` steps of brief section 9.8).

## 1. What the install step puts on the server

| What | Where | Owner and mode |
|---|---|---|
| the two programs | `/usr/local/bin/azlin-deliver`, `/usr/local/bin/azdrive` | root, 0755 |
| two units, installed, not started | `/etc/systemd/system/azlin-deliver.service`, `azdrive.service` | root, 0644 |
| the user | system user and group `azlin`, no login | |
| the folders | `/etc/azlin` (0700), `/var/lib/azlin/spool` (0700), `/var/lib/azlin/state` (0700) | `azlin` |
| the mailbox secrets | `/etc/azlin/mailboxes/<address>.secret` (the `Mailbox` step) | `azlin`, 0600 |
| the drive link | `/etc/azlin/drive.json` (the `Drive` step) | `azlin`, 0600 |
| the rule file | `/etc/azlin/rules.json` (the `SyncRule` step) | `azlin`, 0600 |

The text of each unit is `azlin-deliver print-unit` and `azdrive print-unit` (and `azlin_deliver::units::DELIVER`, `azdrive_cli::units::AZDRIVE` in Rust). The `Deliver` check compares the file with that text.
Both units carry `ConditionPathExists=/etc/azlin/drive.json`, so a server without storage never starts them. Without storage the two programs are installed and nothing runs.
Every flag below has a default that is the path in this table; tests pass their own.

## 2. Commands, output, exit codes

```text
azlin-deliver run | once      [--rules F] [--link F] [--spool D] [--state D]     run forever / one pass
azlin-deliver check           [--rules F] [--link F] [--online]                   look at the files (and, online, at Stalwart)
azlin-deliver status          [--state D] [--json]                                 counts, as the Mail page shows them
azlin-deliver journal         [--state D] [--tail N] [--all]                       the log lines (default the last 50)
azlin-deliver backlog         [--rules F] [--mailbox ADDRESS]                      what is on the server now (JSON line)
azlin-deliver hold | release  [--state D] [--mailbox ADDRESS]                      "Stop deleting" and back
azlin-deliver print-unit | version

azdrive run | once            [--link F] [--spool D] [--state D]
azdrive check                 [--link F] [--online]
azdrive status                [--state D] [--json]
azdrive print-unit | version
```

- Output is `KEY=value` lines on stdout. Diagnostics for an operator go to stderr as `azdrive: <sentence>`. The app never shows stderr: it maps `AZ-ERROR` codes to its own words.
- `version` prints `azlin-deliver 0.1.0` (first line) and `SUITES=5` `RULES=1`. `azdrive version` prints `azdrive 0.1.0` and `LINK=1`.
- Exit: `0` done. `1` failed while running. `2` a file is refused (nothing changed). `64` usage. `75` try later (the storage or Stalwart did not answer; `once` only).
- `run` never exits because a file is missing or refused. The units start before `rules.json` exists, so waiting is the normal first minute: the status says `waiting` and the code, and the program looks again after the poll time (20 seconds).
- `once` prints `NOTICED SEALED VERIFIED DELETED SKIPPED` (`azdrive`: `UPLOADED ACKED FAILED`) and then `AZ-WAITING=<code>` or one `AZ-ERROR=<code>` per problem.
- `status` prints `STATE=none` before the first pass. The keys of a mailbox are `MBX.<mbx8>.<KEY>`.
- `check` ends with one of `AZ-STATE=unchanged` (files valid, and with `--online` everything answers), `AZ-STATE=needed` (the file is not there) or `AZ-STATE=drift` followed by one `AZ-DRIFT=<code>` line per problem. Exit `0` for `unchanged`, `2` otherwise.
- `check` prints `AZ-MISSING=<code>` for every file that is not there yet, then the verdict. A file that is there and wrong is `drift`, even when another file is missing.
- Codes (stable, the app owns the words). Files: `rules-missing`, `rules-too-big`, `rules-bad:<field>`, `link-missing`, `link-bad:<field>`, `drop-suite-unknown:<n>`, `drop-key-bad`, `delete-without-rule`, `credentials-missing`, `credentials-expired`. Stalwart: `jmap-down:<mbx>`, `jmap-denied:<mbx>`, `jmap-refused:<mbx>:<type>`, `jmap-protocol:<why>:<mbx>`, `password-missing:<mbx>`, `password-bad:<mbx>`. Storage: `storage-down`, `storage-denied`, `storage-full`, `storage-readonly`, `clock-skew`. Files of the spool: `readback-mismatch`, `readback-size`, `file-too-large`, `file-empty`, `spool-read`, `spool-write`, `ack-bad:<name>`, `ack-mismatch:<name>`, `ack-without-file:<name>`. Limits: `spool-full`, `disk-low`, `message-too-large`, `download-failed:<mbx>`, `download-size:<mbx>`. `<mbx>` is the first 8 hex digits of SHA-256 of the address (the journal and the codes never hold an address).

## 3. `/etc/azlin/drive.json` (the `Drive` step writes it)

```json
{ "version": 1,
  "drive": "d_1234",
  "endpoint": "https://storage.azlin.io", "region": "auto", "bucket": "d-1234", "path_style": true,
  "credentials": { "access_key_id": "...", "secret_access_key": "...", "session_token": null },
  "credentials_file": null,
  "credentials_expire": 1765324800,
  "drop": { "suite": 5, "key_id": "<32 hex>", "public": "<base64 of the 1600-byte public bundle>" } }
```

- `drop` is the drive's PUBLIC drop key (the audit's header, suite 5 today). The server never holds the secret half and never holds the team key. `key_id` is the first 16 bytes of SHA-384 over the suite id (2 bytes, big endian) and the bundle. A file with another `key_id` is refused (`link-bad:drop.key_id`).
- The credential is the drive's own. `credentials` may be `null` when `credentials_file` is set. The file has the shape of `credentials` and may carry its own `expire`. It is read again before every pass, so whoever refreshes the 12 hour credentials rewrites one file. `expire` of the file, else `credentials_expire`, makes `status` and `check` say `credentials-expired` before the storage does. `azdrive` then waits and goes on when the file is new.
- `endpoint` is `https://...`, or `http://` on this computer (tests). Anything else is `link-bad:endpoint`: a signed request never goes over plain text.
- A `version` above what the build reads is refused (`link-bad:version`, `rules-bad:version`). The program does not guess.
- Unknown keys are kept by the app and ignored by the programs. A suite the program does not know is `drop-suite-unknown:<n>`: `azlin-deliver` seals nothing and deletes nothing (fail closed).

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
- Which mail: the Inbox and the Junk folder (JMAP roles `inbox`, `junk`). Moves and flag changes made later are not synced in the first release.
- `password_file` holds one line. A trailing line break is not part of the password. The file is read before every connection.
- Caps (a value over its cap is cut with `status` saying so, never a crash): file 1 MiB, mailboxes 1000, `poll_seconds` 5 to 3600, `spool_max_bytes` 16 MiB to 1 TiB, `max_message_bytes` up to 64 MiB less 4096 bytes (the sealed file is capped at 64 MiB). A message over `max_message_bytes` stays on the server and is counted as `skipped`.

## 5. The hand-over: the spool

`azlin-deliver` writes, `azdrive` uploads, `azlin-deliver` deletes. Files in `/var/lib/azlin/spool/`, `<name>` is 32 lowercase hex digits (128 random bits, also the object name):

| File | Written by | Meaning |
|---|---|---|
| `<name>.azx` | azlin-deliver (temp file, fsync, rename) | one sealed message, the format of `azlin-drop` |
| `<name>.ack` | azdrive | JSON `{"object","size","sha256","at"}`: uploaded to `.azlin/drop/<name>` and READ BACK, the hash of what was read equals the hash of the file |
| `<name>.err` | azdrive | JSON `{"code","at","tries"}`: why it is not done (informational) |

- `azdrive` never deletes a `.azx`. `azlin-deliver` reads an `.ack`, hashes its own `.azx` again, compares size and sha256, writes `verified` to the journal and only then removes both files.
- An ack whose hash or size differs from the program's own hash of its file is not believed: the ack is removed, `azdrive` uploads and checks again, and `ack-mismatch` is reported.
- A message is deleted from Stalwart only if: the journal shows `verified`, the delay since then has passed, the rule says so (the backlog rule for old mail), no `hold` flag is set, and `drive.json` still names a suite this version knows. A message that is not verified is never deleted.
- Without `delete_after_sync` a verified message stays on the server and counts as `kept`. When the user turns the rule on later, the messages that are already verified are deleted after their delay.
- A sealed file that the journal knows and the spool lost (someone removed it) is sealed again under a new name when the program starts. An ack that no journal line knows is counted (`foreign_acks`) and removed after 7 days.
- The same message sealed twice (a lost journal) gets two names; the device files both under the same name (`<received>-<hash>.eml`), so there is no duplicate in the mail folder.
- Limits: the spool is capped by `spool_max_bytes` and by `min_free_bytes` of free disk. At the cap `azlin-deliver` stops reading and the mail stays in Stalwart (`spool-full` / `disk-low` in `status`). `azdrive` skips a file over 64 MiB (`.err`) and sweeps temp files older than one day.

## 6. State files (read by the app over SSH)

- `/var/lib/azlin/state/journal.jsonl`: one line per step of a message (and, for a mailbox, `baseline`, `cursor`, `bpos`, `bdone`): `{"t":unix,"m":"<mbx8>","e":"<jmap id>","h":"<hash8>","s":"seen|sealing|sealed|verified|deleted|skipped|failed","o":"<name>"}`. No subject, no address. Rotates at 32 MiB (the old file is kept as `journal-<unix>.jsonl`, the new one starts with the open items).
- `deliver-status.json` and `azdrive-status.json`, rewritten every pass: counts per mailbox (`seen sealed verified deleted kept skipped failed`: `verified` waits for its delay, `kept` is verified and stays), `spool_files`, `spool_bytes`, `oldest_unverified_age`, `next_delete_at`, `held`, `jmap` (`ok|denied|down`), `drop_suite`, `drop_key_id`, `unreachable_since` (storage), `last_error` (a code), `credentials_expire`. `status --json` prints both as one object. The Health line "storage not reachable for N hours" is `now - unreachable_since`.
- `hold` (all mailboxes) or `hold.<mbx8>`: while the file exists nothing is deleted. `azlin-deliver hold` and `release` make and remove it.

## 7. The device side: opening the drops

The program on the server never opens a drop. A device of the drive does (AzMail, the bridge), with code in `azul-storage` (`crypto::hybrid_drop`) and `azul-mail-core` (`mail_drive::file_drops`).

- The key pair is made by `Account::enable_server_mail_drop` (azcloud-kit). It returns the `drop` record for `drive.json`. The secret half stays in the bucket as `.azlin/keys/_drop-hybrid.key`, sealed under a key derived from the drive key. `Account::server_mail_drop_record` reads the record again.
- A drive-key change ("I was hacked: new keys") makes a NEW pair. The old pair is kept, sealed under the new drive key, as `_drop-hybrid-previous.key` (up to 8 pairs). The `Drive` step must write the new `drop` record into `drive.json` after such a change. Until it does, new mail is sealed to the old public half, and the device still opens it through the previous keys.
- A key file sealed under another drive key than the device holds is never written over (`KeyRefused`). The mail waits in the bucket and nothing is deleted.
- `file_drops` opens every `AZX` drop in `.azlin/drop/`, files the message as `mail/<Inbox|Spam>/<received>-<hash>.eml`, writes the flags `$seen`, `$flagged` and `$answered` as the state markers `mail/.state/<id>/<flag>`, and deletes the drop. Filing twice gives the same name, so a stop in between loses and duplicates nothing.
- A drop that does not open stays in the bucket. `wrong-key` is a drop for an older pair, `auth` is a drop that was changed or moved to another name, `truncated` is too short to be one. Drops of the Cloudflare Worker (`AZD1`) are not touched by this opener, and the Worker's opener does not touch these.
- The context of a drop is `drop:<name>`. A drop copied to another name does not open.

## 8. What the loopback tests and the end-to-end prove

`azlin-drop`, `azlin-deliver` and `azdrive-cli` have unit tests and a loopback test (a JMAP stand-in on a TCP port, an S3 stand-in on a TCP port, the real HTTP clients, the real engine). The real server run (steps 3 to 16 twice, hashes equal) is WS-20.

## 9. Where the two programs come from

`build-server-binaries.sh <out-dir> [<base-url>]` builds `azlin-deliver` and `azdrive` as static musl binaries, once for `x86_64-unknown-linux-musl` and once for `aarch64-unknown-linux-musl`. The files have no debug information and no symbols. It writes `server-binaries.json` next to them.

`binaries` in that file is a list in the shape of `ServerBinary` in `azul-workspace-core`: `name`, `version`, `target`, `url`, `sha256`, `size`, and for the local path mode `local_path`. The checksum is the one of the file, so the list belongs to exactly these files. The script publishes nothing.

### 9.1 The published files

- The workflow `.github/workflows/server-tools.yml` builds and tests the programs on a runner and uploads the files to the PRERELEASE `server-tools-<version>` of `fschutt/azul`. The version is the one of the `azlin-deliver` crate. The release is its own: it is not an Azul release, it is not the latest release, and it changes no Azul version. A new version of the programs is a new tag.
- The `url` of an entry is `https://github.com/fschutt/azul/releases/download/server-tools-<version>/<name>-<target>`. The checked-in `server-binaries.json` is the list of the run that uploaded the files. The run downloads every file again from its address and compares the hash before it ends.
- A file that is on the release is never replaced by a file of another hash, unless the run is told to (`replace`). The apps that pinned the old hash would refuse the new file.
- A second build need not give the same bytes. So the files of one run and the list of the same run belong together.

### 9.2 The local path mode (no publication)

For a test on a local VM, the files need not be published. An entry with `local_path` and no `url` is installed like this:

1. `local_path` is a file on the machine of the app. A relative path is read from the folder of the list. A dry run of the workflow (the default) and `build-server-binaries.sh <out-dir>` without an address both write such a list, with the file name as `local_path`.
2. The app reads the file and compares its size and its sha256 with the entry. A file that differs is refused (`azworkspace-deliver-binary-bad`, field `local_path`), and nothing is sent.
3. The app copies the file with `scp` to a new folder on the server (`/tmp/azlin-stage.<random>`, mode 0700, owned by the login user).
4. The `Deliver` script gets `file:<that path on the server>` where it gets the https address otherwise. Its `fetch_program` copies that file instead of calling curl, and then compares the sha256 again with the pinned one before it installs. A file that differs ends the script with `AZ-ERROR=checksum:<name>` (exit 21), as for a download.
5. The folder is removed at the end of the step, also when the step fails.

When an entry has both `local_path` and `url`, the local path wins. The check mode of the step needs no file: it compares the installed binary with the pinned sha256, as before.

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
- `check` ends with one of `AZ-STATE=unchanged` (files valid, and with `--online` everything answers), `AZ-STATE=needed` (the file is not there) or `AZ-STATE=drift` followed by one `AZ-DRIFT=<code>` line per problem. Exit `0` for `unchanged`, `2` otherwise.
- Codes (stable, the app owns the words): `rules-missing`, `rules-bad:<field>`, `rules-too-big`, `link-missing`, `link-bad:<field>`, `drop-suite-unknown:<n>`, `drop-key-bad`, `delete-without-rule`, `credentials-expired`, `jmap-down:<mbx>`, `jmap-denied:<mbx>`, `storage-down`, `storage-denied`, `spool-full`, `disk-low`, `message-too-large`. `<mbx>` is the first 8 hex digits of SHA-256 of the address (the journal and the codes never hold an address).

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

- `drop` is the drive's PUBLIC drop key (the audit's header, suite 5 today). The server never holds the secret half and never holds the team key. `key_id` must equal the first 16 bytes of SHA-384 over the bundle, or the file is refused (`link-bad:drop.key_id`).
- The credential is the drive's own. `credentials_file` (same shape as `credentials`) is read again before every pass, so whoever refreshes the 12 hour credentials rewrites one file. `credentials_expire` (unix seconds, optional) makes `status` and `check` say `credentials-expired` before the storage does.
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
- Caps (a value over its cap is cut with `status` saying so, never a crash): file 1 MiB, mailboxes 1000, `poll_seconds` 5 to 3600, `max_message_bytes` up to 64 MiB. A message over `max_message_bytes` stays on the server and is counted as `skipped`.

## 5. The hand-over: the spool

`azlin-deliver` writes, `azdrive` uploads, `azlin-deliver` deletes. Files in `/var/lib/azlin/spool/`, `<name>` is 32 lowercase hex digits (128 random bits, also the object name):

| File | Written by | Meaning |
|---|---|---|
| `<name>.azx` | azlin-deliver (temp file, fsync, rename) | one sealed message, the format of `azlin-drop` |
| `<name>.ack` | azdrive | JSON `{"object","size","sha256","at"}`: uploaded to `.azlin/drop/<name>` and READ BACK, the hash of what was read equals the hash of the file |
| `<name>.err` | azdrive | JSON `{"code","at","tries"}`: why it is not done (informational) |

- `azdrive` never deletes a `.azx`. `azlin-deliver` reads an `.ack`, hashes its own `.azx` again, compares size and sha256, writes `verified` to the journal and only then removes both files.
- A message is deleted from Stalwart only if: the journal shows `verified`, the delay since then has passed, the rule says so (the backlog rule for old mail), no `hold` flag is set, and `drive.json` still names a suite this version knows. A message that is not verified is never deleted.
- The same message sealed twice (a lost journal) gets two names; the device files both under the same name (`<received>-<hash>.eml`), so there is no duplicate in the mail folder.
- Limits: the spool is capped by `spool_max_bytes` and by `min_free_bytes` of free disk. At the cap `azlin-deliver` stops reading and the mail stays in Stalwart (`spool-full` / `disk-low` in `status`). `azdrive` skips a file over 64 MiB (`.err`) and sweeps temp files older than one day.

## 6. State files (read by the app over SSH)

- `/var/lib/azlin/state/journal.jsonl`: one line per step of a message: `{"t":unix,"m":"<mbx8>","e":"<jmap id>","h":"<hash8>","s":"seen|sealed|uploaded|verified|deleted|kept|skipped|failed","o":"<name>"}`. No subject, no address. Rotates at 32 MiB (the old file is kept as `journal-<unix>.jsonl`, the new one starts with the open items).
- `deliver-status.json` and `azdrive-status.json`, rewritten every pass: counts per mailbox (`seen sealed uploaded verified waiting deleted kept skipped failed`), `spool_files`, `spool_bytes`, `oldest_unverified_age`, `next_delete_at`, `held`, `jmap` (`ok|denied|down`), `drop_suite`, `drop_key_id`, `unreachable_since` (storage), `last_error` (a code), `credentials_expire`. `status --json` prints both as one object. The Health line "storage not reachable for N hours" is `now - unreachable_since`.
- `hold` (all mailboxes) or `hold.<mbx8>`: while the file exists nothing is deleted. `azlin-deliver hold` and `release` make and remove it.

## 7. What the loopback tests and the end-to-end prove

`azlin-drop`, `azlin-deliver` and `azdrive-cli` have unit tests and a loopback test (a JMAP stand-in on a TCP port, an S3 stand-in on a TCP port, the real HTTP clients, the real engine). The real server run (steps 3 to 16 twice, hashes equal) is WS-20.

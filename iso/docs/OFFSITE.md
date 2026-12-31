# The off-site copy: any WebDAV server

At stage 0 every shard sits in one server, so a fire, a theft or a cancelled contract would lose
everything. The node therefore copies every committed object (the ciphertext it holds) and its
metadata snapshots to another provider's storage, minutes behind, and once a day it puts the
control plane's export there too (Turso: accounts, payments, the tax journal, the cluster maps;
encrypted to the secrets repo's recipients, see "The control database's daily export" below). The
storage is any server that speaks WebDAV: no provider is built in.

## What the target needs

| What | Why |
|---|---|
| WebDAV class 1 (RFC 4918): `OPTIONS` answers with a `DAV` header that names class `1` | the probe refuses anything else before it writes, with the reason (`... answers OPTIONS with no DAV header, without class 1: not a WebDAV server`) |
| `PUT`, `GET`, `DELETE`, `MKCOL`, `PROPFIND`, `MOVE` | what the copy uses; a server whose `Allow` header leaves one out is refused, naming it. A server that sends no `Allow` header is taken at its class |
| `PROPFIND` at `Depth: 0` and `Depth: 1` | listings go one level at a time and ask for the resource type only; `Depth: infinity` is never sent |
| HTTP Basic authentication over https | the user and the password have fields of their own and never sit in the URL. Plain http is accepted only to this machine (the local stack's stand-in) |
| a certificate under DigiCert's roots, or the target's own roots named | the password travels on this connection, so the node and `backup export` trust DigiCert's current roots only (the target the copy was first set up for is served under them). A target under another CA names its roots: `[offsite] roots` in node.toml, `<env>/offsite.roots` (PEM) in the secrets repo |
| an upload with its `Content-Length` | uploads are streamed with their length sent ahead, never chunked |
| room for the stored bytes plus the exports | a full target answers `507 Insufficient Storage`; the copier names it full in its error and the lag alert follows |

Byte ranges are welcome but not needed: a server that answers a ranged `GET` with the whole file
is cut to the range as it streams past. A base collection that does not exist yet is made, its
parents first (a strict server answers `MKCOL` with 409 while a parent is missing). A collection
taken away behind the client's back (someone tidied the target) is made again on the next round.

The unit tests in `iso/crates/azinit/src/s3d/offsite_tests.rs` hold the client to this against an
in-memory server that answers as strictly as RFC 4918 lets a server, with these quirks of servers
in the field switched on alone and all at once: no `PROPFIND` at `Depth: infinity`, ranges
answered whole, no `Allow` header, a quota (507), a missing base and missing parents. The local
stack's stand-in (the mock host's WebDAV stand-in, `iso/crates/azctl/src/davmock.rs`) answers the same way (its tests: `davmock_tests.rs`).

## Pointing it at a provider

1. Make an account (or a sub-account) for the copy at a provider other than the server's, with a
   folder for it: `https://dav.example.net/azlin/` below. The folder may be missing; the probe
   makes it.
2. Put the target into the secrets repo (the operator's computer reads it from there):

   ```sh
   azctl secrets set trial/offsite.url https://dav.example.net/azlin/
   azctl secrets set trial/offsite.user <user>
   azctl secrets set trial/offsite.password -      # typed or piped, never on the command line
   ```

   `AZLIN_OFFSITE_USER` and `AZLIN_OFFSITE_PASSWORD` win over the repo's for one run; `--to <url>`
   names another target for one `backup export`. A target whose certificate is not under
   DigiCert's roots also needs `azctl secrets set trial/offsite.roots -` (its root CA, PEM).
3. Try it: `azctl --env trial backup export --offsite`. The probe runs first; a target that is not a
   WebDAV server the copy can use is refused with the reason before anything is written, and on
   success the export lands in `backups/` with its URL printed.
4. Give the server its `[offsite]`: `azctl server add` (and `node provision`) write the repo's
   target into the new server's `node.toml`, and refuse without one; `--offsite` takes it as
   `backup export --offsite` does (with `AZLIN_OFFSITE_*`), `--no-offsite` writes none on purpose.
   The copier probes the target the same way before its first round;
   `azctl offsite status --node <node>` shows the lag and the last error, and `azctl check` turns red
   when the copy falls behind.
5. The daily export of the control database runs on the server (below). A second copy on the
   operator's computer is optional: `azctl --env trial backup schedule` writes a launchd agent
   (macOS) or a systemd user timer that runs `backup export --offsite --dir <config>/backups/trial`
   every day and prints the one command that loads it.

## The control database's daily export

The server(s) node_config `turso_export_nodes` names export the control database once a day
(`azinit::s3d::turso_export`): `azctl node-config turso_export_nodes <node id>`.

- **What:** every table of Turso, typed, in the format `azctl backup` reads
  (`azlin_proto::backup`), brotli-compressed and encrypted to the secrets repo's age recipients. The
  server cannot open what it made, nor any export before it; the operator's age identity can (`azctl
  backup drill`, `backup restore`, or `age -d`). `azctl check` opens the newest one (below).
- **Read with:** a node's own token reaches only the nodes' tables (M10), so the export node reads
  with an export token: a read-only token of the whole database that the token server's upkeep mints
  for the named nodes only, seals to each one's box key in `export_tokens` and renews like the node
  tokens (30 days). Why not the token server itself, which holds a full token already: a Cloudflare
  Worker sends no MKCOL, MOVE or PROPFIND (the copy's folders, its whole-or-nothing uploads, its
  listing), and it cannot pin the target's roots for the WebDAV password. The remaining risk: a
  compromised export node reads the control database with its token until it ends.
- **Where:** `backups/turso-<env>-<YYYY-MM-DD>.azlb` in the copy, beside the operator's own exports
  (an export of the same day replaces the other: both are whole). Uploaded to a `.part` first and
  moved into place once whole.
- **What it needs:** node.toml's `[offsite]` names `env`; `azctl node provision` and `server add` write it
  with the recipients of the secrets repo (`.age-recipients`) of that day. Who the export is encrypted
  to afterwards is node_config `backup_recipients` - the repo's `age1...` lines joined by `,` - which
  `azctl secrets add-recipient` and `remove-recipient` write (signed, like every node_config row)
  after they change the repo, so a recipient added later reaches the next export; node.toml's list is
  the fallback while no row exists (a row that does not parse is a `backup_export` warning and the
  export keeps the set it had). The success event says what it was encrypted to: "N recipient(s),
  node_config's set 1a2b3c4d" - the same 8 digits for the same set, in any order. A key that was
  removed still opens every export made before its removal and every file of the repo's history:
  rotate what it could read. After a lost key, add the new one before anything else.
- **Whose list counts:** whoever can push to the secrets repo can write a key into its list. So each of
  your computers keeps the list that it accepted, and azctl seals no file and no export for another one.
  After `add-recipient`, `remove-recipient` or `rotate identity` on one computer, run `azctl secrets
  accept-recipients <fingerprint>` on the others; the first command says the fingerprint.
- **Opened:** nothing but the operator's key can open an export, so `azctl check` does it: its
  `node_export` row lists the copy's `backups/`, takes the newest export this computer did not make
  (the operator's own timer puts one there every day: a file that is byte for byte one of the
  scheduled folder is skipped), downloads it and opens it with the age identity as `backup drill`
  does. Green when it opens and every table loads; red when it does not (the server encrypts to a
  set this key is not in, or the file is damaged - `azctl secrets add-recipient <the key>` writes the
  row the servers read); amber when no server's export is in the copy or the key could not be
  read (a locked keychain is no verdict on the file). `backup-stale` counts exports, not
  openings; this row is the one that opens one.
- **When:** a named node looks every 10 minutes and exports once the newest success is a day old;
  after a failure it tries again every 30 minutes. Two named nodes read the same evidence first, so
  one export a day is made.
- **Kept:** node_config `backup_keep_days` days (30 by default; the newest always stays), the same rule
  as `envs.<env>.backup_keep_days` for AzCtl's exports. Set both to the same number.
- **Watched:** a success is an info `backup_export` event of the node (the nodes' own tables are all it
  may write). While node_config names an export node, the watcher pages `backup-stale` (warning) when
  the newest such event is more than 26 hours old, or none of the last 3 days is on record; each new
  reason an export fails for is a `backup_export` warning (`azctl logs --level warn`).
- **Restore** (a lost or damaged Turso database):
  1. Fetch the newest export from the copy (`backups/`; AzCtl's Backups page lists it) and check it:
     `azctl backup drill --from turso-<env>-<date>.azlb` (loads it into memory and compares every
     table with the digest it was made with).
  2. Make a new, empty Turso database under the same name (so its URL stays the one every node.toml
     and Worker names), give azctl a token for it (`azctl init`, or AzCtl's Setup page), then `azctl backup restore
     --from turso-<env>-<date>.azlb --into-env <env>` (AzCtl: Go live, Backups, Restore). An export
     that a server or another computer made is restored only when you say that you mean it: the first
     try refuses and names the key and its server, or says that nothing proves whose key it is; the
     second adds `--maker <key>`. AzCtl says the same in its question before the restore. On a new
     computer, copy `<env>/token-master` from the keychain of the old one before `azctl init`, which
     makes a new one when there is none: the servers and clusters of the export carry the signature of
     the old one, and with another one nothing is written. The secrets repository has the same key as
     `token_master` in `<env>/token-server.yaml` once `azctl secrets rotate token-master` has run or
     somebody has put it there; until then the field is empty. When the old key is lost, add
     `--token-master-lost`; AzCtl asks in its question. Then the drives, accounts and orders come
     back, and azctl leaves the servers and clusters of the export out. The same holds for an export
     that is older than the last two rotations. It needs no `schema apply` first: the export
     carries every table, index and trigger. A database that only `schema apply` set up counts as new
     (its version row, the operator's audit rows and the restore's own lease row are no data:
     `SETUP_TABLES`); one that holds rows of the control plane needs `--force`. In live the restore's
     own audit row (`live backup restore`) is written last, after the restored trail.
  3. The old database's tokens do not open the new one: make the token server's and the watcher's
     anew at Turso (its dashboard, or `turso db tokens create <database> --expiration 90d`), put them
     into the secrets repo and install them (`azctl secrets push token-server`, `azctl secrets push
     watcher`), then each node's (`azctl node token renew`). The loss is at most the day since the
     export (RPO 24 h plus the retries).
  4. Devices go on: a drive token carries a tag of the token master, so a device whose token is newer
     than its restored row is known as ours and its family moves on to it (a `token_reanchored` line in
     the drive's log). A device added after the export is not in the restored database and signs in
     again (its recovery code or another device).
  5. The cluster map: the servers keep serving with the newest epoch they hold. If a `map apply` ran
     after the export was made, the restored database holds an older epoch, and the next `map apply`
     says so instead of forking from the servers' map (they would refuse it). Run it on the computer
     that applied the lost epochs: it keeps every epoch it published (`<config>/<env>/maps/`) and
     publishes them again, verified with the map key; then make the change again
     (`azctl map draft --discard`). Without those records, restore an export made after that
     `map apply`.

  `azctl`'s `backup_tests` prove it: the server's export of the real schema with rows of every kind,
  opened with the identity, restored into the wiped database, reads back identical, table by table
  and schema entry by schema entry.

## How long the copy keeps what

| What | Kept |
|---|---|
| object versions | every version the server keeps: a version leaves the copy only once the server's own retention purged it, so the copy outlives a mistaken or malicious delete as long as the retention does |
| purged versions | 14 days more: the copier deletes a version from the copy 14 days after the server purged it (node_config `offsite_purge_grace_secs`, at most 20 days, 0 is at once), so a purge nobody meant (a retention setting, a ban lifted too late, a stale control state) can still be stopped. The data the server erased therefore leaves the copy up to 14 days later than it left the server; say so wherever the erasure is promised |
| metadata snapshots | the newest 48 (the copier takes one a day while the node applies entries, besides those the node cuts on its own) |
| Turso exports (`backups/`, and the schedule's folder) | `envs.<env>.backup_keep_days` days, 30 by default; the newest always stays, and another environment's exports and other files are never touched |

A purge that was not meant: stop the copy's deletions first, then look (`azctl offsite status`
shows "purges waiting N (held)"); the copy still has every version.

```sh
azctl node-config offsite_purge_hold true           # no purge is applied to the copy until the row goes
azctl node-config offsite_purge_burst 5000          # how many waiting purges are said as an event (10000 by default, 0 is off)
```

Past that many waiting purges the copier writes an `offsite_purge_burst` event, at most once an
hour, with the count, the grace and how old the oldest waiting purge is; the watcher pages it as
`offsite-purge-burst` (warning). The grace is the 14 days a drive's deleted versions are kept by
default; the node's constant is `PURGE_GRACE`, and the ceiling of the node_config row 20.

The hold also applies by itself while the server's clock sync fails: a clock that runs ahead
would age every purge past its grace.

```sh
azctl config set envs.trial.backup_keep_days 90     # days the older exports stay, 1 or more
azctl config set envs.trial.backup_at 04:15         # when the scheduled export runs (HH:MM, this computer's clock); 03:30 by default
azctl --env trial backup schedule                   # written again with the new hour
```

## What the copy lacks, and who says so

The copier's lag is the age of the oldest version not copied yet. A version it set aside (the
target refuses it three rounds in a row, as a file-size cap does, or its bytes do not read on this
server) is passed by the cursor, so the lag stays 0 and the audit skips it, and the copy lacks it.
Three places say so:

- `azctl offsite status` prints `set aside: N version(s) (bytes) not in the copy, the oldest for H h,
  R refused by the target`; `azctl check` has an amber row `offsite-set-aside` on one server, and the
  restore drill's copy step does not pass while any is set aside, nor while the copy holds
  objects and no snapshot yet (a restore needs it).
- Once the oldest has waited 6 hours (node_config `offsite_unreadable_alert_secs`, 0 is off) the
  copier writes an `offsite_unreadable` event, at most once an hour, with the counts, the bytes, the
  first reason and the first version's number (never a key or a bucket); the watcher pages it as
  `offsite-unreadable` (critical, held 24 hours after the last event).
- `azctl offsite status` prints the snapshot as `snapshot N, up H h ago`, with `(STALE: ...)` when the
  node judges that a restore could not be called whole from it (older than 3 hours while entries were
  applied since, or none for that long, whatever the node answered the copier's asks) and, while the
  node cannot cut a fresh one, `the node could not cut a fresh one: <its answer>` (a node that
  accepts the ask and leaves its snapshot where it was through two asks in a row says so: `the node
  accepted the ask and cut nothing`); a snapshot is as old as its cut, which the node's info file
  records, never the moment it went up. The restore drill's copy step does not pass on a stale
  snapshot either. The copier writes an `offsite_snapshot_stale` event, at most once an hour (held
  while the node's clock cannot be trusted), which the watcher pages as `offsite-snapshot-stale`
  (warning, held 24 hours after the last event).
- A restore says it again (below).

The audit (every 6 hours, node_config `offsite_audit_secs`) checks that the copy lists every
version's file and sidecar and reads versions back against their own hashes. The contract: every
live version is read back at least once in 30 days (node_config `offsite_audit_coverage_days`), as
long as the target is reachable. A pass reads at most its budget, 2 GiB or what covers the live bytes
in that window (about 66 GB a pass at 4 TB); the next pass goes on where it stopped, and `azctl
offsite status` says when the whole copy was last read back. A version over 256 MiB is checked by
four of its chunks, one without chunk hashes is counted as not read; versions waiting for their
purge (deleted or overwritten) are checked by name only. A version is read back against what the
metadata holds: the BLAKE3 of its chunks (placed versions), else the MD5 its ETag is (a single-part
upload), else only its size (a multipart upload without chunk hashes), and `azctl offsite status`
counts them apart ("N read back and verified (a by BLAKE3, b by MD5)", and the versions compared by
their size alone on a line of their own): a size alone is no verification. A copy bigger than the bandwidth allows
needs a longer coverage window.

What a restore takes the deletions from is the copy's newest snapshot of the group's metadata:
a version deleted after it was copied is in no sidecar. The node cuts a snapshot on its own once per
50,000 log entries (weeks at a quiet cluster's traffic), so the copier asks for one: at the round
that copies the first version, and again once the copy's newest is an hour old and entries were applied
since. The cadence of the node's own snapshots is the node_config knob `raft_snapshot_every_entries`
(entries between two, 50000 by default, 1000 to 1000000, read when the node starts). A restore of a
group that holds objects and no snapshot that checks stops, saying so, unless
node_config `offsite_accept_unverified_deletions` is true (then every deletion since each object was
copied comes back and the report says so); a snapshot that could not be fetched (the target did not
answer, a body broke off) stops it too, and nothing is passed over: run it again. A snapshot whose
bytes do not match its hash is damaged, which is another word: it is passed over for the older one
and named in the report. What a snapshot records as deleted stays deleted; its age only decides
whether the report may call the restore whole (more than 3 hours older than the copy's last round:
it may not). A restore that IS called whole still brings back the deletions made since the snapshot
it took its deletions from: up to 3 hours before the copy's LAST ROUND (the copy's snapshot is at
most an hour old while the node applies entries, and a restore whose newest snapshot was torn by a
server that died uploading it falls back to the one before), and every deletion the server made
after that round, which is in no sidecar and no snapshot. The copy's last round moves only when a
round changed something, so a copier that could not reach its target for three days leaves it three
days before the loss, and the deletions of those three days come back too. The line says so and
names the round: "deletions made since the copy's snapshot come back: up to 3 h before the copy's
last round at 2026-11-10T03:14:00Z, and every deletion the server made after that round". A late
round does not make the restore "not whole": that is a rule of the owner's to make (`offsite_lag`
pages the copier that falls behind); the line tells the operator how far back to look. It is not
called whole when the age of the snapshot cannot be told: the copy's own state does not read, the snapshot has no time in its `.json` or one after the
copy's last round, or the copy's cursor names a newer snapshot than the one that checks.

A restore ends with a report that is whole only when it lacks nothing it could know about. Besides
the objects written, kept and failed it lists, by kind and group of the copy and with the first few
of each (a bucket id and a key hash, never a key): deletions no snapshot of the copy confirms
(`offsite_accept_unverified_deletions` accepts them), a snapshot far older than the copy's last round,
sidecars the copy lists and the provider answers 404 for, **objects the group's snapshot has live and
the copy does not hold** (the restore compares the snapshot with the copy, up to the version the
copier had reached; a bucket directory the provider lost is found the same way), and versions the
copier set aside. A snapshot more than the purge grace (14 days) older than the copy's last round is
not compared (a key deleted and purged since would read as missing); the report says so.

## What the provider sees

The objects' bytes go as the server holds them: the ciphertext the app made. Everything else the
copy writes would name buckets and keys, so with node.toml's `[offsite] key` (the secrets repo's
`<env>/offsite.key`, 32 bytes in base64, made by `azctl node provision` or `server add` the first
time a node needs it) it is sealed before it leaves (`s3d/offsite_seal.rs`):

- the objects' `.json` sidecars (bucket, key, headers, and the share that wrote it, n34);
- `cursor.json` (the last key copied, the versions set aside);
- the metadata snapshots `meta/snap-<index>.db` and their `.json`.

A sealed file starts with `azlin-sealed-v1`, the key's id (8 bytes), then age's payload stream
(ChaCha20-Poly1305 in 64 KiB chunks) under a key derived from `[offsite] key` and the file's path in
its group directory, so a sealed file put in another file's place does not open. The audit and a
restore run on a server with the same key and open them; a server without it, or with another key,
says so and reads nothing. A file sealed under the key that does not open is damaged: the audit
writes it again, a restore passes over its object (logged), and a damaged cursor starts the copy
again from the first version. A copy started before the key keeps its older plain
files, and both are read; to have them sealed too, start the copy anew in another directory of the
target.

A share's write keeps its writer in its sidecar, and a restore charges it to that share again while
the share's grant is live and writable and the version fits its cap; otherwise it is the bucket
owner's, as the bytes of a share that is no longer live are.

## Layout of the copy

One directory per metadata group, `groups/<generation>-<group id>/`, and the base URL itself for
the groups from before the ids (generation 0). Object versions are the group's Raft log indexes, and
a server rebuilt from the copy forms a new group whose log starts again near 1, so each group copies
into its own directory, never goes on from another group's cursor (it refuses one), and a restore
reads every group, the newer generation first and the version within one group second
(`[offsite] restore_from` starts it at one group's directory). Inside each group's directory:
`objects/<bucket id>/<version / 10000>/<version>-<key hash>.obj` with its `.json` sidecar beside
it (keys never appear in names), `meta/snap-<index>.db` with its `.json`, and `cursor.json` (where
that group's copier stands, so a new leader goes on from there). The exports are
`backups/turso-<env>-<YYYY-MM-DD>.azlb` under the base URL.

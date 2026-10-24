# The off-site copy: any WebDAV server

At stage 0 every shard sits in one server, so a fire, a theft or a cancelled contract would lose
everything. The node therefore copies every committed object (the ciphertext it holds) and its
metadata snapshots to another provider's storage, minutes behind, and the operator's daily
`azctl backup export --offsite` puts the control plane's export (Turso, encrypted to the secrets
repo's recipients) there too. The storage is any server that speaks WebDAV: no provider is
built in.

## What the target needs

| What | Why |
|---|---|
| WebDAV class 1 (RFC 4918): `OPTIONS` answers with a `DAV` header that names class `1` | the probe refuses anything else before it writes, with the reason (`... answers OPTIONS with no DAV header, without class 1: not a WebDAV server`) |
| `PUT`, `GET`, `DELETE`, `MKCOL`, `PROPFIND`, `MOVE` | what the copy uses; a server whose `Allow` header leaves one out is refused, naming it. A server that sends no `Allow` header is taken at its class |
| `PROPFIND` at `Depth: 0` and `Depth: 1` | listings go one level at a time and ask for the resource type only; `Depth: infinity` is never sent |
| HTTP Basic authentication over https | the user and the password have fields of their own and never sit in the URL. Plain http is accepted only to this machine (the local stack's stand-in) |
| a certificate under DigiCert's roots, or the target's own roots named | the password travels on this connection, so the node and `backup export` trust DigiCert's current roots only (a Hetzner Storage Box is served under them). A target under another CA names its roots: `[offsite] roots` in node.toml, `<env>/offsite.roots` (PEM) in the secrets repo |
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
5. The daily export: `azctl --env trial backup schedule` writes a launchd agent (macOS) or a systemd
   user timer that runs `backup export --offsite --dir <config>/backups/trial` every day and prints
   the one command that loads it.

## How long the copy keeps what

| What | Kept |
|---|---|
| object versions | every version the server keeps: a version leaves the copy only once the server's own retention purged it, so the copy outlives a mistaken or malicious delete as long as the retention does |
| metadata snapshots | the newest 48 (hourly) |
| Turso exports (`backups/`, and the schedule's folder) | `envs.<env>.backup_keep_days` days, 30 by default; the newest always stays, and another environment's exports and other files are never touched |

```sh
azctl config set envs.trial.backup_keep_days 90     # days the older exports stay, 1 or more
azctl config set envs.trial.backup_at 04:15         # when the scheduled export runs (HH:MM, this computer's clock); 03:30 by default
azctl --env trial backup schedule                   # written again with the new hour
```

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

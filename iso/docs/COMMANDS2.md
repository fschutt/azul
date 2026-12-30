# azctl: the command reference (target design)

The operator's command line for the architecture in `planning/architecture.md`. It is the reference the CLI and the
AzCtl GUI are built against. Where a command does not exist yet, this page is its specification.

- **Grammar**: `azctl <noun> <verb> [arguments] [flags]`. Fifteen nouns run a cluster (the thirteen of the table of contents, plus `cluster` and `meta`, 2.2 and 2.4 of the architecture); four more are for developers
  only (section 14).
- **One library, two faces.** AzCtl links azctl in-process and never shells out. Every GUI page uses the same nouns
  and calls the same operations, so a step in a runbook can name either.
- **Every change to the cluster's shape goes through `map plan` / `map apply`**:
  - the desired state is one JSON document (servers and their roles, datacenters, the rule, storage classes, seeds,
    names, linked regions);
  - `plan` shows the difference and what it costs;
  - `apply` signs it once with the map key (Touch ID) and publishes it.
- **Every cluster setting goes through `config set`**, signed with the operator key and checked by every node.
- The Help page's third part, Architecture, is `planning/architecture.md` itself.

## 0. Conventions

### 0.1 Global flags

| Flag | Meaning |
|---|---|
| `--env trial\|live\|dev` | the environment; the default comes from `azctl config local get env`. `dev` is the local stack |
| `--json` | one JSON document on stdout instead of text: the machine mode the GUI drives. It never asks; a question it would ask is an error unless `--yes` answers it |
| `--yes` | answer confirmations. For scripts and tests; a command that needs Touch ID still asks for it |
| `--dry-run` | every command that changes something takes it: it shows the plan and changes nothing |
| `-q`, `-v` | less or more text |
| `-h`, `--help`; `-V`, `--version` | |

### 0.2 Targets

Wherever a command takes a cluster or a node:
- a **name**: `storage.azlin.io` (the seeds from its A/AAAA and TXT records);
- a **connection string**: `azlin://<ip>:<port>/<node public key>?map=<root key hash>`, as a node's status line prints
  it;
- an **address with flags**: `<ip> -p 12611 -k <node public key>`;
- a **server id**: `s1`, `fra2-03`, from the map.

Without a target, the environment's own cluster is used.

### 0.3 Exit codes

| Code | Meaning |
|---|---|
| 0 | done, and every check passed |
| 1 | an error, or a finding: a check failed, a server did not answer, a drill failed. The JSON document says which (`error.kind`, or `degraded: true` with warnings) |
| 2 | the arguments did not parse (`usage`) |

### 0.4 What signs what

| Key | Where it lives | What it signs | Asked how |
|---|---|---|---|
| map key | the operator's Keychain | map epochs (servers, voters, datacenters, rule, classes, seeds, region links), the endpoints document, price ladders and changes, competitor tables | Touch ID per signature |
| operator key | the operator's Keychain | `node_config` rows (`config set`), operator leases | Touch ID per batch |
| release key | the owner's computer, with 2-of-3 shares offline | release manifests and images | Touch ID, then a paired phone approves activation |
| payments key | the payments service; the Keychain for clusters without one | entitlements | the service holds it; ceremonies through `keys rotate payments` |
| issuer keys | the payments service | blind period tokens, one per tier and year | `keys rotate issuer` |
| WireGuard operator key | the Keychain (GotaTun in AzCtl) | admin access over `wg0` | at connect |

The secrets repository (age-encrypted, one folder per environment) holds provider secrets and service secrets. Its
identity sits in the Keychain.

### 0.5 Databases

`ctl`, `rel` and `ops` are written by AzCtl only. `accounts` and `biz` are written by the payments service only.
`fleet`, `tele` and `bulk` are written by nodes (own signed rows), and `tele` also by the watcher and the prober. Each
command below names what it reads (R) and writes (W).

---

## 1. `azctl ping`: is it there, is it well

GUI: **Health** (and the lights on Overview).

`azctl ping [target] [flags]`

- Resolves the target (0.2), then sends the `azlin/1` `ping` verb, which is gated like everything else.
- Each node answers with its id, datacenter, roles, map epoch, release, uptime and health summary.
- **With operator credentials** (the environment's), AzCtl reads the map directly from `ctl`, checks its signature
  chain, and pings **every server** once. That is the cluster health check.
- **Without credentials** a node returns only the seeds, never the full map.

| Flag | Meaning |
|---|---|
| `--only` | ping just the target node |
| `--all` | ping every server of the map (the default for a name, the environment or a connection string with credentials) |
| `-p`, `--port <port>` | the UDP port (default 12611) |
| `-k`, `--key <key>` | the node's public key (the gate needs it) |
| `--count <n>`, `--interval <s>` | repeat |
| `--timeout <s>` | per node (default 2) |
| `--stats` | add each node's last `node_stats` row: link, rx/tx, drops, active clients, CPU (busy, hot core, softirq, iowait, pressure), disk busy |
| `--check` | the deep check. Every server checks a sample of its packs where they lie (all `k + m` shards against their hashes, parity recomputed, the pack's hash) and reports its placement groups; plus each server's configuration check, SMART, the map epochs and the off-site copy's lag. One verdict, green, amber or red, with its reasons. No data leaves the servers |
| `--write` | an end-to-end test through the protocol: a test pack written to the canary account, read back, compared, deleted; every step timed |
| `--speed` | upload and download throughput to each node with test packs |
| `--regions` | the linked regions: reachability and replication lag per replicated space |

- R: `ctl` (map), `tele` (`--stats`). W: nothing, except `--write` and `--speed`, whose test packs land in the canary
  account and are deleted.
- Exit 1 when a server does not answer, refuses, or the verdict is red.

```text
azctl ping storage.azlin.io
azctl ping azlin://203.0.113.7:12611/pk-5xq7k...m2a?map=h-9d3f...71c --only
azctl ping s1 --stats
azctl ping --check
```

---

## 2. `azctl watch`: alerts and the prober

GUI: **Alerts**.

| Verb | Arguments and flags | What it does | R / W |
|---|---|---|---|
| `run` | `[--interval <s>]` (default 60), `[--once]`, `[--canary]`, `[--dry-run]` | **The prober**, outside the cluster: it pings every server (as `ping --all`), reads the pages the watcher on the metadata group's leader writes to `tele` (the watcher evaluates the alert rules every 5 minutes), adds its own (`node-down` for a server that does not answer), runs the storage canary round with `--canary` (a few packs written to and read back from the canary account), writes its heartbeat, and delivers due notices through its channels. `--dry-run` prints what it would send | R `ctl`, `fleet`, `tele`; W `tele` (own signed rows) |
| `alerts` | `[--all]` | the open alerts with what to do; `--all` adds the resolved ones of the last days | R `tele` |
| `rules` | | every alert class the watcher evaluates: severity, when it opens, its notice, what to do | |
| `test` | `[--channel <name>]` | a test alert through every channel (or one) on the next run | W `tele` |
| `mute` | `<class> --for <duration>` | the class's pages open and show in AzCtl, but nobody is told until the mute ends | W `tele` |
| `unmute` | `<class>` | ends a mute; an open page of the class is told on the next run | W `tele` |
| `silence` | `<label=value>... --for <duration>` (at most 90 days), `--list`, `--end <id>` | alerts matching the labels show as silenced and page nobody | W `tele` |
| `channels` | `list`, `add <kind> <name>`, `remove <name>` | delivery channels: `push` (phones running AzCtl, through the push relay), `discord`, `email`, `webhook`. Secrets go to the secrets repo | |
| `phones` | `list`, `forget <device id>` | the phones registered for push (AzCtl on a phone registers itself, its token sealed to the push relay) | R/W `ctl` |

- **Where it runs**: on the operator's machine or a small VM outside the cluster; two probers at two providers are the
  advice. Nodes make no outgoing alert calls.
- **Push**: a notice is encrypted to the operator key, sent with the phone's sealed token to the push relay, and opened
  on the phone. Apple and Google see only an encrypted blob.
- **The prober's own absence** is an alert on the phones: no heartbeat for 15 minutes.
- **AzCtl on the desktop**, while open, reads the same pages every minute and shows system notifications. It does not
  deliver to channels; that is the prober's job.
- **Credentials**: the prober holds a watch credential (read the map, use the canary account) and the operator's
  public key for sealing notices, never the map key.

---

## 3. `azctl logs`: what happened

GUI: **Logs**.

| Verb | Arguments and flags | What it does | R / W |
|---|---|---|---|
| (none) | `[--node <id>] [--since <1h\|30d>] [--until <time>] [--level info\|warn\|error] [--grep <text>] [--follow] [--raw] [--live]` | events from `tele`, newest first. `--since 30d` reads the rollups, `--raw` the archives in `bulk`, `--live` the node's ring through the admin port on `wg0` | R `tele`, `bulk` |
| `boot` | `<node> [--previous]` | the newest boot's lines (kernel, init, azinit) | R `bulk` |
| `trace` | `<request id>` | a request (`<node>-<seq>`) in the node's events and live ring | R `tele`, `wg0` |
| `stats` | `--node <id> [--since 1h]` | the node's `node_stats` rows: network, CPU, disks, drops per reason, active clients | R `tele` |
| `audit` | `[--since 30d] [--who <operator>]` | the operator's actions (`rollout_log`), newest first | R `ops` |
| `report` | `[--day <date>] [--send]` | the daily report; `--send` delivers it through the watch channels | R `tele`, `ops` |

No line holds a customer's IP address or an account's content (R1).

---

## 4. `azctl server`: servers and approval

GUI: **Servers**.

| Verb | Arguments and flags | What it does | R / W |
|---|---|---|---|
| `join-code` | `--dc <dc> --profile <profile> [--count <n>] [--name <id>] [--expires 14d] [--replaces <id>] [--provider <name>] [--public-ip <ip>] [--ipmi-addr <ip> --ipmi-user <user> --ipmi-password -] [--link-gbit <n>] [--rent <amount>] [--boot virtual-media\|user-data\|pxe\|rescue] [--net <iface=addr/len,gw>] [--dns <ip,...>] [--format kernel-line\|node-json\|user-data\|esp] [--out <dir>]` | registers the expected server(s) and makes each one's `node.json` (architecture 2.2): its one-time join code, the `fleet` address and token, the root key's hash. The codes' hashes go into `ctl` with the profile, datacenter, expiry and, if given, the expected name, provider and addresses; the inventory and costs go into `ops`, the IPMI login into the secrets repo. It prints each server's `node.json` as a kernel-line parameter (`azlin.node=`, the preferred form), as the file, as provider user-data, or as an `AZLINESP` volume image (`esp`) for servers without a metadata service; never as a URL; plus `boot.txt` (how to boot it for the chosen `--boot`). `--replaces` marks the ticket as the replacement for a server | W `ctl`, `ops`, secrets repo |
| `list` | `[--pending] [--dc <dc>] [--role storage\|voter]` | every server: pending ones first (join requests with fingerprint, inventory, claimed datacenter, burn-in progress), then approved ones with roles, disks by state, last report, release | R `ctl`, `fleet`, `tele` |
| `show` | `<id>` | one server: hardware report, configuration check, key fingerprint, connection string, burn-in records, roles, disks | R `ctl`, `fleet`, `tele` |
| `approve` | `<pending id> --role storage\|voter\|storage,voter [--fingerprint <fp>] [--replaces <id>] [--weight <w>]` | **the trust step**. AzCtl shows the fingerprint the server printed on its console and the one in its join request; they must match (typed, or `--fingerprint`). It then signs a map epoch adding the server with the map key (Touch ID). The node receives its database tokens sealed to its key through the endpoints document, opens WireGuard peering and gets shards; rebalancing follows | R `fleet`; W `ctl` (epoch) |
| | on an approved server: `--role <roles>` | changes its roles: adds or drops the voter role (Raft membership changes one voter at a time) | W `ctl` |
| | `--replaces <old>` | the new server takes the old one's slot. AzCtl asks whether to adopt the old data disks (if they are in it) or wipe them | W `ctl` |
| `reject` | `<pending id>` | refuses a pending server (a failed burn-in, an unknown machine): its join code is spent, it is never offered again, and the node shows "rejected" on its console and powers its disks down | W `ctl` |
| `drain` | `<id>` | every disk of the server drains: its shards move away while it still serves reads (a signed epoch) | W `ctl` |
| `retire` | `<id> [--force]` | after a drain, the server leaves the map (signed). `--force` for a dead server: its shards are rebuilt from the others | W `ctl` |
| `maintenance` | `<id> --for <duration>`, `<id> --end` | planned downtime: the server is `maintenance`, not `down`, so no repair starts for its shards (a signed config row) | W `ctl` |
| `reset` | `<id> [--hard]` | a reset through the provider's API (software; `--hard` cuts power) | provider API |
| `rescue` | `<id>` | boots the server into the provider's rescue system | provider API |
| `profile` | `list`, `capture <capture.sh output>`, `register [<slug>]` | hardware profiles: list them with their servers, make one from the capture script's output, register checked-in ones | R/W `rel` |

- **Before approval** a server has nothing: no peering, no shards, no vote, no secrets, no database tokens.
- A disk added to a approved server joins automatically after burn-in; it needs no approval.
- Exit 1 when the fingerprints differ, the join code is unknown or expired, or the server is not pending.

---

## 5. `azctl disk`: disks, repair, scrub, where data lies

GUI: **Servers › Disks**.

| Verb | Arguments and flags | What it does | R / W |
|---|---|---|---|
| `list` | `[--server <id>] [--state <state>] [--smart] [--worst-first]` | every disk: state (`new`, `burn-in`, `in`, `draining`, `out`, `failed`), fill, SMART, the monitoring verdict, burn-in and drain progress, "safe to pull" | R `fleet`, `tele` |
| `burnin` | `<disk> [--abort]` | runs burn-in again (new disks of approved servers start it themselves); `--abort` stops it and the disk stays untested | W `fleet` |
| `drain` | `<disk>` | moves every shard off a disk so it can be pulled; the metadata group changes its state, no map key needed | W metadata group |
| `return` | `<disk>` | a drained, healthy disk goes back `in` | W metadata group |
| `replace` | `<serial> [--dead]` | the disk drains (`--dead`: out at once) and the new disk in the server's newest report is enrolled (burn-in follows) | W metadata group |
| `rescan` | `<server>` | picks up disks that appeared since boot | wg0 |
| `compact` | `<disk> [--abort]` | rewrites a disk's volumes (fragmentation): its placement groups are read through parity and written to substitutes meanwhile | W metadata group |
| `scrub` | `<disk> [--deep]` | the light round again, or a deep run (every byte against its hashes) | wg0 |
| `repair` | `status`, `now [--disk <d>\|--pg <p>]`, `pause [--for 4h]`, `resume` | the placement-group engine of every server: backlog by priority, bytes left, rate, ETA; run a pass now; pause (it ends by itself) | R `tele`; wg0 |
| `locate` | `<object\|pack\|disk>` | where data lies: every shard's disk, server and datacenter, the spread against the rule, the off-site copy. The proof after a test upload that the data landed apart and is backed up | R metadata group |
| `verify` | `[--account <id>] [--space <id>] [--sample <n>]` | reads objects end to end and compares them with their recorded hashes (D49) | R metadata group |

Exit 1 from `locate` when a pack breaks the rule or misses shards, from `verify` when an object does not match.

---

## 6. `azctl map`: the cluster's shape

GUI: **Servers › Map**.

| Verb | Arguments and flags | What it does | R / W |
|---|---|---|---|
| `show` | `[--epoch <n>]` | the published epoch, the draft, servers and disks by state, storage classes and their re-encoding, seeds, names, linked regions | R `ctl`, `fleet` |
| `export` | `[--epoch <n>]` | the desired state as JSON on stdout | R `ctl` |
| `edit` | | opens the draft in `$EDITOR`; it is checked on save | local draft |
| `set` | `<path> <value>` | one change to the draft, e.g. `map set classes.standard.k 6`, `map set datacenters.ams1.state out`, `map set seeds s1,s4,s7` | local draft |
| `import` | `<file.json>` | the draft from a file | local draft |
| `draft` | `[--discard]` | shows the draft, or throws it away | local draft |
| `plan` | `[--link-mbps <n>]` | **the dry run**: the difference to the published epoch; the moves, bytes and time; what the layout survives; the burn-in gate; re-encoding work for class changes; the DNS records it would write. It refuses a class whose rule cannot survive its failure domain. It prints the draft's hash | R `ctl`, `fleet` |
| `apply` | `[--draft-hash <h>] [--dry-run]` | signs the draft as the next epoch with the map key (Touch ID), writes it to `ctl`, pushes it to every node over `wg0`, then makes DNS match (the seeds' A/AAAA and TXT, the fallback name, reverse DNS) through the typed DNS provider. `--draft-hash` refuses any other draft than the one planned. With no change to sign, it only checks DNS and fixes drift | W `ctl`; DNS provider |
| `progress` | `[--classes]` | how far the newest epoch has spread; rebalancing; per class, the re-encoding's progress (it runs on the nodes, throttled): packs left, bytes, ETA, paused or running | R `tele`, metadata group |
| `reencode` | `pause <class>`, `resume <class>` | pauses or resumes a class's re-encoding (a signed config row) | W `ctl` |
| `azctl cluster create` | | AzCtl's "New cluster": the eight databases (empty; each writer migrates its own), the map key in the Keychain, the cluster's root key, next map key and approver recovery key saved as a recovery-kit PDF (never uploaded), the genesis map with an empty server list, and the DNS TXT records. Approving the first server then makes it storage and the first voter (architecture 2.2, 2.19) | W all databases, `ctl`; Keychain; DNS provider |
| `azctl meta recover` | `<surviving voter>` | break glass after a voter majority is lost for good: shows the last heartbeats and the provider's status, then, after the operator confirms, signs (map key, Touch ID) that the surviving voter is now the whole group; a restore epoch tells devices to send again what was committed after its last entry (architecture 2.4) | W `ctl` (signed epoch), metadata group |
| `azctl meta skip` | `<index> [--cluster] [--dry-run]` | an entry that stops every server which tries it is passed over for good, and what it wrote is lost: first every server says how it stands to the entry, then the order, signed with the map key (Touch ID), goes to each of them; if it did not reach all, the same command goes on (architecture 2.4) | W metadata group |
| `azctl meta retry` | `<index> [--cluster] [--dry-run]` | the servers that an entry stopped try it again, for a fault that is gone, such as a broken disk; refused as soon as one server has the order to pass it over | W metadata group |

**The desired state**:

```json
{
  "cluster": "eu1",
  "datacenters": [
    { "id": "fra1", "provider": "colo-b", "metro": "fra", "state": "in" },
    { "id": "fra2", "provider": "colo-c", "metro": "fra", "state": "in" },
    { "id": "fra3", "provider": "colo-a", "metro": "fra", "state": "maintenance" }
  ],
  "servers": [
    { "id": "s1", "dc": "fra1", "key": "pk-5xq7k...m2a", "roles": ["storage", "voter"], "weight": 1000 }
  ],
  "rule": { "max_per_dc": 2, "max_per_server": 1, "whole_dc": true, "whole_server": true },
  "classes": [
    { "name": "standard", "k": 4, "m": 2, "rule": "default" },
    { "name": "wide", "k": 6, "m": 3, "rule": { "max_per_dc": 3, "max_per_server": 1 } }
  ],
  "seeds": ["s1", "s4", "s7"],
  "names": { "primary": "storage.azlin.io", "fallback": "storage.example.net" },
  "regions": [
    { "cluster": "us1", "anchors": ["h-41ac...09e"], "connect": "azlin://198.51.100.20:12611/pk-...?map=h-41ac...09e" }
  ]
}
```

- **Shorthands**: a rule may be written `"6/6"` (`max_per_dc/max_per_server`), a class `"4+2 6/6"`, so
  `azctl map set classes.standard "4+2 6/6"` works.
- **Datacenter states**: `in`; `out` (its shards are rebuilt elsewhere, as during a datacenter outage); `maintenance`.
- **Region links** need both operators: each side's `map apply` signs the other's anchors.
- **Disk states** of approved servers are not in the desired state. The metadata group keeps them (section 5).

---

## 7. `azctl db`: the eight control databases

GUI: **Settings › Databases**.

| Verb | Arguments and flags | What it does | R / W |
|---|---|---|---|
| `status` | | per database (`ctl`, `rel`, `ops`, `accounts`, `biz`, `fleet`, `tele`, `bulk`): the endpoints document's epoch, primary and fallbacks, reachability from AzCtl and from each node, size, row counts per table, token ages | R all |
| `create` | `[--provider turso\|sqld]` | a new environment: creates the eight databases (Turso API or sqld namespaces), applies their schemas, mints tokens, and signs the first endpoints document with the map key | W all |
| `migrate` | `[--db <name>] [--dry-run]` | applies schema migrations, per database or all | W the database |
| `endpoints` | | the current signed endpoints document (tokens shown only as "sealed to N nodes") | R `ctl` |
| `rotate` | `<db>\|--all [--roots <file.pem>] [--grace 24h]` | new tokens, and new TLS roots with `--roots`. AzCtl signs a new endpoints document (map key, Touch ID) with the tokens sealed to each node, pushes it over `wg0` to every node it reaches and writes it into the old `ctl`; nodes pass it on. Each node tests the new tokens (a read, and a write of its own row) before it switches, and keeps the old ones if the test fails; the command shows which nodes have switched. After the grace period, once every node has switched, the old tokens are revoked | W `ctl`; wg0 |
| `move` | `<db> --to <url> [--from-export <file>] [--grace 24h]` | creates the database at the new place, copies the data (or loads an export), signs a new endpoints document with the new URL as primary and the old one as a read-only fallback, distributes it as `rotate` does, then deletes the old one after the grace period | W the database, `ctl` |

- The endpoints document never travels only through the database being changed.
- The update path needs only `rel` and `ctl`, read-only.

---

## 8. `azctl config`: settings

GUI: **Settings**, **Setup**.

| Verb | Arguments and flags | What it does | R / W |
|---|---|---|---|
| `show` | `[<key>]` | the signed cluster settings (`node_config`) and this computer's settings | R `ctl` |
| `set` | `<key> <value\|-> [--now] [--dry-run]` | a cluster setting, as a row signed with the operator key (`-` reads the value from stdin, for logins). Nodes check the signature and pick it up on their next read; `--now` pushes it over `wg0`. A sealed value (a login) is sealed per node | W `ctl` |
| `unset` | `<key>` | removes a setting (signed) | W `ctl` |
| `local` | `get <key>`, `set <key> <value>` | this computer: the default environment, the secrets repo, the default cluster | local file |
| `init` | | first-time setup of this computer: the Keychain identities (map key, operator key, WireGuard key, the secrets repo's age identity, its printed backup), the secrets repo layout, the first providers | Keychain, secrets repo |
| `provider` | `types`, `list`, `add <name> --type <type> --set field=value...`, `set <name> --set field=value...`, `remove <name>`, `status` | the environment's providers: each a name, a type and that type's fields. Secret fields go to the secrets repo (`--set field=-` reads from stdin). `status` lists each provider's servers next to ours | secrets repo |

**Cluster settings**:

| Key | Values | Meaning |
|---|---|---|
| `signup` | `paid`, `free`, `invite` | the signup policy that `price_list` returns (default `invite` on a new self-hosted cluster) |
| `offsite.login` | a login, sealed to each node | the off-site copy's account |
| `offsite.target` | a WebDAV URL | at another provider than the servers' |
| `delete_rate_per_10s` | a number | the per-account delete throttle (D42) |
| `repair.budget` | a percentage of disk time | how much repair may use while users are served |
| `dns.forget` | a name | a name the nodes stop answering from a stale cache |
| `canary.account` | an account id | the canary's account |
| `retention.default` | days | the free retention (D38) |

---

## 9. `azctl release`: releases, rollouts, Azlin's services

GUI: **Releases & Images**.

| Verb | Arguments and flags | What it does | R / W |
|---|---|---|---|
| `prepare` | `<tag>` | commits `releases/<tag>/release.toml` (the release decisions every manifest of the tag carries) and tags the commit | git |
| `list` | | the images in `rel`, newest first, with state and approvals | R `rel` |
| `import` | `<CI run\|directory>` | a CI artifact into staging, checked: checksums, the manifest, commit = tag, inputs | local |
| `reproduce` | `<slug>` | the local build at the tag against CI's artifact; signing needs identical bytes (D59) | local |
| `sign` | `<slug> [--dev]` | every check again, then the signature with the release key (Touch ID) | local |
| `upload` | `<slug>` | the signed image's chunks into `rel`, then its rows | W `rel` |
| `verify` | `<slug>` | everything read back as a node reads it | R `rel` |
| `activate` | `<slug>` | a verified image goes live after a paired phone approves | W `rel` |
| `media` | `<profile> <version> [--iso\|--usb\|--pxe]` | a new server's boot media from `rel`, checked against the signed manifest. `--pxe` gives a kernel and an iPXE line. `node.json` is never fetched from a URL: it goes on the kernel line (`azlin.node=`), into a provider's user-data or onto an `AZLINESP` volume (`server join-code`) | R `rel` |
| `push` | `<node> <slug>` | the signed image straight to a node over its admin port on `wg0` (a fix while the control databases are unreachable) | wg0 |
| `retire` | `<slug>` | no node may be told to run it | W `rel` |
| `gc` | `[--apply]` | the chunks no node can need (a plan unless `--apply`) | W `rel` |
| `rollout` | `start <version>`, `halt`, `resume`, `status` | sets `desired_release` canary first, one server at a time, behind the health gate; waits for each to come back on the new release and soak. `halt` freezes every rollout | W `ctl` (signed config) |
| `rollback` | `<version> [--permission <file>]` | every server back to a published release at once. Below a node's floor only with a signed downgrade permission | W `ctl` |
| `allow-downgrade` | `<version>` | signs that permission (release key) | local |
| `service` | `<name> <version>` with `<name>` = `meet`, `payments`, `push-relay`, `prober` | deploys one of Azlin's operator services: `meet` as a Worker on Azlin's Cloudflare account through the typed provider; the others to their machines over SSH | provider API, SSH |

---

## 10. `azctl keys`: keys, secrets, phones

GUI: **Keys**.

| Verb | Arguments and flags | What it does |
|---|---|---|
| `status` | | the presence and age of every key and secret, and what rotates when (never a value) |
| `list` | `[--env <env>]` | the secrets repo's entries and the Keychain's keys, by name |
| `get` | `<path>` | one value from the secrets repo, e.g. `live/providers/<provider>.token` |
| `set` | `<path> [-]` | sets a value (`-` reads from stdin) |
| `edit` | `<file>` | decrypts a file into `$EDITOR` and encrypts it again on save; plaintext never stays on disk |
| `recipients` | `list`, `add <age public key>`, `remove <key>` | who can open the secrets repo |
| `push` | `<service> --host <ssh target>` | installs a service's secrets onto its machine as root-readable files: `prober`, `payments`, `push-relay` |
| `rotate` | `map` | the map key's next generation, which the root key vouches for; it signs the newest maps and all price lists again (Touch ID) |
| | `operator` | the operator key; every signed config row is re-signed |
| | `release` | the release key, with its 2-of-3 shares |
| | `payments` | the payments key: the new public half goes into `ctl` signed with the map key; the service switches; entitlements signed by the old key stay valid until they expire |
| | `issuer --year <yyyy>` | the blind-token issuer keys of every tier for a year, into the secrets repo (then `keys push payments`) |
| | `wireguard` | the operator's WireGuard key; the nodes learn the new public half through signed config |
| `rebuild` | `release --from-shares` | a release key rebuilt from two of its three shares |
| `pair` | `[list\|forget <device id>]` | pairs a phone in person: a QR code, then the same six digits on both screens. Pairing gives no rights |
| `approvers` | `list`, `add <device>`, `remove <device>`, `replace <old> <new>`, `sign-next` | the phones that approve release activations. Changes are signed by two of: this computer's release key, the offline next key, a current approver; never the last one removed |

Escrow keys are the customers', never the operator's: no `keys` verb touches them.

---

## 11. `azctl backup`: the off-site copy and the control databases

GUI: **Backups**.

| Verb | Arguments and flags | What it does | R / W |
|---|---|---|---|
| `status` | | the off-site copy per node: lag, what it copied, the last error, a restore's progress; the control-database exports: the last one, the schedule | R `tele`, wg0 |
| `export` | `[--db all\|<name>,...] [--offsite]` | every table of the chosen databases, compressed and encrypted to the secrets repo's recipients; `--offsite` also into the off-site copy | R all |
| `schedule` | `[--at 03:30] [--off]` | runs `export --offsite` every day on this machine | local |
| `drill` | `[--from <file>]` | opens an export into an in-memory SQLite and checks every table's rows against the export's digests | local |
| `restore-db` | `<file> --to-env <env>` | loads an export into the databases of a fresh environment | W the target |
| `repair` | `<object\|pack>` | puts back a pack's shards that no longer read, from its range in the off-site copy | wg0 |
| `restore-server` | `--node <new> [--wait]` | writes every live object of the copy into a new server through its normal write path; with `--wait`, every space it wrote is announced to its devices | wg0 |
| `announce` | `<restore id>` | announces a restore (signed, one epoch up), so devices take the older repository head they meet as the restore | W metadata group |

Exit 1 when a drill or a restore has a failed entry.

---

## 12. `azctl account`: accounts, abuse, legal

GUI: **Customers**.

Accounts are pseudonymous: ids, kinds, quotas and states, never names or addresses.

| Verb | Arguments and flags | What it does | R / W |
|---|---|---|---|
| `list` | `[--state <state>] [--kind <kind>]` | accounts with kind, quota, use, state, region | R metadata group |
| `show` | `<id>` | one account's timeline: entitlements, state changes, lockdowns, restores, member and device changes, revocations, replicas | R metadata group |
| `incidents` | `[--days 7]` | lockdowns, revocations, restores and token reuse across all accounts, and the opt-in client error counts | R metadata group, `tele` |
| `invite` | `[--kind personal\|family\|team\|business] [--quota <size>] [--expires 14d]` | for `invite` clusters (and the operator's own accounts): prints the new account's id and an invite link `https://azlin.io/i/<id>#<secret>`; its entitlement is signed with the payments key | W metadata group |
| `lock`, `unlock` | `<id> --reason <text>` | the account reads but cannot write, or back | W metadata group |
| `ban`, `unban` | `<id> --grace 14d --reason <text>` | its links stop at once, it reads (never writes) until the grace ends, then it locks | W metadata group |
| `revoke` | `<id> --device <d>\|--member <m>` | revokes a device or a member at once | W metadata group |
| `hold` | `<id\|space> --until <date> --request <id>`, `--release` | a legal hold from an authority request | W metadata group |
| `archive` | `list`, `export <id> --to <dir>`, `verify <dir>`, `release-live <id>`, `import <id> --from <dir>` | the cold archive of accounts locked unpaid past their read-only time: the review list, an export of the ciphertext to an offline disk, its verification, dropping the live copy after a verified export (a move, not a deletion), and bringing it back | R/W metadata group |
| `replica` | `add <space> --region <cluster> [--sync]`, `drop <space> --region <cluster>`, `status <space>` | a space's replica in a linked region | W metadata group |
| `promote` | `<space\|account> --region <cluster>` | **failover**: the replica becomes the writing region (signed; never automatic) | W both regions |
| `move` | `<id> --group <g>` | moves the account to another metadata group: a signed map epoch marks it moving, its writes pause while its rows are copied and checked, reads go on, then the next epoch names the new group; a stopped move resumes from the epoch it reached | W `ctl` (map epochs), both groups |
| `link` | `block <link id\|url>`, `unblock <link id>`, `list` | blocks a public link; nodes refuse it | W `ctl` |
| `content` | `list`, `show <id>`, `add`, `decide <id> --action <...>` | content reports (DSA): the open ones, one with its evidence, a report received by letter, the decision | R/W `ops` |
| `request` | `list [--all]`, `show <id>`, `add`, `respond <id>` | requests from police, prosecutors and courts: deadline first, what we hold for each id of the scope (pseudonymous ids, sizes, coarse times), the decision and what was handed over (D50) | R/W `ops` |
| `delete` | `<id>` | deletes an account. A customer deletes their own account with a signed `account_delete` (architecture 5.17: a 14-day cool-off, then the purge); this verb is for the operator's own test and canary accounts on `live`, and for a court order, recorded through `request respond` | W metadata group |

---

## 13. `azctl money`: prices, payments, vouchers, finance

GUI: **Prices** (a table of the tiers to create, edit and retire), **Finance**. The rules behind these commands
(the price table's validations, notices, refunds, tax) are in
`iso/docs/PRICES.md`; this section lists the commands only.

| Area and verb | Arguments and flags | What it does | R / W |
|---|---|---|---|
| `prices show` | | the active price table, every signed version, the scheduled changes, the draft | R `ctl`, `ops` |
| `prices add` | `<tier> --quota <q> --period <p> --price <cur>=<amount>...` | adds a tier to the draft of the next table | R/W `ops` |
| `prices set` | `<tier> <field> <value>` | changes a tier in the draft (a price in one currency, the period, active) | R/W `ops` |
| `prices retire` | `<tier>` | retires a tier in the draft; customers who have it keep it until a scheduled change | R/W `ops` |
| `prices discard` | | throws the draft away | W `ops` |
| `prices plan` | `[--from <date>]` | the difference between the draft and the active table, in each currency, and which existing customers a change would touch | R `ctl`, `ops` |
| `prices apply` | `[--from <date>]` | signs the draft as the next version with the map key (Touch ID), for new customers from `--from` | W `ctl` |
| `prices schedule` | `--from-version <n> --to-version <m> --effective <date>` | moves one version's customers to another's prices after the notice (signed) | W `ctl` |
| `payments list` | `[--all] [--days <n>]` | reversals of the last days (open first) with their checkouts; `--all` every kind | R `biz` |
| `payments show` | `<event id>` | one event, its checkout, the checkout's other events, its mandate's reversals | R `biz` |
| `payments accept` | `<event id>` | records that a reversal's loss is accepted | W `biz` (through the payments service) |
| `payments stop-mandate` | `<event id>` | no more period tokens for that mandate | W `biz` |
| `payments case` | `[<account key> [--order <order>]]` | a customer wants money back: his drive with its hours and bytes, his order, what can go back | R `biz`, `accounts`, `ctl` |
| `payments refund` | `<event id> [--amount <amount>] [--account <account key>]` | refunds a payment at its provider, once per payment; without an amount the order ends, and its months with it | W `biz`, `accounts`; provider |
| `payments settle` | `<event id> --eur <amount>`, `import <provider> <report file>`, `unsettled` | the euros a payment in another currency became, from a settlement report | W `biz` |
| `cash` | `list`, `activate <code>`, `reject <code>` | cash by post: a customer's activation code | W `biz` |
| `vouchers` | `list`, `issue --tier <tier> --count <n> --out <file.pdf>` | voucher codes (only hashes stored) and a printable PDF of QR codes | W `biz` |
| `finance` | `summary`, `ustva <period>`, `oss <quarter>`, `zm <quarter>`, `datev <year>`, `journal`, `evidence`, `rates`, `deadlines`, `costs`, `assets <year>`, `invoice`, `book`, `ledger <year>`, `yearend <year> [--post]`, `ebilanz <year>`, `annual <year>`, `deposit <year>`, `export <year>`, `jurisdictions`, `submit <filing> [--dry-run]`, `project`, `post`, `filed`, `settings` | Azlin's own books and taxes: revenue and VAT by month and country, the German and EU returns, the DATEV export, the year-end, ELSTER submission, the cost and revenue projection | R/W `biz`, `ops` |

Writes to `accounts` and `biz` go through the payments service, the only writer of those two databases. `money` asks
it over its admin interface.

---

## 14. Developer commands (never needed to run a cluster)

| Command | Verbs | What it does |
|---|---|---|
| `azctl dev` | `up [--processes\|--vms] [--servers <n>] [--dcs <n>]`, `down`, `status`, `logs`, `node stop\|kill\|start <n>`, `disk add\|evacuate`, `restart`, `stack`, `keys`, `use-local`, `use-default`, `open-azdrive`, `settings`, `jwt` | the local stack: the databases (sqld), the nodes as processes or QEMU VMs, the payments service with provider fakes, the prober, the meet service; what a client needs to reach it; pointing this computer's apps at it and back |
| `azctl test` | `e2e`, `chaos`, `soak`, `load`, `sim`, `kernel`, `gui`, `cli`, `client`, `purchase`, `money`, `contract`, `providers`, `drill` | the suites against the running local stack: end to end, the fault catalogue with its invariants, hours of random faults, tenant mixes with noisy neighbours at one scale factor (`load --mix <file> --neighbour L1 --scale 1/50`), the deterministic simulation, every kernel target in QEMU, the apps' suites, every operator command's exit code, the client crate, the purchase and money flows in the providers' sandboxes, the `prices` contract with AzDrive, the provider API fixtures, and the growth drills (one server to three datacenters) |
| `azctl build` | `binaries`, `image <slug>`, `fetch`, `check-inputs`, `bump-kernel` | local builds of the binaries and images; the pinned inputs into the cache; newer kernels of the pinned series and their CVEs |
| `azctl trial` | `report` | the trial environment's exit checklist |

---

## 15. From today's commands to these

| Today | Target |
|---|---|
| `init` | `config init` |
| `config` | `config local` (this computer); cluster settings are `config set` |
| `schema` | `db create`, `db migrate` |
| `block` | gone: blocks no longer exist (one metadata group) |
| `node` (`add`, `list`) | `server join-code`, `server list` |
| `node logs` | `logs --node`, `logs boot` |
| `node token` | gone: tokens arrive sealed after approval; `db rotate` |
| `node provision`, `node replace`, `node move` | `server join-code --replaces`, then `server approve --replaces` |
| `node set-site`, `node sync-datacenters` | the datacenter in the join code; `map set` |
| `node reset`, `node rescue` | `server reset`, `server rescue` |
| `bucket` (`create`, `list`, `set`, `delete`) | gone as an operator task: buckets belong to accounts and regions in the metadata group |
| `bucket move`, `bucket sweep` | `account replica add`, then `account promote`, then `account replica drop` |
| `key`, `creds` | gone: no S3 |
| `dev` | `dev` |
| `test` (`e2e`, `chaos`, `soak`, `gui`, `client`, `kernel`, `sim`, `cli`, `purchase`, `money`, `contract`, `providers`) | `test`, same verbs |
| `test differential`, `test s3tests`, `test warp`, `test overflow` | gone: no S3, no overflow store |
| `build` | `build` |
| `revoke` | `account revoke` |
| `node-config` | `config set`, `config show` |
| `status` | `ping` |
| `logs` | `logs` |
| `report` | `logs report` |
| `disks` (SMART table) | `disk list --smart --worst-first` |
| `site` | `map set datacenters...` and `map apply`; the image per site is the server's profile |
| `disk` (`status`, `life`, `burnin`, `evacuate`, `rebalance`, `rescan`, `replace`, `compact`) | `disk list`, `disk burnin`, `disk drain`, automatic rebalancing, `disk rescan`, `disk replace`, `disk compact` |
| `disk add`, `disk state`, `disk weight` | disks of approved servers join after burn-in; `disk drain` / `disk return`; weights in `map set servers.<id>.weight` |
| `map` (`show`, `init`, `rule`, `dc-add`, `plan`, `apply`, `progress`, `draft`) | `map show`, `map edit` / `map set` / `map import`, `map plan`, `map apply`, `map progress`, `map draft` |
| `map key` | `keys rotate map`; created by `config init` |
| `server` (`add`, `status`, `confirm`, `drain`, `remove`, `list`, `adopt`) | `server join-code`, `server show`, `server approve`, `server drain`, `server retire`, `server list` |
| `profile` | `server profile` |
| `repair` | `disk repair` |
| `check` | `ping --check` |
| `scrub` | `disk scrub` |
| `capacity` | `ping --stats`; the capacity gate on the Prices page (`money prices show`) |
| `connections` | `ping --stats` (active clients per node) |
| `net` | `ping`; DNS is checked by `map apply` |
| `speed` | `ping --speed` |
| `selftest` | `ping --write` |
| `reports` (DSA) | `account content` |
| `payments` | `money payments`, `money cash` |
| `prices` | `money prices` |
| `drives` (`bans`, `ban`, `unban`, `delete-objects`) | `account ban`, `account unban`; objects behind a reported link: `account link block`, then the account's own deletion rules |
| `archive` | `account archive` |
| `finance` | `money finance` |
| `authority` | `account request` |
| `audit` | `logs audit` |
| `trace` | `logs trace` |
| `locate` | `disk locate` |
| `watch` | `watch run` |
| `alerts` | `watch alerts`, `watch rules`, `watch test`, `watch mute`, `watch silence` |
| `secrets` (`init`, `edit`, `get`, `set`, `list`, `add-recipient`, `status`, `issuer-keys`) | `config init`, `keys edit`, `keys get`, `keys set`, `keys list`, `keys recipients add`, `keys status`, `keys rotate issuer` |
| `secrets push` | `keys push <service> --host` (no Workers in the storage layer) |
| `secrets rotate token-master`, `secrets rotate node-admin`, `secrets anchor` | gone: no token master, no admin tokens; WireGuard and the signed map replace them |
| `providers` | `config provider` |
| `lb` | gone: no load balancer; `map apply` keeps DNS |
| `dns` (`rdns`, `failover`, `check`) | `map apply` (reverse DNS, the fallback name) |
| `dns stale`, `dns forget` | `logs --node` shows stale names; `config set dns.forget <name>` |
| `vswitch` | gone: node-to-node traffic runs inside WireGuard |
| `firewall` | gone: the node's firewall is always on and needs no provider firewall in front |
| `cert` | gone: nodes use no certificates |
| `release` (`prepare`, `allow-downgrade`, `key`) | `release prepare`, `release allow-downgrade`, `keys rotate release`, `keys rebuild release` |
| `image` (`list`, `import-ci`, `reproduce`, `sign`, `upload`, `verify`, `activate`, `push`, `media`, `retire`, `gc`) | `release list`, `release import`, `release reproduce`, `release sign`, `release upload`, `release verify`, `release activate`, `release push`, `release media`, `release retire`, `release gc` |
| `pair` | `keys pair` |
| `approvers` | `keys approvers` |
| `rollout` | `release rollout` |
| `rollback` | `release rollback` |
| `incident` (`drive`, `list`) | `account show`, `account incidents` |
| `link` | `account link` |
| `overflow` | gone: no overflow store on an external S3 |
| `canary` | `watch run --canary` (the prober writes and reads back through the protocol) |
| `offsite` (`status`, `repair`, `restore`, `announce`) | `backup status`, `backup repair`, `backup restore-server`, `backup announce` |
| `backup` (`export`, `schedule`, `drill`, `restore`) | `backup export`, `backup schedule`, `backup drill`, `backup restore-db` |
| `verify` | `disk verify` |
| `trial` | `trial` |
| `voucher` | `money vouchers` |
| `jwt` | `dev jwt` (local sqld only) |

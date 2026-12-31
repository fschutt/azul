# azctl --json: the machine contract

`azctl --json <command>` prints ONE JSON document on stdout instead of the text a person reads.
azctl is a library (`iso/crates/azctl`, `azctl::run(args, Io)`) with a thin command line in front of
it, and the AzCtl GUI (`apps/azctl`) links the same library: it runs `--json --env <env> ...` in its
own process, one run per job with writers of its own, and reads the document the run writes. The
documents are the serialization of the library's structs: every command builds its struct first and
renders the text a person reads from it, so the two never drift. For `status`, `image list` and
`alerts silence list` the GUI skips the JSON altogether and calls the library typed
(`azctl::api::status | images | silences`), which answers the same structs (`StatusDoc`,
`ImagesDoc`, `SilencesDoc`), or the error document's fields (`azctl::api::Failure`); a document of
these commands reads into those structs, missing fields as their default. No azctl binary has to be
installed for the GUI; what must outlive a job (the local environment's servers, the scheduled jobs)
starts the GUI itself as `AzCtl --cli <args>`.

A run of the library never ends the process and never prints past its `Io`: help and usage errors
come back as exit codes, and a run's variables, `--json` state and HTTP client are its own. A run
stopped by its cancel flag (the GUI's Cancel) returns 130, as an interrupted CLI run does: a command
that only reads is dropped and prints no document; a command that changes something finishes the
step it is in, ends itself at its next checkpoint and prints its error document (`kind` `failed`,
the message ending in `cancelled`; `completed` and `next` say what it had changed and what finishes
it) before it returns 130. The server roles (`token`, `lb`, `proxy`, `acme-mock`, `pay-sandbox`) run only in a
process of their own.

Contract version: **1** (the `contract` field of every document). Fields may be ADDED in version 1;
renaming or removing one, or changing its type, bumps the contract.

Not written out here yet: the documents of the v1 storage commands (`map ...`, `server ...`, `disk replace |
state | weight`, `offsite repair | restore`, `backup export | restore`, `cert setup | retire-shared`) and of the payment commands merged on
2026-10-17 (`payments unsettled | settle`, `prices rates`). They follow the same envelope and action rules; the
AzCtl app's fixtures (`apps/azctl/fixtures/map-show.json`, `map-plan.json`, `map-apply-plan.json`,
`server-status.json`, `disk-replace-plan.json`, ...) are real examples of their shapes, and the structs in
`iso/crates/azctl/src/ctl/` are the definition.

## The rules

- **One document on stdout.** Progress for a person (what a long command is doing) goes to stderr
  under `--json`, one line at a time; stdout carries nothing but the document.
- **Streaming commands** (`logs --follow`, `verify --loop`) print JSON LINES: one document per line,
  each a complete envelope.
- **Errors** are a document too, with a nonzero exit:
  `{"contract":1,"command":"status","env":"dev","at":1759900000,"error":{"kind":"unreachable","message":"..."}}`.
  Exit 2 for `usage` errors, 1 for every other kind.
- **A run that stops halfway** says what it changed: its error carries `completed` (the steps
  done, in order) and `next` (the command that finishes it from there), both absent when nothing
  changed. The kind is still the cause's:
  `{"error":{"kind":"unreachable","message":"stopped halfway; ...","completed":["registered node n5 ..."],"next":"azctl node provision ..."}}`.
- **Findings are not errors.** A command that ran and found problems (`verify`, `selftest`,
  `overflow drill`, `speed` with a failed target) prints its normal document and exits 1. Only a
  document with a top-level `error` means the command itself failed. An action that ran but not
  whole (a delete where some keys failed, a test message no channel took) is the same kind of
  finding: its document has `"degraded": true`, its text ends `done in part` and then lists its
  warnings, and the run exits 1.
- **Secrets from stdin.** `secrets set <path> -`, `block remote-set --secret-key -`, `overflow up
  --secret-key -` and `node add --token -` read the secret from stdin for a person; under `--json`
  a `-` is a `usage` error (see the next rule).
- **No prompts.** Under `--json` azctl never reads stdin: a command that would ask
  ("costs money", "wipes its disks", the LIVE guard) fails with kind `needs_confirmation` unless
  `--yes` is given. `--dry-run` never asks.
- **Plan, confirm, run.** Every paid or destructive command takes `--dry-run` and answers with an
  ACTION document whose `dry_run` is true and nothing changed. The GUI shows `summary`, `steps`,
  `warnings` and `costs_money`, asks the operator, then runs the same arguments with `--dry-run`
  replaced by `--yes`; that run answers with the same action document, `dry_run` false and `done`
  true.
- **Secrets never appear** in a document (no tokens, keys, passwords, PEMs) - except the one-time
  outputs of `key create`, `creds` and `voucher issue`, which exist to show them once, and the
  local environment's test drives (`dev keys`, `dev drive create`), whose S3 secret and drive token
  appear only with `--show-secrets` (otherwise they read `"********"`). Commands that print a secret
  for a person (`secrets get`, `jwt`) refuse `--json` (kind `refused`); a release key's share is never in a
  document (`release key new` writes share C to `--share-c` under `--json`). azctl
  reads secrets from the keychain and the secrets repo as it always does.
- **Every command answers with a document under `--json`.** A command without a document of its
  own prints `{"exit": <code>}` in the envelope (`test ...`, `build ...`,
  `bucket move`, `site drain`, `release prepare`, `secrets init | edit | push`); one whose
  text has no structure prints `{"text": "..."}` (`site status`); the small mutating commands
  (`config set`, `bucket create | set | delete`, `key revoke`, `node add`, `node-config`, ...) answer
  with an action document with `done` true.
- Times are unix seconds (`*_at`), durations `*_secs` (integers) or `*_ms` (floats), sizes `*_bytes`
  (integers), rates `*_bytes_per_sec` (floats), shares `fill` (0..1, may exceed 1).

## The envelope

Every document - result, action, error, and every JSON line - starts with:

| field | type | meaning |
|---|---|---|
| `contract` | integer | 1 |
| `command` | string or null | the subcommand path, `"status"`, `"rollout status"`, `"node provision"`; null when the arguments did not parse |
| `env` | string or null | the environment the command ran against (`dev`, `trial`, `live`); null when unknown |
| `at` | integer | when the document was made |

The command's own fields follow at the same level.

## Error kinds

| kind | meaning | what the GUI says |
|---|---|---|
| `usage` | the arguments did not parse (exit 2) | the message (clap's) |
| `needs_confirmation` | the command would ask; run it with `--dry-run` first, then `--yes` | the question |
| `no_environment` | the dev environment is not running | the local environment is stopped: its Start button (the sidebar's light, the Local environment page) |
| `not_configured` | no Turso URL, no secrets repo, a secret missing | the message names what is missing |
| `not_found` | no such block / node / bucket / drive / report / link / release | the message |
| `refused` | a precondition holds the action back (rollouts halted, the gate closed, already there) | the message |
| `host_key` | the rescue system of a server shows an SSH host key that its provider does not name; no secret was sent, and the server waits | the message as a question with the fingerprint; yes runs the same command with `--host-key <fingerprint>` |
| `unreachable` | Turso, a node, a provider or the dev process did not answer | the message |
| `denied` | Turso or a provider refused the credentials (401 / 403) | the message |
| `failed` | anything else | the message |

An `unreachable` or `denied` error names who did not answer or refused when its cause does:
`peer` is `control_db` (Turso, or the local environment's own database) or `other` (a server, a
provider), `address` its `host:port` (`127.0.0.1:8080`, `azlin-live-me.turso.io`). Both are absent
when the error names nobody. The GUI words its banner from them (the local environment is not
running; the control database does not answer) and keeps the message for its details.

## The action document

Every mutating command (plan and run) answers with:

| field | type | meaning |
|---|---|---|
| `action` | string | the command path again (`"node provision"`) |
| `dry_run` | bool | true: this is the plan, nothing changed |
| `summary` | string | one sentence: what happens |
| `steps` | [string] | what happens, in order |
| `warnings` | [string] | what the operator should know before confirming |
| `costs_money` | bool | the run orders or creates something that is billed |
| `destructive` | bool | the run deletes, wipes, revokes or blocks something |
| `targets` | [object] | only when `destructive`: what it acts on, each `{"kind", "words", "claim"}` (`kind`: server, node, disk, bucket, drive, database, folder, key, record, name, link, provider; `words`: the operator's words for it, which the confirm shows; `claim`: `own` read from this environment's registry, `free`, `foreign`, `unknown` named by the arguments and checked against nothing); never empty; absent from any other action |
| `degraded` | bool | only when true: the run finished but not whole; the warnings say what is missing; the exit code is 1 |
| `done` | bool | false in a plan; true when the run completed |
| `details` | object | the command's plan facts (below) |
| `result` | object or null | the command's outcome; null in a plan |

---

## Read commands

### `status [<block>]`

```json
{"contract":1,"command":"status","env":"dev","at":1759900000,
 "control_url":"libsql://127.0.0.1:8080?tls=0",
 "blocks":[{"name":"b1","id":1,"k":2,"m":1,"endpoint":"http://127.0.0.1:9000","backend":"local",
   "health":"healthy","page":null,"fill":0.012,"used_bytes":123456,"total_bytes":206158430208,
   "nodes":[{"name":"n1","id":1,"slot":0,"state":"up","role":"leader","term":3,"applied_index":120,
     "release":"v0.1.0","desired_release":null,"heartbeat_age_secs":4,"disk_used":41152,
     "disk_total":68719476736,"missing_pieces":0,"repair_bytes_left":0,"repair_rate":0,
     "repair_eta_secs":null,"failed_disks":[],"live":null,"live_error":null}]}],
 "open_pages":[]}
```

- `health`: `healthy` | `degraded` | `cannot_serve` | `unknown` (no health row yet).
- `page`: the paging rule's message for the block, or null.
- `fill`: raw use over the sellable capacity (`total * k / (k + m) * 0.8`), as `capacity`.
- node `state`: `up` | `down` (no heartbeat for the down time) | `not_ready`.
- node `live` (only with a block argument): `{"uptime_secs","objects","stored_bytes","garbage_bytes",
  "tombstones","requests","errors","control_fresh":bool,"s3_connections":int|null}` from the node
  itself, or null when the node did not answer.
- `open_pages`: `[{"kind","message","sent_at"}]`.

### `connections`

Who is connected, from what exists: the drives, members and devices in Turso, each node's open S3
connections (as it says itself), and the load balancer's count (the dev balancer's `/status`;
Cloudflare's DNS-only balancer keeps none).

```json
{"contract":1,"command":"connections","env":"dev","at":1759900000,
 "control_url":"libsql://127.0.0.1:8080?tls=0",
 "drives":{"total":2,"active":2,"read_only":0,"cancelled":0,"locked_down":0,"signups_24h":2,"cancellations_24h":0},
 "members":{"total":3},
 "devices":{"total":4,"active_1h":1,"active_24h":3,"active_30d":4,"revoked":0},
 "nodes":[{"name":"n1","block":"b1","reachable":true,"s3_connections":2,"requests":120,"errors":0,"error":null}],
 "lb":{"source":"dev-lb","connections":3,"backends":3,"healthy":3,"note":null},
 "s3_connections":5}
```

- `devices`: refresh-token families (one per signed-in device), by `last_used_at`; `revoked` counts
  the revoked ones.
- Day granularity (D37, AZLINSEC17): the token server keeps a day's start, never the second, on the
  drive and the payment side, so `active_1h` counts the families used today, `active_24h` since
  yesterday 00:00 UTC, and `signups_24h` / `cancellations_24h` the same window; `signups_24h` counts
  paid checkouts (approved or reversed since). The drive pool's drives (status `pool`: made ahead of
  any purchase, not handed out) and the ones it retired (`retired`) are in no count.
- node `s3_connections`: null when the node runs a release without the counter; `requests`,
  `errors` and `s3_connections` are null and `reachable` false (with `error`) when the node did
  not answer.
- `lb.source`: `dev-lb` | `cloudflare` | `none`; `connections`, `backends` and `healthy` are null
  when the source keeps no count (`note` says why).
- `s3_connections`: the sum over the reachable nodes (null when none reported one).
- `pool`: `[{"tier","slots","oldest_at"}]`: the drive pool's ready drives per tier (D37); a tier at
  0 takes no paid signup until the token server's upkeep makes more.

### `capacity`

```json
{"contract":1,"command":"capacity","env":"dev","at":1759900000,
 "thresholds":{"fill_target":0.8,"warn":0.4,"order":0.5,"stop_placing":0.85},
 "blocks":[{"name":"b1","id":1,"k":2,"m":1,"backend":"local","nodes":3,"fill":0.012,
   "used_bytes":123456,"total_bytes":206158430208,"sellable_bytes":109951162777,
   "quota_sold_bytes":400000000000,"growth_bytes_per_day":0.0,"order_by":null,"level":"ok","flag":"ok"}],
 "suggestions":[{"block":"b1","level":"order","message":"ORDER THE NEXT BLOCK (50 %)",
   "command":["block","order","--count","3"]}]}
```

- `order_by`: `"YYYY-MM-DD"` (when the fill reaches the order threshold at the growth of the last 14
  days), `"now"` (already past it), or null (no growth data).
- `level`: `ok` | `warn` (40 %) | `order` (50 %) | `stop_placing` (85 %); `flag` is the text's words.
- `suggestions`: what to do, each with the azctl arguments that do it (the GUI runs them with
  `--dry-run` first): `block order` at `order`, `overflow up` at `stop_placing`.
- `cold` (absent when nothing was archived): `[{"block","bundles","bytes","pending",
  "last_upload_at"}]`, the cold archive per block (D58); `pending` bundles wait for their upload.

### `logs [--since 24h] [--node <n>] [--level warn|error] [--raw]`

```json
{"contract":1,"command":"logs","env":"dev","at":1759900000,
 "since_secs":86400,"node":null,"level":null,
 "rollups":[],
 "events":[{"id":17,"at":1759899000,"node":"n1","level":"warn","kind":"repair_started","message":"...","count":1,"source":"events"}],
 "ring":null,"truncated":false}
```

- `rollups` (only when `--since` reaches past the 3 days of raw events):
  `[{"day","node","level","kind","count","sample"}]`.
- `events[].source`: `events` (Turso) | `archive` (`--raw`: the brotli archives in the ops bucket;
  `id` null).
- `ring` (with `--node`): `{"node","lines":[string],"error":string|null}`, the node's live log ring.
- `truncated`: the 2000-event cap was hit.

`logs --follow`: JSON lines, one per event as it arrives, the rollups first when `--since` asks for
them:

```json
{"contract":1,"command":"logs","env":"dev","at":1759900002,"type":"event","id":18,"event_at":1759900001,"node":"n1","level":"info","kind":"repair_finished","message":"...","count":1,"source":"events"}
{"contract":1,"command":"logs","env":"dev","at":1759900002,"type":"rollup","day":"2026-10-07","node":"n1","level":"warn","kind":"slow_disk","count":3,"sample":"..."}
```

An event line carries the fields of `events[]`, except that the event's own time is `event_at` (the
envelope's `at` is when the line was printed).

A read that fails does not end the follow (nor `watch --interval`, nor `verify --loop`): a
`{"type":"gap","message":"...","retry_in_secs":4}` line says so, and the next read waits 2 s
doubling up to a minute; 30 failures in a row end the stream with an error document.

### `report` (the daily report)

```json
{"contract":1,"command":"report","env":"dev","at":1759900000,"date":"2026-10-08",
 "uptime":[{"block":"b1","hours":24,"percent":100.0}],
 "nodes_down":[{"name":"n2","last_heartbeat_age_secs":120,"over_a_day":false}],
 "errors":[{"level":"warn","kind":"slow_disk","count":3}],
 "repairs_finished":0,"repairs_running":[{"node":"n1","missing_pieces":3,"eta_secs":60}],
 "disks_worsening":[{"node":"n1","disk":"azlin-data0","pending_from":0,"pending_to":2,
   "reallocated_from":0,"reallocated_to":0,"healthy":true}],
 "disks_failed":[{"node":"n1","disks":["azlin-data1"]}],
 "capacity":{"thresholds":{},"blocks":[],"suggestions":[]},
 "drives":{"signups_24h":0,"cancellations_24h":0,"total":2},
 "open_reports":[{"id":1,"category":"copyright","received_at":1759800000}],
 "expiring_keys":[{"id":"AZLL...","bucket":"d-x","expires_at":1760000000}],
 "block_secrets":[{"block":"b1","sealed_until":1760100000}],
 "pending_releases":["v0.2.0"],"pages_24h":[{"kind":"node-down:n2","message":"..."}],
 "discord":{"posted":false,"note":null}}
```

`report --discord` sends only `the daily report is ready` through the alert channels (the report
holds names and figures no third party gets); `discord.posted` says whether a channel took it.

`capacity` is the `capacity` document's body (no envelope). `block_secrets` lists only blocks whose
sealed secrets end within 14 days. `drives`: as in `connections` (day granularity, paid checkouts
for `signups_24h`, the pool's drives in no count); `capacity`'s quota sold leaves the pool's buckets
out.

### `disks`

```json
{"contract":1,"command":"disks","env":"dev","at":1759900000,
 "disks":[{"node":"n1","node_id":1,"disk":"azlin-data0","state":"ok","pending":0,"reallocated":0,
   "temp_c":null,"power_on_hours":null,"io_errors":0,"at":1759899000,"score":0}]}
```

Worst first: `failed` (the node says so) before `unhealthy` (SMART) before `ok`, then pending and
reallocated sectors (`score`).

### `disk status <node>`

```json
{"contract":1,"command":"disk status","env":"dev","at":1759900000,"node":"n1",
 "disks":[{"label":"azlin-data0","used":41152,"total":68719476736,"failed":false,"evacuating":false}],
 "evacuations":[{"label":"azlin-data1","state":"done","moved":12,"bytes":4096,"error":null}],
 "evacuated":["azlin-data1"],"rebalancing":false,
 "last_rebalance":{"state":"done","moved":3,"bytes":1024}}
```

### `disk life [<node>]`

Every data disk as its node sees it: the nodes' signed `disk_states` rows (a row whose signature
does not verify comes with `unverified` set and nothing else), the serials joined from the sealed
hardware reports (empty without the inventory key).

```json
{"contract":1,"command":"disk life","env":"dev","at":1759900000,
 "disks":[{"node":"n1","node_id":1,"label":"azlin-data2","slot":"Slot 03","tag":"3333cccc4444dddd",
   "serial":"ZL2ABC12","model":"WDC WUH721816ALE6L4","map_disk":12,"map_state":"burn-in",
   "lifecycle":"burn-in",
   "burnin":{"run_id":"br_x","phase":"write","permille":175,"eta_secs":169714,"result":null,
     "reason":"","write_mbps":null,"read_mbps":null},
   "smart":{"passed":true,"reallocated":1,"pending":0,"uncorrectable":0,"offline_uncorrectable":0,
     "temp_c":39,"power_on_hours":31000,"last_self_test":"short passed at 31000 h"},
   "level":"ok","reasons":[],"weight_milli":779,"hot":false,"live_bytes":0,
   "safe_to_remove":null,"advice":[],"updated_at":1759899800,"stale":false,"unverified":null}],
 "safe_to_remove":["n2: safe to remove: Slot 07, serial ZL2XYZ99"]}
```

`lifecycle`: `untested`, `burn-in`, `burn-in-failed`, `ready`, `serving`, `suspect`,
`drain-advised`, `draining`, `drained`, `out`, `safe-to-remove`. `level`: `ok`, `suspect`, `drain`,
`out-now`. `advice`: the next commands (`azctl disk burnin n1 azlin-data2`, `azctl disk weight 12
500`, `azctl disk state 12 draining`, ...). `stale`: the row is older than 30 minutes.

### `locate object <bucket> <key>` / `locate chunk <id>` / `locate disk <node> <disk> [--limit 200] [--after-pg P]`

Where data lies: the proof, after a test upload, that it landed on separate disks, servers and
datacenters as the stage's rule allows, and reached the off-site copy. Every chunk's six shard
positions as the map places them (disk, server, datacenter), what the nodes actually hold (`ok`
at its home, `substitute` held elsewhere, `missing`, `unreachable`; `unknown` when no node
answered), the spread against the rule, and the copy's answer. `whole`: all six at home;
`readable`: at least four held. No data leaves the servers: the nodes are asked what they hold.
Exit 1 unless every chunk is whole and keeps the rule and (an object) the copy does not say the
version is missing.

```json
{"contract":1,"command":"locate object","env":"dev","at":1759900000,"cluster":"eu1","epoch":4,
 "rule":{"name":"one-server","max_per_dc":6,"max_per_server":6},
 "bucket":"d-devtest","key":"photos/2026/a.jpg","version":7,"size":12582912,"deleted_at":null,
 "node":"ams1-s1",
 "chunks":[{"chunk":"<32 hex>","pg":7,"len":4194304,
   "shards":[{"pos":0,"disk":3,"disk_tag":"azlin-data3","server":1,"server_name":"ams1-s1","dc":1,"dc_name":"ams1","state":"ok","at":3,"len":1048576}],
   "spread":{"disks":6,"servers":1,"datacenters":1,"max_per_disk":1,"max_per_server":6,"max_per_dc":6,"rule_kept":true},
   "relax":0,"whole":true,"readable":true,"asked":"ams1-s1","errors":[]}],
 "offsite":{"node":"ams1-s1","target":"https://dav.example.com/azlin/","version":7,"present":true,"detail":""},
 "summary":{"chunks":3,"whole":3,"readable":3,"rule_kept":3,"disks":12,"servers":1,"datacenters":1},
 "errors":[]}
```

`locate chunk` answers `cluster`, `epoch`, `rule` and one `chunk` of the same shape (`len`
null). `locate disk` lists the live shards a disk holds, a page at a time:

```json
{"contract":1,"command":"locate disk","env":"dev","at":1759900000,"cluster":"eu1","epoch":4,
 "node":"ams1-s1","disk":3,"disk_tag":"azlin-data3","total_shards":8192,"groups":2730,
 "shown":200,"more":true,"next_pg":61,
 "entries":[{"pg":2,"chunk":"<32 hex>","pos":4,"len":1048576,"epoch":4}],"errors":[]}
```

The nodes are asked with signed orders (`azinit::contract::orders`): for the object's chunks, for one
chunk's shards, for a disk's shards and for the copy; azctl joins the answers with the map's placement (`azlin_proto::placement::locate`).

### `repair <block>`

```json
{"contract":1,"command":"repair","env":"dev","at":1759900000,"block":"b1","k":2,"m":1,
 "nodes":[{"name":"n1","missing_pieces":0,"bytes_left":0,"rate_bytes_per_sec":0,"eta_secs":null,"last_scrub_at":null}]}
```

### `check [--sample 20] [--pg P] [--deep] [--cluster eu1]`

"Is everything OK?". Every server of the published map checks a sample of its own chunks where
they lie (all 6 shards against their hashes, the parity recomputed, the chunk's BLAKE3) and
reports its placement groups; azctl adds each server's configuration check, the SMART snapshots
and the nodes that did not answer. `verdict` is the worst row; the exit code is 1 on red.

```json
{"contract":1,"command":"check","env":"dev","at":1759900000,"cluster":"eu1","epoch":4,
 "verdict":"amber",
 "rows":[{"id":"nodes","level":"green","title":"1 nodes answered","detail":"...","fix":""},
   {"id":"chunks","level":"green","title":"20 sampled chunks verified: all 6 shards, parity and hashes match","detail":"...","fix":""},
   {"id":"redundancy","level":"amber","title":"3 placement groups at 5 of 6 (6/6: 16381, 5/6: 3, 4/6: 0, below: 0)","detail":"...","fix":"..."},
   {"id":"epochs","level":"green","title":"Every node holds map epoch 4","detail":"...","fix":""},
   {"id":"repair","level":"amber","title":"3 MB to copy or rebuild, done in 1 min","detail":"...","fix":"..."},
   {"id":"scrub","level":"green","title":"...","detail":"...","fix":""},
   {"id":"maintenance","level":"amber","title":"ams1-s1/azlin-data3 compacting: 42 % - temporarily read via parity","detail":"...","fix":"..."},
   {"id":"offsite","level":"amber","title":"The off-site copy reports nothing","detail":"...","fix":"..."},
   {"id":"smart","level":"green","title":"No SMART warnings","detail":"...","fix":"..."},
   {"id":"node_export","level":"green","title":"the newest export a server made opens with this computer's key: turso-dev-2026-11-06.azlb (61 tables, made 2026-11-06T03:10:00Z)","detail":"","fix":""},
   {"id":"ams1-s1/link","level":"green","title":"10 Gbit/s negotiated","detail":"...","fix":""}],
 "histogram":{"pgs":[0,0,0,0,0,3,16381]},
 "nodes":[{"node":1,"name":"ams1-s1","epoch":4,
   "chunks":[{"pg":7,"chunk":"<32 hex>","shards":[{"pos":0,"disk":3,"state":"ok"}],
     "parity_ok":true,"chunk_hash_ok":true,"catalog_ok":null,"receipts_ok":null,"fixed":[]}],
   "health":{"at":1759899990,"epoch":4,"acting_pgs":16384,"histogram":{"pgs":[0,0,0,0,0,3,16381]},
     "at_risk_since":null,"lost_chunks":0,"backlog":{"degraded":3},"bytes_left":3145728,"rate":52428,
     "eta_secs":60,"repaired":12,"paused":false,"survey_at":1759899990,"settled":false,
     "disks":[{"disk":3,"label":"azlin-data3","condition":"compacting","light_scrub_at":null,
       "deep_scrub_at":1759800000,"deep_permille":0,"findings":0,"rebuilding_pgs":0,
       "compaction":{"permille":420,"started_at":1759896000,"status":"running"}}]},
   "errors":[]}],
 "unreachable":[],"sample":20,"pg":null,"deep":false}
```

Row ids: `nodes`, `chunks`, `redundancy`, `epochs`, `receipts` (only where a node compared
them), `repair`, `scrub`, `maintenance` (only while a disk compacts), `offsite` (one server
only), `smart`, `node_export` (the newest export a server made of the control database, opened
with this computer's age key and loaded as `backup drill` does: green when it opens or no server is
named to export, red when it does not open - the server encrypts to another set of recipients, or
the file is damaged - amber when none is in the off-site copy or it could not be looked at), then
`<server>/<id>` for every row of each server's configuration check (`ssd`, `hba`, `disks`, `link`,
`ram`, `clock`, `firewall`, `rule`, `headroom`, `release`).
A shard state is `ok`, `missing`, `corrupt`, `mismatch` or `unreachable`; a disk condition `in`,
`failed`, `missing` or `compacting`; a backlog key `lost`, `critical`, `degraded`, `home`,
`backfill`, `balance` or `scrub`.

### `build check-inputs --all`

Whether the image's pinned inputs are current: the newest release of the pinned kernel series on
kernel.org (`releases.json`), whether that series is end of life, the kernel CVE announcements
that name a file our configs compile (`out/<target>.files.txt`), and the other pins (Rust,
Limine, Zig, sqld, the Debian build image). It reads kernel.org, the kernel CNA's feed,
static.rust-lang.org, GitHub's release API, ziglang.org and Docker Hub, nothing of ours. The exit
code is 3 when something is to do (the kernel behind or end of life, a CVE hit, an input behind),
0 otherwise; the document is the same either way.

```json
{"contract":1,"command":"build check-inputs","env":null,"at":1792600000,
 "kernel_pinned":"7.2.12","kernel_latest":"7.2.12","kernel_sha256":null,
 "kernel_series_eol":false,"kernel_update":false,
 "cve_hits":[{"id":"CVE-2026-12345","title":"net: ...","files":["net/ipv4/tcp.c"]}],
 "inputs":[{"name":"rust","pinned":"1.99.1","latest":"1.99.1","current":true},
   {"name":"limine","pinned":"12.9.4","latest":"12.9.4","current":true},
   {"name":"zig","pinned":"0.17.0","latest":"0.17.0","current":true},
   {"name":"sqld","pinned":"0.24.32","latest":"0.24.32","current":true},
   {"name":"debian","pinned":"trixie-20261020-slim","latest":"trixie-20261020-slim","current":true}],
 "notes":[]}
```

`kernel_latest` is null when kernel.org did not answer (then `notes` says so); `kernel_sha256` is
always null (it was the hash from kernel.org's sums file, which no maintainer signs; `build bump-kernel`
writes the SHA-256 of the tarball whose maintainer signature verified). An input
whose source did not answer has `latest` null and counts as current. `notes` are sentences for
the operator (a source that failed, "series 7.2 is end of life: ... move to the next series").

### `repair status [--cluster eu1]` (also `repair` without a block)

```json
{"contract":1,"command":"repair status","env":"dev","at":1759900000,"cluster":"eu1","epoch":4,
 "nodes":[{"name":"ams1-s1","health":{"...":"as in check"},"error":null}],
 "backlog":{"critical":2,"backfill":30},"bytes_left":4000000000,"rate":100000000,"eta_secs":40,
 "paused":[],"settled":false}
```

`home` and `backfill` are the rebalancing after a map change (substitutes going home, positions
that moved).

### `repair now [--disk D | --pg P]` / `repair pause [--for 24h]` / `repair resume` / `scrub start --disk D [--deep]` / `disk compact <disk> [--abort]`

```json
{"contract":1,"command":"disk compact","env":"dev","at":1759900000,
 "action":"compaction abort of disk 3",
 "nodes":[{"node":"ams1-s1","answer":{"stops-compacting":
   {"permille":120,"started_at":1759900000,"status":"aborting"}},"error":null}]}
```

`answer`: `"repairs"`, `{"pauses":{"until":1759986400}}`, `"copies-again"`, `"scrubs"`, or
`{"stops-compacting":...}` as above (`null` in it: the disk was not being compacted).

`error` holds the node's refusal or why it gave no answer. Exit code 1 when a node refused or did
not answer.

`disk compact <disk> [--dry-run]` (without `--abort`) answers with the action document: the plan
asks the disk's node whether it may start (`details`: disk, node), the run (`--yes` outside dev)
starts it (`result`: `"may-compact"`, or `{"compacts":{"permille","started_at","status"}}`). A refusal (a group below 6 of
6, another disk of its groups away, another compaction running) is the error kind `refused` with
the node's reason.

### `trace <request-id>`

```json
{"contract":1,"command":"trace","env":"dev","at":1759900000,"request_id":"n1-12",
 "events":[{"at":1759899000,"node":"n1","level":"warn","kind":"s3_error","message":"... n1-12 ..."}],
 "ring":[{"node":"n1","line":"..."}]}
```

### `net [--node <n>] [--no-ping] [--no-dns]`

DNS of every node and block name (what Turso says, the Cloudflare zone, the system resolver),
reverse DNS of every node IP, and per node: ICMP ping, a TCP connect to its S3 port, `GET /health`
on its public URL and on its admin port, with timings. Block endpoints (the load balancer) get the
TCP connect and `/health`.

```json
{"contract":1,"command":"net","env":"dev","at":1759900000,"domain":"s3-trial.azlin.io",
 "names":[{"name":"n1.s3-trial.azlin.io","kind":"node","block":"b1","node":"n1",
   "expected":["203.0.113.10"],
   "cloudflare":{"records":["203.0.113.10"],"error":null},
   "resolver":{"addrs":["203.0.113.10"],"ms":12.5,"error":null},
   "ok":true,"problems":[]}],
 "reverse":[{"ip":"203.0.113.10","expected":"n1.s3-trial.azlin.io","ptr":["n1.s3-trial.azlin.io"],"ok":true,"error":null}],
 "nodes":[{"name":"n1","block":"b1","public_url":"http://127.0.0.1:9001","host":"127.0.0.1","port":9001,
   "ping":{"ok":true,"ms":0.05,"error":null},
   "tcp":{"ok":true,"ms":0.4,"error":null},
   "health":{"ok":true,"status":200,"ms":2.1,"error":null},
   "admin":{"ok":true,"status":200,"ms":1.0,"error":null}}],
 "endpoints":[{"block":"b1","url":"http://127.0.0.1:9000",
   "tcp":{"ok":true,"ms":0.3,"error":null},"health":{"ok":true,"status":200,"ms":1.8,"error":null}}],
 "ok":true}
```

- A probe is `{"ok":bool,"ms":number|null,"error":string|null}` (`health` / `admin` add `status`,
  the HTTP status or null). `ping` is null with `--no-ping` or where no `ping` program exists.
- `names` and `reverse` are empty in `dev` (its nodes are addressed by IP) and with `--no-dns`;
  `cloudflare` is null where no Cloudflare zone is configured (dev, dry runs).
- `reverse[].ptr` comes from the public resolver (DNS over HTTPS); private and loopback IPs are
  skipped.
- `ok`: every probe and name is ok. A failed probe is a finding: exit 1.

### `speed [--size 8MB] [--count 3] [--block <b>] [--bucket <name>] [--nodes]`

Upload and download throughput: `count` objects of `size` bytes through each block's endpoint (the
load balancer), and with `--nodes` through each node directly; the objects are deleted afterwards.
The bucket is `--bucket`, else the dev environment's test bucket, else `azlin-selftest` on the block
(created with a 10 GB quota when missing).

```json
{"contract":1,"command":"speed","env":"dev","at":1759900000,"size":8000000,"count":3,"bucket":"d-devtest",
 "results":[{"target":"b1","kind":"endpoint","block":"b1","node":null,"url":"http://127.0.0.1:9000",
   "upload_bytes":24000000,"upload_secs":0.52,"upload_bytes_per_sec":46153846.1,
   "download_bytes":24000000,"download_secs":0.31,"download_bytes_per_sec":77419354.8,
   "first_byte_ms":3.2,"ok":true,"error":null}],
 "ok":true}
```

`kind`: `endpoint` | `node`. A failed target is a finding (`ok` false, exit 1).

### `selftest [--size 1MB] [--block <b>] [--bucket <name>] [--nodes]`

A test object end to end: put, head, get (blake3 compared), list (the key is there), delete, head
again (404), each step timed. Per block endpoint; with `--nodes` the object is also read through
every node of the block. Same bucket rule as `speed`.

```json
{"contract":1,"command":"selftest","env":"dev","at":1759900000,"bucket":"d-devtest",
 "key":"azctl-selftest/1759900000-4f2a.bin","size":1048576,"blake3":"5d1f...",
 "targets":[{"target":"b1","kind":"endpoint","block":"b1","node":null,"url":"http://127.0.0.1:9000",
   "steps":[{"step":"put","ok":true,"ms":12.3,"detail":"200"},
            {"step":"head","ok":true,"ms":1.1,"detail":"200, 1048576 bytes"},
            {"step":"get","ok":true,"ms":8.2,"detail":"200, 1048576 bytes"},
            {"step":"compare","ok":true,"ms":0.4,"detail":"blake3 matches"},
            {"step":"list","ok":true,"ms":2.0,"detail":"listed"},
            {"step":"delete","ok":true,"ms":1.5,"detail":"204"},
            {"step":"gone","ok":true,"ms":0.9,"detail":"404 after delete"}],
   "ok":true}],
 "ok":true}
```

`step`: `put` | `head` | `get` | `compare` | `list` | `delete` | `gone`; a node target has `get` and
`compare` only. A failed step is a finding (exit 1).

### `reports` / `reports all` (DSA content reports: the customer complaints)

```json
{"contract":1,"command":"reports","env":"dev","at":1759900000,"all":false,
 "reports":[{"id":1,"received_at":1759800000,"url":"https://dl.azlin.io/l/abc123","link_id":"abc123",
   "reason":"...","category":"copyright","reporter_name":null,"reporter_email":"x@example.org",
   "status":"open","decided_at":null,"decision":null,"statement_sent_at":null,"appeal_at":null,
   "appeal_decision":null}]}
```

`reports` lists the open ones (oldest first), `reports all` the last 200 (newest first). `status`:
`open` | `actioned` | `rejected`. The link key a reporter may have sent (`key_material`) never
appears; `reports show` says whether there is one.

### `reports show <id>`

```json
{"contract":1,"command":"reports show","env":"dev","at":1759900000,
 "report":{"id":1,"received_at":1759800000,"url":"...","link_id":"abc123","reason":"...","category":"copyright",
   "reporter_name":null,"reporter_email":null,"status":"open","decided_at":null,"decision":null,
   "statement_sent_at":null,"appeal_at":null,"appeal_decision":null,"has_key_material":false},
 "link":{"id":"abc123","bucket":"d-x","object_key":"photos/a.jpg","expires_at":null,"downloads":4,
   "created_at":1759000000,"revoked_at":null},
 "link_blocks":[{"id":3,"reason":"...","created_at":1759850000,"lifted_at":null}]}
```

`link` is null when no public link has the reported id.

### `incident list [--days 7]`

What happened to customers lately: lockdowns, revocations, restores, refresh-token reuse (a leaked
device token), and the opt-in client error counts.

```json
{"contract":1,"command":"incident list","env":"dev","at":1759900000,"days":7,
 "lockdowns":[{"drive":"d_x","at":1759800000,"action":"lockdown","authorized_by":"recovery","detail":"..."}],
 "revocations":[{"drive":"d_x","member":null,"created_at":1759800000}],
 "restores":[{"id":2,"bucket":"d-x","status":"done","requested_at":1759800000,"done_at":1759800100,"error":null}],
 "token_reuse":[{"drive":"d_x","member":"m1","revoked_at":1759800000,"reason":"reuse"}],
 "client_errors":[{"day":"2026-10-07","code":"E_TIMEOUT","app_version":"0.3.1","os":"macos","block":"b1","count":4}]}
```

### `incident drive <id>`

```json
{"contract":1,"command":"incident drive","env":"dev","at":1759900000,
 "drive":{"id":"d_x","bucket":"d-x","block_id":1,"tier":"100GB","status":"active","created_at":1759000000,
   "lockdown_at":null,"lockdown_by":null,"lockdown_pending_until":null,"ban_reason":null,"ban_until":null},
 "lockdown_log":[{"at":1759800000,"action":"lockdown","authorized_by":"recovery:rk_legacy","detail":"..."}],
 "members":[{"member":"m1","role":"owner","added_at":1759000000,"removed_at":null}],
 "revocations":[{"member":null,"not_before":1759800010,"created_at":1759800000}],
 "revoked_token_families":[{"family":"f1","member":"m1","revoked_at":1759800000,"reason":"reuse"}],
 "restores":[{"id":2,"prefix":"","as_of":1759700000,"requested_at":1759800000,"status":"done","done_at":1759800100,"objects":12,"error":null}],
 "restore_announcements":[{"epoch":1,"kind":"point_in_time","as_of":1759700000,"prefix":"","announced_at":1759800000,"announced_by":"device","verified":true}],
 "shares":[{"id":"s_1","owner":"d_x","grantee":"d_y","prefix":"shared/","perms":"rw","cap_bytes":5000000000,"created_at":1759800000,"accepted_at":1759800100,"revoked_at":null,"verified":true}],
 "events":[{"node_id":1,"at":1759800000,"level":"warn","kind":"lockdown_refused","message":"...","count":1}]}
```

- `shares`: the folders the drive shares and the shares it took (S14), newest first; a read-write
  share's `cap_bytes` comes off the grantee's quota while it is taken; `verified` when a generation
  the keychain holds signed the row (only those count at the nodes).
- `restore_announcements`: the restores announced to the bucket's devices, newest first (`offsite
  restore --wait`, `offsite announce`, a drive's own point-in-time restore); `verified` when a
  generation the keychain holds signed it, since only those reach the devices.

- `ban_reason`, `ban_until`: a ban (CONTRACT ban v1, `drives ban`); the log names `ban`,
  `ban_locked`, `unban`, `objects_deleted` with the operator (`ctl:<login>`).
- `claims`: a paid drive's pick-ups `{"used","max","until"}` (CASHBAN17), null without a claim
  ticket; never the ticket's hash.
- `recovery_keys`: `{"count","legacy":bool,"newest_created_at"}`: how many keys can lock the drive
  down, whether the key from before (`drives.recovery_pubkey`) counts; never a key.

### `link list`

```json
{"contract":1,"command":"link list","env":"dev","at":1759900000,
 "blocks":[{"id":3,"bucket":"d-x","link_id":"abc123","object_key":"photos/a.jpg","reason":"notice (DSA Art. 16)",
   "report_id":1,"created_at":1759850000,"lifted_at":null}]}
```

### `block list` / `node list` / `bucket list [--block <b>]`

```json
{"contract":1,"command":"block list","env":"dev","at":1759900000,
 "blocks":[{"id":1,"name":"b1","endpoint":"http://127.0.0.1:9000","box_pubkey":"...","k":2,"m":1,"backend":"local","created_at":1759000000}]}
```

```json
{"contract":1,"command":"node list","env":"dev","at":1759900000,
 "nodes":[{"id":1,"name":"n1","block_id":1,"slot":0,"sign_pubkey":"...","mesh_id":"...","box_pubkey":"...",
   "cluster_addr":"127.0.0.1:17001","public_url":"http://127.0.0.1:9001","desired_release":null,
   "created_at":1759000000,"ipv4":"127.0.0.1","ipv6":null,"site":null,"target":null,
   "release":"v0.1.0","ready":true,"reported_at":1759899996,"heartbeat_age_secs":4}]}
```

(The public keys are the node's identity and box keys, never a secret.)

```json
{"contract":1,"command":"bucket list","env":"dev","at":1759900000,
 "buckets":[{"name":"d-devtest","block_id":1,"quota_bytes":100000000000,"read_only":false,"canary":false,
   "retention_days":14,"created_at":1759000000,"deleted_at":null,"lockdown_until":null}],
 "sweeps_pending":["d-7f3a"]}
```

`sweeps_pending`: the buckets whose move switched and whose sweep is not done (their
`bucket_move_freeze` knob names another block than their row); `bucket sweep <bucket>` runs it (AzCtl:
Buckets, Finish move), and the watcher pages `move-sweep-pending` 15 minutes after the move's freeze.

### `block placement [<block>]`

Where a block's pieces live: each slot's node, site and datacenter, the pieces per datacenter,
whether the block survives the loss of one datacenter, and the warnings (exit 1 when there are
any). Without a block, every block's under `blocks` (the AzCtl Overview's Placement card). The
library's struct: `azctl::api::BlockPlacement`, `azctl::api::PlacementDoc`.

```json
{"contract":1,"command":"block placement","env":"dev","at":1759900000,
 "blocks":[{"block":"b1","k":2,"m":1,
   "slots":[{"slot":0,"node":"n1","site":null,"datacenter":"dev1"}],
   "per_datacenter":{"dev1":3},"max_per_datacenter":3,"survives_datacenter_loss":false,
   "verdict":"...","production_rule":"4+2 over 3 datacenters, 2 pieces each (FSN / NBG / HEL)",
   "follows_production_rule":false,
   "warnings":["block b1 does NOT survive the loss of one datacenter: ..."]}]}
```

With a block, the document is that block's object itself (no `blocks`).

### `node logs <node> [--boot] [--follow] [--since <secs>] [--level warn] [--limit 500]`

What the node's init and `azinit logship` reported to Turso, with no ssh (`node_logs`, `node_boot`,
REVIEW-INIT-2026-10.md I6). Without `--boot`: the newest boot's lines (the kernel's, init's, s3d's,
logship's), oldest first, the newest `--limit`; `boot_id` is null and `lines` empty when the node
never reported. `at_ms` is the node's clock (before SNTP: its RTC), `boot_us` the time since its
kernel started. Messages are scrubbed on the node (no secrets, object keys or customer IPs; a
customer IP reads `ip:<6 hex>`).

```json
{"contract":1,"command":"node logs","env":"dev","at":1759900000,"node":"n1","node_id":1,
 "boot_id":"6c2e1f7a-1b2c-4d5e-8f90-123456789abc",
 "lines":[{"seq":1,"at_ms":1759899000123,"boot_us":5140900,"src":"kernel","level":"info",
   "message":"Linux version 7.0.1 ..."}]}
```

`--boot`: the node's boots, newest first. `phase`: kernel, net, time, disks, s3d-started, serving,
stopping (how far that boot got); `upgrade`: null, pending:<v>, handover:<v>, rollback:<v> or
promoted:<v>; `last_error`: init's newest warning; `dropped`: lines lost before they were shipped.

```json
{"contract":1,"command":"node logs","env":"dev","at":1759900000,"node":"n1","node_id":1,
 "boots":[{"boot_id":"6c2e1f7a-...","started_at":1759899000,"updated_at":1759899990,"phase":"serving",
   "release":"v0.9.3","slot":"b","upgrade":"pending:v0.9.3","last_error":null,"clock_ok":true,
   "lines":1840,"dropped":0}]}
```

`--follow`: JSON lines, one per log line, as they arrive (every 2 s; a newer boot is followed):

```json
{"contract":1,"command":"node logs","env":"dev","at":1759900002,"node":"n1","node_id":1,
 "boot_id":"6c2e1f7a-...","line":{"seq":1841,"at_ms":1759900001500,"boot_us":905140900,
   "src":"s3d","level":"warn","message":"2026-10-10T12:00:01Z WARN  [n1] ..."}}
```

### `rollout status`

```json
{"contract":1,"command":"rollout status","env":"dev","at":1759900000,"halted":false,
 "blocks":[{"name":"b1","nodes":[{"name":"n1","running":"v0.1.0","desired":null,"pending":false}]}],
 "recent":[{"at":1759800000,"action":"rollout","detail":"b1 n3: v0.1.0 -> v0.2.0"}],
 "releases":[{"version":"v0.2.0","created_at":1759700000,"targets":["generic-x86-v1"]}]}
```

`releases`: the versions with active images, newest first (what `rollout start` and `rollback` accept);
`targets` are the image lines active at that version, `created_at` when the newest of them went live.

### `secrets recipients`, `secrets accept-recipients`

The computers that open the secrets repo, named by the fingerprint of their keys. `state` says whether
files are sealed for this list on this computer: `accepted`, `waiting` (this computer has not accepted a
list yet) or `changed` (it is another list than the accepted one). `line` is `this_computer`, `accepted`,
`new`, or `gone` for one that was accepted here and is not on the list any more.

```json
{"contract":1,"command":"secrets recipients","env":"trial","at":1759900000,
 "fingerprint":"5d1c...","state":"changed",
 "computers":[{"fingerprint":"77aa...","line":"this_computer"},{"fingerprint":"03fe...","line":"new"}]}
```

### `secrets status`

The age and presence of everything azctl can rotate or must renew - never a value.

```json
{"contract":1,"command":"secrets status","env":"dev","at":1759900000,
 "keychain":"macOS Keychain",
 "repo":"/Users/me/.config/azlin/secrets","repo_error":null,
 "token_master":{"present":true,"rotated_at":null,"generation":1,"pending":false},
 "generations":[
   {"gen":0,"key_id":"9f2c41d0","vouched_by":null,"vouch_ok":null,"activated_at":1759000000,
    "retires_at":1759946800,"state":"retiring"},
   {"gen":1,"key_id":"03ab77e1","vouched_by":0,"vouch_ok":true,"activated_at":1759900000,
    "retires_at":null,"state":"active"}],
 "jwt_seed":{"present":true},
 "node_admin_tokens":[{"node":"n1","present":true,"pending":false}],
 "node_trust":[{"node":"n1","mode":"anchored","trusted":[0,1],"newest":1,"refused":[],"error":null}],
 "block_secrets":[{"block":"b1","epochs":[8,9,10],"generations":[0,1],"valid_until":1767000000}],
 "issuer_keys":[{"tier":"100GB","year":2026}],
 "issuer_year":2026,"issuer_year_complete":true,
 "access_keys":{"active":1,"expiring_14d":[{"id":"AZLL...","bucket":"d-x","expires_at":1760000000}]},
 "repo_files":[{"path":"trial/provider-dc1.yaml.age","env":"trial","changed_at":1759000000}]}
```

- `rotated_at`: the last `secrets rotate token-master` in `rollout_log`, null when never.
- `token_master.generation`: the generation of the keychain's master (null when there is none);
  `pending`: an unfinished rotation left the next master in the keychain (`<env>/token-master-next`;
  the next `secrets rotate token-master` finishes it).
- `generations`: `master_generations` ([STATUS.md](../STATUS.md) §4.4), oldest first. `key_id`: the first 8 hex
  characters of SHA-256 of the generation's public key. `vouch_ok`: null for the root, else whether
  the vouch verifies under the previous generation's key. `retires_at`: the next generation's
  activation + 13 h (the nodes' default overlap), null for the newest. `state`: `active` (the
  newest trusted) | `retiring` (superseded, inside the overlap) | `retired` | `refused` (a vouch that
  does not verify, or one not made by the newest trusted generation: the chain from the oldest
  generation, as a node trusting on first use sees it, does not reach the key).
- `node_admin_tokens[].pending`: an unfinished admin-token rotation left a second token for the node
  in the keychain (the next `secrets rotate node-admin` finds out which one the node takes).
- `node_trust`: what each node says of its `master_trust`: `mode` `legacy` (no generation known: a
  database from before) | `tofu` (trusts what it saw first) | `pinned` (its pinned file) |
  `anchored` (node.toml `master_keys`) | `unanchored` (a release build with neither: it trusts
  nothing until anchored, AZLINSEC17); `trusted` the generations it accepts now; `refused`
  `[{"gen","why"}]`; `error` when the node did not answer (then the rest is empty); `mode` null and
  no `error`: a release from before generations.
- `block_secrets[].epochs`: epoch numbers (the generation stripped from the word);
  `generations`: the generations with sealed rows for the block.
- `issuer_keys`: the tiers and years Turso holds public issuer keys for; `issuer_year_complete` says
  whether every tier has one for the current UTC year.
- `issuer_tiers_error` (absent when the tiers are known): why they are not, for example no map key on
  this computer to check the signed prices with; `issuer_year_complete` is then false.
- `rows_error` (absent when the rows could be checked): this computer has no token master to check the
  rows of the servers and clusters with; `node_admin_tokens`, `node_tokens`, `node_trust` and
  `block_secrets` are then empty.
- `repo` / `repo_files`: the secrets repo (null and `repo_error` when none is configured, as in dev).
  `repo_error` beside a `repo`: its history could not be read, and no file has a `changed_at`.
- `node_tokens`: `[{"node","in_use_until","next_until","days_left"}]`: when each node's Turso token
  ends (its heartbeat's `token_until`) and the renewal sealed for it (`node_tokens`); `days_left`
  of the one in use.

### `secrets list`

```json
{"contract":1,"command":"secrets list","env":"trial","at":1759900000,"repo":"/Users/me/.config/azlin/secrets",
 "files":[{"path":"trial/provider-dc1.yaml.age","env":"trial","changed_at":1759000000}]}
```

Fails with `not_configured` when there is no secrets repo. `changed_at`: when the newest commit
that changed the file was made, null for a file no commit holds yet. `history_error` (only when it
happened): why the store's history could not be read (a folder that is no git repository, a
broken one); the files are listed, every `changed_at` null.

### `providers types`

```json
{"contract":1,"command":"providers types","env":"dev","at":1759900000,
 "types":[{"id":"s3-compatible","label":"S3-compatible object storage",
   "help":"A bucket at any service that speaks S3: the overflow block keeps its chunks there (`overflow up`).",
   "capabilities":["object-storage"],
   "fields":[{"name":"endpoint","label":"Endpoint","kind":"text","required":true,"default":null,"choices":[],"help":"..."},
             {"name":"secret_key","label":"Secret access key","kind":"secret","required":true,"default":null,"choices":[],"help":"..."}]}]}
```

Every provider type this azctl knows (iso/docs/PROVIDERS.md), in the order a type list shows them.
`capabilities`: what azctl does through a provider of the type: `servers` (list, rescue, reset),
`order`, `create` (virtual servers), `firewall`, `reverse-dns`, `costs`, `dns` (keeps DNS records),
`object-storage`; empty for a type without an API. `fields[].kind`: `text` | `secret` (kept in the
secrets repo, never shown back) | `number` | `choice` (one of `choices`). `default` is never set
for a secret. Needs no Turso and no keychain.

### `providers list`

```json
{"contract":1,"command":"providers list","env":"trial","at":1759900000,
 "providers":[{"name":"bucket1","type":"s3-compatible","label":"S3-compatible object storage",
   "capabilities":["object-storage"],
   "fields":{"endpoint":"https://s3.example.com","bucket":"azlin-overflow","access_key":"AKEXAMPLE"},
   "secrets":["secret_key"],"choices":{},"missing":[],"unknown_type":false}]}
```

The environment's providers (ctl.toml `[envs.<env>.providers.<name>]`). `fields`: the fields that
are no secrets, each with its value or its type's default; `secrets`: the names of the secret
fields (their values stay in the secrets repo, `<env>/provider-<name>.<field>`); `choices`: the
values each choice field takes; `missing`: the required fields that are no secrets and have no
value (secrets are not looked at: that needs the keychain); `unknown_type`: the type is not one
this azctl knows (then `label`, `capabilities` and `choices` are empty).

### `providers status [--dry-run]`

```json
{"contract":1,"command":"providers status","env":"dev","at":1759900000,
 "providers":[{"name":"dc1","type":"<type id>","label":"<type label>",
   "servers":[{"id":"2345001","kind":"dedicated","name":"","ip":"203.0.113.10","product":"big-12",
     "location":"dc-a","datacenter":"DC-A-14","status":"ready","cancelled":false,"ours":"n1"},
    {"id":"42","kind":"virtual","name":"ov1","ip":"203.0.113.20","product":"small-2",
     "location":"dc-a","datacenter":null,"status":"running","cancelled":false,"ours":null}],
   "error":null}],
 "calls":2}
```

One entry per provider whose type lists servers (capability `servers`). `id`: the provider's id
for the server (what its calls take); `kind`: `dedicated` | `virtual`; `datacenter`: the building
(the failure domain of `block placement`) when the provider names one; `ours`: the node with the
server's IPv4, null when none. `error`: why the provider's list could not be read (then `servers`
is empty; the other providers still show). `calls`: the API calls it took.

### `verify --bucket <b> [--records f] [--limit n]`

```json
{"contract":1,"command":"verify","env":"dev","at":1759900000,"bucket":"d-devtest","objects":5,"bytes":5120,
 "verified_against_records":0,"wrong_bytes":[],"unreadable":[],"size_mismatch":[],"etag_mismatch":[],
 "missing_from_bucket":[],"secs":0.2,"ok":true}
```

`--loop`: JSON lines, one per round.

### `trial report`

```json
{"contract":1,"command":"trial report","env":"dev","at":1759900000,"ready":false,
 "items":[{"ok":false,"what":"0 lost acknowledged writes and 0 wrong bytes (D49: verify, chaos, differential)","evidence":"0 verify runs ..."}]}
```

### `audit [--days 30] [--action <prefix>]`

The operator's actions (`rollout_log`), newest first:

```json
{"contract":1,"command":"audit","env":"dev","at":1759900000,"days":30,"action":null,
 "entries":[{"at":1759899000,"actor":"ctl","action":"lb-sync","detail":"1 creates, 0 updates, 0 deletes"}],
 "truncated":false}
```

`truncated`: more than 1000 entries fall in the window (the newest 1000 are listed).

### `drives bans`

```json
{"contract":1,"command":"drives bans","env":"dev","at":1759900000,
 "bans":[{"drive":"d_x","bucket":"d-x","reason":"spam","ban_until":1760000000,"locked":false,
   "hours_left":28,"bucket_ban_until":1760000000}]}
```

`locked`: the grace is over; `hours_left` is null then.

### `archive list` (the review list of unpaid and locked drives)

```json
{"contract":1,"command":"archive list","env":"dev","at":1759900000,
 "drives":[{"drive":"d_x","status":"restore_pending","stage":"restore_pending",
   "period_until":1750000000,"read_only_at":1751209600,"locks_at":1758985600,
   "archive":{"locked_at":1758985600,"state":"restore_pending",
     "disk_label":"AZ-COLD-07","disk_path":"/Volumes/AZ-COLD-07/d_x-20260927",
     "exported_at":1759017600,"exported_by":"ctl:op","objects":1234,"bytes":5368709120,
     "manifest_blake3":"<hex>","verified_at":1759104000,"released_at":1759190400,"mac":"g0:<hex>",
     "proof_at":1759795200,"proof_key":"recovery_key:rk_legacy","restore_requested_at":1759795200,
     "restored_at":null},
   "next":"TASK: its owner proved it and paid - bring its files back from disk AZ-COLD-07 (...): azctl archive import d_x --from ...",
   "task":true}],
 "contact":"none on file: Azlin keeps no name, email or address with a drive and never links a payment to one (D37); ..."}
```

`stage`: `grace` (writable, unpaid), `read_only`, `locked`, `restore_pending`. The timeline is the contract's:
read-only 14 days after `period_until`, locked 90 days after that (day 104, `locks_at`; a locked drive's is its
archive's).
`archive` is null before the lock. `task`: the operator acts (export, verify, release-live, import). An archive has
no date (`keep_until` is not in the document): nothing deletes one on its own. `contact` is the
same for every drive: there is none.
`archive export|verify|release-live|import` answer with the action document; `release-live` is destructive (it
drops the live copy after a verified export: a move to the offline disk).

### `payments cash list`

```json
{"contract":1,"command":"payments cash list","env":"dev","at":1759900000,
 "waiting":[{"checkout_id":"ck_...","tier":"1TB","months":12,"amount_cents":1188,
   "created_at":1759800000,"expires_at":1764984000,"status":"awaiting_cash"}],
 "expired":[],"waiting_cents":1188}
```

### `voucher list`

```json
{"contract":1,"command":"voucher list","env":"dev","at":1759900000,
 "vouchers":[{"code_hash":"9f2c...","tier":"1TB","months":1,"value_cents":0,"channel":"cash","redeemed":false,"voided":false}],
 "summary":{"issued":2,"redeemed":0,"voided":0}}
```

### `payments case <account key> [--order <order>]`

A customer wants money back (PRICES.md §8.1). `account`: the drive his key belongs to; `order`, `settled` and `commands`
only with `--order`. The two are found by what the customer sent, never one by the other (D37). Changes nothing. Without a
key: `{"open":[{"order","day","cut","currency","agreed_cents","back_cents"}]}`, the orders that were ended and whose money is
not back, or whose end was cut.

```json
{"contract":1,"command":"payments case","env":"dev","at":1759900000,
 "account":{"drive":"d_x","tier":"1TB","status":"active","made":"2026-10-01","paid_until":"2026-12-08",
   "first_upload":"2026-10-01T09:00:00Z","end":null,"hours_stored":231,"hours_unknown":0,
   "days":[{"day":"2026-10-01","bytes":5000000}]},
 "order":{"id":"ck_x","tier":"1TB","months":1,"months_given":1,"status":"approved","currency":"EUR","paid_cents":499,
   "back_cents":0,"ordered":"2026-10-01","payer":"card through stripe, which knows the name; country DE",
   "dashboard":"https://dashboard.stripe.com/payments/pi_1",
   "events":[{"id":7,"at":1759800000,"kind":"paid","amount_cents":499,"action":null}]},
 "settled":{"used_hours":231,"paid_hours":720,"free_hours":231,"back_hours":720,"drive_until":1759881600,"value_cents":161,"due_cents":338},
 "commands":["azctl payments refund 7 --account <the key>"]}
```

- `hours_unknown`: hours nobody looked at; they count as used.
- `settled`: what ending the order comes to now, or came to when it was ended.

### `payments list [--all] [--kind <kind>] [--days 90]`

Payment events (D50): by default the reversals (`sepa_return`, `chargeback`, `refund`) of
the last `days` days, open ones first, then newest first; `--all` every kind (`paid`, `declined`
too); `--kind` one kind. Never a drive: payer and drive are unlinkable (D37).

```json
{"contract":1,"command":"payments list","env":"dev","at":1759900000,"all":false,"kind":null,"days":90,
 "events":[{"id":7,"at":1759800000,"checkout_id":"ck_x","kind":"chargeback","amount_cents":499,
   "vat_country":"DE","provider_ref":"PM123","reason":null,"action":null,"open":true,
   "tier":"1TB","method":"sepa","mandate_ref":"MD1","checkout_status":"reversed"}],
 "summary":{"open":1,"reversals":2,"reversed_cents":998}}
```

- `open`: a reversal whose `action` is still empty (nobody accepted it or stopped its mandate).
- `tier`, `method`, `mandate_ref`, `checkout_status`: from the checkout; null when it is gone.
- `summary`: over the listed window: open reversals, reversals, their amount.

### `payments show <id>`

```json
{"contract":1,"command":"payments show","env":"dev","at":1759900000,
 "event":{"id":7,"at":1759800000,"checkout_id":"ck_x","kind":"chargeback","amount_cents":499,
   "vat_country":"DE","provider_ref":"PM123","reason":null,"action":null,"open":true,
   "tier":"1TB","method":"sepa","mandate_ref":"MD1","checkout_status":"reversed"},
 "checkout":{"id":"ck_x","tier":"1TB","method":"sepa","months":1,"amount_cents":499,"vat_country":"DE",
   "status":"reversed","created_at":1759000000,"approved_at":1759000100,"tokens_issued":1,
   "mandate_ref":"MD1","provider_ref":null},
 "checkout_events":[{"id":3,"at":1759000100,"kind":"paid","amount_cents":499,"action":null}],
 "mandate":{"ref":"MD1","checkouts":3,"reversals":2,"stopped":false},
 "actions":["accept","stop-mandate"],
 "notes":["Payer and drive are unlinkable (D37): ..."]}
```

- `checkout` is null when the checkout is gone; `mandate` is null when the provider reported none.
- `actions`: what applies now - `accept` (an open reversal), `stop-mandate` (a mandate not stopped).
- `notes`: the plan's rules for the operator, as sentences (the GUI shows them).

### `payments cash show <code>`

Cash by post (CONTRACT cash v1): a customer's activation code read and checked - its MAC (with the
environment's cash key: the dev state's `token-cash-key`, else the secrets repo's
`<env>/token-server.cash_key`), its checkout, the amount, the status. The code is read as typed
(any case, spaces or dashes, `0` / `1` / `8` for `O` / `I` / `B`).

```json
{"contract":1,"command":"payments cash show","env":"dev","at":1759900000,
 "code":"AZC1-AAAQ-EAYE-...","reads":true,"error":null,
 "checkout_id":"ck_aaaqeayeaudaocajbifqydiob4","amount_cents":1188,"currency":"EUR","mac":"ok",
 "checkout":{"id":"ck_aaaq...","status":"awaiting_cash","method":"cash","tier":"100GB","months":12,
   "amount_cents":1188,"created_at":1759881600,"vat_country":"DE"},
 "amount_matches":true,"status":"awaiting_cash","expires_at":"2026-12-07T00:00:00Z",
 "can_activate":true,"problems":[]}
```

- `mac`: `ok`, `wrong` (a typo, or another server's code) or `unchecked` (no cash key here).
- `status`: the checkout's now - `awaiting_cash`, `approved`, `rejected`, `expired` (past its 60
  days, stored or not).
- `can_activate`: no `problems`; `activate` and `reject` refuse otherwise (kind `refused`).

### `authority list [--all]`

Authority requests (D50): the open ones (deadline first, then oldest first); `--all` the
answered ones too (newest first after the open ones).

```json
{"contract":1,"command":"authority list","env":"dev","at":1759900000,"all":false,
 "requests":[{"id":1,"received_at":1759800000,"authority":"LKA Berlin","legal_basis":"§ 100j StPO",
   "scope":"d_x","deadline":1760000000,"gag_order":true,"decision":null,"provided":null,
   "responded_at":null,"notes":null,"status":"open","days_left":3}],
 "summary":{"open":1,"overdue":0,"answered":0}}
```

- `status`: `open` | `overdue` (open and past its deadline) | `answered` (`responded_at` set).
- `days_left`: whole days until the deadline (negative when overdue); null without a deadline or
  once answered.
- `summary`: every request, listed or not (disjoint: an overdue request is not counted as open).

### `authority show <id>`

```json
{"contract":1,"command":"authority show","env":"dev","at":1759900000,
 "request":{"id":1,"received_at":1759800000,"authority":"LKA Berlin","legal_basis":"§ 100j StPO",
   "scope":"d_x","deadline":1760000000,"gag_order":true,"decision":null,"provided":null,
   "responded_at":null,"notes":null,"status":"open","days_left":3},
 "holdings":[{"id":"d_x","kind":"drive","exists":true,
   "facts":{"bucket":"d-x","tier":"1TB","status":"active","created_at":1759000000,
     "period_until":1761600000,"members":2}}],
 "notes":["Hand over only what exists (§18.2): ..."]}
```

- `holdings`: every id in the scope (words split at spaces and commas): `kind` `drive` (`d_...`) |
  `bucket` (`d-...`) | `link` (a public link id) | `unknown` (no link of that id either); `facts`
  null when nothing exists, else for a drive `{"bucket","tier","status","created_at","period_until",
  "members"}`, a bucket `{"block_id","quota_bytes","read_only","retention_days","created_at",
  "deleted_at"}`, a link `{"bucket","object_key","created_at","expires_at","downloads","revoked_at"}`.
- `notes`: the plan's legal notes (hand over only what exists; the gag order; no early purge;
  overdue; not legal advice).

### `config show`

```json
{"contract":1,"command":"config show","env":"trial","at":1759900000,
 "default_env":"trial","config_path":"/Users/me/.config/azlin/ctl.toml","keychain":"macOS Keychain",
 "envs":{"trial":{"turso_url":"libsql://azlin-trial-me.turso.io","domain":null,"failover_domain":null,
   "failover_dns":null,"cloudflare_zone":null,"token_server":null,"healthchecks_ping":null,
   "admin_port":null,"dns":[],"ntp":[],
   "providers":{"bucket1":{"type":"s3-compatible","endpoint":"https://s3.example.com",
     "bucket":"azlin-overflow","access_key":"AKEXAMPLE"}}}},
 "secrets":{"repo":null,"clone_dir":null},
 "effective":{"env":"trial","turso_url":"libsql://azlin-trial-me.turso.io","domain":"s3-trial.azlin.io"},
 "providers":[<as in providers list>],
 "dev":{"running":true,"control_url":"libsql://127.0.0.1:8080?tls=0","endpoint":"http://127.0.0.1:9000",
   "token_url":"http://127.0.0.1:8081","state_dir":"/.../iso/dev/state"}}
```

`effective.turso_url` is what this run would connect to (`AZLIN_TURSO_URL` wins, except in live, which
takes only its configured URL); for `--env dev` it is the dev environment's local sqld. `dev` is null when no dev environment is running.
`envs.<env>.providers`: the providers by name, each its `type` and its fields that are no secrets
(absent when there are none); `failover_dns`: the provider that keeps the failover domain's zone
(null: the environment's only provider that keeps DNS records). `providers`: the effective
environment's providers as `providers list` shows them (no keychain needed).

### `dev status [--quick]`

```json
{"contract":1,"command":"dev status","env":"dev","at":1759900000,
 "state":"running","quick":false,
 "mode":"processes","layout":"2+1","block":"b1","endpoint":"http://127.0.0.1:9000",
 "control_url":"libsql://127.0.0.1:8080?tls=0","token_url":"http://127.0.0.1:8081","relay":null,
 "state_dir":"/.../iso/dev/state","nodes_up":3,"nodes_total":3,"failure":null,"started_at":1759899000,
 "nodes":[{"name":"n1","pid":4242,"alive":true,
   "admin":{"role":"leader","ready":true,"leader":1,"applied_index":120,"missing_pieces":0,"objects":7},"error":null,
   "url":"http://127.0.0.1:9001","admin_url":"https://127.0.0.1:9101","log":"/.../nodes/n1/s3d.log"}],
 "services":[{"name":"sqld","pid":4240,"alive":true,"url":"libsql://127.0.0.1:8080?tls=0","log":"/.../sqld.log"},
   {"name":"lb","pid":4250,"alive":true,"url":"http://127.0.0.1:9000","log":"/.../lb.log"},
   {"name":"token","pid":4251,"alive":true,"url":"http://127.0.0.1:8081","log":"/.../token.log"},
   {"name":"proxy","pid":null,"alive":false,"url":null,"log":"/.../proxy.log"}],
 "apps_config":{"path":"/Users/me/.azlin/config.json","exists":true,"profile":"local",
   "token":"http://127.0.0.1:8081","uses_local":true,"names_local":true,
   "backup":"/Users/me/.azlin/config.json.before-local","problem":null}}
```

- `state`: `running` (every node and every started service runs) | `degraded` (one of them is down)
  | `down` (none of them runs, as after a restart of the computer or a crash: the environment and
  its data are kept, and `dev up` or `dev stack up` starts its parts again) | `starting` (a `dev up`
  runs: `up.json` in the state dir, its azctl alive) | `failed` (the last `dev up` failed, or ended
  before it was done; `failure` says why) | `stopped`.
- A pid file written before the computer last started names no process (`pid` null, `alive`
  false): its number may belong to another process now, which is never signalled.
- `--quick` (`quick` true) asks no node: every `admin` is null; it reads only files and pids, so the
  AzCtl GUI polls it for its status light. A stopped, starting or failed environment is a document
  too (`mode` "", empty lists); without `--quick` such an environment fails with `no_environment`.
- A service with `pid` null was never started (`proxy` without `--fault-proxy`, `token` with
  `--no-token`) and does not count against `running`.
- `apps_config`: the shared Azlin config (`$AZLIN_CONFIG`, else `~/.azlin/config.json`; `path` null
  when `AZLIN_CONFIG=off`): its `endpoints.profile`, the token server the apps use after it
  (`token`: its `token`, else the profile's address, else the built-in `local` profile's),
  `uses_local` (that is this environment's token server - with no `endpoints` section too, since
  the apps' built-in profile is `local`), `names_local` (the file itself names this environment's
  token server: what `dev use-local` writes, the GUI's "use local everywhere" is on), `backup`
  (`dev use-local`'s copy of the file before it), `problem` (the file is no JSON object).
- `preset`: the preset `dev up --preset` started (`single`, `stage0`, `cluster`; null: nodes and
  layout as given), `store`: `block` or `v1` (stage 0 and the servers added to it; `""` when
  nothing runs), `hotplug`: its VMs take a new disk while they run (`dev disk add`; a preset's VMs
  do), `disks_per_node`, `vm_memory_mb` (each VM's guest memory: what one more server takes),
  `shape` (only while an environment exists: the ids of the ways it differs from production, from
  the table `azlin_proto::shape::OVERRIDES` - the node.toml keys the local stack sets, the flags the
  nodes start with, and the stack's own rows `intervals-dev` and `control-plane-engine`).

### `dev rebalance [--watch]`

How the local environment's data moves: per disk and per node the fill, what moved and what is
left, the rate, the time to go, and the state. The library answers the same struct typed
(`azctl::api::rebalance`; `rebalance_watch` streams it with a tracker's rate).

```json
{"contract":1,"command":"dev rebalance","env":"dev","at":1759900000,
 "at_ms":1759900000000,"store":"block","state":"rebalancing",
 "nodes":[{"name":"n1","used":67645734912,"total":206158430208,"fill_permille":328,"state":"rebalancing",
   "disks":[{"label":"azlin-data0","used":32212254720,"total":68719476736,"fill_permille":468,
     "failed":false,"evacuating":false,"moved_bytes":null}],
   "moved_bytes":3221225472,"moved_pieces":120,"remaining_bytes":16106127360,"rate":null,"error":null}],
 "moved_bytes":3221225472,"moved_pieces":120,"remaining_bytes":16106127360,"rate":null,
 "eta_secs":null,"map_epoch":null,"settled":null}
```

- `state`: `idle` | `rebalancing` | `evacuating`, the busiest node's. A node's state, moves and
  bytes left come from what it says of its disks: the block store's running rebalance (its pieces and
  bytes so far, since it reports them while it runs) or its evacuations; in the v1 store from its
  PG engine (`bytes_left`, `rate`, `bytes_moved`, `repaired` as
  `moved_pieces`), and a disk the published map drains is `evacuating`.
- `remaining_bytes`: the v1 store's PG engines' own; the block store's an estimate - for a
  rebalance the bytes above the mean fill plus its 5 % slack over the writable disks (the node's
  own stop rule, so it reaches 0 when the node stops), for an evacuation the evacuating disk's
  bytes that did not move yet.
- `rate` (bytes a second) and `eta_secs`: the v1 store's nodes' together; null from the block
  store, whose rate a watcher measures over successive looks (`--watch`, AzCtl's storage view).
- A node that did not answer has `error` and zero figures, left out of the sums.
- `--watch [--every 3]`: a look every few seconds until the moves rest again, with the measured
  rate and time to go; under `--json` one document per look (JSON lines), each the look under
  `doc` with `rate`, `eta_secs`, `moved_run_bytes` (what this run moved) and `done_permille`.

### `dev settings`

What the local settings resolve to on this computer (AzCtl's Settings > Local testing reads it):

```json
{"contract":1,"command":"dev settings","env":"dev","at":1759900000,
 "items":[{"tool":"azinit","used":{"path":"/src/azul-apps/iso/target/debug/azinit","source":"repo_debug","found":true},
           "candidates":[{"path":"/src/azul-apps/target/release/azinit","source":"beside_program","found":false},
                         {"path":"/src/azul-apps/iso/target/debug/azinit","source":"repo_debug","found":true}],
           "version":"azinit dev","need":"processes"}],
 "problems":[{"field":"services.relay.port","message":"port 9001 is kept for the servers' S3 ports"}],
 "vm_profiles":["qemu-arm64-v80-virtio","qemu-x86-v1-virtio"]}
```

- `items`: every program and folder (`tool`: `azinit`, `vm_image`, `vm_disks`, `qemu_x86`,
  `qemu_arm`, `sqld`, `node`, `wrangler`, `iroh_relay`, `state_dir`), in that order: `used` the
  one the environment uses (the setting, else the first found; null: nothing, also when the chosen
  one is gone), `candidates` every place looked at (`source`: `setting`, `beside_program`,
  `app_bundle`, `repo_release`, `repo_debug`, `path`, `homebrew`, `download`, `repo_out`, `repo`,
  `home`), `version` what the used one reports, `need` when a start needs it (`always`,
  `processes`, `vms`, `optional`).
- `problems`: what the checks refuse, by setting (`paths.<tool>`, `services.port_base`,
  `services.<role>.port`, `vms.<field>`, `shapes.<preset>`).

### `dev keys [--show-secrets]`

What a person needs to point a client at the running environment.

```json
{"contract":1,"command":"dev keys","env":"dev","at":1759900000,
 "state":"running","secrets_shown":false,
 "token_url":"http://127.0.0.1:8081","s3_endpoint":"http://127.0.0.1:9000","region":"us-east-1",
 "path_style":true,"control_url":"libsql://127.0.0.1:8080?tls=0",
 "control_token_file":"/.../iso/dev/state/admin.jwt","relay":null,
 "nodes":[{"name":"n1","s3_url":"http://127.0.0.1:9001","admin_url":"https://127.0.0.1:9101"}],
 "drives":[{"id":"d_7f3a","name":"Test drive","tier":"100GB","bucket":"d-7f3a",
   "endpoint":"http://127.0.0.1:9000","region":"us-east-1","path_style":true,
   "access_key_id":"AZK4F2...","secret_access_key":"********","key_expires_at":1791436000,
   "drive_token":"********","quota_bytes":100000000000,"created_at":1759900000}],
 "variables":[{"name":"AZLIN_PROFILE","value":"local"},{"name":"AZLIN_TOKEN_URL","value":"http://127.0.0.1:8081"},
   {"name":"AZLIN_S3_URL","value":"http://127.0.0.1:9000"}],
 "apps_config":{"path":"/Users/me/.azlin/config.json","exists":true,"profile":null,
   "token":"http://127.0.0.1:8081","uses_local":true,"names_local":false,"backup":null,"problem":null}}
```

- `token_url` is null when the environment runs without a token server (`dev up --no-token`).
- `drives`: the test drives `dev drive create` made (kept in the state dir's `drives.json`, gone
  with the environment). `access_key_id` / `secret_access_key` are a long-lived S3 key for the
  drive's bucket (S3 tools, AzDrive's "S3-compatible storage"); `drive_token` is the drive's refresh
  token as the sign-up answered it (it rotates on every credentials refresh: whoever refreshes first
  holds the drive). Both secrets read `"********"` unless `--show-secrets`.
- `variables`: what points a shell, a test or an app at the environment (`AZMEET_RELAY` too when it
  has a relay); `control_token_file` is a path, never the token.
- Fails with `no_environment` when the environment is not running.

### `dev logs [--node <n>] [--lines 40]`

`{"files":[{"name":"n1","path":"/.../nodes/n1/s3d.log","lines":["..."]}]}`: the last lines of each
node's log, then `sqld`, `lb`, `token` and `proxy` (with `--node` only that node's).

### `overflow drill [--block b] [--objects 20] [--size N]`

```json
{"contract":1,"command":"overflow drill","env":"dev","at":1759900000,"block":"b-overflow","ok":true,
 "objects":20,"bytes":20971520,"write_secs":1.2,"read_secs":0.8,"detail":"ok: 20 objects, 20 MB written in 1.2 s, read back in 0.8 s, deleted"}
```

A failed drill is a finding (exit 1).

### `offsite status --node <n>`

```json
{"contract":1,"command":"offsite status","env":"dev","at":1759900000,
 "target":"http://127.0.0.1:8797/","lag_secs":0,"waiting":false,"last_error":null,"copied_objects":42,
 "copied_bytes":104857600,"snapshot_index":1200,"snapshot_age_secs":7200,"snapshot_stale":false,
 "snapshot_ask_error":null,"updated_at":1759899990,
 "audit":{"running":false,"checked":0,"last":{"started_at":1759890000,"done_at":1759890060,"checked":42,
   "read_back":1,"read_bytes":2500000,"found":1,"rewritten":1,
   "gaps":[{"path":"objects/00ab.../00000000000000000017-1f2e3d4c5b6a7980.obj","version":17,"kind":"Missing","rewritten":true}]}},
 "restore":{"state":"done","done":40,"total":40,"bytes":104000000,"failed":[],"buckets":[{"bucket":"d-x","as_of":1759800000}]}}
```

`snapshot_age_secs` is how old the copy's newest Raft snapshot is by the node's own clock, counted from the time
the node cut it (from its upload for one that records no cut time; null when there is none, it carries no time,
or its time is ahead of the clock), `snapshot_stale` whether a restore now would take its deletions from a
snapshot too old (over 48 hours, with entries applied since, or none for that long whatever the node answered the
asks) to be called whole, `snapshot_ask_error` what the node answered the copier's last ask for a fresh one while
the asks fail, or that it accepted the ask and cut nothing (the text
`offsite status` prints says it as "snapshot N, up H h ago"). A node on an older release says none of the
three: they read null.

`audit` is the copy's audit: whether a pass is running and the last finished one; each gap's `kind` is
`"Missing"`, `"NoSidecar"` or `{"Damaged": "<why>"}`, and `rewritten` says it was written again from the
server (one that was not stays for the next pass).

`lag_secs` is the age of the oldest committed version not copied yet (null: this node does not copy; only
the leader does); `waiting` says whether any version waits at all (a version written this second has a lag
of 0), so "the copy holds every version" is `waiting: false` with `unreadable: 0`. `offsite repair --node <n> --bucket <b> --key <k> [--dry-run]` answers
an action document (`"action":"offsite repair"`, planned first like every other action) whose `result` is
`{"version":7,"chunks_fine":3,"chunks_repaired":1}`; `offsite restore --node <n> --wait` answers the
restore's totals (a `failed` entry is a finding, exit 1) and `"announced":[{"bucket","epoch"}]`, the
restore announced to each bucket's devices. `offsite announce --bucket <b>... | --node <n> [--as-of <t>]`
answers `{"announced":[{"bucket","epoch"}]}` (`{"dry_run":true,"buckets":[...]}` with `--dry-run`).

### `backup drill --from <file>`

```json
{"contract":1,"command":"backup drill","env":"dev","at":1759900000,"export_env":"live","made_at":1759800000,
 "tables":[{"name":"drives","rows":104,"matches":true}],"ok":true}
```

A table whose reloaded rows do not give the digest recorded at the export is a finding (exit 1).
`backup export [--out F | --dir D] [--offsite]` answers `{"file":"turso-live-2026-10-15.azlb","tables":61,
"rows":5120,"bytes":402113,"offsite":"https://.../backups/turso-live-2026-10-15.azlb","pruned":[],
"pruned_offsite":["turso-live-2026-09-14.azlb"],"checked":["the export loads into a database and every
table reads back","the file reads back as written","the off-site copy reads back as sent"]}` (`pruned`:
the exports older than `envs.<env>.backup_keep_days` deleted from `--dir`, `pruned_offsite` from the
copy; the newest always stays; `checked`: what was read back before the export counted as made - an
export any of those failed for is an error, nothing is pruned, and the off-site copy's older exports
stay); `backup schedule [--dry-run]` is a plan (`details.files`, `details.load`, `details.at`,
`details.keep_days`); `backup restore --from F --into-env E [--maker KEY] [--token-master-lost] [--force]` answers
`{"into_env":"drill","rows":5120,"tables":61}`.

### `node-config` (no arguments)

```json
{"contract":1,"command":"node-config","env":"dev","at":1759900000,
 "knobs":[{"key":"delete_rate_per_10s","value":"2000","sealed_bytes":null,"version":1759800000,"signed":true},
   {"key":"remote_s3:4:secret_sealed","value":null,"sealed_bytes":64,"version":1759800001,"signed":true}]}
```

A key holding `secret` or `sealed` shows only its size. `signed` false: the nodes refuse the row.

### `cert status`

`{"domain","names","blocks":[{"block","not_before","not_after","days_left","due","own"}],
"failover":{...} (D36, when configured),"schedule":{"installed":bool,"file":path} (the daily
renewal job of this computer, `cert schedule`; null without a HOME),"nodes":[{"node","block_id",
"not_after","days_left","phase","failing","error"}] (each node's own certificate)}`. `own`: every
node of the block serves its own certificate for these names, so the shared one is not needed and
`due` is false.

### `site list` / `site create` / `site set` / `site prefer`

`{"sites": [<site>]}` (or `{"site": <site>}`), a site being `{"name","provider","location","target",
"weight","draining","notes","created_at"}`; `target` is the site's hardware profile (a slug of `profile
list`; the name is contract 1's). A node's `target` (`node list`) is its profile too.

### `watch [--dry-run] [--interval N]`

`{"open":[key],"opened":[{"key","message"}],"resolved":[key],"notices":[text],"held":0,
"problems":[{"kind","text"}],"healthy":true,"status":{...}}`; with `--interval` one JSON line per run. A key is
`<class>:n<node>`, `<class>:b<block>` or `<class>`; `notices` are the texts due this run (sent
unless `--dry-run`), `held` how many wait for the rate limit, `problems` what the run noticed without
stopping: `kind` is `blind` (a rule could not look: the dead-man switch hears `/fail`) or `note` (a
state the watcher says and does not fail on), and `healthy` is false when a problem is blind (a notice
no channel took fails the ping too: `notices` and the status line show it).

### `alerts list [--days 7]`

```json
{"contract":1,"command":"alerts list","env":"dev","at":1760100000,
 "open":[{"id":12,"key":"block-down:b1","class":"block-down","severity":"critical","node":null,
   "block":1,"text":"Azlin critical: block 1 cannot serve. Open AzCtl.","todo":"...",
   "opened_at":1760099000,"delivered_at":1760099010,"resolved_at":null,"muted":false,
   "silenced_by":null}],
 "history":[...],"mutes":[{"class":"node-down","node":3,"block":null,"until":1760107200}],
 "silences":[{"id":4,"matchers":["alert=offsite-missing","node=3"],"starts_at":1760099000,
   "ends_at":1761308600,"reason":"stage 1 keeps no copy","author":"felix"}],
 "watcher_ran_at":1760099880,"channels":{"discord":true,"webhook":false,"ping":true}}
```

`muted`: a mute or a silence holds the page's notice back now; `silenced_by`: the silence that
does (its id; null for a mute or nothing). A silenced page stays open and in the list; it pages
on the watcher's first run after the silence ends.

`open`: the open pages, the most severe first; `history`: those resolved within `--days`, newest
first (at most 200); a page from before the alerts (no class) is left out. `text` and `todo` come
from the text table (`azlin_proto::alerts::RULES`) with the ids put in. `channels` says which
channels this computer knows, not the Worker's. `severity`: `critical` | `warning` | `notice`.

### `alerts rules`

`{"rules":[{"class","severity","subject","when","notice","todo","dedup_secs","clear_secs","event"}]}`,
every class in order; `subject`: `node` | `block` | `control plane`; `notice` holds `{node}` /
`{block}` where the ids go.

### `alerts test [--direct]` / `alerts mute <class> [--for 2h] [--node N | --block B]` / `alerts unmute <class> [...]`

Action documents, done at once (none asks first): `alerts test`'s result
`{"page":<id>,"sent_from_here":null|true|false}`, `alerts mute`'s `{"class","node","block","until"}`,
`alerts unmute`'s `{"class","node","block"}`. An unknown class is a `usage` error naming the
classes; a missing table or column is `not_configured` (`azctl schema apply`).

### `alerts resolve <key> [--dry-run]`

Closes an open page by hand: only a page of a class this azctl does not know (a newer watcher wrote it) or one a
release retired (`alerts::RETIRED`); the page of a class it knows is `refused` (its rule closes it when its condition
is gone), and no open page of the key is a `usage` error. The plan `{"key","class","pages":[<page ids>]}`, the result
`{"key","resolved":n}`; the action writes the audit row `alerts-resolve`. A missing table or column is
`not_configured` (`azctl schema apply`).

### `alert silence add --match L=V ... --for D --reason R [--author A]` / `alert silence list` / `alert silence expire <id>`

`alerts` and `alert` are the same command. `silence list`:
`{"silences":[{"id","matchers":["label=value"],"starts_at","ends_at","reason","author"}]}`, the
silences in force, newest first. `silence add` is an action document whose result is one such
silence (with its new `id`); `silence expire` an action document with `{"id","ended_at"}`. Labels:
`alert` (a class id), `node` and `block` (ids; `n3` = `3`), `site`, `severity`
(`critical` | `warning` | `notice`); every matcher must hold. A duration over 90 days, no
matcher, an unknown label or class, an empty reason, or an unknown id to expire is a `usage`
error; a missing `alert_silences` table is `not_configured` (`azctl schema apply`).

### `token keys [--file KEYS.json] [--year YYYY] --json`

Not a ctl command (`azctl token ...`), so `--json` goes AFTER `keys`. The document never holds the
private keys (the file does):
`{"contract":1,"command":"token keys","env":null,"at":...,"file":"keys.json","year":2026,"keys":[{"id":"100GB/2026","new":true}]}`.

### `finance ...` (Azlin's own VAT, iso/docs/PRICES.md §33)

Read from the payment side's tax tables (`iso/schema/tax.sql`); never a drive (D37). Amounts are
`*_cents` (EUR), rates `rate_permille` (25.5 % is 255), days `YYYY-MM-DD` strings (the journal keeps
UTC days, PRICES.md §22). The settings file is `~/.config/azlin/finance.toml` (filing, `[datev]`,
`[costs]`, `[project]`). Not legal or tax advice (PRICES.md §35.2).

`finance summary [--year Y]`:

```json
{"contract":1,"command":"finance summary","env":"dev","at":1759900000,
 "year":2026,"from":"2026-01-01","to":"2026-12-31","oss_since":"2026-01-01",
 "months":[{"month":"2026-10","gross_cents":10978,"net_cents":9983,"vat_cents":995,"sales":5,"reversals":1}],
 "countries":[{"country":"FR","scheme":"oss","gross_cents":5489,"net_cents":4574,"vat_cents":915,"sales":2,"reversals":0}],
 "gross_cents":10978,"net_cents":9983,"vat_cents":995,"sales":5,"reversals":1,"review":1,"conflicts":2,
 "thresholds":[{"name":"eu_10000","limit_cents":1000000,"previous_cents":0,"current_cents":4574,"share":0.0045,"exceeded":false},
   {"name":"one_item_100000","limit_cents":10000000,"previous_cents":0,"current_cents":4574,"share":0.0005,"exceeded":false}],
 "foreign":[{"country":"CH","policy":"sell","counted_cents":4990,"approx_limit_cents":10700000,"share":0.0005,"level":"ok"}],
 "deadlines":[<deadline>],"journal_entries":6,"notes":["..."]}
```

- `scheme`: `domestic` (German VAT: German consumers, EU consumers under the threshold) | `oss` |
  `non_eu` | `reverse_charge` | `registered` (a jurisdiction outside the EU we are registered in:
  its VAT is in the price and owed there).
- `foreign[].level`: `ok` | `watch` (half of the threshold) | `act` (80 %) | `over`.
- `<deadline>`: `{"filing":"ustva"|"oss"|"zm"|"annual_vat"|"corporate_tax"|"trade_tax"|
  "annual_statements"|"adoption"|"deposit"|"transparency","period":"2026-10","due":"2026-11-10",
  "due_at":1794268800,"days_left":31,"moved":false,"note":"...","amount_cents":76|null,"filed":false}`;
  `moved`: the legal day fell on a weekend or holiday (never for the OSS); `amount_cents`: the
  UStVA's Kz 83 without input VAT, the OSS return's total, null for the ZM and the year.

`finance ustva <YYYY-MM|YYYY-Qn> [--input-vat EUR] [--special-prepayment EUR]`:

```json
{..., "period":"2026-10","figures":{"period":"2026-10","kz81_euros":4,"kz81_tax_cents":76,"other_rates":[],
   "kz45_euros":95,"kz21_euros":0,"kz66_cents":5000,"kz39_cents":0,"kz83_cents":-4924,"booked_vat_cents":80,"entries":6},
 "lines":[{"kz":"81","label":"Steuerpflichtige Umsätze zu 19 % ...","value":"4","cents":400},
   {"kz":"81 tax","label":"Steuer darauf","value":"0.76","cents":76}, ...],
 "due":"2026-11-10","moved":false,"filed":<filing>|null,"notes":["Mein ELSTER ..."]}
```

`lines[].kz`: `81`, `81 tax`, `45`, `21`, then the purchase side when the period has any (`46`,
`47`, `84`, `85`, `89`, `89 tax`, `61`, `67`), `66`, `39`, `83`; `value` as the form takes it (whole
euros for the taxable amounts). `figures` also carries `kz46_euros`, `kz47_cents`, `kz84_euros`,
`kz85_cents`, `kz89_euros`, `kz89_tax_cents`, `kz61_cents`, `kz67_cents` (from the purchase invoices
of the books; `--input-vat` overrides Kz 66). `checks`: the dry run, `[{"level":"error"|"warn"|
"info","text"}]` (against the last period too; an `error` exits 1); `xml_path`: where `--xml FILE`
wrote ELSTER's XML (`Anmeldungssteuern` 2026); `--corrected` marks a corrected return (Kz 10);
`purchase_findings`: invoices of the period whose record looks wrong; `rates`: the rates the sales
in other currencies were converted with, `[{"currency":"PLN","rule":"bmf_monthly_average"|
"ecb_period_end","at":"2026-10","per_eur_micro":4374400}]` (`notes` says the same in words);
`by_settlement`: the entries (`seq`) declared at their provider's euros, their currency quoted by
neither the ECB nor the BMF. `<filing>`: `{"id",
"return_kind","period","figures","journal_seq_to","filed_day","reference","paid_day","note"}`.

`finance oss <YYYY-Qn> [--csv FILE]`:

```json
{..., "quarter":"2026-Q4","return":{"quarter":"2026-Q4",
   "lines":[{"country":"FR","rate_permille":200,"gross_cents":5489,"net_cents":4574,"vat_cents":915,"booked_vat_cents":915,"entries":2}],
   "corrections":[{"country":"FR","period":"2026-Q3","delta_vat_cents":-832,"declared_before_cents":1664,"corrected_cents":832}],
   "balances":[{"country":"FR","vat_cents":83}],"total_vat_cents":83,"nil":false},
 "csv":"#v2.0\n1,FR\n...","csv_error":null,"csv_path":"/tmp/oss.csv","due":"2027-01-31","filed":null,"notes":[...]}
```

`csv` is null with `csv_error` when it can't be written (a correction without the figures filed
for its quarter); `--csv` then exits 1.

`finance datev --from D --to D --out FILE`: `{"from","to","file","entries","bytes","warnings":[..],
"notes":[..]}` (one fiscal year per file, else `refused`).

`finance journal [--from D] [--to D]`: `{"from","to","entries":[<entry>],"total":6,"verified":true,
"chain_error":null|{"kind":"gap"|"bad_link"|"bad_hash",...},"error":null|"..."}`; a broken chain
exits 1. `<entry>`: `{"seq","day","kind","checkout_id","country","scheme","rate_permille",
"gross_cents","net_cents","vat_cents","month","quarter","corrects_period","evidence":"FR,FR,LT",
"rule","conflict","service","provider_ref","charged"}`; `rule`: `two_items` | `one_item` |
`declared_fallback` | `single_item` | `no_evidence`; `charged`: null for a sale in euros, else
`{"currency":"PLN","gross":26199}` (the minor units the payer was charged; `gross_cents` is then the
euros its provider settled, and the returns convert `charged` at the law's rates).

`finance evidence [--days 90]`: `{"days","from","sales","review":[<entry>],"conflicts":[<entry>],
"blocked":[<entry>],"rules":{"two_items":3},"notes":[..]}`.

`finance rates [--check]`: `{"day","table":[{"country","rate_permille","since","source"}],
"changes_after":[{"country","day","from_permille","to_permille"}],"straddling":[{"seq",
"checkout_id","country","paid_day","months","ends_day","change_day","from_permille","to_permille",
"extra_vat_cents"}],"check":null|{"day","differences":[{"country","ours","tedb"}],"error","ok"}}`;
`--check` asks the Commission's TEDB and exits 1 when it differs or can't be asked.

`finance deadlines`: `{"today","deadlines":[<deadline>],"notes":[..]}`.

`finance costs [--month YYYY-MM] [--model [--customers N] [--cash EUR] [--one-time-paid EUR]]`:
`{"items":[{"name","source":<a provider's name>|"finance.toml","monthly_cents","note"}],
"monthly_cents","per_tb_month_cents","compliance_yearly_cents","provider_error":null|"...",
"config_path","month":<month costs>,"purchase_vat":{"kz46_euros","kz47_cents","kz84_euros",
"kz85_cents","kz89_euros","kz89_tax_cents","kz61_cents","kz66_cents","kz67_cents",
"not_deductible_cents","invoices"},"model":null|<model>,"findings":[..]}`.
`<month costs>`: `{"month":"2026-10","invoices":[<invoice>],"invoice_cents","depreciation_cents",
"actual_cents","stored_tb","customers","per_tb_cents":null|n,"per_customer_cents":null|n}` (the
invoices covering the month, net plus VAT that cannot be deducted, assets bought not counted; a
twelfth of the year's write-offs; `stored_tb` the customers' share of the disks' bytes (raw / 1.5);
`customers` the paying drives now). `<invoice>`: `{"id","supplier","number","day","net_cents",
"vat_cents","treatment","category","vat_month","paid","asset","note","findings":[..]}`; `treatment`:
`domestic-19` | `domestic-7` | `reverse-charge-eu` | `reverse-charge-foreign` | `eu-goods` |
`exempt` | `none` | `foreign-vat`. `<model>`: `{"model":{"one_time","yearly","monthly_fixed",
"per_server","per_tb","per_customer":[{"name","cents","note"}],"revenue_per_customer_cents",
"stored_tb_per_customer","tb_per_server","min_servers"},"inputs":{"customers","cash_cents",
"one_time_paid_cents"},"report":{"one_time_cents","yearly_cents","monthly_fixed_cents",
"per_server_cents","per_tb_cents","per_customer_cents","contribution_cents","break_even":null|
<point>,"break_even_with_yearly":null|<point>,"now":<point>,"points":[<point>],"burn_cents",
"runway_months":null|n,"upfront_cents","notes":[..]}}`; `<point>`: `{"customers","servers",
"stored_tb","revenue_cents","fixed_cents","servers_cents","variable_cents","margin_cents"}`. Break-even
counts the monthly fixed, server and per-customer / per-TB costs; one-time and yearly costs are
apart, the runway spreads the yearly ones over their months.

`finance project [--months N] [--start N] [--new N] [--growth %] [--churn %] [--yearly %] [--fill %]
[--vat %]`: `{"assumptions":{"months","start_subscribers","new_per_month","growth","churn",
"yearly_share","vat_permille","fill","tiers":[{"id","month_cents","year_cents","quota_tb","share"}],
"route_monthly","route_yearly"},"costs":{"fixed_monthly_cents","per_tb_month_cents",
"compliance_yearly_cents"},"projection":{"rows":[{"month","subscribers","payments","gross_cents",
"vat_cents","fees_cents","revenue_cents","costs_cents","margin_cents","stored_tb"}],"gross_cents",
"vat_cents","fees_cents","revenue_cents","costs_cents","margin_cents","first_positive_month",
"mor":[{"route":"paddle","fees_cents","margin_cents","ours_minus_mor_cents"}]},
"break_even":[{"tier","period":"month"|"year","price_cents","mor","monthly_cents"}],"notes":[..]}`.
`growth`, `churn`, `yearly_share`, `fill` are shares (0.05); the flags take per cent.

#### The books of the UG (FIN23): assets, ledger, year-end, filings

The books beside the sales come from the sealed `assets` table (unsealed with the inventory key)
and the hash-chained `books_journal` (purchase invoices, stornos, payments, manual bookings,
closed years). Accounts are SKR 04. `finance.toml` adds `[company]` (name, street, zip, city,
tax_number in ELSTER's 13 digits, vat_id, register_court, register_number, founded, business,
hebesatz_percent, manufacturer_id, closing_costs_cents), `[model]` and `[jurisdictions]` (path,
`fx`).

`finance assets [--year Y]`: `{"year","lines":[<asset>],"expensed":[<asset>],"totals":{
"opening_cents","additions_cents","depreciation_cents","disposals_cents","proceeds_cents",
"closing_cents","gains_cents","losses_cents","by_account":{"6220":n}},"findings":[{"id","level":
"error"|"warn","text"}],"closable","rented":[{"id","supplier","monthly_cents"}],"notes":[..]}`;
`<asset>`: `{"id":"server:12","kind","label","supplier","invoice","acquired","method":"one-year"|
"straight-line"|"immediate"|"pool"|"expense","life_months","installed_in","cost_cents",
"opening_cents","addition_cents","depreciation_cents","disposal_cents","proceeds_cents",
"closing_cents","disposed","asset_account","depreciation_account"}`; a record in error exits 1.

`finance ledger [--year Y]`: `{"year","records","verified","chain_error","trial_balance":[{"account",
"name","debit","credit","balance"}],"findings":[..]}` (the balance sheet's accounts from the start,
the rest for the year); a broken chain or a finding exits 1.

`finance yearend [--year Y]` (default: last year): `{"year","balance_sheet":{"assets":[<position>],
"equity_liabilities":[<position>],"total_assets_cents","total_equity_liabilities_cents"},
"income_statement":{"lines":[<position>]},"taxes":{"profit_before_tax_cents","loss_used_cents",
"loss_carried_cents","taxable_income_euros","corporate_tax_cents","solidarity_cents",
"trade_add_backs_cents","trade_income_euros","trade_loss_carried_cents","trade_tax_base_cents",
"trade_tax_cents","corporate_prepaid_cents","trade_prepaid_cents","corporate_provision_cents",
"trade_provision_cents"},"reserve":{"loss_carried_before_cents","allocation_cents","total_cents"},
"net_income_cents","posted","closing":[<booking>],"micro":{"total_assets_cents","revenue_cents",
"micro"},"findings":[..],"register_closable","notes":[..]}`; `<position>`: `{"key":"A.II","label",
"cents","accounts":[["0690",240000]]}` (balance sheet keys `A` .. `E`, income statement `1` .. `8`);
a finding exits 1.

`finance annual [--year Y]`: `{"year","vat":{"year","ustva":<figures>,"prepaid_cents",
"remaining_cents"},"corporate":{"net_income_cents","non_deductible_taxes_cents","income_cents",
"loss_used_cents","taxable_income_euros","corporate_tax_cents","solidarity_cents","prepaid_cents",
"remaining_cents","loss_carried_cents","lines":[{"label","value"}]},"trade":{"profit_cents",
"add_backs_cents","trade_income_euros","base_cents","hebesatz_percent","trade_tax_cents",
"prepaid_cents","remaining_cents","loss_carried_cents","lines":[..]},"notes":[..]}`.

`finance ebilanz [--year Y] --out FILE [--elster FILE]`, `finance deposit [--year Y] --out FILE`,
`finance export [--year Y] --out DIR`: `{"year","files":[{"name","path","bytes","what"}],"checks":
[{"level","text"}],"notes":[..]}`; an `error` check (E-Bilanz) or any check (deposit, export) exits
1. The E-Bilanz is XBRL of taxonomy 6.9 (MicroBilG shell); `--elster` also writes ELSTER's transfer
around it. The export writes `bookings-Y.csv`, `assets-Y.csv`, `invoices-Y.csv` and `datev-Y.csv`.

`finance zm <YYYY-Qn> [--csv FILE]`: `{"quarter","lines":[{"vat_id","net_cents","entries"}],"csv",
"csv_path","csv_error","notes"}` (ELSTER's ZM import 3.0); no CSV exits 1.

`finance jurisdictions [--code CC] [--fx-ecb]`: `{"today","table","schema_version","fx":{"GBP":
0.85},"fx_source":"ecb"|"finance.toml","registered":["GB"],"statuses":[{"code","name","level":
"not_taxable"|"blocked"|"ok"|"watch"|"act"|"over"|"register"|"registered"|"unknown","share",
"sales_cents","transactions","counted","threshold","currency","from","to","policy","note"}],
"alerts":[{"code","text"}],"code","checklist":[..],"checkout_rate_permille","evidence_fields":[{"field":
"region"|"postal_code","why"}],"notes":[..]}`; an alert exits 1. The table is the one built into
azlin-tax (`data/jurisdictions.toml`) unless `[jurisdictions] path` names another. A region (US state,
Canadian province) whose sales' regions are not recorded counts all of its country's sales as an upper
bound: `ok` with a note "at most ..." while that stays under half, else `unknown`.
`evidence_fields` (with `--code`): what the checkout would need beyond the country, all optional.

### `prices ...` (the price ladders, iso/docs/PRICES.md)

Amounts are `*_cents` in the ladder's currency (EUR, VAT included), shares `*_permille`, times unix
seconds. Read with the operator's own key chain (`map_keys`): a row that does not verify is listed
under `refused`, never shown as a price.

`prices show`:

```json
{"contract":1,"command":"prices show","env":"dev","at":1791590400,
 "active":{"version":1,"name":"decided","currency":"EUR","active_from":1789862400,"active_until":null,
  "tiers":[{"id":"1TB","quota_bytes":1000000000000,"prices":{"EUR":{"month_cents":599,"year_cents":5999}},
            "methods":[],"yearly_only":false,"watch_fill":true}],
  "sell_limit_permille":1000,"growth_alert_permille":700,"fill_alert_permille":500,"note":""},
 "versions":[{"version":1,"name":"decided","active_from":..,"active_until":null,"tiers":8,"state":"active"}],
 "changes":[{"id","from_version","to_version","tiers":[..],"announced_at","effective_at","note"}],
 "scheduled":[the changes announced and not yet in effect],
 "refused":[{"table":"price_ladders","id":3,"refusal":{"kind":"unsigned"}}],
 "drafts":[{"name","tiers","computed","updated_at","draft":{"ladder":{..},"params":{..} or null,"competitors_version"}}],
 "capacity":{the token server's capacity_status body: "at","ladder_version","stage","map_epoch","usable_bytes",
  "limit_bytes","sold_bytes","free_bytes","used_permille","growth_alert","growth_alert_permille",
  "fill_alert_permille","tiers":[{"id","quota_bytes","state":{"state":"open"} or {"state":"closed","reason":
  "capacity-full"|"capacity-unknown"|"not-sold"|"not-ready"},"sold_drives","sold_bytes","watch_fill"}],
  "fills":[{"tier","trend":{"permille","per_30_days_permille","days_to_full"},"alert","samples"}],
  "refused_rows":[..],"map_refused":[..],"missing_issuer_keys":[..],"trusted","dev"} or null,
 "capacity_at":..,"margins":[the active ladder's, as in `prices plan`],"missing_issuer_keys":["20TB"],
 "year":2026,"open_decisions":[..]}
```

`prices compute [--params FILE] [--competitors V] [--floor-fill %] [--floor-margin %] [--cost-per-tb EUR]
[--undercut 200GB:25,2TB:10] [--endings 49,99] [--mix 100GB:30,..] [--customers N] [--yearly-permille N]
[--fill-permille N] [--offline]` (changes nothing):
`{"params":{"currency","step_gb","max_gb","sizes_gb":[..],"fill_floor_permille","floor_margin_permille",
"cost_cents_per_tb_month","vat_permille","fee_ppm","fee_fixed_cents","support_cents_month",
"undercut":[{"up_to_gb","permille"}],"endings":[49,99],"yearly_without_envelope_months"},
"competitors":{"version","read_on","plans":[{"provider","plan","size_gb","month_cents","year_cents",
"currency","read_on","source"}],"note"},"competitors_signed":bool,"warnings":[..],
"rows":[every 50 GB step: {"size_gb","month_cents","year_cents","floor_month_cents","floor_year_cents",
"competitor_month":{"provider","plan","size_gb","cents"} or null,"competitor_year":..}],
"tiers":[the rows at the tier sizes],"margins":[{"tier","size_gb","month_cents","year_cents",
"stages":[{"stage","label","cents_per_tb_month","fills":[{"fill_permille","month":{"net_cents_month",
"cents_month","permille"} or null,"year":{..}}],"break_even_month_permille","break_even_year_permille"}]}],
"worst":[{"stage","label","usable_tb","worst":{"size_gb","period","cents_month","per_tb_cents_month",
"sold_out_cents_month"}}],"scenario_input":{"mix":[{"size_gb","permille"}],"customers","yearly_permille",
"fill_permille"},"scenarios":[{"stage","label","result":{"customers","revenue_cents_month",
"fees_cents_month","support_cents_month","infra_cents_month","profit_cents_month","sold_quota_gb",
"stored_gb","sold_out_customers","sold_out_profit_cents_month"}}],
"charts":[{"id":"price-month"|"price-year"|"per-tb-month"|"per-tb-year"|"margins-0"|"margins-1p"|"margins-2",
"title","svg","svg_dark"}]}`. The charts are complete SVG documents (AzCtl draws them as images).

`prices plan <draft> [--from now|YYYY-MM-DD|RFC 3339]` (exit 1 when the draft cannot be signed):
`{"draft","version","against","ladder":{as it would be signed},"tiers":[{"id","before":{"month_cents",
"year_cents"} or null,"after":..,"change":"new"|"same"|"cheaper"|"dearer"|"mixed"|"dropped"}],
"margins":[..],"gate":{"capacity_known","limit_bytes","sold_bytes","free_bytes","used_permille",
"growth_alert","tiers":{"1TB":{"state":"open"}}} or null,"closed":[ids],"new_tiers":[ids],
"missing_issuer_keys":[ids],"year","warnings":[..],"ok":bool,"error":string or null}`.

`prices draft list`: `[{"name","tiers","computed","updated_at","draft"}]` (a bare array in the
envelope's body). `prices competitors show`: `{"newest":{a table} or null,"versions":[..],"refused":[..],
"seed":{the seed table}}`.

---

### Release images, hardware profiles and release keys

The image pipeline of [RELEASES.md](RELEASES.md): the GUI runs each step, shows its document, and never holds
a key, writes Turso itself or offers a way around a failed check. A check that fails is a finding (exit 1)
or a `refused` error, never a prompt. Passphrases (phase A's dev key) go to stdin with `--passphrase-stdin`;
the Touch ID prompt of phase B is the OS's own.

`image list` (the serialization of `azctl::api::ImagesDoc`, which the AzCtl GUI gets typed):

```json
{"contract":1,"command":"image list","env":"trial","at":1792000000,
 "images":[{"image_slug":"generic-x86-v1","version":"v1.2.0","arch":"x86","cpu_baseline":"v1","state":"active",
            "kernel_size":12582912,"uploaded_by":"5c1e0a77","uploaded_at":1792000000,"verified_at":1792000100,
            "activated_at":1792000200,"retired_at":null,"approvals":1,
            "profiles":["qemu-x86-v1-virtio","t640-x86-v4-xfs12disk"]}],
 "prepared":{"image_slug":"generic-x86-v1","version":"v1.3.0","staging":"/Users/op/.cache/azlin/images/generic-x86-v1/v1.3.0",
             "imported_at":1792100000,"reproduced":true,"signed":false,"uploaded":false,
             "differences":["input kernel: 7.2.12 -> 7.2.13"],"errors":[]}}
```

`images`, newest first: `state` is `uploaded` | `verified` | `active` | `retired`; `uploaded_by` is the signing
key's id; `approvals` counts the paired phone's approvals of its activation; `profiles` are the hardware
profiles it covers. `prepared` is the image staged last on this computer (`~/.cache/azlin/images/<slug>/<version>`,
null before the first import), each step read from its staging folder: `reproduced` from `reproduced.json`
(null before `image reproduce`), `signed` from `manifest.sig`, `uploaded` from Turso, `differences` against the
active image of its line, `errors` the names of the file checks it fails.

`image import-ci <image_slug> <version> --run <id> | --dir <path>` (a finding exits 1):

```json
{"contract":1,"command":"image import-ci","env":"trial","at":1792000000,
 "image_slug":"generic-x86-v1","version":"v1.2.0","staging":"/Users/x/.cache/azlin/images/generic-x86-v1/v1.2.0",
 "channel":"release","commit":"3f2a...","ok":false,
 "checks":[{"name":"SHA256SUMS matches the files","ok":true,"detail":"5 files"},
           {"name":"the inputs are the pins of this azctl","ok":false,"detail":"kernel: 7.2.12 bb18... pinned, 7.2.13 ... built"}]}
```

The checks, in order: `SHA256SUMS matches the files`, `the manifest reads` (only when it does not),
`the manifest names this image`, `every artifact's size and chunk hashes`, `the inputs are the pins of this
azctl`, `the kernel is under its cap`, `no draft profile is covered`, `the manifest's commit is its tag's`,
`the version is new and ordered for its line`, `every covered profile is registered with the same devices`.

`image reproduce <image_slug> <version>` (exit 1 when not reproduced):

```json
{"contract":1,"command":"image reproduce","env":"trial","at":1792000000,"image_slug":"generic-x86-v1","version":"v1.2.0",
 "reproduced":true,"differences":null,
 "files":[{"file":"kernel","local":"ab12...","ci":"ab12..."},{"file":"manifest.json","local":"77be...","ci":"77be..."}]}
```

`image media <image_slug> <version> --iso | --disk`: `{"image_slug","version","media":"iso"|"disk","path"}`: a
local file, read from the control database and checked against the signed manifest.

`profile list`:

```json
{"contract":1,"command":"profile list","env":"trial","at":1792000000,
 "profiles":[{"slug":"t640-x86-v4-xfs12disk","arch":"x86","cpu_level":"v4","draft":true,
              "drivers":["ahci","mpt3sas","tg3"],"firmware":["intel-ucode/06-55-04"],"devices_sha256":"9c01...",
              "registered":true,"confirmed_at":null,"retired_at":null,"differs":false,"servers":["n1"]}]}
```

`differs`: the row in the control database names another device set than the checked-in file.

`profile capture <file> --slug <slug> [--out <file>]`: `{"slug","profile":"<the profile file>","written":path or null}`.

`release key status`:

```json
{"contract":1,"command":"release key status","env":"dev","at":1792000000,
 "dev_key":{"key_id":"5c1e0a77","sealed":true,"unsealed_file":false},
 "compiled":{"current":"a1b2c3d4","next":"e5f6a7b8"},
 "keychain":{"built":false,"note":"the production release key lives in the macOS Keychain ..."}}
```

The image, profile and key actions (plan with `--dry-run`, run with `--yes` where the table of the next
section says so; `details` and `result`):

| command | details | result |
|---|---|---|
| `image sign <image_slug> <version> [--dev] [--passphrase-stdin]` | `{"image_slug","version","channel","manifest_sha256","checks":[<as import-ci>, "the local build reproduced CI's bytes", "the signing key fits the channel"],"diff":[string]}`; a failed check is a warning in the plan and `refused` in the run | `{"key_id","sig":path}` |
| `image upload <image_slug> <version>` | `{"image_slug","version","key_id","chunks":n,"profiles":[{"slug","devices_sha256"}]}`; refused when unsigned, uploaded already, or covering a draft | `{"state":"uploaded","chunks":n}` |
| `image verify <image_slug> <version>` | `{"image_slug","version","key_id"}` | `{"state":"verified","bytes_read":n}` |
| `image activate <image_slug> <version> --approval <file> --confirm <version>` | `{"image_slug","version","channel","state","servers":[names]}` (`servers`: the nodes whose profile it covers); a release image without `--approval` is refused, `--confirm` other than the version is `needs_confirmation` | `{"state":"active","servers":[..]}` |
| `image push <image_slug> <version> --node <n> [--approval <file>]` | `{"image_slug","version","node"}` | `{"node","answer":{"staged":version}}` |
| `image retire <image_slug> <version>` | `{}` (refused while a node is told to run it) | `{"state":"retired"}` |
| `image gc [--apply]` | `{"delete":[{"target","version"}]}` (without `--apply`: the plan, `dry_run` true) | `{"rows_deleted":n}` |
| `profile register [<slug>...]` | `{"profiles":[slugs]}` (steps: insert or update, draft or confirmed); a confirmed profile registered again with other devices is refused | `{"registered":[slugs]}` |
| `release key new --dev --share-b <file> [--share-c <file>] [--passphrase-stdin]` | `{"dev","share_b","share_c","offline_export"}`; under `--json` share C needs `--share-c`; without `--dev` (the production key) `not_configured` until the Keychain signer exists | `{"key_id","public","share_b","share_c"}` (the public half only; never a share's content) |
| `release key new --offline-export <file>` | as above | `{"key_id","public","export"}` |
| `release key import --dev --share <file> --share <file> [--passphrase-stdin]` | `{"dev","shares":[paths]}` | `{"key_id","public"}` |
| `release allow-downgrade <version> --out <file> [--dev] [--passphrase-stdin]` | done at once | `{"version","key_id","file"}` |

## Action commands (plan with `--dry-run`, run with `--yes`)

Each answers with the action document; `details` and `result` per command:

| command | details | result |
|---|---|---|
| `block order --type <server type> --count 3 [--provider <name>] [--locations dc-a] [--uplink-10g]` | `{"provider","server_type","count","locations":[..],"uplink_10g","products":[{"id","name","price_monthly_net","price_setup_net","locations":[..]}],"chosen":{"id","name","location","price_monthly_net"} or null,"total_monthly_net":string or null}` | `{"transactions":[{"id","status"}]}` |
| `node provision <server> --block b --slot s [--provider <name>] [--create <type> --location <location>] [--ip ..] [--site ..] [--profile ..]` | `{"block","slot","name","hostname","server":{"provider":<its name>,"provider_type":<its type id>,"kind":"dedicated"/"virtual","id" (dedicated) / "name" (virtual),"type","location","ip"},"site","profile","target","image":{"image_slug","version","sha256"} or null,"image_url":null,"image_sha256","data_disks":[..],"slot_taken_by":string or null,"refuses":[string]}` (`refuses`: what makes the run refuse, empty when it can go; `target` is the profile again and `image_url` is always null, both kept for contract 1: the disk image of the newest active image covering the profile goes over SSH, never as a URL) | `{"node_id","node_toml":path,"healthy":bool}` |
| `node move <node> <new-server> --boot-disk .. [--provider <name>] [--create <type> --location <location>] [--ip ..] [--profile ..] [--keep-data] [--cancel-old]` | `{"node","block","slot","new_server","provider","create","location","profile","target","site","boot_disk":{"device","data_partition"},"keep_data","node_toml":path or null,"cancel_old"}`; no node.toml on this computer: a warning, the run refuses; a stop before the nodes row changes undrains the node again | `{"node","ip","healthy":true,"old_server_cancelled":bool}` |
| `node replace <old> <new-server> --boot-disk .. [--provider <name>] [--data-disk ..] [--cancel-old]` | `{"old","block","slot","new_server","provider","cancel_old","provision":{the provision plan's details, the old slot counted free}}`; the first step removes the old node (one transaction); a refusing provision plan refuses before anything changes | `{"removed","node","provision":{the provision result},"old_server_cancelled":bool}` |
| `overflow up [--storage <name>] [--endpoint ..] [--bucket ..] [--access-key ..] [--name b-overflow] [--layout 2+1] [--provider <name>] [--server-type <type>] [--location <location>]` | `{"name","layout","endpoint","bucket","access_key","secret_source","block_endpoint","servers":{"count","type","location","provider"}}` (`servers.provider`: the provider's name; `dev` in dev, where `type` is `process` and `location` `local`) | `{"block_id","nodes":[name]}` |
| `providers add <name> --type <type> [--set field=value ...]` | `{"name","type","fields":{field:value},"secrets":[field names]}` (steps: ctl.toml, then each secret into the secrets repo, by name only) | `{"name","type"}` |
| `providers set <name> --set field=value ...` | as for `providers add` (an empty value clears a field that is no secret) | `{"name"}` |
| `providers remove <name>` | `{"name"}` (destructive; its secrets stay in the secrets repo) | `{"name"}` |
| `rollout start <version> [--block b] [--no-wait]` | `{"version","blocks":[..],"order":[{"block","node","from","to"}]}` (refused, `not_found`, unless an active image at the version covers every node of the order) | `{"set":[{"block","node"}],"complete":bool}`; every row the nodes act on is signed first, and each upgraded node not anchored to the keychain's generation is anchored (a failure is a warning; AZLINSEC17) |
| `rollout halt [--reason ..]` | `{"reason"}` | `{"halted":true}` |
| `rollout resume` | `{}` | `{"halted":false}` |
| `rollback <version> [--block b]` | `{"version","nodes":[{"block","node","from"}]}` | `{"set":[{"block","node"}]}` |
| `disk evacuate <node> <disk>` | `{"node","disk","pieces_move_to":[disk labels]}` | `{"node","disk"}` |
| `disk rebalance <node>` | `{"node"}` | `{"node"}` |
| `disk burnin <node> <disk> --confirm <serial> [--format]` | `{"node","label","slot","tag","serial","lifecycle","map_state"}` (destructive; without `--confirm` naming the disk's serial or tag the run is a `needs_confirmation` error, a wrong one `refused`) | `{"run_id","label","tag","slot"}` |
| `disk burnin-abort <node> <disk>` | `{"node","label","tag"}` | `{"aborting"}` |
| `secrets rotate token-master` | `{"name","blocks":[..],"epochs":[..],"generation":{"from","to"},"overlap_secs","access_keys":n,"token_server":"restart (dev)" or "push (secrets push token-server)"}`; finishing an interrupted rotation (its generation is active in Turso, the keychain lags): `"resumed":true`, `"token_server":"unchanged"` | `{"blocks":[{"block","epochs":[..]}],"generation","activated_at","old_generation_until","access_keys_resigned","token_server":"restarted" or "pushed" or "none (dev up --no-token)"}`; resumed: `{"generation","resumed":true}` |
| `secrets rotate node-admin <node>` / `--all` | `{"name":"node-admin","nodes":[{"node","admin_url","token":"present" or "missing","pending":bool}]}` | `{"nodes":[{"node","rotated":bool,"verified":bool,"error"}]}`; a node not rotated is a finding (exit 1) |
| `secrets rotate box-keys` | `{"name":"box-keys","nodes":[names],"blocks":[names],"own":["inventory-key","moderation-key"],"stuck":[why, one per node that cannot be changed]}`; with a stuck node the run is `refused` and changes nothing | `{"nodes":n,"blocks":n,"own":[..],"rows":n}` |
| `secrets rotate identity` | `{"name":"identity","strong_here":bool,"strong_files":bool}` | `{"public_key","files":n,"strong_files":bool,"waiting_for":n}`, and `"recovery_key"` once for a new key (as `secrets init`) |
| `secrets anchor [<node>]` / `--all` | `{"generation","key_id","nodes":[{"node","admin_url","token"}]}` | `{"nodes":[{"node","anchored":bool,"error"}],"rows_signed":n,"rows_left":n,"token_rows":{"families","recovery_keys","bans","claims","adopted","drives","drives_left","drives_ready","left"}}` (every row the nodes act on is signed by the generation first, and the token server's rows MAC'd again, AZLINSEC17; `rows_left` / `token_rows.left`: rows without a valid signature / MAC, left as they are and refused; `token_rows.drives`: drive entitlements MAC'd again, `drives_left`: drive rows left unsigned or changed after their MAC, `drives_ready`: every drive row carries a valid MAC - then the run sets the signed knob `drive_mac_required` and the token server refuses a drive row without one, WO-1); a node not anchored is a finding (exit 1) |
| `payments accept <id> [--note ..]` | `{"id","checkout_id","kind","amount_cents","action"}` | `{"action"}` |
| `payments keep <id> [--note ..]` | `{"id","checkout_id","amount_cents","currency","action"}` (a late `paid` payment nobody decided on that still waits: any other event is `refused`, and so is one a refund booked after it answers - the refusal names the one that waits; a second payment is decided beside its word, in its `reason`, which the books read; no refund is asked) | `{"action"}` |
| `finance post` | `{"pending"}` | `{"posted"}` |
| `finance invoice add --supplier S --number N --day D --net EUR [--vat EUR] [--treatment T] [--category C] [--from D --to D] [--asset ID] [--paid D] [--note ..]` | `{"invoice":<invoice>}` (a known supplier fills the treatment and category; warnings: what looks wrong, the supplier's note) | `{"seq","hash"}` |
| `finance invoice storno <seq> --reason R` | `{"cancels","reason"}` | `{"seq"}` |
| `finance invoice paid <seq> --day D` | `{}` | `{"seq"}` |
| `finance book --day D --debit A --credit A --amount EUR --doc X --text T [--tax none|input-19|input-7|output-19|output-7]` | `{"booking","lines":[{"account","debit","credit"}]}` | `{"seq"}` |
| `finance yearend --post [--year Y]` | `{"net_income_cents","closing":[<booking>]}` (refused before the year is over, when closed already, or with assets in error) | `{"seq"}` |
| `finance submit ustva <period> [--corrected] / ebilanz <year> [--certificate FILE] [--test]` | `{"checks":[..],"eric":{"ok","validation","server"},"bytes"}` (ERiC's check; a build without the `eric` feature says what is missing) | `{"answer":{"ok","validation","server"}}`; a real transfer is recorded as filed |
| `finance settings ... [--register CC:rate]` | `{"settings":{"registered:GB":"200"}}` | as before |
| `finance filed <kind> <period> [--reference ..] [--paid D] [--note ..]` | `{"kind","period","reference","paid_day","journal_seq_to","figures"}` | `{"id"}` |
| `finance settings [--oss-since D] [--taxation ist\|soll] [--sell CC] [--block CC]` | `{"settings":{"oss_since":"2026-11-01","policy:GB":"block"}}` | `{"set"}` |
| `payments stop-mandate <id>` | `{"id","checkout_id","mandate_ref","checkouts":n,"tokens_issued":n}` | `{"action","mandate_ref"}` |
| `payments cash activate <code> --received <cents> [--accept-short]` | `{"checkout_id","amount_cents","received_cents","tier","months","token_url"}`; refused (`refused`) unless the code checks out and `received` is at least the price (or `--accept-short`, then a warning) | `{"status"}` (the checkout's after the signed `paid` event went to the token server's webhook: `approved`, else a warning) |
| `payments cash reject <code> --reason ..` | `{"checkout_id","reason","status"}` (destructive; a waiting or expired cash checkout only) | `{"status":"rejected"}` |
| `drives ban <drive> --reason .. --grace <hours>` | `{"drive","bucket","reason","grace_hours","ban_until","public_links":n,"long_lived_keys":n,"share_manifests":n}` (destructive; the steps say what stops at once and when it locks; refused for a drive banned already) | `{"ban_until","share_manifests_blocked":n}` |
| `drives unban <drive>` | `{"drive","bucket","ban_reason","ban_until","locked":bool,"bucket_restored":bool}` | `{"unbanned":true,"bucket_restored":bool}` |
| `drives delete-objects <drive> (--share <link> \| --key <k> ...) --reason ..` | `{"drive","bucket","source":"share <id>" or "the keys given","count":n,"keys":[the first 50],"reason"}` (destructive; never a file name) | `{"deleted":n,"failed":n,"blocked":n}` |
| `authority respond <id> --decision .. --provided .. [--notes ..]` | `{"id","authority","decision","provided","gag_order","deadline","overdue"}` | `{"responded_at"}` |
| `prices apply <draft> [--from D] [--until D]` | the plan of `prices plan` (refused when it is not ok) | `{"version","hash","key_gen","issuer_keys":{"done","summary"} or {"error"} or null,"next":"azctl secrets push token-server" or null}` |
| `prices schedule --from-version F --to-version T --effective D [--announce D] [--tiers 1TB,2TB] [--note ..]` | the change: `{"id","from_version","to_version","tiers","announced_at","effective_at","note"}` (refused with less than 60 days' notice for a change that costs customers more) | `{"id","hash"}` |
| `prices draft seed` | `{}` (the steps name each draft added or kept) | `{"added":[names]}` |
| `prices draft compute <name> [the compute flags]` | `{"ladder","params","competitors_version"}` | `{"name"}` |
| `prices draft set <name> --file LADDER.json` / `prices draft delete <name>` | `{}` | `{"name"}` / `{"deleted":n}` |
| `prices competitors seed` / `prices competitors apply --file TABLE.json` | the table as it would be signed (the next version) | `{"version","hash"}` |
| `secrets issuer-keys [--year YYYY]` | `{"year","tiers":[..],"new":[ids],"kept":[ids],"store":"secrets repo trial/token-server.issuer_keys" or "dev token server"}` | `{"new":[ids]}` |
| `revoke <drive> [--member m]` | `{"drive","member","bucket","tier","status","members":[..]}` | `{"revoked":true,"keys_revoked":n}` (a whole drive: its bucket's long-lived keys too) |
| `link block <link-id> [--reason ..] [--report N]` | `{"link_id","bucket","object_key","reason","report"}` | `{"blocked":true}` |
| `link unblock <link-id>` | `{"link_id","active_blocks"}` | `{"lifted":n}` |
| `reports decide <id> <decision> [--block]` | `{"id","url","link_id","decision","status":"actioned"/"rejected","block_link":bool,"link":{"bucket","object_key"} or null}` | `{"status"}` |
| `lb sync` | `{}` | `{"creates":[..],"updates":[..],"deletes":[..]}` |
| `dns rdns` | `{"records":[{"ip","ptr"}]}` | `{"set":n}` |
| `dev down --wipe` | `{"wipe":true,"state_dir","processes":[{"name","pid"}]}` | `{"stopped":[names],"wiped":true,"state_dir"}` |
| `dev drive delete <id>` | `{"id","name","bucket","access_key_id"}` | `{"deleted","bucket"}` |
| `dev disk evacuate --node <n> --disk <label>` | the block store: `disk evacuate`'s; the v1 store: `{"node","disk","map_disk","epoch","store":"v1"}` (destructive; refused when fewer than six disks would stay in) | the block store: `disk evacuate`'s; the v1 store: `{"epoch","map_disk"}` |
| `dev use-local` | `{"path","existed","backup","before":<endpoints or null>,"after":<endpoints>,"variables":[{"name","value"}]}` | `{"changed":bool,"path","backup"}` |
| `dev use-default` | `{"path","backup":path or null,"before","after":<endpoints or null>}` | `{"changed":bool,"path"}` |

`dev use-local` writes the shared Azlin config's `endpoints` section the way azul-appkit's
`azlin_config.rs` reads it - `profile` `local`, `token` the environment's token server, `s3` its
load balancer, `relay` its relay when it has one - and keeps every other key of the section and
every other section of the file (the look). Before it writes it copies the file to
`<config>.before-local` (`{}` when there was none) - unless that copy exists already: a second
run keeps the copy from before the local environment; a plan's `steps` show the section before
and after. `dev use-default` puts back the section that copy held and deletes the copy; without a copy
it removes `profile`, `token`, `s3` and `relay` when the token is still this environment's. Both
answer `changed` false (and `steps` empty, no confirmation) when there is nothing to change. A file
that is no JSON object is refused (kind `refused`) and left alone; `AZLIN_CONFIG=off` is
`not_configured`.

Six `dev` commands change only the local, throwaway environment and need no confirmation; they
answer with an action document with `done` true (`--dry-run` plans each but `dev node add`):

| command | details | result |
|---|---|---|
| `dev up [--processes \| --vms] [--preset single\|stage0\|cluster \| --nodes N --layout k+m] [--no-token] ...` | `{"mode","nodes","layout","token_server","load_balancer","store","state_dir","preset","memory":{"total_mb","budget_mb","nodes_mb","need_mb","fits","reason"}}` | `{"already_up":bool,"resumed":bool,"environment":<the dev status --quick document's body>}` |
| `dev disk add --node <n> [--size 4GiB]` | `--dry-run`: the plan's `{"node","bay","label","store","vm","dir","image","size_bytes","serial","monitor","monitor_commands":[..],"steps":[..]}` | `{"node","label","bay","tag","size_bytes","store","rebalancing":bool,"map_epoch"}` |
| `dev node add [--dc dev1]` | - | `{"name","id","dc","disks","map_epoch"}` |
| `dev down` (without `--wipe`) | `{"wipe":false,"state_dir","processes":[{"name","pid"}]}` | `{"stopped":[names],"wiped":false,"state_dir"}` |
| `dev drive create [--tier 100GB] [--name ..] [--show-secrets]` | `{"tier","name","token_url"}` | `{"drive":<a dev keys drive>,"secrets_shown":bool}` |
| `dev open-azdrive [--azul <dir>]` | `{"binary","data_dir","variables":[{"name","value"}]}` | `{"pid","binary","log","data_dir"}` |

`dev up` (and `dev stack up`) on an environment that is kept but not running (`state` `down` or
`degraded`, as after a restart of the computer) starts again each part that does not run, the
servers one by one, and keeps its data: `resumed` true; on one that runs, nothing starts
(`already_up` true).

While they run, `dev up` and `dev down` print their progress on stderr, one line per step
(`sqld: starting on 127.0.0.1:8080`, `n1: starting`, `n1: healthy (s3 :9001, admin :9101)`,
`load balancer: starting on 127.0.0.1:9000`, `n1: stopping`, ...): the AzCtl GUI shows them as they
come; so do `dev disk add` and `dev node add` (`n1: a blank 4.0 GiB disk in bay 12 (azlin-blank12)`,
`n1: the burn-in of azlin-data12 passed`, `cluster map eu1 epoch 3: 1 servers, 13 disks in`). A
`dev up --preset` sizes the VMs' memory and the directory disks and gives the VMs the disk
controller that takes a new disk while they run; a fresh start this machine's memory cannot hold
(the VMs' guest memory, QEMU's beside each, the local services, against the total less a 2.5 GB
reserve) is refused with `refused` and the reason before anything starts, and its plan shows the
memory as a step and the refusal as a warning. `dev disk add` makes the next directory disk, or
hot-plugs a sparse blank image into the VM through its QEMU monitor (refused on VMs started
without a preset's controller); the node picks it up, and the block store spreads its pieces
over its disks, while the v1 store burns it in and publishes the next map epoch with it (as
`dev node add` publishes one with the new server and its disks; the v1 store only, refused when
it does not fit beside what runs). An epoch waits while two are unsettled, as `map apply`. `dev drive create` is a development sign-up (`POST /v1/drives` at the local token server, no
payment) plus a long-lived S3 key for the drive's bucket; it fails with `refused` when the
environment runs without a token server. `dev open-azdrive` starts AzDrive from the azul checkout's
`target/release` (the checkout as `azctl test gui` finds it: `--azul`, `$AZUL_DIR`, `../azul` next to
this repository; `not_found` when there is no checkout or no build) with `variables` and
`AZLIN_DATA=<state dir>/apps-data` (its own drives list), detached; its log is
`<state dir>/azdrive.log`.

Three commands change something small and need no confirmation; they answer with an action document
with `done` true at once: `reports add --url .. --reason .. --category .. [--reporter-name ..]
[--reporter-email ..]` (a notice received by mail; `result`: `{"id"}`), `authority add --authority ..
--legal-basis .. --scope .. [--deadline YYYY-MM-DD] [--gag-order] [--notes ..] [--received
YYYY-MM-DD]` (a request received by letter; `--dry-run` plans it; `details`: the fields, `result`:
`{"id"}`) and `disk rescan <node>` (`result`: `{"added":[labels]}`).

A plan reads but never writes: Turso is read, a provider's GET calls go to the provider (or the
stand-in `AZLIN_PROVIDER_API`, or the recorded fixtures in dev), its POST / PUT / DELETE calls are
only listed. In `dev` the providers are the recorded fixtures (`iso/fixtures/`) unless
`AZLIN_PROVIDER_API` names a stand-in, so every action can be planned and run against
`azctl dev up --processes`.

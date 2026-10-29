# Storage v1, phase P3: the metadata group, mode (b) ingest, the off-site copy

What phase P3 built, and the exact runs that prove it. They passed on the process stack (2026-10-15) and
in one QEMU VM with 12 disks (2026-10-17); [../STATUS.md](../STATUS.md) has the results. The design is
[monetization5.md](../../planning/monetization5.md) (sections 3, 4, 8, 8.7, 9.3).

## What runs where

| Piece | Code | Notes |
|---|---|---|
| Chunk ids, bucket ids, the ack check over receipts | azlin-proto `ingest.rs` | shared by the metadata group and every writer (mode (a) later) |
| Placed chunks, sessions, commits, liveness facts in the log | azlin-proto `raft.rs` | `ChunkRef.epoch > 0` marks a placed chunk |
| Sessions, orphans, the delete queue, degraded chunks, purges, liveness, chunk shards | azinit `s3d/meta/db.rs` | |
| The Raft log on the SSD and a mirror, BLAKE3 per row | azinit `s3d/meta/logstore.rs` | `node.toml [meta] dir`, `mirror` |
| Verified snapshots (both devices), the checked open of meta.db | azinit `s3d/meta/sm.rs` | |
| Mode (b) write and the placed read | azinit `s3d/ingest.rs` | |
| The node's placed storage: map view, shard store, sessions, the leader's check, liveness, catalog | azinit `s3d/placed.rs` | starts when the map names this server's disks |
| The off-site copier, repair and restore | azinit `s3d/offsite.rs` | `node.toml [offsite] url, user, password` |
| `azctl offsite`, `azctl backup`, `dev up` stage 0 | azctl `ctl/offsite.rs`, `ctl/backup.rs`, `ctl/dev.rs` | |

## 1. Build and unit tests

```
cd iso
cargo test -p azlin-proto -- ingest raft placement alerts
cargo test -p azinit -- s3d::meta s3d::ingest s3d::placed s3d::offsite s3d::cluster s3d::datapath s3d::pg s3d::store
cargo test -p azctl --features dev -- backup offsite devenv health alerts
cargo test --workspace --features azctl/dev,azinit/dev
cargo clippy --workspace --all-targets --features azctl/dev -- -D warnings
```

The ingest tests write about 60 MiB into temp directories (twelve "disks" each); the meta tests open SQLite
files in temp directories.

## 2. Stage 0 on the process-mode stack

```
cd iso
cargo run -p azctl --features dev -- dev up --processes --nodes 1 --layout 4+2 --disks-per-node 12
```

`dev up` starts the WebDAV stand-in (the mock host's, `azctl mock-host`, on 8797, its fault admin on 8798) as the off-site
target unless `AZLIN_DEV_DAV` names another one.

`dev up` with one node and a larger layout makes a one-slot block, starts n1 with 12 directory disks, burns
each in through `/admin/disks/burnin` (seconds), and publishes a one-server map (rule one-server, the 12
disks `In`, n1 the metadata group's only voter) signed with the dev map key. Then:

- `curl -sk -H "authorization: Bearer $(jq -r .nodes[0].admin_token dev/state/dev.json)" https://127.0.0.1:9101/admin/status | jq .store_v1`:
  `map_epoch` 1, `placed` true, 12 `disks`, `meta.copies` with one copy (no SSD in process mode: the log
  stays on the first data directory), `offsite.target` set.
- `azctl map show`: epoch 1, one server, 12 disks In.
- `azctl check`: amber only for the NIC speed and the node firewall, which process mode cannot have; the
  off-site row turns green after the first copy round (30 s).

## 3. The existing E2E suites on stage 0

Against the running stage-0 environment (`--no-up`):

```
azctl test e2e --processes --no-up                          # AzDrive, metadata CAS race, multipart, token, aws, rclone
azctl test e2e --processes --no-up --only aws --only rclone # the S3 transfer suites alone
azctl test client                                           # the AzDrive client crate (23 MiB multipart, ranges)
azctl test gui --only azcloud                               # azcloud's own suite (../azul built)
```

What to look at besides the exit code: every object the suites wrote has placed chunks
(`sqlite3 dev/state/nodes/n1/azlin-data0/meta/meta.db "select count(*), sum(epoch>0) from chunks"`: the two
numbers equal), and `chunk_shards` has a row per chunk. Expected differences on one node: the suites'
failover checks to a second node and the canary routing (the canary release goes to the last node, which is
n1 here) have nothing to fail over to; note them, they are not P3 failures.

## 4. Proof steps (chaos)

Each against the stage-0 stack; STORETEST's `azctl test chaos --store` carries the automated versions.

1. **Two disks killed under load.** `POST /admin/fault` `{"disk": "azlin-data3", "fault": {"fail_writes": true,
   "fail_reads": true}}` (a test-hooks build) and the same for `azlin-data7` while `azctl test e2e --no-up --only aws` runs: no error; new chunks
   land on substitutes (`chunk_shards` never names their map ids after the fault); every object reads.
2. **A third disk.** Fail `azlin-data11` as well, then read an object whose chunk had shards on all three
   (`select chunk from chunk_shards` and the map's disk ids): the read fails rather than returning wrong bytes;
   `azctl offsite repair --node n1 --bucket <b> --key <k>` puts it back from the copy (`chunks_repaired` > 0),
   and it reads again.
3. **A server rebuilt from the off-site copy alone.** Wait for `offsite.lag_secs` 0, `azctl dev down`, move
   `dev/state/nodes` away, `dev up` stage 0 again (same `AZLIN_DEV_DAV`), then
   `azctl offsite restore --node n1 --wait`: `done` equals the live objects of the first stack, `failed`
   empty, and the E2E suites' objects read back with their ETags.
4. **SSD loss.** In process mode the "SSD" is the meta directory: stop n1, delete
   `dev/state/nodes/n1/azlin-data0/meta/meta.db` (or the whole `meta/` with `[meta] dir` and `mirror` set in
   node.toml), start n1: a `meta_restored` event, every committed object reads.
5. **Raft log corruption.** With `[meta] mirror` set: stop n1, `sqlite3 <dir>/raft.db "update log set
   data = x'00' where idx = (select max(idx) from log)"`, start: a `meta_restored` event (the row came from
   the mirror). The same on both copies: the node refuses the read (`meta_corrupt`) instead of answering
   wrongly; recover with `touch <meta dir>/RECOVER` and a restart (meta.db from the newest snapshot).
6. **Snapshot corruption.** Flip a byte of `meta/snapshots/snap-<n>.db`: `/admin/status` store_v1.meta
   still lists it, the next restore takes the previous one or the mirror's (`meta_corrupt` names the bad one).
7. **Turso restore drill.** `azctl backup export --out /tmp/t.azlb` then `azctl backup drill --from
   /tmp/t.azlb` (exit 0, every table `ok`); `azctl backup restore --from /tmp/t.azlb --into-env drill` into a
   scratch environment.
8. **Off-site lag.** `POST http://127.0.0.1:8798/_fault {"status": 503}` for longer than the alert threshold
   (an hour; the node_config knob `offsite_lag_alert_secs` shortens it): an `offsite_lag` event and the
   `offsite-lag` alert; `{}` clears it. The lag is the age of the last successful copy.
9. **Off-site audit.** Every 6 hours (node_config `offsite_audit_secs`) the copier checks that the copy
   lists every version it passed and its sidecar, and reads one version in 100 back whole against its
   chunks' BLAKE3 or its MD5 (`offsite_audit_sample`; 1 reads every one). A gap is written again at once
   and raised as an `offsite_gap` event (the `offsite-gap` alert); `azctl offsite status` shows the last
   pass. `POST http://127.0.0.1:8798/_damage {"suffix": ".obj", "nth": 1, "mode": "delete"}` makes one;
   the store chaos scenario `offsite-copy-audit` runs it end to end.

## 5. Not done in P3

- The garbage collection that consumes `orphans` and `deletes` (P6).
- A command to fetch the off-site metadata snapshot into a node's snapshot directory (section 8.7 says how,
  by hand); the daily `azctl backup export --offsite` schedule and the pruning of old exports.
- Mode (a) sessions for clients (P7); a session token for them; `x-azlin-map` epoch headers on S3 replies.
- Deleting the block code (section 11.4): P3 passes the E2E suites on stage 0, but the block store is still
  the default of `dev up` and `local/up.sh` ([../NEXT.md](../NEXT.md)).

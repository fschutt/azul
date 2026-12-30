# Storage tests: the v1 store

How the store is tested, layer by layer: what each test injects, what must hold afterwards, how to
run it, and what is not covered yet. The stages are those of planning/architecture.md sections 2.10 and 2.17: stage 0 is
one server with 4+2 over its 12 disks (the failure domain is the disk) and an off-site copy of the
ciphertext over WebDAV; then three servers in three datacenters, three of two, three of three. Every scenario also checks that its fault did not fail
silently: the event it causes must reach Turso (`node_events`), and where the fault needs a
person, an alert must open.

| Layer | What | Command | Runs on |
|---|---|---|---|
| unit | the fault layer, the shard store under faults, the canary, the alert rules, the VM drill disks | `cargo test` | any machine |
| sim | placement, receipts, repair and map changes under seeded faults, invariants after every event | `azctl test sim --store` | any machine, seconds per seed |
| chaos | 105 scenarios against a process-mode stack, each with its expected outcome | `azctl test chaos --store` | the Mac (process mode) |
| VM | real kernels, real block devices: sector errors, slow and pulled disks, links between datacenters, growth, a datacenter lost | `local/drills/*.sh` | the 8 GB Mac (stage 0, 1'), the 16 GB Linux PC (to 3 x 3), 18 cloud servers |
| soak | hours of random faults under a checker that verifies every acknowledged object | `azctl test soak` | any stack, for hours |
| canary | production: a bucket written and read back around the clock | `azctl canary --loop` | an always-on host with the operator's credentials |

A scenario names the features it needs (`store_v1.features` in the node's `/admin/status`). Until
the phase that builds a feature lands, the scenario is pending: `azctl test chaos --store` lists it
with what it waits for and does not run it; `--scenario <name>` runs it and fails with the same
words.

## 1. Unit tests

| File | What it shows |
|---|---|
| `crates/azinit/src/s3d/store/faults_tests.rs` | every fault of the fault layer on its own: EIO by range and by seeded rate, latency with jitter and spikes under a 120 s cap, slow-then-dead, a lying fsync and the power cut that keeps only what a real sync covered (with a torn, sector-aligned tail), torn writes with and without a crash, misdirected writes, bits flipped on the way to disk, ENOSPC after a byte budget, ENODEV in the middle of a write, crash points; on the old volume store: a torn needle is cut on reopen, a failed partial write is overwritten by the next needle, a bad sector is an error and never other bytes, a slowly dying disk is marked failed and writes move on. a misdirected write in the middle of a volume costs only the needles it hit (the old store skips a broken needle instead of truncating the volume) |
| `crates/azinit/src/s3d/store/shard/tests.rs` (the last four) | the shard store under the fault layer: a lying fsync loses receipted shards at a power cut and the disk reopens without them (an index entry past the volume's end reads as missing), a torn shard write fails the put and is never served, a crash after the sync and before the answer costs a retry and never the shard, a bad sector is an error |
| `crates/azctl/src/ctl/testing/chaos_v1.rs` (its tests) | every scenario is in this document and named once; the disk faults parse; `azctl check`'s findings map to their classes; the fake health file the scenarios write reads back through the node's reader; each of the five drain counters crosses its weekly limit with what the scenarios inject. a process-mode burn-in whose fake counters grow fails (the judge compares SMART in process mode too), and a counter that starts reporting in the middle of the week still drains (growth counts from its first report) |
| `crates/azctl/src/ctl/canary_tests.rs` | canary keys, bytes that follow from the key, a round's plan (the new, the previous, a seeded sample, the expired), the verdict |
| `crates/azlin-proto/src/tests/alerts_tests.rs` | `canary-failed` pages on a damaged round for a day, `canary-stalled` warns after 3 h without a round, a canary that never ran is quiet |
| `crates/azctl/src/ctl/vm.rs` | drill disks hang off virtio-scsi as `d<i>` / `sd<i>`, with blkdebug when the drill leaves rules |
| `crates/azctl/src/ctl/testing/sim_store.rs` | a seed replays to the same trace; stage 0 and three datacenters keep every acknowledged object through their faults |
| `crates/azctl/src/ctl/testing/soak.rs` | the monkey's menu names the events each fault must leave; the report's text |
| `davmock_tests.rs` (azctl) | the WebDAV stand-in of the off-site target: collections, ranges, auth, the root, faults, the lying target, the damage, and the strict RFC 4918 answers (OPTIONS class 1, no Depth: infinity, 409 for a missing parent, 415 for a MKCOL body) (`cargo test -p azctl --features dev davmock`) |

## 2. The simulation: `azctl test sim --store`

A deterministic, single-threaded discrete-event simulation. One seed is one schedule of faults over
simulated hours; everything draws from one seeded generator and iterates in a fixed order, so a
failing seed replays exactly (`seed N replays exactly` compares the trace hashes).

What runs for real: the placement (`Placer`: effective placement with the overlay's outs,
candidates, substitutes), the liveness rules (`out_set`, `skip_set`), the map chain (`MapKey::sign`,
`sign::accept` over the newest rows of each poll), the receipts (`Receipt::signed`, `verify`), the
metadata group's commit check (`AckCheck` from `azlin-proto::ingest`) and the 4+2 code (`ec.rs`).
What is modelled: servers, disks, the network, the ingest path (mode b), the metadata service on the
first live voter, repair (until the PG engine exists) and the watcher.

The fault menu: disks dying (at most two within six hours and two hours apart, which 4+2 survives:
a loss is a bug), disks that die after a snapshot and come back with the stale copy, disks away and
full for a while, servers down (their open writes lost), one-way cuts between any two nodes
including the client, duplicated and reordered messages, server clocks jumping by up to two hours
either way, new epochs racing the writes (a weight, a new disk, a drain), two maps signed for one
epoch, an old signed map put back into Turso, a map signed by an unvouched key, a reader with the
first epoch's map.

Invariants after every event that can lose data and every 30 simulated seconds: no acknowledged
chunk below 4 shards on disks that exist; every "saved" is a commit of the object's own chunks with
5 receipts that passed the check; no server takes a map off the operator's chain or goes back an
epoch; queues, open writes, map rows and overlay entries stay bounded; more shards in one
datacenter than the rule allows only once a datacenter has been down for 5 minutes (at stage 1' a
datacenter is one server). At the end, after six hours of healing: every chunk at 6 of 6 on its
placement, no strays, every acknowledged object reads back, a stale reader finds everything, and
every placement group that sat at 4 of 6 for over an hour had an alert (or the watcher was blind and
said so).

```sh
azctl test sim --store --stage 0 --seeds 50                 # one server, 12 disks
azctl test sim --store --stage 1 --seeds 50                 # three datacenters of one server
azctl test sim --store --stage 3 --seeds 20 --hours 24      # three of three, a day of faults
azctl test sim --store --start-seed 1234 --seeds 1 --verbose   # replay one seed
```

Expected: every seed ok, the replay check ok. A failing seed prints its problems (the first lost
chunk, the refused commit, the stale map); it replays exactly with `--start-seed`.

## 3. Chaos: `azctl test chaos --store`

Process mode, against a running stack or one it starts (stage 0: one node, 12 disks, 4+2). Every
scenario runs under the load generator and ends with the invariants: no acknowledged write lost
(I1), never wrong bytes (I2), linearizable CAS keys (I3), the nodes agree (I4), every placement
group healed (I5 on a v1 node), availability as designed (I6), only expected error codes (I7),
paging as designed (I8 through the watcher on a v1 node), bounded resources (I9); then "no silent
failure": every event kind in the table below has a `node_events` row since the scenario began.
Faults are set through `POST /admin/fault` (test hooks only); scenarios that edit files run in
process mode only.

```sh
azctl test chaos --list                              # both catalogues, with what each needs
azctl test chaos --store --processes                 # every runnable v1 scenario; the rest listed pending
azctl test chaos --store --quick                     # the quick subset
azctl test chaos --scenario power-cut-torn-tails     # one, pending or not
azctl test chaos --store --fault-proxy               # with the proxy, for the link scenarios
tests/chaos-catalogue.sh store 0 1                   # every scenario in its own fresh environment
```

The full round runs every scenario of both catalogues in its own environment, so none starts on
what another one left (beside a running stack: `AZLIN_DEV_PORT_BASE=28080` moves every port of the
round's environments, `STATE=` their state directory): `tests/chaos-catalogue.sh <store|block> <share> <shares>` (from `iso/`; a
summary line per scenario, the exit code the number that did not pass). CI runs it in six shares
per catalogue side by side: `gh workflow run iso.yml --ref <branch> -f round=chaos` (the round
alone; `both` adds the regular jobs), optionally `-f chaos_only="power-cut disk-returns"`.


105 scenarios (`meta-ssd-inodes` and `memory-pressure` run on Linux only; macOS reports them skipped). **Last results** (process mode, a fresh environment per scenario): 41 passed at the
integration of 2026-10-15; the fixes of 2026-10-17 made repair-priority, maintenance-compaction, the five
drain scenarios, the off-site lag, target-down, target-full and restore drills, turso-restore-drill and the
block catalogue's four TLS scenarios pass as well. The whole catalogue has not been rerun on the final
binaries ([../STATUS.md](../STATUS.md) §2.1 has the last partial run). The `stage` column says which stage a
scenario needs: a `1'` one brings up three servers; the ones that need `mode_a` (P7) stay pending.

| scenario | injects | must hold | events in Turso | alert | needs (phase) | stage | quick |
|---|---|---|---|---|---|---|---|
| `one-disk-dies` | one of the 12 disks is pulled under load and stays out | writes go on (5 receipts from other disks, the next candidate for the dead one); reads go on (any 4 shards); the dead disk's PGs fall to 5 of 6 and heal into the other 11 disks' free space; no page | disk_failed, repair_started / pg_repair, repair_finished / pg_repair | disk-failed | ingest, repair (P3, P4) | 0 | yes |
| `two-disks-die` | two disks are pulled 5 s apart under load, before the first has healed | nothing acknowledged is lost; the PGs on both disks fall to 4 of 6 and are repaired before the PGs at 5 of 6; never wrong bytes | disk_failed, repair_finished / pg_repair | disk-failed | ingest, repair (P3, P4) | 0 | yes |
| `three-disks-die` | three disks are pulled within seconds, before any has healed | the PGs holding all three (about 9 % of PGs, C(9,3)/C(12,6)) fall to 3 of 6: their chunks read as errors, never wrong bytes, until the off-site copy restores them; afterwards every acknowledged object reads back and every PG is at 6 of 6 on the 9 disks left | disk_failed, chunk_lost / piece_lost, offsite_repair | chunks-lost | ingest, repair, offsite (P3, P4) | 0 |  |
| `disk-bad-sectors` | one disk answers 2 % of reads and writes with EIO (seeded), like a disk with growing bad areas | a read that hits a bad sector is rebuilt from other shards; a failed write goes to the next candidate; no acknowledged shard sits on a write that failed | disk_failed | - | ingest (P3) | 0 | yes |
| `disk-latency-tail` | one disk at 5-25 ms per I/O with spikes of 2 s on half its I/Os | no acknowledgement waits on the slow disk: the writer acks at 5 receipts and sends the sixth shard later; reads use the first 4 of 5 shards; p99 stays far below the spike | - | - | ingest (P3) | 0 | yes |
| `disk-slow-then-dead` | one disk gets 50 ms slower every 20 I/Os and dies after 200 | acknowledgements never wait for the dying disk; when it stops answering it is marked failed and its PGs heal | disk_failed | disk-failed | ingest, repair (P3, P4) | 0 |  |
| `disk-vanishes-mid-write` | one disk disappears (ENODEV) in the middle of its 20th write | the write in flight fails on that disk only and its shard goes to the next candidate; the half-written needle is never served; the disk's PGs heal | disk_failed | disk-failed | ingest, repair (P3, P4) | 0 | yes |
| `disk-flips-bits-on-write` | one disk flips a bit in 5 shards on their way to the platter (a bad cable or controller) | each flipped shard fails its BLAKE3 at its first read or scrub, counts as missing and is rebuilt; no read returns it | shard_corrupt / scrub_finding / shard_wrong | - | ingest, repair, scrub (P3, P4) | 0 | yes |
| `disk-misdirected-writes` | every 7th write of one disk lands 1 MiB before its place and the disk says it worked | every shard a misdirected write overwrote and every shard that never reached its place is found (a hash mismatch, a hole) and rebuilt; a restart keeps every intact needle after the damage | shard_corrupt / scrub_finding / shard_wrong | - | ingest, repair, scrub (P3, P4) | 0 |  |
| `bit-rot-data-shard` | a byte of a data shard (position 0-3) rots on disk; a deep scrub runs | reads before the scrub decode around the bad shard and never return its bytes; the deep scrub finds it and repair rewrites it | shard_corrupt / scrub_finding / shard_wrong | - | ingest, repair, scrub (P3, P4) | 0 | yes |
| `bit-rot-parity-shard` | a byte of a parity shard (position 4-5) rots on disk; a deep scrub runs | reads never touch a parity shard while the data shards are fine, so only the scrub (or the codeword audit) can find it; it does, and repair rewrites it | shard_corrupt / scrub_finding / shard_wrong | - | ingest, repair, scrub (P3, P4) | 0 | yes |
| `wrong-parity-writer` | the ingest path writes 3 chunks with a wrong but self-consistent parity shard (its own hash matches), as a buggy encoder would | `azctl check` and the codeword audit find each one by the chunk BLAKE3 after a decode that uses the parity; repair rewrites them; a degraded read that would need one fails closed instead of returning wrong bytes | chunk_mismatch / shard_wrong | - | ingest, repair, check (P3, P4) | 0 | yes |
| `check-finds-every-fault` | on a stopped node: a wrong parity shard (written live before), a shard with a bad hash, a shard whose header names an older epoch, a missing shard | `azctl check` reports each fault in its own class and nothing on the clean store before; repair fixes all four and a second check is clean | chunk_mismatch / shard_wrong, shard_corrupt / scrub_finding / shard_wrong | - | ingest, receipts, repair, check (P2, P3, P4) | 0 | yes |
| `crash-before-append` | the node dies just before a shard's bytes are appended | every object acknowledged before the crash reads back; the object in flight is whole or absent, never partial; the client's retry succeeds; shards without a commit become garbage, never data | - | - | ingest, receipts (P2, P3) | 0 | yes |
| `crash-after-append` | the node dies after a shard is appended and before its batch is synced | every object acknowledged before the crash reads back; the object in flight is whole or absent, never partial; the client's retry succeeds; shards without a commit become garbage, never data | store_recovered | - | ingest, receipts (P2, P3) | 0 | yes |
| `crash-after-fsync` | the node dies after a batch's fdatasync and before any receipt is signed | every object acknowledged before the crash reads back; the object in flight is whole or absent, never partial; the client's retry succeeds; shards without a commit become garbage, never data | - | - | ingest, receipts (P2, P3) | 0 | yes |
| `crash-after-receipt` | the node dies after signing a shard's receipt and before the object's commit | every object acknowledged before the crash reads back; the object in flight is whole or absent, never partial; the client's retry succeeds; shards without a commit become garbage, never data | - | - | ingest, receipts, sessions (P2, P3) | 0 | yes |
| `crash-before-commit` | the node dies with 5 receipts in hand, before the commit reaches the metadata group | every object acknowledged before the crash reads back; the object in flight is whole or absent, never partial; the client's retry succeeds; shards without a commit become garbage, never data | - | - | ingest, sessions (P3) | 0 | yes |
| `crash-after-commit` | the node dies after the commit and before the client hears 200 | the object is committed exactly once: the client's retry of the same PUT or commit finds it (a new version for a plain PUT, the first result for a session commit); every acknowledged object reads back | - | - | ingest, sessions (P3) | 0 | yes |
| `power-cut` | the power is cut under load right after a write, before its sync (armed in the fault layer): every write since its file's last real sync is lost | the cut took unsynced bytes (the node's log names them); no receipted shard is lost (a receipt is signed only after the fdatasync, the index row only after it too); every acknowledged object reads back; the cut volume ends where its index ends, so the start has nothing to recover | - | - | ingest, receipts (P2, P3) | 0 | yes |
| `power-cut-torn-tails` | the power is cut and every unsynced tail survives in part, sector-aligned, with its last sector scrambled | the torn needles are cut off or cleared on start, never served and never appended after; no receipted shard is lost | store_recovered | - | ingest, receipts (P2, P3) | 0 | yes |
| `lying-fsync-power-cut` | one disk's fdatasync lies; then the power is cut, so that disk loses shards it had receipted | the lost shards are found (the light scrub's digests differ, reads miss them) and rebuilt from the other members; no acknowledged object is lost, because 5 receipts never all sit on one disk | shard_missing / scrub_finding, store_recovered | - | ingest, repair, scrub (P3, P4) | 0 |  |
| `ssd-lost` | the metadata SSD dies: the node stops, the Raft log and state on the SSD are deleted, the node starts | the Raft log comes back from its second, synchronous copy on an HDD; every object committed before the loss reads back, none is missing | meta_restored | - | ingest, meta_ssd, meta_protect (P3) | 0 | yes |
| `raft-log-entry-corrupt` | on a stopped node, bytes of committed entries in the Raft log on the SSD are flipped | the entry checksums catch it at start; the node takes the entries from the second copy (never applies a damaged one); every committed object reads back | meta_corrupt, meta_restored | meta-corrupt | ingest, meta_ssd, meta_protect (P3) | 0 | yes |
| `snapshot-corrupt-or-missing` | on a stopped node, the newest metadata snapshot is corrupted (then, in a second round, deleted) | the node verifies the snapshot, refuses it, falls back to an older verified one and replays the log from there; every committed object reads back | meta_corrupt, meta_restored | meta-corrupt | ingest, meta_protect (P3) | 0 |  |
| `sqlite-integrity-fail` | on a stopped node, pages of the metadata state database (meta.db) are overwritten | SQLite's integrity check fails at start; the node rebuilds the state from a verified snapshot and the log instead of serving from a damaged file; every committed object reads back | meta_corrupt, meta_restored | meta-corrupt | ingest, meta_protect (P3) | 0 | yes |
| `disk-index-corrupt` | on a stopped node, one disk's shard index is overwritten (and on a second disk, deleted) | the index is rebuilt from the needles and matches a dump of the old one exactly; every shard is found; reads are right | store_recovered | - | ingest, receipts (P2, P3) | 0 | yes |
| `turso-restore-drill` | the control plane is lost: a fresh sqld is filled from our own daily encrypted export | the export decrypts and its drill loads every table; accounts, drives, keys, the signed maps and the disk ledger come back; the nodes keep working against the restored database | - | - | - (azctl backup, P3) | 0 |  |
| `abandoned-upload` | an upload stops after its shards were receipted and before the commit (the node dies there); the session's expiry passes | the receipted shards no commit names are queued for deletion when the session expires and are gone after GC; the quota they reserved is held after the crash and free again after the GC, to the byte (the room of a bucket with a quota is read before the upload, after the crash and after the GC); nothing committed is touched | - | - | ingest, sessions, gc (P3, P6) | 0 |  |
| `leader-loss-mid-commit` | the metadata group's leader is killed while commits are in flight (three voters) | a new leader takes over; each commit in flight is applied once or not at all, and its retry is answered with the first result | - | - | ingest, sessions, multi_server (P3, P8) | 1' |  |
| `turso-down-writes` | sqld (Turso) is stopped under load | writes and reads go on: Turso is not in the data path; the events of the outage reach Turso once it is back | - | - | ingest (P3) | 0 | yes |
| `turso-stale-writes` | the node's control cache is older than 24 h | writes are refused with a clear error, reads go on | - | - | ingest (P3) | 0 | yes |
| `ingest-crash-mid-upload` | the ingest node is killed during a multipart upload, after some parts were acknowledged | after the restart the upload goes on from the acknowledged parts and completes; the object reads back whole | - | - | ingest (P3) | 0 | yes |
| `client-crash-mid-chunk` | a mode (a) client sends 3 of a chunk's 6 shards and dies; it resumes from its journal | the resumed client sends only the positions without a receipt and commits; the shards of the dead attempt that no commit names become garbage after the session expires | - | - | ingest, sessions, mode_a (P3, P7) | 0 |  |
| `disk-full-next-candidate` | one disk is full (ENOSPC) | the full disk answers 507 and its shards go to the next candidate, where reads find them; no write fails | disk_full | - | ingest (P3) | 0 | yes |
| `all-candidates-full` | every disk is full | PUTs fail cleanly (507 or 503, never a 200 for an object that is not stored); reads and listings go on; once space is back, writes work again | disk_full | - | ingest (P3) | 0 | yes |
| `fill-then-add-bays` | the 12 disks are filled to 75 %; 5 disks join in one signed epoch while the load runs | backfill moves about 5/17 of the shards onto the new disks (within 1.2x of `azctl map plan`), one read per shard; the fill drops; nothing is lost and reads go on | repair_finished / pg_repair | - | ingest, placement, repair (P1, P3, P4) | 0 |  |
| `weight-change-storm` | six epochs that move disk weights back and forth are signed and published quickly | `azctl map apply` refuses a third unsettled epoch (not built yet); the nodes settle on the newest epoch; nothing is lost and no PG drops below 5 of 6 because of a move | - | - | ingest, placement, repair (P1, P3, P4) | 0 |  |
| `smr-disk-refused` | a new disk reports itself rotational with TRIM and an SMR model name | admission refuses it with the reason; it never becomes In and receives no shard | disk_refused / disk_attention / disk | - | lifecycle (P5) | 0 | yes |
| `burn-in-fails-on-smart-growth` | a new disk passes admission, but its reallocated sectors (SMART 5) climb during burn-in | burn-in fails on the SMART comparison and the disk is refused; it never becomes In | burnin | disk-attention | lifecycle (P5) | 0 | yes |
| `no-burn-in-record-never-in` | a disk without our signed burn-in record is set In (`azctl disk state <d> in`, a hand-made map) | `azctl` refuses to sign the map; a map that says In anyway is not honoured by the node for that disk; the disk gets no shard | disk_refused / disk_attention / disk | - | placement, lifecycle (P1, P5) | 0 | yes |
| `no-passed-marker-no-writes` | a disk is In in the map, but its burn-in marker is missing; then another disk's marker is copied onto it | the node gives that disk no shards and says why in its status, both times (the writer takes the next candidate); shards already there read; with its own marker back it takes shards again | shard_disk, disk_attention | disk-attention | ingest, lifecycle (P3, P5) | 0 | yes |
| `burn-in-refuses-live-disk` | burn-in is started on a disk that holds live shards: while it is In, and once a map takes it Out before its shards moved | burn-in refuses to start both times, naming why (In; live shards); the shards are untouched and read back | burnin | - | ingest, lifecycle (P3, P5) | 0 | yes |
| `drain-on-smart-5` | one disk's reallocated sectors (SMART 5) climb from report to report | the disk is drained automatically: its shards are copied away (one read each) while it keeps serving, so no PG drops below 6 of 6 because of the drain | disk_draining / disk_attention / disk | disk-attention | ingest, repair, lifecycle (P3, P4, P5) | 0 | yes |
| `drain-on-smart-197` | one disk's pending sectors (SMART 197) climb | drained automatically, as for SMART 5 | disk_draining / disk_attention / disk | disk-attention | ingest, repair, lifecycle (P3, P4, P5) | 0 |  |
| `drain-on-smart-198` | one disk's offline uncorrectable sectors (SMART 198) climb | drained automatically, as for SMART 5 | disk_draining / disk_attention / disk | disk-attention | ingest, repair, lifecycle (P3, P4, P5) | 0 |  |
| `drain-on-read-errors` | one disk answers 5 % of reads with EIO, past the weekly I/O-error limit | drained automatically; the failed reads were rebuilt from other shards | disk_draining / disk_attention / disk | disk-attention | ingest, repair, lifecycle (P3, P4, P5) | 0 |  |
| `drain-on-scrub-errors` | bytes rot in many needles of one disk; a deep scrub runs | the scrub's bad needles pass the threshold and the disk is drained; the bad shards are rebuilt | shard_corrupt / scrub_finding / shard_wrong, disk_draining / disk_attention / disk | disk-attention | ingest, repair, scrub, lifecycle (P3, P4, P5) | 0 |  |
| `drain-on-latency` | one disk's reads take 300-800 ms for long enough to count as persistent outliers | drained automatically; user reads stopped waiting on it (first 4 of 5) | disk_draining / disk_attention / disk | disk-attention | ingest, repair, lifecycle (P3, P4, P5) | 0 |  |
| `drain-on-bad-sectors` | every read of one disk's first volume fails with EIO, as bad sectors do; the disk's id file reads fine | drained automatically for its I/O errors; the shards it cannot read are rebuilt at their new homes from the other shards and its copies dropped unread; the disk ends empty and every object reads back | disk_draining / disk_attention / disk | disk-attention | ingest, repair, lifecycle (P3, P4, P5) | 0 |  |
| `stale-disk-returns` | a disk is pulled, its PGs heal elsewhere, objects are deleted; then the disk returns with its old contents | nothing deleted comes back; the returning disk's shards that were rebuilt elsewhere are strays and are deleted once the new holders report them settled; every read is right | disk_failed | - | ingest, repair, gc (P3, P4, P6) | 0 |  |
| `disk-returns` | a disk is pulled under load and its groups heal into the others, objects are written meanwhile; then the same disk is plugged back and `azctl disk rescan` runs | the rescan takes the disk back under its map id (its id file names it, never an empty mount point or another disk); it serves and takes shards again; a deep scrub of it starts; what was rebuilt elsewhere goes as strays; every PG at 6 of 6; everything written before, while and after reads back | disk_failed, disk_returned | disk-failed | ingest, repair (P3, P4) | 0 |  |
| `offsite-lag` | the WebDAV target answers every request 3 s late | writes are not slowed (the copy is not in the ack rule); the lag grows past the test threshold and the offsite-lag alert opens; when the target is fast again the lag returns to near 0 | offsite_lag | offsite-lag | ingest, offsite (P3) | 0 |  |
| `offsite-target-down` | the WebDAV target answers 503 to everything | writes go on; the copier logs and retries with backoff; it catches up after the target returns, with nothing skipped | offsite_error | - | ingest, offsite (P3) | 0 | yes |
| `offsite-target-full` | the WebDAV target answers 507 Insufficient Storage | writes go on; the copier reports the full target as an error event and an alert; nothing counts as copied that was not | offsite_error | offsite-lag | ingest, offsite (P3) | 0 |  |
| `offsite-restore-drill` | the server is lost: its disks and metadata are wiped; the off-site restore rebuilds it from the copy | every object committed before the copy's lag reads back with its bytes; objects committed within the lag are the only ones that may be missing, and the drill names them | offsite_repair | - | ingest, offsite (P3) | 0 |  |
| `offsite-replace-drill` | the server is lost and rebuilt from the copy (a new metadata group, its log from 1); new objects are written and overwrite old ones; then it is lost and rebuilt again | the writes after the first rebuild reach the copy although their versions are below the lost group's cursor (each group copies into its own directory); the second rebuild reads every object back with its newest bytes, never an older version | offsite_repair | - | ingest, offsite (P3) | 0 |  |
| `offsite-copy-audit` | the WebDAV target loses a copied object and a sidecar and rots another object's bytes behind the copier's back (a lying provider, rot at the provider) | within one audit period (30 s here) an offsite_gap event names the gaps and each is written again from the server; the next audit has nothing to write again; a restore drill afterwards puts back every object with an empty failed list | offsite_gap | offsite-gap | offsite (P3) | 0 |  |
| `offsite-single-chunk-repair` | one chunk loses 3 of its 6 shards (beyond parity) while the node serves | reads of that chunk fail closed until the copier fetches its 4 MiB range from the copy and writes 6 new shards; then it reads back; other objects are served throughout | chunk_lost / piece_lost, offsite_repair | chunks-lost | ingest, offsite, repair (P3, P4) | 0 |  |
| `quota-exact-boundary` | a bucket with a quota of stored bytes is filled to exactly the quota, then one byte more is written | the write that reaches the quota exactly succeeds; the next byte is refused with quota_exceeded; the open sessions' reserved bytes count; reads and deletes go on | - | - | ingest, sessions (P3) | 0 | yes |
| `expired-sessions` | upload sessions are opened and never committed; the clock passes their expiry | their reserved bytes return to the quota and their chunk ids are queued for deletion; the space comes back after GC | - | - | ingest, sessions, gc (P3, P6) | 0 |  |
| `gc-grace` | an object is deleted and, within the retention, copied from its old version; another is deleted for good | the re-referenced chunks are never purged; the other object's bytes come back after retention plus GC; no live shard is ever deleted | - | - | ingest, gc (P3, P6) | 0 |  |
| `multipart-abort` | multipart uploads are aborted after some parts | the parts' reserved bytes return at once; their shards become garbage; the key stays absent | - | - | ingest (P3) | 0 | yes |
| `edge-sizes` | objects of 0 B, 1 B, 4 MiB - 1, 4 MiB, 4 MiB + 1, 3 chunks + 1 B and a large one; ranges across chunk borders | every object and every range reads back exactly, with the right size and ETag | - | - | ingest (P3) | 0 | yes |
| `small-file-storm` | 100,000 objects under 16 KiB (5,000 in the quick run) | every one reads back; a full listing has each exactly once; the node's memory stays bounded | - | - | ingest (P3) | 0 | yes |
| `store-list-under-churn` | keys are added and deleted while listings page through them | listing pages stay sorted and free of duplicates | - | - | ingest (P3) | 0 |  |
| `conflicting-if-match` | 16 clients compare-and-swap one key with If-Match in rounds | exactly one swap per round wins, the others get 412; the history is linearizable | - | - | ingest (P3) | 0 | yes |
| `duplicate-commits` | the same commit (one session) is sent five times at once, as after lost answers | one object version exists; every answer carries the same ETag | - | - | ingest, sessions, mode_a (P3, P7) | 0 | yes |
| `bad-receipts` | commits carrying a forged receipt, a receipt replayed from another chunk, one from an older epoch and one for a disk that is not a candidate | each commit is refused and nothing is committed; each refusal is an event | receipt_refused | - | ingest, sessions, receipts, mode_a (P2, P3, P7) | 0 | yes |
| `expired-and-banned-tokens` | an expired session token on a shard PUT; replayed, tampered and expired credentials; a banned drive | each is refused (401 or 403) and nothing is stored | - | - | ingest (P3) | 0 | yes |
| `slowloris` | 200 connections that send their headers one byte a second | the load is served throughout; the slow connections are dropped at the header timeout; the open connections stay under the cap | - | - | nothing new (now) | 0 | yes |
| `conn-reset-mid-upload` | client connections are reset in the middle of request bodies (a proxy in front of the S3 port resets 1 % of the chunks it forwards, about half of the 1 MiB PUTs) | a reset PUT is never stored in part; its retry stores it whole; nothing acknowledged is lost | - | - | ingest (P3) | 0 | yes |
| `store-dns-outage` | the node's resolvers fail | Turso through the fallback, then the last good answer, then the cache file after a restart; the data path never needs DNS | - | - | ingest (P3) | 0 |  |
| `clock-jump` | the node's clock jumps 10 minutes ahead under load, then back | uploads, sessions and receipts are unaffected (timeouts use the monotonic clock); requests within SigV4's window keep working | - | - | ingest (P3) | 0 | yes |
| `fd-cap` | the node runs with 256 file descriptors while many clients connect (Linux: prlimit) | connections past the cap are refused or answered 503, never a crash; the node serves again when the clients go | - | - | nothing new (now) | 0 |  |
| `upgrade-during-backfill` | a disk joins (backfill runs); then the node is upgraded to a new release | the upgrade costs about a minute of downtime at stage 0 and nothing else; the backfill resumes where it was and finishes; nothing is lost | - | - | ingest, placement, repair (P1, P3, P4) | 0 |  |
| `stale-client-map` | a client sends a request with an older map epoch | the node answers 409 with the newer epoch and its hash; the client's retry with the new map succeeds | - | - | ingest, placement (P1, P3) | 0 | yes |
| `two-maps-one-epoch` | two operators publish different maps for the same next epoch at the same moment | exactly one lands (the epoch is the primary key of cluster_maps), the other is refused with a hint to look at `azctl map show`; every node takes the one that landed and none ever holds the other | - | - | placement (P1) | 0 | yes |
| `replayed-old-map` | the newest epoch's row vanishes from Turso, so an older signed map is the newest a poll sees (lost rows, or a rollback attempt) | every node keeps the epoch it holds and refuses the older map as older; placement does not change | map_refused | map-refused | placement (P1) | 0 | yes |
| `forged-map` | a map signed by a key nobody vouched for is inserted into Turso as the next epoch | every node refuses it (the signature does not verify) and keeps its epoch; placement does not change | map_refused | map-refused | placement (P1) | 0 | yes |
| `replayed-old-map-wrong-clock` | an older signed map is the newest a poll sees (the newest epoch's row vanishes from Turso) while the node's clock is a year ahead, and again a year behind (`clock_offset`) | every node keeps the epoch it holds and its last poll refused the older map as older, whatever its clock says: the decision is the chain's, never the time's (the evidence is the node's poll report: its events carry its own clock) | - | - | placement (P1) | 0 | yes |
| `forged-map-wrong-clock` | a map signed by a key nobody vouched for is inserted into Turso as the next epoch while the node's clock is a year ahead, and again a year behind | every node's last poll refused it as forged and the node keeps its epoch, whatever its clock says | - | - | placement (P1) | 0 | yes |
| `repair-priority` | two disks die; the load follows once the repair order is judged | while PGs wait at 4 of 6, no PG at 5 of 6 is repaired (the count at 5 of 6 never falls but for a small slack); then every PG heals (redundancy left decides the order) | disk_failed | - | ingest, repair (P3, P4) | 0 |  |
| `repair-budget` | one disk dies while readers keep the disks busy | user GETs stay within 3x their latency before the failure while repair runs; a pause stops repair within seconds and a resume finishes it | repair_finished / pg_repair | - | ingest, repair (P3, P4) | 0 |  |
| `maintenance-compaction` | one disk is compacted under load (it leaves service, its volumes are rewritten, it comes back); then a second disk's compaction runs while a third disk dies | while away the disk's PGs read at 5 of 6 and new shards go to substitutes; it comes back judged by its burn-in marker again and takes shards; the substitutes move home; a compaction stops at once when another disk fails and its disk comes back as it was; every object reads back | compaction, disk_failed | - | ingest, repair (P3, P4) | 0 |  |
| `pg-at-4-pages` | two disks die and repair is paused; the node's clock is moved past one hour | exactly one page for PGs at 4 of 6 for more than an hour; it resolves once repair runs | pg_at_risk | pg-at-risk | ingest, repair (P3, P4) | 0 |  |
| `dc-down-substitutes` | one datacenter of three (one server) is unreachable for longer than 5 minutes | before 5 minutes writes wait and retry; after it, new chunks go 3 + 3 into the other two datacenters and are acked at 5; existing data reads at 4 of 6; when the datacenter returns, the substitutes move home | pg_degraded | dc-loss | ingest, placement, repair, multi_server (P1, P3, P4, P8) | 1' |  |
| `upgrade-in-maintenance` | a release rolls out over the three servers under load, one at a time | each server goes into maintenance before it restarts into the new release: the others count it in maintenance, never down, and rebuild nothing for it; after it is back its flag is gone; every PG at 6 of 6 | - | - | ingest, placement, repair, multi_server (P1, P3, P4, P8) | 1' |  |
| `server-drain` | `azctl server drain` on one of three servers under load | its shards are copied away by backfill while it serves; no PG drops below 6 of 6 because of the drain; then it is removed and nothing is lost | - | - | ingest, placement, repair, multi_server (P1, P3, P4, P8) | 1' |  |
| `conn-reset-mid-shard` | 5 % of the shard RPC transfers between servers are reset | the ingest retries the same (chunk, position), then the next candidate; every acknowledged object reads back | - | - | ingest, placement, repair, multi_server (P1, P3, P4, P8) | 1' |  |
| `store-mixed-versions` | one server on the new release, two on the old, under load; then the rest follow | shards, receipts and maps written by either release are read by both; nothing is lost | - | - | ingest, placement, repair, multi_server (P1, P3, P4, P8) | 1' |  |
| `store-restart-loop` | every node is restarted, one after the other, under load | requests the node took before it began to drain are answered before its Raft stops (never a 500); every acknowledged object reads back | - | - | ingest (P3) | 0 |  |
| `store-restart-all` | every node is killed at once (SIGKILL) under load, then started again | the nodes come back from their logs and indexes; every acknowledged object reads back; every PG at 6 of 6 | - | - | ingest (P3) | 0 |  |
| `store-sqld-restart` | sqld (Turso) is stopped and started three times under load | the data path goes on; the control cache and the events catch up after each restart | - | - | ingest (P3) | 0 |  |
| `store-mass-delete` | 500 deletes in a burst against the delete throttle | some deletes are answered SlowDown (503), none fails otherwise; the rest of the load is not slowed | - | - | ingest (P3) | 0 |  |
| `store-big-object-kill` | a follower is killed while a big object is uploaded to the leader | the PUT completes or fails cleanly, never half an object; the object reads back whole when acknowledged | - | - | ingest, placement, repair, multi_server (P1, P3, P4, P8) | 1' |  |
| `store-multipart-leader-kill` | the metadata leader is killed between two parts of a multipart upload | the upload continues on the new leader and completes; the object reads back whole | - | - | ingest, placement, repair, multi_server (P1, P3, P4, P8) | 1' |  |
| `meta-ssd-full` | the metadata SSD fills up under load (a small filesystem of its own: an HFS+ image on macOS, a tmpfs on Linux), a snapshot is asked for, then the space comes back | reads go on and a write is acknowledged or refused with 503 within a minute, never a 500 or a hang; or the node exits so that init starts it again (REVIEW27 R04), never runs on with its Raft stopped; once there is space, writes resume without an operator and a snapshot succeeds; nothing acknowledged is lost | meta_corrupt / disk_full / meta_full | meta-disk-full | ingest (P3) | 0 |  |
| `meta-ssd-inodes` | Linux: the metadata SSD runs out of inodes under load (a tmpfs with nr_inodes), a snapshot is asked for, then the files go | as meta-ssd-full: a new file that cannot be made fails one operation, never the node | - | - | ingest (P3) | 0 |  |
| `control-db-locked` | another connection holds the control database's write lock for 45 s under load ("database is locked": an operator's sqlite3 left in a transaction, a stuck migration) | the data path goes on; nothing that talks to Turso exits; the node's heartbeat and events reach Turso within a minute of the release, none of them twice | - | - | ingest (P3) | 0 |  |
| `control-db-slow` | the node reaches the control database through a link that answers 2-3 s late, then later than the node waits (25 s against its 20 s), under load | the data path goes on from the cache; heartbeats go through the slow link; after the link is fast again they resume within a minute; a write the node retried after its timeout is not in Turso twice | - | - | ingest (P3) | 0 |  |
| `store-cold-start` | the control database is stopped, then the node is killed and started under load | the node comes up from its control cache, serves reads and takes writes while the cache is fresh; once the control database is back its heartbeat follows | - | - | ingest (P3) | 0 | yes |
| `store-token-down` | the token server is down under load | S3 goes on with the credentials the clients hold | - | - | ingest (P3) | 0 | yes |
| `store-freeze` | the node is frozen (SIGSTOP) for 20 s under load, as a VM stall or a swap storm freezes it, then thawed | it answers within 30 s of the thaw; reads and writes go on; nothing acknowledged is lost | - | - | ingest (P3) | 0 | yes |
| `oversized-put` | request heads past S3's limits, without a body: a PutObject of 5 GiB + 1 B and of 5 TB + 1 B, a part of 5 GiB + 1 B, part number 10,001 | each is refused with a 4xx within 10 s, before a body byte is sent or stored (S3 caps a PutObject and a part at 5 GiB); the node writes on | - | - | ingest (P3) | 0 | yes |
| `slow-readers` | 16 clients each GET an object of 32 MiB of their own and read it at 32 KiB/s for 30 s; the load starts after them (alone it adds about 550 MiB) | the node holds a few chunks per reader, not whole objects: its RSS grows by less than 320 MiB (whole objects would be 512 MiB); the objects read back whole under the load | - | - | ingest (P3) | 0 |  |
| `memory-pressure` | Linux: the node's cgroup gets memory.high 96 MiB above what it uses, so the kernel reclaims from it all the time, under load and 16 readers of a 16 MiB object | the node keeps running (slower); nothing acknowledged is lost; it serves at full speed once the cap is gone | - | - | ingest (P3) | 0 |  |

The disk faults the scenarios set, as `/admin/fault` takes them (`{"disk": "azlin-data3", "fault":
{...}}`, or `{"disks": {"azlin-data3": {...}, ...}}`):

| Field | What the disk does |
|---|---|
| `removed` | pulled: every I/O fails with NotFound |
| `fail_reads`, `fail_writes` | every read / write fails |
| `enospc`, `enospc_after_bytes` | full, at once or after a byte budget |
| `read_eio`, `write_eio` | EIO on byte ranges of a volume (`ranges`, `volume`) and at a seeded rate (`per_million`) |
| `slow_io_ms`, `latency` | a fixed wait; base + jitter + spikes (`spike_per_million`, `spike_ms`), capped at 120 s |
| `slow_then_dead` | slower every `every` I/Os by `step_ms`, dead after `dead_after` |
| `lying_fsync` | fdatasync answers yes and does nothing; a power cut takes what it lied about |
| `fsync_error` | every fdatasync fails (`"enospc"` or `"eio"`) after the appends landed: the batch's answers are all Busy and the disk is failed, no receipt is signed (the unit tests of the writer) |
| `create_error` | the creation of a new volume fails with `error` (`"enospc"`, `"eio"`) once `after_creates` creations went through: the rollover meets a full file system, the half-made file is removed, the disk is full and not failed (the unit tests of the writer) |
| `torn_write` | the write after `after_writes` lands in part (`keep_bytes`), then EIO, or the node crashes (`crash`) |
| `misdirected` | every `every`-th write lands `shift_bytes` away (before the asked offset with `backward: true`) and the disk says it worked |
| `bitflip_reads`, `bitflip_writes` | a bit flipped in the next N reads / writes |
| `vanish_after_writes` | ENODEV in the middle of a write, then gone |
| `seed` | the generator of the rate-based faults |

And for the node: `crash_at` (`{"point": "after_fsync", "after": 2}`; points `before_append`,
`after_append`, `after_fsync`, `after_receipt`, `before_commit`, `after_commit`), `track_unsynced`,
`power_cut` (`{"torn_tail": true, "seed": 7}`: the unsynced tails are cut and the process ends),
`smart_report_now` (the hourly SMART report and the disk monitor read the disks now),
`corrupt_parity` (the next N chunks the ingest codes get a wrong parity shard),
`refuse_writes`, `mark_disk_failed`, `clock_offset`, `control_age_secs`, `blackhole_peers`, `clear`.
`/admin/status` shows them with their counters under `fault_state`.

A disk's SMART counters and identity are not a fault of this layer: in process mode s3d reads them
from `fake-health.json` in the disk's directory instead of init's reading (the same
`DiskHealth` document init writes). The admission, burn-in and drain scenarios write it, climbing
counters by rewriting it (to a temporary name, then renamed), and ask for `smart_report_now`.

## 4. VM drills: `local/drills/`

The local stack in VM mode with drill disks: `eval "$(local/drills/profile.sh auto)"` (sets
`AZLIN_VM_DRILLS=1`, the VM size and how many fit), then `local/up.sh --vms`. Each drill prints PASS
or FAIL per check and exits non-zero on a failure; those that run under load start the soak checker
(`azctl test soak`) and read its verdict.

| Drill | Injects | Must hold |
|---|---|---|
| `disk.sh errors <node> azlin-dataN <sector> [read\|write\|both]` | QEMU blkdebug: EIO on the requests that touch the sector (the VM restarts to open the disk under it) | reads that hit it are rebuilt from parity; the disk is marked failed or drained; `disk_failed` / `disk_draining` in Turso |
| `disk.sh throttle <node> azlin-dataN <B/s> [iops]` | a slow disk through `block_set_io_throttle` | no write waits for it past the ack at 5; reads use the first 4 of 5 |
| `disk.sh dying <node> azlin-dataN` | slower every step, then pulled | acknowledgements never wait for it; it is marked failed when it goes; its PGs heal |
| `disk.sh pull` / `plug` | hot-unplug (`device_del sd<i>`: the guest sees a SCSI disk vanish) and the same disk back, then `azctl disk rescan` | `disk_failed` at once, the PGs heal into the other disks; on the rescan init lets go of the dead mount and mounts the disk again, the node takes it back under its map id (`disk_returned`), a deep scrub of it runs, the copies made meanwhile are deleted as strays, every PG at 6 of 6, nothing deleted comes back |
| `net.sh dc` / `setup` / `link` / `cut` / `heal` | datacenters as sets of nodes; delay, jitter, loss, 1 or 10 Gbit between them; partitions both ways or one way. Linux: per direction (a cgroup per datacenter, nftables marks by the sending cgroup and the target port, tc on `lo`); macOS: by target port (pf and dummynet) | what the growth and DC drills check, under the link's latency |
| `growth.sh [--to 1\|2\|3]` | stage 0 bootstrapped (map key, map, adopt, confirm, apply), then 1 -> 3 servers in 3 datacenters -> 3 x 2 -> 3 x 3 under load | every node on the new epoch; every PG at 6 of 6; bytes moved within 10 % of `map plan`; the layout survives a disk (and a server from stage 2); the soak checker clean |
| `dc-loss.sh [dc3]` | a datacenter dark for over 5 minutes, then back | `dc-loss` opens; nothing below 4 of 6 elsewhere; after the return the substitutes move home and every PG is at 6 of 6; the soak checker clean |
| `drain.sh <node>` | `server drain`, then `server remove` | the server empties while it serves; no PG below 6 of 6 meanwhile; nothing lost |
| `oom.sh <node> [MB]` | the node VM with 384 MB under a heavy load | s3d keeps running, or the kernel log names the OOM killer and PID 1 restarted it; the soak checker clean |
| `providers/<type>.sh up` / `deploy` / `drill` / `down` | 18 small cloud VMs at a provider that creates them, in three of its locations (three datacenters with real WAN between them) plus a control server; process-mode nodes | the growth to 3 x 3, a lost datacenter and a drain over real links. Needs the provider's token (its script names it) and release binaries built on Linux; one script per provider type, as the provider's own command line is called |

Machines: a VM that serves stage 0's twelve disks takes 2.5 GB (azctl's default for it; a heal
under load needs about 2 GiB). The 8 GB Mac runs stage 0 (one VM); the 16 GB Linux PC runs stage
0 and stage 1' (three VMs and a spare) with KVM; stages 2 and 3 are the cloud drill's, which runs
everything at once on throwaway servers for a few hours.

**Last runs** (2026-10-17, one VM at stage 0 with 12 disks): `pull` passes (the liveness probe fails the
disk within 1-13 s, no crash, every PG back at 6 of 6, a 25-minute soak with no failed operation);
`throttle` passes (the node stays healthy, repair goes on); `plug` fails (the returning disk is not taken
back: init keeps the shut-down mount); `errors` found false drain advice, fixed since, not rerun.
Not run: `dying`, `oom`; `net.sh` (it needs root on the Mac); `growth.sh`, `dc-loss.sh` and `drain.sh`;
the cloud drill. A drill VM that serves stage 0 needs 2.5 GB of memory.

## 5. Soak: `azctl test soak`

A seeded chaos monkey injects one fault at a time and heals it after its time: disk latency, 1 %
EIO, a pulled disk, a full disk, bit flips on read, a killed node, a frozen node, a power cut (torn
tails half of the time), a clock jump, the control plane stopped, lossy links (with the fault
proxy). The checker is the load generator in ten-minute windows with keys of their own; each
window's compare-and-swap history is checked for linearizability on its own, a sample of every
object acknowledged so far is re-read after each window, and all of them at the end once the
monkey stopped and the nodes healed. Every fault that should leave an event is checked for it.
A stack the soak starts itself runs stage 0 like the chaos run's (a directory as the SSD, the
WebDAV stand-in as the off-site target, every disk burned in, the map applied).

```sh
azctl test soak --minutes 240 --seed 7 --report /tmp/soak.json     # 4 h on the running stack
azctl test soak --minutes 30 --no-faults                            # the load alone
azctl test soak --minutes 20 --heavy                                # more workers, small objects
```

The report (JSON) has the faults injected, what was lost, wrong, not linearizable or silent, the
peak RSS and the file descriptors, and the verdict (`ok` / `failed`); the exit code follows it.

## 6. The production canary

Each block's leader runs the canary itself (M41): every 15 minutes a round on its block's canary
bucket (`azlin-canary` on one block, `azlin-canary-<name>` on each other one; bucket names are
global), through its own S3 port on the loopback with a credential it issues from its block's
secret. A block without such a bucket runs none, and `canary-stalled` warns a day after the first
server. `azctl canary` runs the same round from an operator's computer.

Each round writes five objects into the canary bucket (empty, one byte, a page, past one shard,
across the 4 MiB chunk border) whose bytes follow from their keys, reads back what it and the round
before wrote plus a sample of 16 older objects, checks that the listing has every object it
expects, and deletes objects past the retention (48 h). Reads and writes retry for half a minute,
so a restarting node does not page. Every round goes into `canary_runs` (kept 30 days).

```sh
azctl --env live bucket ...                # once per block: its canary bucket, `azlin-canary` / `azlin-canary-<name>`
azctl --env live canary                    # one round, its verdict as the exit code
azctl --env live canary --loop             # round after round, every 10 minutes (run it under a service manager)
azctl --env live canary --report           # the newest rounds
```

The watcher reads `canary_runs`: `canary-failed` (critical; it stays a day) when a round found an
object lost, unreadable or with other bytes; `canary-stalled` (warning) when no round finished for
three hours, once the canary had run.

## 7. No silent failure: the events and alerts the tests expect

| `node_events` kind | Written by | Checked by |
|---|---|---|
| `disk_failed` | the store, when a write or sync fails or a disk vanishes | one/two/three disks die, bad sectors, slow-then-dead, vanishing disk, stale disk, soak (pulled disk) |
| `disk_full` | the store, on ENOSPC | disk full, all candidates full, soak |
| `shard_corrupt` / `scrub_finding` / `shard_wrong` | the shard reader on a hash mismatch; the scrub's bad shards; the check and repair replacing a shard that does not fit | bit flips, misdirected writes, bit rot, check, drain on scrub errors |
| `shard_missing` / `scrub_finding` | a disk's open, on shards its index names that its volumes lost; the light scrub, on a member without its shard | lying fsync + power cut |
| `chunk_mismatch` / `shard_wrong` | a decode on a wrong chunk BLAKE3; the check and repair | wrong parity, check |
| `chunk_lost` / `piece_lost` | the PG engine, on chunks below 4 shards | three disks die, single-chunk repair |
| `pg_at_risk` | the PG engine, on PGs at 4 of 6 or below for over an hour | the 4-of-6 page |
| `pg_degraded` | the liveness overlay, on PGs below 6 of 6 because a server or datacenter is away | DC down |
| `repair_started` / `repair_finished` / `pg_repair` | the old store's repair; the PG engine's passes | one disk dies, fill and add bays, repair budget |
| `store_recovered` | the store at start, after cutting a torn tail or rebuilding an index | crashes after append, power cuts, index corrupt |
| `receipt_refused` | the commit check | bad receipts |
| `map_refused` | the node's map poll, on a forged, older, forked or chain-breaking map | replayed and forged maps |
| `operator_orders` | the leader of the metadata group, on a row of `account_orders` or `key_ends` that the operator did not sign, on an order that was not carried out, and on more than 20 in an hour that take something away; a paged kind (class `operator-orders`) | none yet: the unit tests in `s3d/meta/registry/operator_test.rs` run the leader's look over a control database |
| `offsite_error`, `offsite_lag`, `offsite_gap`, `offsite_repair` | the off-site copier | the off-site scenarios (the audit's gaps: offsite-copy-audit), three disks die |
| `offsite_unreadable`, `offsite_purge_burst` | the off-site copier's hourly look: versions set aside for 6 hours (`offsite_unreadable_alert_secs`), purges waiting past `offsite_purge_burst`; both are paged kinds | none yet: a chaos run is shorter than the six hours, unless the knob is lowered |
| `offsite_snapshot_stale` | the off-site copier's hourly look: the copy's newest Raft snapshot is older than 48 hours while the node applied entries since (or the copy holds versions and no snapshot, and the node's asks for one failed that long); a paged kind (class `offsite-snapshot-stale`), its text names the age and what the node answered the ask | none yet: a chaos run is shorter than the 48 hours; the copier's rounds are run by the unit test `x_delta_node5_12_a_node_that_cannot_cut_a_snapshot_is_seen_by_the_status_and_the_page` |
| `schema_behind` | a node whose control database lacks a table or a column its release reads, so the work that reads it waits (an older backup restored, `azctl schema apply` not run): the leader's restore loop (`restore_requests`: this leader works no customer restore; said at the first round and then hourly), the node's token renewal (`node_tokens`: no renewed Turso token is taken and the node's own ends on schedule; said at the first look and then hourly) and the leader's cold export (`cold_bundle_bodies`: the pass stops and the job is tried again in an hour, so once an hour); a paged kind (class `schema-behind`) | none yet: the unit tests `x_ar3_n6_a_leader_whose_control_database_lacks_the_restore_table_says_so_and_pages`, `x_ar3_n6_a_node_whose_control_database_lacks_its_token_table_says_so_and_pages` and `x_ar3_n6_a_cold_export_over_a_database_without_its_staging_table_stops_and_pages` run the production pass, look and drain over a database without the table |
| `restore` | the leader's restore loop (ARCH29 9.11): a request it ran or reported (done or failed), and the two tellings that are the operator's record and no page: a request older than the reach that a leader began and whose answers are gone (`Unreported`), and, in ONE event for the stint, the requests the token server's record says ended that this replica holds no answer of (`NoAnswers`); an Info kind no rule reads | the unit tests of the loop in `s3d/restore_loop_tests.rs` (`x_ar2_a4_*`, `a_request_the_latch_says_ended_is_not_run_again_by_a_replica_that_holds_no_answer`, `a_begun_request_whose_answers_are_gone_is_told_outside_the_reach_and_run_inside_it`) |
| `restore_altered` | the leader's restore loop: a request row that does not verify (a signed column or the signature edited, a row a node made, or a generation this node no longer trusts; told once per row, at most twenty by name a round and the rest in one event; nothing run for it); also, each in ONE event and never by an id: the rows of the window that do not read as a request though SQL keeps out what it can (a text that is no UTF-8, a column of a type or a size the token server does not write: counted each round), the page that could not be read for five minutes in a row, and the restores left half done or false (the token server's record says it ended and the replica applied only part of it, or it is half applied and past the answers' memory, or the record and the replica disagree on how it ended: once per request and stint); a paged kind (class `restore-altered`, critical) | none yet: a chaos run has no compromised node token; the unit tests `x_ar2_a4_*`, `x_delta_offsite4_1_*`, `x_delta_node5_1_*`, `x_delta_offsite5_2_*`, `a_half_done_or_false_restore_is_told_once_per_stint_and_paged` and `a_leader_on_a_database_of_the_version_before_works_nothing_and_says_so` (s3d/restore_loop_tests.rs) run the production pass over the harness's control database, and `x_delta_node5_1_*`, `x_delta_offsite5_*` and `latch_tests` (azlin-token) the poll, the cap and the latch over the stand-in |
| `restore_unreported` | the token server's tick (every five minutes, `latch::tick`): how many requests older than the reach nobody reported on (no verified end, no verified `running` report younger than a day) among the newest thousand rows of the window and the age of the oldest, never a drive, a bucket or a request; the control plane's event (node 0) that opens the page `restore-unreported` (class `restore-unreported`, critical; the page's own query reads it) | none yet: the unit tests `the_tick_counts_the_requests_nobody_reported_on` and `a_flood_of_junk_rows_costs_the_tick_five_pages_and_is_counted` (azlin-token, `latch_tests`) and the rule's tests `a_restore_nobody_reported_on_pages_from_the_token_servers_tick_for_a_day` and `the_restore_unreported_event_reaches_the_facts_and_pages` (azlin-proto) |
| `disk_refused` / `disk`, `disk_draining` / `disk` | admission; the node's disk monitor, on every change of a disk's level or life | SMR, the map's burn-in gate, every drain trigger |
| `compaction` | the PG engine's maintenance compaction: done, stopped, or its disk does not open again | maintenance compaction |
| `burnin` | the burn-in job: started, passed, failed with its reasons (an error), a refused start | burn-in on SMART growth, burn-in on a busy disk |
| `disk_attention` | the node's disk monitor, on a disk that needs the operator | drains, burn-in failures, a disk in the map without a valid marker |
| `disk_returned` | the node, on a rescan that took a failed disk back (its id file names it; the copies made meanwhile go as strays) | disk-returns, the plug drill |
| `disks_server_wide` | the node's disk monitor, on one symptom most of its disks show at once (no disk drains for it; at most the parity's 2 disks drain or are out at once) | the bound's unit tests, the blkdebug drill on the Linux run |
| `shard_disk` | the shard store: a disk left out at open, a disk without a valid burn-in marker of this node | no marker, a copied marker |
| `meta_corrupt`, `meta_restored` | the metadata group at start | SSD lost, log entries, snapshots, SQLite integrity |
| `quota_refused` | the S3 front | quota at the boundary (where it writes one) |

A kind written `a / b` means either counts: the read path, the scrub and the check each name what
they found in their own words.

Alerts the scenarios expect: `disk-failed`, `chunks-lost`, `dc-loss`, `map-refused`, `pg-at-risk`
(a PG at 4 of 6 for over an hour), `disk-attention` (a disk that should drain, failed its burn-in,
or is let in by the map without this node's burn-in), `meta-corrupt` (a damaged metadata copy),
`offsite-lag` (the copy more than an hour behind), `canary-failed`, `canary-stalled`.

## 8. What the tests expect from the store's phases

- The store status the tests read is put together from the node's reports, each part from the
  phase that has it: `store_v1` in `/admin/status` (`map_epoch`, `placed`, `disks` as the shard
  store's stats with `disk`, `label`, `failed`, `full`, `puts`, `burnin`, and `meta` with
  `primary`, `mirror`, the log's `copies` and the verified `snapshots`), `/admin/pg/status` (PG
  counts, repair figures), `/admin/disks/life` (each disk's live shards, map state and life),
  `/admin/disks` (each disk's used and total bytes). Each field is read on its own, so one that
  changes shape does not hide the rest. The features follow from the reports: placed storage on
  stands for `receipts`, `ingest` and `sessions`; a mirror for `meta_ssd`; log copies or a
  snapshot for `meta_protect`; the PG engine's report for `repair`, `scrub` and `check`; the disk
  monitor's rows for `lifecycle`; a usable signed map for `placement`; placed storage also for
  `multi_server` (the map takes servers into the metadata group). Each disk's live shards are in
  `store_v1.disks[].shards` (counted at every status request) and the disk monitor's rows (`live`);
  the PG engine's report has `bytes_moved`; `store_v1.liveness` lists what the node counts up, down
  or in maintenance. A disk's index in short (its rows and the BLAKE3 of its canonical dump) comes on
  demand from `POST /admin/pg/index {"disk": D}`. The off-site copier's part (`offsite`:
  `lag_secs`, `last_error`, `copied_objects`, `target`) and Turso's export are built. Still
  contracts: `pgs_at_4_over_1h` beyond the engine's report, and `features` for `mode_a`; `gc` is reported
  since the delete queues landed (`store_v1.gc`, `POST /admin/gc-now`).
- The PG engine's admin endpoints, as they are: `POST /admin/pg/repair {"action": "now" | "pause" |
  "resume", "for_secs"}`, `POST /admin/pg/scrub {"disk": id, "deep": bool}`, and `azctl check --deep --sample
  16384` (each node's `NodeCheck` under `nodes`; the node's own `POST /admin/pg/check` when azctl
  cannot run it: the chunk checks with `shards[].state` = ok /
  missing / corrupt / mismatch / unreachable, `parity_ok`, `chunk_hash_ok`; the scenarios read them
  as wrong_parity, bad_hash, missing_shard, header_mismatch, and expect a shard placed under an
  epoch its group has moved on from to show as a stale state, `stale_epoch`, which the check does
  not have yet). `mark_disk_failed` marks the disk of both
  stores failed, as a failed write does, until the operator acts.
- The node's own endpoints the scenarios call, as they are: `POST /admin/offsite/repair {"bucket",
  "key"}` (a lost chunk back from the copy; answers `chunks_repaired`), `POST /admin/offsite/restore`
  (every live object of the copy written anew; `store_v1.offsite.restore.state` = `done`), `POST
  /admin/disks/burnin {"disk", "confirm": serial, "wipe": true}` and `GET /admin/disks/life`
  (the run's `result` and `reason`; the monitor's rows). Turso's own export: `azctl backup export --out <f>`, `backup drill --from <f>`, `backup
  restore --from <f> --into-env dev --force`. `azctl dev add-server --dc <name>` adds a server (in the
  cluster's block at its next free slot, in the balancer's pool, its disks burned in), and a stage
  1' scenario run on its own grows its environment to three servers in three datacenters first
  (`bootstrap_stage1`). The new servers serve shards, vote in the metadata group and answer S3 for
  every bucket (the block is the cluster's S3 identity), so one server down leaves reads going;
  writes wait while a server, its datacenter, is down (no ack at 4 of 6, substitutes after 5
  minutes). Still contracts: `azctl test client --mode-a <scenario>`; `map apply` refuses a third
  unsettled epoch with an error naming "unsettled".
- The ingest codes a wrong parity shard when `Faults::take_corrupt_parity` says so, and PutObject
  and UploadPart pass the crash points `before_commit` and `after_commit` (the shard store passes
  `after_receipt`). Still a contract: the commit check judges the datacenter limit with the
  writers' skip set (a datacenter down 5 minutes).
- `azctl test chaos --store`, when it starts the stack itself, gives each node a directory as its
  SSD (`AZLIN_DEV_META_SSD=1`: node.toml `[meta] dir`, the log mirrored onto the first data disk)
  and starts the WebDAV stand-in on a thread of the mock host (`azctl mock-host`, the dev stack's `mocks` process) (WebDAV on 127.0.0.1:8797, faults
  on 127.0.0.1:8798, its URL in `AZLIN_DEV_DAV`, which `dev up` writes into the stage-0 node's
  `[offsite] url`); `azctl dev down` stops it.

## 9. Proof: the commands and what they must show

```sh
cd iso
cargo test -p azinit -- s3d::store                        # the fault layer and the shard store under faults: all pass
cargo test -p azinit -- s3d::ingest                       # incl. the wrong parity shard caught by its hash
cargo test -p azlin-proto -- alerts                       # the canary rules among the others
cargo test -p azctl --features dev -- canary sim_store soak vm::tests store_view chaos_v1
cargo test -p azctl --features dev davmock               # the WebDAV stand-in's tests
target/debug/azctl test sim --store --stage 0 --seeds 50  # every seed ok, the replay ok
target/debug/azctl test sim --store --stage 1 --seeds 50  # every seed ok
target/debug/azctl dev down --wipe                        # so the next command starts stage 0 itself (dev up stage 0)
target/debug/azctl test chaos --store --quick             # "== stage 0: n1: 12 disks burned in"; the runnable quick scenarios pass, the rest listed pending
target/debug/azctl test chaos --scenario forged-map       # placement's map trust
target/debug/azctl test soak --minutes 30 --report /tmp/soak.json   # verdict ok
target/debug/azctl canary --bucket <a test bucket>        # one round, ok
```

The simulation at stage 1' checks the design's rule that a lone server's outage is its datacenter's
(5 minutes before writes go 3 + 3): a datacenter's only server follows the datacenter rule, so writes
wait those 5 minutes instead of counting it out at once. The last runs: stages 0, 1 and 2 with 10 seeds
each and stage 3 with seeds 1-6, every seed ok.

## 10. Gaps

- Mode (a): the client's chaos (a client crash mid-chunk, duplicate commits, bad receipts from a
  client) waits for the mode (a) client; the scenarios call `azctl test client --mode-a`.
- The client side (AzDrive sync under network flaps, sleep, two devices, renames, quota mid-sync,
  the iroh lane down and HTTPS by IP, DNS outages seen from the client) belongs to the client chaos
  wave, not here.
- Repair, scrub, the check, the disk lifecycle, the ingest and the off-site copy are called through
  their phases' real endpoints (section 8), and so is Turso's export (`azctl backup`); mode (a)
  is still written against an expected interface and stays pending until it lands; the GC's delete queues
  and the growth stages run (the GC's Bloom sweep is not built: its acceptance test T28 - a writer killed
  with 4 of its 6 shards, the sweep a week after the session's expiry, obligation P9 of
  `notes/EDGE-CASES-PLANNED.md`, plan item S26 - is written with the sweep, not before: the ignored
  placeholder with an `unimplemented!` body was removed with its ledger row, X-TESTFIX3-1).
- `azctl dev up --processes --nodes 1 --layout 4+2 --disks-per-node 12` runs stage 0 (every
  directory disk burned in, a one-server map published); `azctl test chaos --store` and `azctl test
  soak` start it that way and, on a stack that has no placed storage yet, bring it there the
  operator's way (burn-in, `server confirm`, `map apply --dev-skip-burnin`).
- The simulation models repair, the watcher and the metadata service; the placement, the map trust,
  the receipts, the commit check and the code are the real ones.
- Power cuts are simulated for the volume files (what a sync covered survives); SQLite files (the
  disk index, the metadata state) are damaged by the scenarios that corrupt them on purpose, not by
  the power-cut model.
- The VM drills' datacenter links shape by destination port on macOS (not by sender); per-direction
  links need the Linux PC or the cloud.
- The cloud drill has not run yet.
- `fd-cap` needs Linux (`prlimit`); on macOS it reports itself skipped.

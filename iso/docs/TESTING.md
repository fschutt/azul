# Testing

Every test is reachable as `azctl test ...`. The suites print one line per check and a summary table; the
exit code is 0 only when every check passed. Results of e2e, chaos, differential and cli runs are also
recorded in the local stack's `rollout_log`, and `azctl trial report` of every environment counts the e2e,
chaos and differential ones there (the evidence says "of the local stack"; the trial's own database never
receives one). A run that started its own stack and took it away when done (no `--keep`) leaves no row, and
says so on stderr.

The v1 store's own layers (the simulation `sim --store`, the 105 chaos scenarios of `chaos --store`, the VM
drills, the soak, the production canary) are in [STORAGE-TESTS.md](STORAGE-TESTS.md); their last results
are in [../STATUS.md](../STATUS.md). This file lists every suite, and the block store's chaos catalogue.
Most suites run against either store: `--no-up` against a stage-0 environment
(`azctl dev up --processes --nodes 1 --layout 4+2 --disks-per-node 12`; `--preset stage0` is the same
with 1 GiB directory disks), or an environment of their own, which is the block store for the suites that were
not moved to the cluster map yet. A plain `azctl dev up` starts three servers on the map.

## The whole local stack: AzCtl's Local stack card, or `azctl dev stack`

Most suites run against the local stack. Start it from AzCtl's Local page (the **Local stack**
card: the parts as checkboxes following Settings > Local testing, **Start all**, **Check it
works**, **Open AzDrive (test profile A / B)**, each part's state, log and Restart, Stop, Wipe) or
from a terminal:

```sh
azctl dev stack up [--preset single|stage0|cluster | --nodes N --layout k+m] [--vms] [--with relay,...] [--without meet,...] [--check]
azctl dev stack status --ask      # each part: running, stopped, starting, failed; address, pids, log
azctl dev stack check             # a purchase with the test card through the sandbox, a file in and out
azctl dev stack open-azdrive --profile a
azctl dev stack down | wipe
```

`dev stack up` starts, in order, the control plane's database, the relay, the fault proxy, the
storage servers, the load balancer, the local CA, the payment sandbox, the token server (azctl's
own, or the Worker build), the apps' database, the watcher and AzMeet's server, each waited for
until it answers, then the operator's first steps (the map key, the decided price ladder applied
and sold, the secrets repo, an encrypted backup exported and drilled). `local/up.sh`,
`local/fullsim.sh`, `local/status.sh` and `local/down.sh` are its wrappers ([../../local/README.md](../../local/README.md)).

The databases are AzCtl's own stand-in for Turso by default (`azctl local-db`: Hrana 2 over JSON,
SQLite underneath, tokens checked as sqld checks them); sqld stays a choice (`AZLIN_DEV_DB=sqld`,
Local testing). Where the stand-in differs from Turso: SQLite rather than libSQL (no vector
search, no `ALTER COLUMN`); no streams between requests (a pipeline's open transaction is rolled
back at its end); no Hrana 3 or protobuf (a v3 client falls back to v2); one pipeline at a time;
no stored statements or `describe`; no usage counts. The full-flow round runs once against each.
It enforces what the pinned sqld enforces and answers as sqld does (ARCH31-4a): a token with
`"a": "ro"` is refused a write with HTTP 403 for the whole request, and the per-table claim of a
node's token is NOT read (sqld reads none, so a node token writes every table of the database:
X-DELTA-ARCH31-1). `azctl local-db --auth-jwt-key-file F --turso-model` holds a token to its claim
as the owner supposes Turso Cloud does; the tests that need it say so (`c04_model_*`,
`c41_model_*`) and prove the model, never the provider. `ctl/sqld_proof_tests.rs` asks the real
sqld and the stand-in the same questions (`AZLIN_SQLD=<sqld> cargo test -p azctl --features dev
--lib -- --ignored arch31_4a_` for the sqld half).

The full-flow round, by hand (the Mac as processes, the Linux PC also with `--vms`):

1. AzCtl, Local page: Start all (stage 0). Every part shows running (the Workers take minutes on
   their first start).
2. Check it works: "It works: a test purchase went through in N steps".
3. Open AzDrive (test profile A): Add drive, Buy storage, pay with 4242 4242 4242 4242 on the
   sandbox's page, upload a file.
4. Open AzDrive (test profile B): sign in to the same drive, download the file, compare it.
5. Stop, Start all again: the drives and the file are still there (the databases on disk); Wipe
   after typing the word: everything is gone.
6. Again with Settings > Local testing > "Use the external sqld" on.

| Command | What it proves | Needs |
|---|---|---|
| `cargo test --workspace --features azctl/dev,azinit/dev` | unit tests: needles, EC (with the independent Reed-Solomon witness), meta.db, SigV4, credentials, paging rules, vouchers | nothing |
| `python3 scripts/gen_commands_md.py --check target/debug/azctl` | [COMMANDS.md](COMMANDS.md) is current: every command the help lists has its section, each section's help block matches `--help` (exit 1 names the commands that changed; without `--check` it rewrites the file) | a built azctl |
| `python3 -m unittest scripts/test_gen_commands_md.py` | the generator and its check against a stand-in azctl: the tree, the kept notes, a stale doc fails, a failing help stops it | Python |
| `python3 -m unittest scripts/test_gates_ratchet.py` | the ratchet of the source gates' baselines on small repositories: a rise, a new row, a new file (fails unless `--allow-new` names it), a renamed or deleted-and-written-again baseline, a baseline a gate still names that is gone, `ci-local.sh --tests` running it | Python |
| `azctl test purchase [--quick]` | the whole purchase through the payment sandbox: a signed ladder, a card checkout, the webhook, the sealed signup, the period tokens, a file on the new drive, a renewal, a returned debit, a chargeback, a refund, the books | a running environment |
| `azctl test money` | declined cards and their reasons, a renewal at the locked price, refunds, a provider that hangs, a sanctioned country, the books recomputed from the journal | a running environment |
| `azctl test contract` | the token server's contract with AzDrive's Buy storage: options and tiers per country and currency, sanctions, the method order | a running environment |
| `azctl test e2e --processes` | AzDrive profile (14), metadata-repo profile incl. the 1,000-attempt CAS race (4), multipart (4), the token server (10: signup, refresh + reuse detection, checkout, blind tokens, vouchers, lockdown, restore, canary routing), `aws s3api` (2), `rclone` (1). `--only aws --only rclone` picks suites; `--no-up` uses a running environment; `--keep` leaves it up | `aws` and `rclone` in PATH for their suites |
| `azctl test cli` | the operator commands against the dev environment, exit code and a line of output each (on stage 0, `cli-stage0`: `map`, `server`, `offsite`, `backup`, `prices`, `finance`); then the machine mode (`--json`, docs/AZCTL-JSON.md): every read document parses with contract 1, the plans change nothing, a content report from notice to decision, a chargeback and a SEPA return from the webhook to the operator's action, an authority request from receipt to response, an admin token rotated through its node, a token-master rotation, the error kinds; the local environment for testing apps (`dev status --quick`, `dev up` / `dev down` plans and their confirmation, `dev keys`, a test drive created, used through its S3 key, revealed and deleted, `dev use-local` / `use-default` on a throwaway `AZLIN_CONFIG`) | nothing more |
| `azctl test chaos --store --processes --scenario <name>` | one scenario of the v1 store's catalogue (stage 0), with its expected outcome and events ([STORAGE-TESTS.md](STORAGE-TESTS.md) §3) | run each in a fresh environment |
| `azctl test chaos --processes --quick` | the block store's quick scenarios under load, each ending with invariants I1-I9 (no lost write, no wrong bytes, linearizable CAS, node agreement, heals, availability, error codes, paging, bounded resources) | nothing more |
| `azctl test chaos --processes --scenario <name>` | one scenario; `--list` prints the catalogue with its one-line intent; `--fault-proxy` scenarios need the proxy (`partition-leader`, `latency`, `packet-loss`, `bandwidth`) | nothing more |
| `azctl test chaos --processes --random --minutes 60 --seed S` | the nemesis: random faults for an hour; `--replay S` reruns a schedule | nothing more |
| `azctl test chaos --vms` / `test e2e --vms` | the same suites with one QEMU VM per node (`dev up --vms`); `--no-dns` blocks the block's name to exercise failover layers 3-4 | `azctl build --kernels --images`, QEMU, ideally KVM |
| `azctl test native --folder F [--only TEST] [--rounds 3] [--kills 50] [--second-kills 10] [--seed 1] [--azdrive PATH [--sync-kills 12]]` | real storage servers and the real client over `azlin/1`, each in a process of its own (a build with the features `dev` and `native-test`). A pack goes in, is committed, the head moves, and another device reads the same bytes. With three servers one gets SIGKILL in the middle of an upload, 50 times in each round: what the client was told is there afterwards, and what it was not told is there whole or not at all. The next kill comes when the disks say that every piece is at home, for which there are 120 s; from then on everything has to be readable with one server away. A read has its answer within 5 s when the servers that run have enough pieces, the first one of a new client within 10 s, and an older head is an error at once. In a further test the second server is killed before that, while the repair is paused: the storage may stand still, and has everything again when that server is back. A further one kills one of three datacenters with one server each. Another begins with two servers and takes in a third and a fourth while it runs: each has the metadata, also without a vote on it, serves everything from before, and after a kill rebuilds pieces that were deleted on one of its disks. With two servers and one down a client hears "not now", and goes on by itself when that server is back. With `--azdrive`, the program `azdrive` built with `cargo build -p azlin-drive-cli --features test-hooks`, four tests more run it as the computers of a person, each with folders of its own: from the line of the storage alone a laptop makes an account and syncs a folder, a phone that it lets in has every byte, a computer that was taken out hears "signed out" and gets nothing, and one that comes in later has everything. In the second of them somebody else comes in with an invitation and six words that both compare, gets the files, writes one, and gets nothing more when they are taken away. In the third every computer is stolen, and a new one comes back with the paper: the old ones are out at once, and the new one has to wait for two days, so the test does not see the end of that. In the fourth a server or the program is killed in the middle of a sync, 12 times on three servers: what a sync called done is on the other computer, and no folder ever has a part of a file. No token server and no S3 address is there, and the bytes are counted on the way over `azlin/1`. A server with another key than the client knows gets nothing from it, and a wrong credential gets nothing from a server. On Linux it counts only when every server says that its locks are closed. `F/report.jsonl` has every kill, what each client was told and what was found; the seed in an error repeats the plan of that round (`--seed N --rounds 1`) | nothing more; no other local environment may be there |
| `azctl test sim --store --stage 0 --seeds N` | the v1 store's deterministic simulation: placement, receipts, repair and map changes under seeded faults (stages 0-3, [STORAGE-TESTS.md](STORAGE-TESTS.md) §2) | nothing |
| `azctl test sim --seeds N [--layout 4+2]` | the block store's simulation on turmoil: the real state machine and Reed-Solomon code under seeded cuts, holds, bounces, corruption and loss | nothing |
| `azctl test soak --minutes 240` | hours of random faults under a checker of every acknowledged object ([STORAGE-TESTS.md](STORAGE-TESTS.md) §5) | a running environment, or its own stage 0 |
| `cargo +nightly fuzz run <target>` in `fuzz/` | SigV4, S3 XML, needles, Hrana, node.toml, credentials, SHA256SUMS, dates, vouchers | nightly Rust, cargo-fuzz |
| `azctl test kernel [--profile qemu-x86-v1-virtio]` | boots the image of the VM profile's arch in QEMU: image size, config as specified, DHCP, data disk, s3d, a clean power-off; `--keep` leaves the console log under `dev/state/kernel-test/` | `azctl build --kernels --images`, QEMU |
| `python3 scripts/read_screen.py --work ~/.cache/azlin/build/work out/images/<image> ...` | starts the disk image and the ISO in machines with a screen and **no serial port** (x86 by BIOS and by UEFI, ARM64 by UEFI with virtio's graphics card, once with ACPI tables and once with a device tree only), without settings, with and without a network, and reads the picture of the screen: the boot loader's sentence, the server's page, what it waits for | `azctl build --kernels --images`, QEMU with its UEFI firmware, zstd |
| `azctl test providers` | the commands that call a provider type's API, and Cloudflare's, against `fixtures/` (never the live APIs) | nothing more |
| `azctl test differential --ops 10000` | the same random operations against our cluster, `s3s-fs` and MinIO with a list of known differences | `azctl build fetch --only s3s-fs,minio` |
| `azctl test s3tests` | the Ceph s3-tests subset of `tests/s3tests-subset.txt` (pytest) | Python, an azctl built with the feature `dev` |
| `azctl test overflow` | the remote-s3 overflow block against `s3s-fs`, `bucket move` both ways, remote reconciliation | `s3s-fs` |
| `azctl test warp --duration 5m` | MinIO's warp benchmark | `azctl build fetch --only warp` |
| `azctl test gui [--only azcloud]` | the azul apps' own suites against the cluster: the token API as the apps use it, azcloud (files, folder and `.azlin` sync, S3 over iroh), AzMail's Azlin account | `../azul` built (its apps and `apps/drive-cli`) |

## Watching the storage grow on this computer

`azctl dev up --preset <name> [--vms]` starts the local environment in one of three shapes sized
for this computer; the AzCtl GUI's Local page offers the same and greys out one that does not fit.
A preset is only a starting map: the table is its defaults, and AzCtl's Settings > Local testing
changes a preset's servers, disks per server and layout (checked against what its store runs).

| Preset | Nodes | Layout | Disks per node | Store | Memory per VM | A directory disk (processes) |
|---|---|---|---|---|---|---|
| `single` | 1 | 1+0 | 3 | block | 1 GB | 1 GiB |
| `stage0` | 1 | 4+2 across its disks | 12 | v1 (cluster map) | 2.5 GB | 1 GiB |
| `cluster` | 6 | 4+2 across the servers, one piece each | 2 | v1 (cluster map) | 1 GB | 1 GiB |

The `cluster` servers form one metadata group from their start (a block of one slot per server,
6+0) and the first map lists them all, so `dev node add` grows it as it grows stage 0. The block
store with more than one node runs only from a custom start (`--nodes N --layout k+m`).

What the environment runs comes from the local settings, never from fixed paths: a node program
of one's own (azinit; without one azctl runs the process-mode nodes itself, `azctl s3d`), the VM
image and its blank disks, QEMU, the databases' engine (built in, or sqld), the state folder, the
services on or off and their ports, the VMs' memory and cores, AzDrive. AzCtl keeps them on its
Settings > Local testing page and hands them to every command; the CLI takes them from its
variables (`AZLIN_AZINIT`, `AZLIN_SQLD`, `AZLIN_DEV_DB`, `AZLIN_DEV_DB_MEMORY`, `AZLIN_DEV_STATE`,
`AZLIN_DEV_PORT_BASE`, `AZLIN_PAY_SANDBOX_PORT`, `AZLIN_VM_MEMORY_MB`, `AZLIN_VM_CPUS`). What is not set is found:
beside the program, in its app bundle, in the checkout's `iso/target/{release,debug}`, in PATH,
in Homebrew, in azctl's downloads, in the checkout's `iso/out`. `azctl dev settings` lists what
each resolves to, where it was found, its version, and what the checks refuse.

The memory check: each VM's guest memory and about 150 MB of QEMU beside it (or about 384 MB per
node process), and 512 MB for the local services, against the machine's total less the 2.5 GB it
keeps for itself. On the 8 GB Mac `single` and `stage0` fit as VMs and every preset as processes;
`cluster` as VMs (6 GB of guests, 7.4 GB in all) does not fit, and `dev up` refuses it ("too little
RAM", with what it needs and what the machine has) before anything starts.

While it runs, `azctl dev disk add --node n1 [--size 8GiB]` gives a node one more disk (a new
directory, or a blank disk hot-plugged into its VM through the QEMU monitor): the block store
spreads the node's pieces over its disks, the v1 store burns the disk in and publishes the next
map epoch with it. `azctl dev node add` (the v1 store: stage0 and cluster) adds a server with its disks burned
in, and the epoch that takes it in. `azctl dev rebalance --watch` shows the moves - per disk and
per node the fill, what moved and what is left, the rate, the time to go, the state - until they
rest; `azctl dev disk evacuate --node n1 --disk azlin-data0` empties a disk after its plan.

The integration round's manual check, "start stage 0, add a disk, watch it rebalance" (the Linux
PC with KVM for the VMs; on the Mac with `--processes` instead of `--vms`):

1. `azctl dev up --preset stage0 --vms`: one VM, twelve disks burned in, map epoch 1 published.
2. Data to move: `azctl test e2e --vms --no-up --keep --only azdrive`.
3. `azctl dev disk add --node n1`: the VM takes `azlin-blank12`, the node formats it as
   `azlin-data12` and burns it in, map epoch 2 takes it in.
4. `azctl dev rebalance --watch`: `rebalancing`, `azlin-data12`'s fill rises while the bytes left
   fall, the rate and the time to go show, then `idle`; `azctl repair status` says settled.
5. AzCtl, Local page: the same with fill bars; Add disk on n1 again; Add node (on the 8 GB Mac as
   VMs refused with the reason, on the Linux PC a second server joins and its disks fill);
   Evacuate on a disk: the plan, Confirm, the disk drains to empty.

## The block store's chaos scenarios

`azctl test chaos --list` is the source of truth (`--store --list` for the v1 store's). The quick set (`--quick`) runs in about 15 minutes:
kill-node, kill-leader, pause-leader, corrupt-needle, delete-meta-db, turso-down, turso-stale, disk-enospc,
disk-removed, node-refuses-writes, clock-skew, two-down, double-fault, mass-delete, tampered-creds, revoked-key, token-down,
lb-drain, rolling-upgrade, bad-release, crashloop, restart-all, sqld-restart, cold-start, quota-exceeded,
disk-hot-add, disk-evacuate, burnin-gate.

The long ones (run one at a time, `--scenario`): restart-loop, delete-meta-and-log, partition-leader,
latency, packet-loss, bandwidth, disk-slow, delete-cooloff, compaction, no-dns (VM mode), upgrade-panic,
upgrade-hang, mixed-versions, node-replace, secret-rotation, master-rotation, bucket-move-under-load,
list-under-churn, big-object-kill, multipart-leader-kill, lockdown-under-load, site-drain, release-rollback
(two ordered test releases, then `azctl rollback` refused by the floor and done with a signed permission),
bad-config (a follower restarted on a node.toml cut in half and on one with another node's id and seed), dns-outage
(process mode: one node reaches Turso by a name only a fake DNS server on the loopback knows; its
primary resolver is a black hole, so the fallback answers; then every resolver goes silent and sqld
restarts, so the next connection takes the last good answer; then the node restarts and finds Turso
through `dns-cache.json`; D36).
`master-rotation` needs an environment `dev up` by this azctl (the nodes' 30 s `[dev]
generation_overlap_secs`); it waits out the overlap and checks that the old generation is refused.
`latency` run alone (`--scenario latency`) brings its environment up on the Raft timing of a release
(500 ms heartbeat): openraft's append timeout is the heartbeat, and under `--fast-raft` (150 ms) a link of
100 ms +- 50 ms each way cannot answer an append in time. In an environment on the test timing (a full
or random run, `--no-up` on a `--fast-raft` one) it injects 25 ms +- 10 ms, and the check names the rule.

Every scenario: starts the load generator (random PUT/GET/HEAD/LIST/DELETE/CAS on `chaos/<name>/`, paced
to 12 MiB/s and 256 MiB total), applies the fault, undoes it, then `finish` checks I1-I9. The `Expect`
block of a scenario says how many nodes were down, whether every operation had to succeed after retries,
whether a page was expected and which error codes are acceptable. A failing invariant prints the ledger
summary and the error histogram.

## Stage 0 by hand

After `azctl dev up --processes --nodes 1 --layout 4+2 --disks-per-node 12` (or `--preset stage0`):

- `curl -sk -H "authorization: Bearer $(jq -r .nodes[0].admin_token dev/state/dev.json)"
  https://127.0.0.1:9101/admin/status | jq .store_v1`: `map_epoch` 1, `placed` true, 12 `disks`, `meta.copies`
  (no SSD in process mode: the log stays on the first data directory), `offsite.target` set.
- `azctl --env dev map show`: epoch 1, one server, 12 disks In; `azctl --env dev check`: amber only for the NIC
  speed and the node firewall, which process mode cannot have.
- After the E2E suites: every object has placed chunks (`sqlite3
  dev/state/nodes/n1/azlin-data0/meta/meta.db "select count(*), sum(epoch>0) from chunks"`: the two numbers
  equal). On one node the suites' failover checks and the canary routing have nothing to fail over to.

The faults (disks killed under load, a third disk and the off-site repair, a server rebuilt from the copy, the
metadata SSD lost, a corrupt Raft log or snapshot, the Turso restore drill, the off-site lag and audit) are store
chaos scenarios ([STORAGE-TESTS.md](STORAGE-TESTS.md) §3).

## Reading a failure

- `dev/state/nodes/<n>/s3d.log` is each node's log; `azctl dev logs --node n2 --lines 200`.
- `GET https://127.0.0.1:910N/admin/status` (TLS with the node's own key: `curl -k`) (admin token from `dev/state/dev.json`) shows role, applied
  index, disks, missing pieces, repair, and `store_v1` (map epoch, features); `/admin/logs` the 4 MiB ring;
  `/admin/events` the pending events; `/admin/pg/status` the placement groups' health; `/admin/disks/life`
  every disk's lifecycle.
- Chaos faults are injected with `POST /admin/fault` (`{"disk": "azlin-data0", "fault": {"enospc": true}}`,
  `{"clock_offset": 600}`, `{"control_age_secs": 90000}`, `{"blackhole_peers": true}`, `{"clear": true}`).
- `azctl --env dev logs --since 1h`, `check`, `repair status`, `status`, `trace <request id>` work against
  the dev environment like against Turso.

## Pins

A pin is a value kept in the repository that a test recomputes from the code that uses it (ARCH27 RF12).
Its test, named `rf12_pin_*`, computes the value, compares it with the committed one and fails with the
computed one when they differ. Never write a pin by hand or with a replica in another language (several
were wrong that way): regenerate them, in `iso/`, with

    UPDATE_PINS=1 cargo test --workspace --features azctl/dev,azinit/dev -- rf12_pin_

and commit the diff after reading it: a pin that moved is a contract that moved. A pin that guards a rule is
written only where the rule allows it; otherwise its test fails and says what to do first.

| pin | kept in | its test | rule |
|---|---|---|---|
| control.sql's hash | `SCHEMA_SHA256`, `SCHEMA_SHA256_AT` (epoch, version) in `crates/azctl/src/ctl/schema.rs` | `rf12_pin_control_sql_schema_hash` | a changed control.sql is pinned only at a higher `schema::VERSION`, after its `schema/migrations/NNN.sql` and its `STEPS` line, or at a later `schema::EPOCH`: a squash (control.sql the one schema at version 1 again, the migrations deleted) is one commit and one regeneration |
| the Raft entries' bytes | `crates/azlin-proto/src/tests/raft_golden.txt` | `rf12_pin_raft_golden` (azlin-proto) | one line per `RaftRequest` example (name, protocol, bytes); a variant without a line fails with the line it needs and `UPDATE_PINS=1` appends it; a pinned line is never rewritten: a changed shape is a new variant with a higher protocol. Nested enums (`QuotaCheck`, `ExemptReason`, `LiveSubject`, `LiveState`) need an example for every variant |
| what each Raft entry's apply does (C06) | `crates/azinit/src/s3d/meta/raft_apply_golden.txt` | `rf12_pin_c06_every_raft_entry_variant_applies_as_its_pinned_digest` (azinit) | BLAKE3 of the answer and of every meta.db table but the derived counter `bucket_retained` (kept by the apply from `objects`, rebuilt at every open: not state of the log) after one example of every variant applied to the same start; a missing line is printed and `UPDATE_PINS=1` appends it, a changed one is never rewritten (a changed apply is a new variant with a higher protocol). The branches that start does not reach (a restore that undoes a key, a page after its cursor, a session that replaces a key, a put over a share's version, a piece relocated to no locator) are `b5_ts2_the_branches_the_starting_state_does_not_reach_apply_as_the_spec_says`: the answer and the rows by hand, no digest; it also pins ARCH28 Q7 (a restore gives back the key's latest version at `as_of`) |
| the Raft responses' bytes | `crates/azlin-proto/src/tests/raft_response_golden.txt` | `rf12_pin_raft_response_golden` (azlin-proto) | the same for `RaftResponse`, which meta.db stores with a request id and reads back |
| the node token's tables | `NODE_READS`, `NODE_WRITES` in `crates/azlin-token/src/upkeep.rs` | `rf12_pin_node_token_tables` (azlin-token) | exactly the control.sql tables the node's SQL reads and writes: the string literals of azinit's shipped modules and of the azlin-proto items the node calls (`azlin_proto::pins::source` reads them). A dev-only statement the token need not cover is named, with why, in the test's `NOT_THE_TOKENS` |
| the Workers' cargo-deny policy | `azworker/token/deny.toml`, `azworker/watcher/deny.toml` | `rf12_pin_workers_deny_toml` (azctl) | copies of `iso/deny.toml`, the one policy and the one list of ignored advisories (run_all.sh also gives its ids to cargo audit) |
| azctl's error kinds in the doc | the "Error kinds" table of `docs/AZCTL-JSON.md` | `rf12_pin_error_kinds` (azctl) | the doc lists exactly `out::KINDS`, in order; the test prints the rows to add or remove (the other columns are words for people, so nothing writes them) |

`docs/COMMANDS.md` is generated too, from a built azctl's `--help`: `python3 scripts/gen_commands_md.py
target/debug/azctl` after `cargo build -p azctl -p azinit --features azctl/dev,azinit/dev`; CI's stack job runs
it with `--check`. CI never writes a pin: `UPDATE_PINS` where `CI` or `AZ_CI` is set fails every pin test.

Lists that a type or a macro can make are made, not pinned:
- azctl's error kinds are the rows of one `error_kinds!` table in `crates/azctl/src/ctl/out.rs` (the
  constants and `KINDS`). AzCtl names them only through `azctl::api::kinds`
  (`rf12_azctl_names_error_kinds_only_through_azctl_api`), and the e2e fake answers only those
  (`rf12_the_fake_azctl_answers_only_azctl_s_error_kinds`).
- The node's state files (`StateFile`, its `ALL`, names and carry kinds) are the rows of one `registry!`
  table in `crates/azinit/src/s3d/state.rs` (`rf12_the_state_registry_is_one_table_and_each_row_states_its_carry`).
- Every other enum's `ALL` must name every variant of its enum (`rf12_every_all_list_names_every_variant_of_its_enum`
  reads them from the code); one that leaves a variant out on purpose says why in that test's `ALL_SUBSETS`.

## Source gates

A gate that reads the code (RF3's raw writes, RF4's log calls, RF5's control-database writes, RF7's
environment names and platform probes, RF8's raw units, RF10's plain secrets, RF12's `ALL` lists and
state file names) reads it one way: `azlin_proto::pins::gate` (the feature `pins`, dev-dependencies only).

- `Root { dir, min_files }`: a crate's `src` or a directory of crates, and the least number of compiled files
  it holds. `gate::files` follows each crate's module trees from its targets: a test-only file is no compiled
  file, and a `.rs` file no build compiles, a file it cannot read or a root with too few files fails the gate.
- `gate::code`: the source with its `#[cfg(test)]` items and comments blanked by the lexer, wherever they
  stand, every line kept, so a finding's line is the file's.
- `Needle`: what a gate looks for, as data, with its own cases: lines it must find and lines it must not.
  `gate::self_test` runs every case (found in code, not in a test module, not in a comment) and fails on a
  needle without them.
- `Allow`: where a needle may stand and why: a file, a file and a needle, or an exact count. A hit no
  allowance takes, a count that moved and an allowance nothing uses fail.
- `Gate { name, roots, needles, allows }.run()` does all of it.

### The gate kit: exceptions at the site, debts generated, the ratchet is git (ARCH29 C3a)

`azlin_proto::pins::gate::kit` is the second way to judge, beside `Allow` (which stays until a gate's table is
converted). A hand-counted `Allow::exactly` is what lanes fitted to each other's uncommitted hunks, so the kit
keeps no count a lane types:

- **An exception is a comment at the hit**: `// gate:<needle> allow: <one sentence> [<register-id>]` on the
  hit's line or alone on the line above (`<needle>` is the needle's name; the id is a register row, grammar
  `^[A-Z][A-Z0-9]*(-[A-Za-z0-9]+)+$`, optional). A plain `//` comment only: a doc comment, a block comment, a
  string and `gate::path` in prose are none. A `gate:` comment that is no annotation (no reason, no needle, a
  bad id) and one that takes no hit (the violation is gone, or the comment moved) fail the gate. `kit::read`
  gives every hit with its annotation (`Hit` itself is unchanged).
- **A debt is a generated baseline**: `Debt::Baseline("iso/gates/<gate>.baseline.tsv")`, rows
  `file<TAB>needle<TAB>count` of the hits that no annotation and no allowance took. The gate holds while no
  count is above its row; a count below it passes and prints "lower the baseline". A file or needle with no
  row is a rise. Annotating or fixing a site is how a debt burns down; nobody edits the file.
- **Writing a baseline** (`kit::Mode`): `GATE_BASELINE=write` lowers the rows that fell and refuses a rise or a
  new file; `GATE_BASELINE=init` creates a baseline that does not exist (the commit says how many hits and why).
  Both refuse unless every file the gate read, and the baseline, equal the last commit, where CI runs
  (`CI`/`AZ_CI`) and outside a git work tree: a baseline records committed code, never a neighbour's half-edit.
  The coordinator's refresh after a run is `GATE_BASELINE=write cargo test ...` on a clean tree, one commit.
- **A row above the code** (a site was fixed and its baseline not lowered) is a note on stderr that a passing
  test never shows, and its headroom would take the next site of the same file and needle unseen.
  `GATE_SLACK=fail` (set by `ci-local.sh --tests` and by the coordinator's RUN) makes each such row a finding
  that names the command that lowers it (`GATE_BASELINE=write cargo test -p <crate> --lib <the gate's test>` on
  a clean tree, then commit the baseline); without it, locally, it stays a note, so a lane is not stopped by a
  neighbour's fix. Any other word is an error. `Slack`, `judge_with`.
- **The ratchet is git**: `python3 scripts/gates_ratchet.py <last-green-tag>` (from `iso/`) compares every
  tracked `*.baseline.tsv` with its copy at the tag and fails on
  - a row that rose (`ROSE`) or a row that is new in a baseline that existed (`NEW ROW`);
  - a baseline file that is new since the tag (`NEW FILE`) unless `--allow-new <path>` names it. This is the
    default (`--deny-new` is accepted and ignored): a baseline renamed with raised rows, and one deleted in a
    commit and written again by `GATE_BASELINE=init` in the next (a `ROSE` against the tag), both begin as a
    "new file" at the code's counts, the one place a raised count can hide. A table moved from `Allow::exactly`
    is the legitimate case: the commit that makes the file says why the debt exists and that its counts are the
    old table's, and the coordinator passes `--allow-new <path>` after reading that; once the next tag holds the
    file the word is stale and fails (`STALE`), so none stays;
  - a baseline that a gate still names, as the path literal beside its `Debt::Baseline(..)`, and that is gone
    (`GONE`, or `MISSING` when the tag had none either): `init` would write it again at today's counts, and the
    Rust gate fails on it too, which the script says without cargo.

  `--worktree` reads the files on disk, which is what `ci-local.sh --tests` does so that a hand-raised row is
  seen before its commit. **The tag is the coordinator's, not a lane's**: after the first green baseline run of
  the suites (and after each later green run) the coordinator tags that commit `gates-green-<date>` (for
  example `git tag gates-green-2026-11-12 <commit>`; a second tag the same day is `gates-green-2026-11-12.2`)
  and hands the tag to the script: `ci-local.sh --tests` takes the newest `gates-green-*` tag itself and runs
  `gates_ratchet.py` and its own tests (`python3 -m unittest scripts/test_gates_ratchet.py`; `--allow-new-baseline
  <path>` passes the word on), and the coordinator's RUN step calls `python3 scripts/gates_ratchet.py <tag>`
  on HEAD. No tag exists yet: until it does `ci-local.sh --tests` lists the tag as "not run" (never "ok") and
  compares the work tree with HEAD, which catches an uncommitted raise and a baseline written again.
  There is no global sum, so two lanes never edit the same number.
- **A gate never reads an uncommitted register or table**: `kit::committed::read(path)` is the file as the
  last commit holds it (`git show HEAD:<path>`), with a documented fallback to the disk for a tree that is not
  a git work tree, a repository with no commit and a file that is new in this commit (`Source` says which).
  "Not a work tree" is what git says (`LC_ALL=C`: exit 128 and `fatal: not a git repository (or any ...`) or no
  `git` program; every other failure of the question is `Lookup::Failed`, never a fallback to the disk: a
  repository the test user does not own ("detected dubious ownership": a checkout mounted into a container
  with another uid), a `.git` file that names nothing, a directory that cannot be entered.
  The kit's baseline reads go through it.
- `kit::Gate { name, roots, needles, allows, debt }.run()` is `gate::Gate` with all of it.

### Fact tests: the reality ledger (ARCH29 C2a)

`facts/REALITY.tsv` is the ledger of claims about systems outside the code (a kernel, a filesystem, a library, a
provider) that a decision relies on: one row per claim with where the code relies on it, the one command or test
that asks the real thing, its cost and its status. A fake of an outside system is never the pin of a row (the
reviewers stated six kernel facts "from memory", and a fake written from the same memory cannot contradict them).
The rows a plain `cargo test` can ask with the standard library alone are fact tests in
`azlin-proto/src/tests/facts_tests.rs`: they ask the real `/sys` and `/proc`, fail where the system says no, and are
asked only on the OS that has it (the rest are listed as not asked there, never counted as passing). The ledger and the
tests cannot drift apart: `every_fact_names_its_row_and_the_row_names_it` reads the committed ledger and checks that each
fact is a row and that the row's `pinned_by` names `every_fact_of_this_os_holds`. The Linux facts run in the colima VM
(`tools/state/tr29/linuxtests.sh`); the rows that need a namespace, root, an account or hardware stay the ledger's `verify` command.

## The gate before a commit

The gate before a commit is `scripts/ci-local.sh`: rustfmt on the changed files,
clippy `-D warnings --all-targets` per changed crate , the Linux build of the node
(`cargo zigbuild`), the Workers' wasm check, and the fuzz crate. `--lints` adds the compiler's sweep
(`scripts/lints.py`, ARCH30-2): one clippy per crate that holds data paths (iso: azlin-proto, azlin-token, azinit,
azctl; the six azul crates - azul-storage, azcloud-kit, AzDrive, azul-bridge, AzMail, azul-mail-core - are not in the
run: the baseline has no row for them, so a run failed each at its first site, and they join with the lane that has
swept them, ARCH30-3C) with a SEPARATE config that only `CLIPPY_CONF_DIR` reads (`iso/lints/clippy.toml`, the one
strict file of the repository: no `-D warnings` run sees it) and `-A clippy::all`, so the old findings of other lints do not matter. It counts `Path::exists` / `is_file` /
`is_dir` / `is_symlink` (a failed stat reads as false), the raw `fs::rename` / `copy` / `write` / `File::create` and
`.create(true)` opens that `durable_gate` needles for (for the azul crates only), `UnixSecs::on` (a time re-stamped with another clock), `todo!` and
`unimplemented!` per crate against `iso/lints/baseline.tsv`, a table of counts that only falls: a count above its row, a
stale `#[expect(clippy::disallowed_methods, reason = "<register id>")]` and a baseline raised above the committed one fail
(the counts are one platform's: another platform's run is "not run"). The committed one is the newest `gates-green-<date>`
tag that holds the file, else HEAD, and the run says which and why (against HEAD a row an earlier commit raised is not
seen: the tag is the owner's step after a green run of the suites); `--allow-new CRATE` is for a crate that has no row
there and is refused for one that has rows; a row above the code is a finding under `--lints` too (`GATE_SLACK=fail`: a
fixed site cannot pay for a new one while its row stays); and `ci-local.sh --tests` runs `lints.py --ratchet`, the
comparison with the committed file alone, with no cargo. `--lints --self-test` plants every entry in a scratch
crate: a call must fail with the lint named, the same call under `#[expect]` must pass, an `#[expect]` with nothing under it
must fail with `unfulfilled_lint_expectations`, and an entry with no case fails the self-test. `UnixSecs::on` is also in
`iso/clippy.toml`, the clippy every lane runs, with an `#[expect(.., reason = "X-ARCH30-1")]` at each of its uses: a new
one is a build error. So is the stat family (ARCH30-3, X-ARCH30-3A-16): `Path::exists` / `is_file` / `is_dir` /
`is_symlink` are in `iso/clippy.toml` too, and every `cargo clippy -D warnings` - a lane's, ci-local's, CI's - fails on a new
one, on the host and on Linux (`cargo-zigbuild clippy --target x86_64-unknown-linux-gnu -p azinit --features dev --
-D warnings` builds azinit's `init/`, which a Mac run does not compile, and CI's Linux clippy builds it too). Every
production call was judged by one question, what does the code do when the stat FAILS?: a decision that acts on "no" takes a
typed look (`azinit::util::present`, azctl's `ctl::look`: found, not there, could not look), and a site that stands - a
display line, a PATH search, a refusal that follows, the safe side - carries `#[expect(clippy::disallowed_methods, reason =
"<register id> <class>: why 'no' is harmless here")]`; an `#[expect]` that nothing fulfils is an error under `-D warnings`
too, so converting a site takes its expect away in the same commit. `iso/lints/baseline.tsv` counts what the lint run finds
beside those expects: nothing, no row is left, and a row appears only for a crate that enters the table. What no lint
names - `unwrap_or(false)` or `is_ok_and` on a stat that can fail - is judged by hand: the reason is a comment at the
site. The code of the tests is excused ONCE per test target, and this is the one place the allowance
lives: `#![cfg_attr(test, allow(clippy::disallowed_methods, reason = ".."))]` at the root of each crate's unit tests
(`lib.rs`) and of each `tests/*.rs` that stats a path - a test asks the file system it just built, and a failed stat fails
its assertion. It does not reach production code (the lib built without `cfg(test)` still reports it), which `lints.py
--self-test` plants (`selftest_test_allow`); it excuses the whole lint in test code, so `UnixSecs::on` and the reqwest
entries too (clippy cannot allow one path). The tests' kit that azlin-proto compiles into its lib under the `pins` feature
(the other crates' dev-dependencies turn it on, so a real `cargo clippy` of their tests lints it as lib code) carries the same
allowance at its declaration in `lib.rs`: it is test code, and the lint run builds a crate without its dev-dependencies'
features, so it does not see it. `todo_gate`, `lint_gate` and `durable_gate` stay until a later step deletes them with a
recorded baseline. Its last lines say what ran and what did not (a missing tool is
"not run", never "ok"): paste them into the commit message. Two more gates keep the tree
honest. Every `#[ignore]` is a row of `scripts/ignored-tests.tsv` with what runs it and why
(`g10_every_ignored_test_has_a_row`); a commit that moves a golden, a pin or a fixture carries a
`Pin-Change: <why nothing else moved>` trailer (`g7_no_commit_moved_a_pin_without_a_reason`). For a commit that was pushed
without it, a later one gives the reason, one line for each commit: `Pin-Change-Of: <its whole hash> <why nothing else moved>`.

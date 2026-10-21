# Testing

Every test is reachable as `azctl test ...`. The suites print one line per check and a summary table; the
exit code is 0 only when every check passed. Results of e2e, chaos, differential and cli runs are also
recorded in `rollout_log` (`azctl trial report` counts them).

| Command | What it proves | Needs |
|---|---|---|
| `cargo test --workspace --features azctl/dev,azinit/dev` | unit tests: needles, EC (with the independent Reed-Solomon witness), meta.db, SigV4, credentials, paging rules, vouchers | nothing |
| `azctl test e2e --processes` | AzDrive profile (14), metadata-repo profile incl. the 1,000-attempt CAS race (4), multipart (4), the token server (10: signup, refresh + reuse detection, checkout, blind tokens, vouchers, lockdown, restore, canary routing), `aws s3api` (2), `rclone` (1). `--only aws --only rclone` picks suites; `--no-up` uses a running environment; `--keep` leaves it up | sqld; `aws` and `rclone` in PATH for their suites |
| `azctl test cli` | every operator command against the dev environment: exit code and a line of output each; then the machine mode (`--json`, docs/AZCTL-JSON.md): every read document parses with contract 1, the plans change nothing, a content report from notice to decision, a chargeback and a SEPA return from the webhook to the operator's action, an authority request from receipt to response, an admin token rotated through its node, a token-master rotation, the error kinds; the local environment for testing apps (`dev status --quick`, `dev up` / `dev down` plans and their confirmation, `dev keys`, a test drive created, used through its S3 key, revealed and deleted, `dev use-local` / `use-default` on a throwaway `AZLIN_CONFIG`) | sqld |
| `azctl test chaos --processes --quick` | the quick scenarios of §16.4 under load, each ending with invariants I1-I9 (no lost write, no wrong bytes, linearizable CAS, node agreement, heals, availability, error codes, paging, bounded resources) | sqld |
| `azctl test chaos --processes --scenario <name>` | one scenario; `--list` prints the catalogue with its one-line intent; `--fault-proxy` scenarios need the proxy (`partition-leader`, `latency`, `packet-loss`, `bandwidth`) | sqld |
| `azctl test chaos --processes --random --minutes 60 --seed S` | the nemesis: random faults for an hour; `--replay S` reruns a schedule | sqld |
| `azctl test chaos --vms` / `test e2e --vms` | the same suites with one QEMU VM per node (`dev up --vms`); `--no-dns` blocks the block's name to exercise failover layers 3-4 | `azctl build --kernels --images`, QEMU, ideally KVM |
| `azctl test sim --seeds N [--layout 4+2]` | the deterministic simulation on turmoil: the real state machine and Reed-Solomon code under seeded cuts, holds, bounces, corruption and loss | nothing |
| `azctl test sim --store --stage 0\|1\|3 --seeds N` | the store's simulation: placement, receipts, repair and map changes under seeded faults at stage 0 (one server, 12 disks), three datacenters, or three of three; invariants after every event ([STORAGE-TESTS.md](STORAGE-TESTS.md) section 2) | nothing |
| `azctl test chaos --store [--quick]` | the store's scenarios against a stage-0 process stack it starts itself (one node, 12 directory disks, the WebDAV stand-in as the off-site target): disks dying, bad sectors, bit rot, power cuts, the metadata SSD lost, the off-site target down, burn-in and admission, map trust; each ends with the invariants and "no silent failure" (STORAGE-TESTS.md section 3) | sqld |
| `azctl test soak --minutes N --seed S` | hours of random faults under a checker that verifies every acknowledged object; a JSON report with the verdict (STORAGE-TESTS.md section 5) | sqld, or a running stack |
| `local/drills/*.sh` | the VM drills: real kernels and block devices (sector errors, slow and pulled disks), links between datacenters, the growth from stage 0 to 3 x 3, a datacenter lost (STORAGE-TESTS.md section 4) | `azctl build --kernels --images`, QEMU; the bigger stages a 16 GB Linux PC with KVM |
| `azctl canary [--loop]` | production: a bucket written and read back around the clock; `canary-failed` and `canary-stalled` alert on it (STORAGE-TESTS.md section 6) | an always-on host with the operator's credentials |
| `cargo +nightly fuzz run <target>` in `fuzz/` | SigV4, S3 XML, needles, Hrana, node.toml, credentials, SHA256SUMS, dates, vouchers | nightly Rust, cargo-fuzz |
| `azctl test kernel [--target cloud-x86]` | boots the built kernel in QEMU: image size, config as specified, DHCP, data disk, s3d, a clean power-off; `--keep` leaves the console log under `dev/state/kernel-test/` | `azctl build --kernels --images`, QEMU |
| `azctl test providers` | the provider API commands (Hetzner, Cloudflare) against `fixtures/` (never the live APIs) | sqld |
| `azctl test differential --ops 10000` | the same random operations against our cluster, `s3s-fs` and MinIO with a list of known differences | `azctl build fetch --only s3s-fs,minio` |
| `azctl test s3tests` | the Ceph s3-tests subset of `tests/s3tests-subset.txt` (pytest) | Python, `AZLIN_TEST_HOOKS` builds |
| `azctl test overflow` | the remote-s3 overflow block against `s3s-fs`, `bucket move` both ways, remote reconciliation | `s3s-fs` |
| `azctl test warp --duration 5m` | MinIO's warp benchmark | `azctl build fetch --only warp` |
| `azctl test gui [--only azcloud]` | the azul apps' own suites against the cluster: the token API as the apps use it, azcloud (files, folder and `.azlin` sync, S3 over iroh), AzMail's Azlin account | `../azul` built (its apps and `examples/azcloud-api`) |
| `azctl test client [--iroh]` | the AzDrive client crate (`crates/azlin-client`): signup, put/get/list/delete, CAS, a 23 MiB multipart + parallel-range object, failover to a direct node URL, the iroh round trip (`--iroh`, builds with the feature) against the running environment (`dev up --processes` or `--vms`) | a running environment |
| `azctl test release v2` | signature and bytes of a published release against the local build, then the suites | a published release |

## The chaos scenarios

`azctl test chaos --list` is the source of truth. The quick set (`--quick`) runs in about 15 minutes:
kill-node, kill-leader, pause-leader, corrupt-needle, delete-meta-db, turso-down, turso-stale, disk-enospc,
disk-removed, node-refuses-writes, clock-skew, two-down, double-fault, mass-delete, tampered-creds, revoked-key, token-down,
lb-drain, rolling-upgrade, bad-release, crashloop, restart-all, sqld-restart, cold-start, quota-exceeded,
disk-hot-add, disk-evacuate, burnin-gate.

The long ones (run one at a time, `--scenario`): restart-loop, delete-meta-and-log, partition-leader,
latency, packet-loss, bandwidth, disk-slow, delete-cooloff, compaction, no-dns (VM mode), upgrade-panic,
upgrade-hang, mixed-versions, node-replace, secret-rotation, master-rotation, bucket-move-under-load,
list-under-churn, big-object-kill, multipart-leader-kill, lockdown-under-load, site-drain, dns-outage
(process mode: one node reaches Turso by a name only a fake DNS server on the loopback knows; its
primary resolver is a black hole, so the fallback answers; then every resolver goes silent and sqld
restarts, so the next connection takes the last good answer; then the node restarts and finds Turso
through `dns-cache.json`; PLAN §4.8 "DNS").
`master-rotation` needs an environment `dev up` by this azctl (the nodes' 30 s `[dev]
generation_overlap_secs`); it waits out the overlap and checks that the old generation is refused.

Every scenario: starts the load generator (random PUT/GET/HEAD/LIST/DELETE/CAS on `chaos/<name>/`, paced
to 12 MiB/s and 256 MiB total), applies the fault, undoes it, then `finish` checks I1-I9. The `Expect`
block of a scenario says how many nodes were down, whether every operation had to succeed after retries,
whether a page was expected and which error codes are acceptable. A failing invariant prints the ledger
summary and the error histogram.

## Reading a failure

- `dev/state/nodes/<n>/s3d.log` is each node's log; `azctl dev logs --node n2 --lines 200`.
- `GET http://127.0.0.1:910N/admin/status` (admin token from `dev/state/dev.json`) shows role, applied
  index, disks, missing pieces, repair; `/admin/logs` the 4 MiB ring; `/admin/events` the pending events.
- Chaos faults are injected with `POST /admin/fault` (`{"disk": "azlin-data0", "fault": {"enospc": true}}`,
  `{"clock_offset": 600}`, `{"control_age_secs": 90000}`, `{"blackhole_peers": true}`, `{"clear": true}`).
- `azctl --env dev logs --since 1h`, `status`, `repair b1`, `trace <request id>` work against the dev
  environment like against Turso.

## CI

The workflows under `.github/workflows/` are manual (`workflow_dispatch`): `iso.yml` (unit, e2e, quick
chaos, both Workers, image binaries, kernel boot, macOS and Windows host builds, audit),
`iso-nightly.yml` (an hour of random faults, 10,000 simulation seeds, fuzzing, the established-tool
checks), `iso-weekly.yml` (a 12 h soak, warp, pinned inputs), `iso-kernel-check.yml` (kernel bump + CVE
check), `iso-release.yml` (the release build, see RELEASES.md). Run one with
`gh workflow run iso.yml` or from the Actions tab.

# The sync chaos harness

Scenarios that prove a folder sync is safe: one TOML file per scenario under `scenarios/`, run
against a pluggable client. The rules they prove (ids like `D3`, `S2`) are in
`planning/architecture.md` §6.10, whose tables the tests read from `planning/tables.md`; the publicly reported
bugs of other services that they stand for (`sources`) are in `catalogue.toml`.

```sh
sync-chaos/run.sh --list                 # every scenario: class, mode, rules, title
sync-chaos/run.sh --host                 # what runs on this machine, against the reference engine
sync-chaos/run.sh --selftest             # each scenario on the reference AND on the mutants it names
sync-chaos/run.sh --coverage             # every catalogue id named by some scenario's sources
sync-chaos/run.sh --host --adapter azcloud   # against `azcloud sync` (a running stack)
sync-chaos/run.sh --vm linux             # in a Debian guest, on ext4, xfs and btrfs (Linux, KVM)
sync-chaos/run.sh --dc --scenario ID     # the server scenarios against a running stack
sync-chaos/vm/power-cut.sh               # the power-cut drill on the reference engine (Linux, KVM)
sync-chaos/vm/power_cut_engine.py        # the same on the engine AzDrive runs, 20,000 files, cut after cut
python3 sync-chaos/test_synchaos.py      # the harness's own tests
```

`--full` adds the slow scenarios (a 6 GiB file, 20,000 files); `--json FILE` writes the results
with the time of every run; `SYNCCHAOS_WORK` sets the sandbox folder (default
`target/sync-chaos`, deleted after each scenario unless `--keep`).

## The clients

| adapter | what it drives | runs |
|---|---|---|
| `reference` | `synchaos/refsync.py`: the smallest sync that keeps every rule; a test oracle, not a product | everything that needs no stack |
| `mutant:<name>` | the reference with one protection off (`refsync.MUTANTS`; `a+b` switches two off) | `--selftest` |
| `azcloud` | `azcloud sync`, the sync AzDrive ships today (azcloud-kit), on a plain drive of the local stack (`AZCLOUD_BIN`, the `state/env` of the stack) | scenarios without harness faults or tampering, and the server scenarios |
| `engine` | `azsync`, the v1 engine (azcloud-kit's sync with its journal, loop detector, operations log, problem list, retries, quarantine marks and base database) against this harness's own drive folder (`AZSYNC_BIN`; azul: `cargo build -p azcloud-kit --features state-db --bin azsync`) | everything the reference runs: it answers the folder's faults and tampering itself |

The selftest is what makes a scenario trustworthy: it must pass on the reference and fail on each
mutant in its `catches`. A scenario that passes with its protection off tests nothing.

## A scenario

```toml
id = "sec-write-through-local-link"        # = the file name
class = "security"                         # merge | delete | portability | security | resilience | server
title = "..."
rules = ["S2", "S1"]                       # the plan's rules it proves
sources = ["SYNCCOM-026"]                  # catalogue ids
platforms = ["macos", "linux"]
mode = "host"                              # host | vm | dc
status = "runnable"                        # runnable | pending (then pending = "why")
linux_round = "..."                        # vm and dc: the exact command
needs = ["tamper"]                         # tamper faults pause crash clock links-policy reserve stack
catches = ["follow-symlinks"]              # mutants it must fail on
adapters = ["reference", "azcloud", "engine"]
slow = false
devices = [{ name = "a" }, { name = "b", fs = "apfs:16m", links = "in-root", reserve = 0,
            clock = 0, settle_ms = 0, pair = true }]
steps = [ { do = "write", device = "a", path = "x.txt", text = "x" }, { do = "sync", device = "a" } ]
expect = [ { check = "outside_untouched" } ]
```

A device's `fs` makes its root a volume of its own: `apfs`, `apfs-cs`, `fat32`, `exfat` (hdiutil on
macOS), `ext4`, `ext4cf` (case folding), `xfs`, `btrfs`, `fat32`, `exfat` (loop devices with sudo on
Linux), with a size (`fat32:40m`). Strings may use `{outside}`, `{run}`, `{secret}`,
`{root:<device>}`, `{state:<device>}`, `{harness}` and `{prefix}` (the azcloud prefix).

Every run gets a sandbox with a fake home outside every root (`outside/.ssh/authorized_keys`,
`outside/Library/LaunchAgents/`, a secret file): `outside_untouched` compares it byte for byte,
`remote_never_has` searches every blob for the secret. Unsafe mutants touch files through a jail
that refuses any path outside the sandbox.

**Steps.** Files: `write` (text, hex, size+seed, fill+size; mtime; exec), `overwrite_in_place`,
`append`, `mkdir`, `rm` (path or glob), `rmtree`, `rename`, `symlink`, `hardlink`, `mkfifo`,
`mksock`, `mknod`, `chmod`, `chflags`, `xattr`, `alias_file`, `utime`, `sparse`, `many`,
`office_save`, `editor_save`, `grow` / `wait_growers`, `move_root`, `remove_root`, `replace_root`.
Passes: `sync` (confirm, expect_exit, timeout, crash_at, pause_at), `sync_bg` / `cont` / `wait`
(SIGSTOP at a named step and SIGCONT: a sleep), `kill`, `kill_loop`, `soak`. Faults: `fault`
(error_rate+seed, rate_limit_every+retry_after, partition (true or device names), cut_after_ops,
quota_bytes, fail_keys, refuse_ops, auth_failed, latency_ms, clear), `clock`, `detach` / `attach`,
`mount_inside` / `unmount_inside`, `bind_inside`, `racer` / `racer_stop`. Others: `tamper` (put with
any field a hostile writer sets, delete, delete_all, rollback, restore, corrupt_index,
corrupt_blob, truncate_blob, raw_key, raw_entry, features), `pair`, `unpair`, `wipe_state`,
`corrupt_state`, `repeat`, `sleep`, `run`, `check` (any check, between steps).

**Checks.** `file`, `link`, `files_count`, `conflict_copies`, `trash_has`, `trash_empty`,
`no_temp_files`, `quarantined`, `converged`, `kept_live`, `kept`, `kept_soak`, `outside_untouched`,
`remote_never_has`, `remote_file`, `remote_count`, `remote_consistent`, `remote_puts`, `problem`
(code or code_any, key, absent, when = "last"), `max_ops`, `retry_after_respected`,
`free_at_least`, `last_pass_quiet`, `state_private`, `mtime`, `run_ok`.

## AzDrive's E2E scenarios

The same scenarios also run inside AzDrive itself, through azul's E2E runner: AzDrive registers
`drive_*` commands (azul `apps/drive/e2e/COMMANDS.md`) that make remotes and devices,
pair folders through AzDrive's own pairing, run passes through its own sync jobs, crash or pause
a pass at the engine's named points, inject the faults above, tamper with a remote and run the
checks above by the same names and fields. One JSON file per scenario or catalogue entry lives
in azul `apps/drive/e2e/sync/`, named after it:

```sh
# in the azul checkout, after building libazul with the debug server and AzDrive
apps/drive/scripts/e2e_sync.sh                     # every scenario
apps/drive/scripts/e2e_sync.sh apps/drive/e2e/sync/res-crash-after-commit.json
```

A step `{ do = "write", device = "a", path = "x", text = "y" }` is `{ "op": "drive_write",
"device": "a", "path": "x", "text": "y" }`; a check `{ check = "converged" }` is
`{ "op": "drive_check", "check": "converged" }`. What only a process can do (`kill -9`, a real
power cut, volumes, a shell) stays here.

## Where each mode runs

- **host**: this Mac (APFS, plus FAT32, exFAT and case-sensitive APFS volumes from hdiutil) and any
  Linux machine. Nothing here needs root.
- **vm**: `vm/run-vm.sh linux` boots a Debian 12 cloud image under KVM with three test disks and
  runs every host and vm scenario on ext4, xfs and btrfs as an unprivileged user with sudo (loop
  volumes, bind mounts, a device file). The Windows guest is described by `vm/run-vm.sh windows`:
  an evaluation image needs a person to accept its licence, so it is not automated.
- **dc**: `dc/server.sh up stage0|block`, then `run.sh --dc`: the process-mode stack, the v1 store's
  chaos scenarios, the off-site stand-in (the mock host's WebDAV stand-in, its `drop_puts` and `/_damage` faults)
  and HARDEN25's replacement drill, with `azcloud` as the client. Multi-datacenter partitions use
  the stack's `drills/net.sh` and wait for stage 1'.

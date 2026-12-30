# Disks and health

## What it is

AzCtl shows the health of every disk and of the whole cluster. One check reads data where it lies, tests redundancy, and ends in a green, amber or red verdict with a fix for each finding. A failed disk rebuilds on its own. Alerts reach you in a chat channel.

## How it works

Every file is stored as six parts on six different disks. Any four rebuild it. A dead disk heals into the free space of the other disks, so nothing waits for a new disk. Until the heal finishes, the group is one piece closer to loss, and the alarm "Data has no spare left" goes out when a group has had no spare piece for over an hour.

A new disk is tested for three to four days (burn-in: writes, reads and self-tests) before it takes data. Each disk has a state: new, burn-in, in, draining or out.

The check reads a sample of chunks on every server (all six parts against their hashes, parity recomputed), looks at every placement group's redundancy, the configuration, SMART data, the map versions and the off-site copy. No data leaves the servers.

## Set up

Alerts need a channel. Open Setup > Alerts, add a chat channel, and send a test alert:

```bash
azctl alerts test
```

The watcher sends the test through every channel on its next run. Run `azctl alerts rules` to list every alert class with its severity, when it opens and what to do.

## Use it

Daily round:

```bash
azctl status
azctl check
azctl alerts list
azctl report
```

`check` ends in a verdict, for example `cluster eu1, map epoch 14: GREEN - everything is OK`. `check --sample N` raises the number of placement groups each server samples. `check --deep` reads every chunk of the sampled groups.

<!-- scene: disks-check-and-replace -->

Read disk health, worst first:

```bash
azctl disks
azctl disk life
```

`disk life` shows burn-in progress, SMART, the verdict, drain progress and the next command for each disk. When a disk is safe to pull it says `safe to remove: <slot>, serial <serial>`.

Replace a disk. `disk replace` drains it (it keeps serving while its data moves away) and enrolls the new disk in the server's newest report. With `--dead` the disk goes out at once:

```bash
azctl disk replace <serial> --dry-run
azctl disk replace <serial>
```

Wait until `disk life` says the disk is safe to remove. Pull it, insert the new disk, then pick it up:

```bash
azctl disk rescan s1
```

The new disk burns in and joins by itself, without a new approval. A disk that was pulled by mistake and plugged back is the disk it was. Run `disk rescan` and the server takes it back while it is still `in` or `draining`.

Test a new disk by hand. The command overwrites the free space of the disk, so you type its serial to confirm:

```bash
azctl disk burnin s1 <disk> --confirm <serial>
azctl disk burnin-abort s1 <disk>
```

Follow and steer repairs:

```bash
azctl repair status
azctl repair now --disk <disk>
azctl repair pause --for 4h
azctl repair resume
```

`repair status` shows the backlog by priority, the bytes left, the rate and the time to go. Groups with the fewest parts left heal first.

Scrub a disk. The light round runs again, or a deep scrub compares every byte with its hashes:

```bash
azctl scrub start --disk <disk>
azctl scrub start --disk <disk> --deep
```

Find where a file lies:

```bash
azctl locate object <bucket> <key>
azctl locate disk <node> <disk>
```

Handle alerts. Each open alert shows what to do next to it. Mute a class during maintenance, so its pages open and show in AzCtl while nobody is told:

```bash
azctl alerts mute node-down --for 2h --node n7
azctl alerts unmute node-down --node n7
```

Runbooks in AzCtl cover the common cases as checklists: the daily round, an alert, a disk that dies, filling free bays, repair and scrub, losing a server and growing.

## Reference

- `status [<block>]`, `check [--sample N] [--pg <pg>] [--deep]`, `disks`, `disk life [<node>]`, `disk status <node>`.
- `disk replace <serial> [--dead]`, `disk evacuate <node> <disk>`, `disk rebalance <node>`, `disk rescan <node>`, `disk burnin <node> <disk> --confirm <serial>`, `disk burnin-abort`, `disk compact <disk> [--abort]`.
- `repair status`, `repair now [--disk <d>|--pg <p>]`, `repair pause [--for <time>]`, `repair resume`.
- `scrub start --disk <d> [--deep]`.
- `alerts list [--days N]`, `alerts test [--direct]`, `alerts mute <class> [--for <time>] [--node <n>] [--block <b>]`, `alerts unmute <class>`, `alerts rules`, `alerts silence`.
- `selftest`: a test object put, read, listed and deleted, with the time of each step.
- `logs [--node <n>] [--level <l>] [--since <t>] [-f]`, `report [--discord]`.

## Limits

- Losing another disk before a heal finishes can lose data. Watch `repair status` after every failure and replace the disk soon.
- `disk compact` is refused unless every group is whole.
- A server whose disks are in a mode the system cannot use (for example a RAID mode) is refused at admission. Switch the controller to plain disks.

## Works with

- [Add servers](/storage/docs/add-servers) for map changes.
- [Backups](/storage/docs/backups) for the off-site copy that `check` also reads.
- [Updates](/storage/docs/updates) for rolling out a new image.

## More

Back to the [Storage Server documentation](/storage/docs).

# Runbooks

How to operate the storage layer as planning/architecture.md designs it: storage nodes that speak only `azlin/1`
over UDP, a metadata group per cluster, eight control databases, servers that join only after the operator's approval.

- **(after unit Sn)** marks a procedure whose commands come with build unit Sn of architecture.md section 11. Until
  then the procedure is the target, not today's command.
- Every command takes `--env trial|live` and `--dry-run` on anything that changes something. `live` asks before it
  changes the fleet; `--yes` answers for scripts. The full argument list of every command is in COMMANDS.md, the JSON
  each one answers in AZCTL-JSON.md.
- **A command that COMMANDS.md does not have does not exist yet.** The parts about a server, a disk or a datacenter that
  fails name the commands of today, and say so where there is none. Other parts still name some of the planned ones;
  COMMANDS2.md, section 15, shows today's name beside each.
- AzCtl (`apps/azctl`) runs the same commands from its pages. Its Runbooks page holds these procedures as
  checklists.

## Daily

```sh
azctl status                  # the fleet: nodes, health, repair, capacity, releases
azctl check                   # is everything well: every server checks a sample of its chunks and its placement groups
azctl alerts list             # the watcher's open alerts with what to do, the mutes, the week's resolved ones
azctl report                  # the daily report: errors by kind, repairs, worsening disks, signups, reports, expiries, pending releases
azctl repair status           # the repair backlog by priority (groups at k first), bytes left, ETA
azctl disk life               # every disk: burn-in, SMART verdict, drain progress, "safe to remove", the next command
azctl offsite status --node <node>   # the off-site copy: lag, what it copied, the last error
azctl map show                # the published epoch, the storage classes, the disks by state, pending servers
azctl logs --since 24h [--level warn] [--node n1]
```

## Alerts (after unit S19)

- **Who decides**: the watcher runs on the metadata group's leader. It evaluates the alert rules every 5 minutes
  (`azctl watch rules` lists them) and writes pages and alerts to `tele`, signed by the node.
- **Who delivers**: the **health prober**, a small native program on a machine outside the cluster (`azctl watch
  run`). Every minute it pings every server over `azlin/1`, reads the open pages from `tele`, and sends a short
  notice to Discord and to a second channel: `Azlin warning: node 3 stopped answering. Open AzCtl.` Storage nodes
  make no outbound call for alerts.
- A notice names only the node, disk or datacenter and the problem. The rest is in AzCtl's Alerts page, read with
  your own credentials.
- **What pages** (D29: only loss of redundancy pages; everything else waits for the daily report):
  - `stripes-lost`;
  - `pg-at-risk`: a placement group at k shards for over an hour;
  - `disk-failed`;
  - `offsite-lag`;
  - `node-down`: a node the prober cannot ping;
  - `map-rejected`: a node refused a map epoch whose classes cannot survive their failure domain.
- **If the prober itself is gone**, nothing is sent. Run two probers on two machines at two providers: each pages
  when the other's rows in `tele` stop.

```sh
azctl watch channels add discord main               # the first channel; its webhook goes into the secrets repo
azctl watch channels add webhook second             # the second: a plain JSON webhook (ntfy, a Matrix hook, a mail relay)
azctl keys push prober --host <prober machine>      # onto the prober's machine, root-readable only
azctl watch test                                    # the prober sends a test notice on its next run
azctl watch mute node-down --for 2h --node 7        # maintenance: the page opens, nobody is told
azctl watch unmute node-down --node 7
azctl watch run --once --dry-run                    # the same from your laptop, nothing sent
```

## Secrets and keys

What lives where:

| Secret | Where | Rotates |
|---|---|---|
| map key | AzCtl's Keychain (Touch ID) | a ceremony (below) |
| release key | the owner's computer; a paired phone approves (D34, D40) | a ceremony |
| payments key, payment-provider secrets, issuer keys | the payments service's machine, root-readable files from the secrets repo | yearly issuer keys; the payments key by ceremony |
| operator WireGuard and signing keys | AzCtl's Keychain | when an operator leaves |
| database tokens | sealed to each node's key, inside the signed endpoints document | `azctl db rotate` |
| the off-site target's login | sealed to each node's key in its signed configuration | `azctl config set offsite.login` |
| the prober's channel webhooks | the prober's machine | when a channel changes |
| everything above, for backup | the encrypted secrets repo (`azctl keys`) | `azctl keys set <name>` |
| the cluster's root key | a file sealed with a passphrase, on a stick or in a safe | never: another root key is another cluster |

Never held by the operator: customers' keys, escrow keys (a company's own admins and key agent hold those), link
keys.

```sh
azctl config init                        # age identity in the keychain + printed backup; repo layout trial/ live/
azctl keys list | get <name> | set <name> | edit <file> | recipients add|remove <age-pubkey>   # also tells the servers: their export is encrypted to the repo's recipients
azctl keys status                        # keys per environment, what each node trusts, the endpoints document's epoch
```

Every secret once, after the change to P-384 with ML-KEM-1024: [CHANGE-SECRETS.md](CHANGE-SECRETS.md).

**Ceremonies** (after unit S12):
- **Map key**: `azctl map key rotate --root-file <file>`. The cluster's root key vouches for the new key, and AzCtl signs
  the current map of every cluster and every price list again with it. The old key signs for one more day. Nodes and apps
  know the root key by its name, so they take the new key without an update. The same command helps when the map key was
  stolen or lost.
  - When the key was stolen, the thief may have published a map or a price list. `--dry-run` shows everything that was not
    signed on your computer. If it is right, add the `--plan-hash` that the plan prints. If it is not, use
    `--leave-unread`: AzCtl signs the rest. Then correct the map and publish it within a day (`azctl map plan`,
    `azctl map apply`).
  - A run that was cut off is started again with the same command. It goes on with the key it has made. It says that it makes
    no new key: if that key was stolen too, run the command once more.
- **Payments key**: `azctl keys rotate payments`. The new public half goes into `ctl` signed with the map key; the
  metadata groups accept entitlements under both keys for a week, then only the new one.
- **Release key**: as RELEASES.md says.
- **Credential keys** of the metadata group rotate themselves every 30 days through Raft. Neither needs the
  operator. **WireGuard preshared keys** are planned to renew every hour through an ML-KEM-1024 exchange. That
  exchange is not built. Today the nodes have no `wg-kx` and no preshared keys.

## The issuer keys of a new year

The payments service signs period tokens (D37) with the blind-RSA keys of the clock's year. Before 1 January, make
next year's and install them (older years stay, for the tokens they signed):

```sh
azctl keys rotate issuer --year 2027     # adds 2027's to the secrets repo, keeps the rest
azctl keys push payments --host <payments machine>   # onto the payments service's machine
```

Without them the service keeps issuing with the newest earlier year's keys and logs "no issuer keys for <year>";
`azctl keys status` shows whether the year is complete.

## Signed configuration

Everything a node acts on is signed, so a write to Turso cannot change the cluster:
- map epochs: the map key;
- the endpoints document (database URLs and sealed tokens): the map key;
- `node_config` rows: AzCtl's operator key;
- entitlements: the payments key;
- releases: the release key.

A node refuses what is not signed and logs `refused: <what>` (`azctl logs --node <n>`). A refusal of a row you
did not write means someone wrote to Turso: `azctl keys status`, then check `ops`' `rollout_log` for who signed
what. Never sign a row you did not write.

## The control plane's certificate is refused

The nodes reach the control databases over HTTPS and trust them only under the roots the endpoints document names
(`roots`: the compiled-in set, Turso's, a CA file or a pinned hash). When Turso moves to another CA, every node
refuses it: a `tls_pin` event (sent once the node reaches a database again), `fail` for that database in its
status line, then `control-stale` and `node-down`. Nodes keep serving from their cache for 24 h.

1. Check the new chain (`openssl s_client -connect <db>.turso.io:443 -showcerts`) against what Turso announced.
2. **Fast**: `azctl db rotate <db> --roots <file.pem>` (after unit S4). AzCtl signs a new endpoints document and
   pushes it over the admin port on `wg0`, which works while the nodes cannot read Turso. Nodes pass it on to their
   peers. Each node tests the new roots and tokens against the database before it switches, so a wrong
   file leaves it on the old settings and says so in its status line.
3. **Lasting**: add the root to `iso/crates/azinit/roots/`, release, roll out.

## The first server (stage 0)

The stage-0 server (a rented Dell T640) boots the x86 image `generic-x86-v1` with the hardware profile
`t640-x86-v4-xfs12disk`. Open item O16 (notes/USER-TODO.md) lists what to confirm with the provider before
ordering. Steps 3-12 need units S4, S8 and S12.

1. **Accounts and secrets** (once; `--env trial` on every command, or `azctl config local set env trial`):
   - Turso: an organisation with a group for this environment, and a Platform API token scoped to that group.
   - The off-site target: a WebDAV account at **another provider than the server's**, so one provider's failure or
     account suspension never takes both (OFFSITE.md says what a target needs).
   - The DNS provider of `azlin.io`, as a typed provider (PROVIDERS.md).

   ```sh
   azctl config init                       # this computer: the Keychain's keys, the secrets repo
   azctl --env trial db create             # the eight databases, their schemas, the first endpoints document
   azctl --env trial config provider add dc1 --type manual   # where the T640 is rented: no API
   azctl --env trial map set classes.standard "4+2 6/6"      # stage 0: one server, never two shards on one disk
   azctl --env trial map key init --root-file <file>         # the root key into a sealed file, the map key into the Keychain
   azctl --env trial map apply             # the first epoch (Touch ID); the name of the root key goes into every join code
   ```
2. **A release** with the server's image (RELEASES.md): the hardware profile registered (a draft until the capture
   of step 5 confirms it), `azctl release prepare`, CI's unsigned image, then `release import`, `release reproduce`,
   `release sign`, `release upload`, `release verify` and `release activate` with the phone's approval.
3. **Register the server and make its join code:**
   `azctl server join-code --name s1 --dc ams1 --profile t640-x86-v4-xfs12disk --provider dc1 --public-ip <ip>
   --ipmi-addr <idrac> --ipmi-user <user> --ipmi-password - --link-gbit 10 --rent 514.00 --boot virtual-media
   --format esp`. It keeps the IPMI login in the secrets repo and the inventory and costs in `ops`, makes a one-time
   join code (its hash goes into `ctl`), and writes `node.json`, the `AZLINESP` image and `boot.txt` into
   `<config>/trial/servers/s1/`.
4. **The settings**: the T640 has no metadata service, so `node.json` goes into the ISO for this one server, which AzCtl
   makes out of the released one. No second volume is needed. Servers at a provider with a metadata service (an
   EC2-style or OpenStack cloud) take `node.json` as user-data instead. A server booted over the network has no source of
   its own yet: init reads `node.toml` from fw_cfg, the `AZLINESP` volumes and the EC2-style metadata path only, and the
   kernel line's `azlin.metadata_url=` is not read by this release (`HARDCODED.md` lists it open), so give such a server
   the `AZLINESP` volume.
5. **Boot it** as `boot.txt` says: the ISO for this server as virtual media, boot once from the virtual CD. The server
   is no node yet. Its screen says `ready to be set up`, and AzCtl lists its disks. Pick the one to write. AzCtl names it
   and what is on it, and writes only after your yes. Then the server starts from this disk. Take the ISO out: with the
   ISO in the drive the server still starts the release on its disk, and AzCtl names the server on the Overview page
   (`Live figures`; also `azctl status <block>`). Within minutes the console (iDRAC's virtual console, or
   serial-over-LAN on COM2) shows the status line:

   ```text
   2026-11-07T09:10:02Z azlin eu1 node 8b20d417 dc ams1 pending, join code ok burn-in 0% | databases after approval | disks 12/12 | connect azlin://<ip>:12611/pk-...?map=h-...
   ```

   The burn-in of every disk starts by itself (3-4 days of writes, reads and self-tests). `azctl server list
   --pending` shows the server with its key fingerprint, inventory, hardware check (HBA mode, CMR disks, the SSD, 10 Gbit/s,
   RAM, clock) and burn-in progress. Before the first data, run `iso/kernel/probes/capture.sh` on the server
   through the console, correct the draft profile (`azctl server profile capture`), and register it confirmed.
6. **Approve it**: compare the fingerprint `azctl server list --pending` shows with the one in the console's status line.
   Equal: `azctl server approve s1 --role storage,voter` (Touch ID). At stage 0 the one server is also the only voter.
   AzCtl signs a map epoch that adds it; the node receives its database tokens sealed to its key, its signed
   configuration and the off-site login; its status line turns to `approved` with every database `ok`. Its disks go
   `In` by themselves as their burn-in passes.
7. **Admin access**: AzCtl now reaches the node over WireGuard (`wg0`), with no other door. `azctl server show s1`
   answers through it.
8. **The map**: `azctl map plan` shows what the layout survives (two disk failures at stage 0) and the burn-in gate.
9. **DNS**: `azctl map apply` writes `storage.azlin.io` A/AAAA (the seeds) and TXT `azlin-seed=<node key>`, and the
   fallback name at the second DNS provider.
10. **Prices and payments**: the payments service on its own small machine, then `azctl money prices apply <draft>`
    (signed with the map key). The details are in PRICES.md.
11. **Check**: `azctl ping storage.azlin.io` (every server answers), `azctl ping --check` (green), `azctl backup status`
    (lag in seconds), a test account made in AzDrive with the connection string, `azctl backup export --offsite`
    and `azctl backup drill --from <file>`.
12. **The restore drill, before the first real customer.** A backup nobody has restored is a hypothesis. This
    proves both halves (the control databases' export and the object copy) on a scratch server, with s1 kept
    intact. It takes about an hour plus the scratch server's boot.

    a. Test data in a drill account, one file deleted again (the restore must not bring it back):

    ```sh
    azctl --env trial account invite --kind personal --quota 1GB > drill.invite   # prints the account id and the invite
    azcloud --profile drill join drill.invite
    head -c 67108864 /dev/urandom > d1.bin; head -c 1048576 /dev/urandom > d2.bin; echo gone > d3.bin
    md5 -q d1.bin d2.bin > drill.md5   # Linux: md5sum d1.bin d2.bin | cut -d' ' -f1 > drill.md5
    for f in d1.bin d2.bin d3.bin; do azcloud --profile drill put $f; done
    azcloud --profile drill rm d3.bin
    ```

    b. Wait until the copy has them: `azctl backup status` prints `lag <n> s` with n under 60 and `last error null`.
       A lag that keeps growing, or an error, stops the drill: fix the copy first.

    c. The control databases' half:

    ```sh
    azctl backup export --offsite
    azctl backup drill --from <the export>   # "restores", every table line "ok", exit code 0
    ```

    d. The scratch server takes s1's place, exactly as after a real loss. Power s1 off first (iDRAC: Power Control,
       Power Off System). Then make a join code for the scratch server as s1's replacement and boot it:

    ```sh
    azctl --env trial server join-code --name s1b --replaces s1 --dc <dc> --provider <provider> --public-ip <scratch ip> --boot rescue --dry-run
    azctl --env trial server join-code --name s1b --replaces s1 --dc <dc> --provider <provider> --public-ip <scratch ip> --boot rescue
    ```

       Boot it as `boot.txt` says, compare its fingerprint, then `azctl server approve s1b --role storage,voter
       --replaces s1`. Approval removes s1 from the map (its WireGuard peering ends, its key is refused) and makes
       s1b the new metadata group. The new group copies into a directory of its own in the copy
       (`groups/<generation>-<id>/`), so it never touches the lost group's files. `azctl map apply` points the seed
       records at s1b.

    e. The object half, onto the scratch server, then the read-back:

    ```sh
    azctl --env trial backup restore-server --node s1b --wait --yes
    # {"bytes":68157440,"done":2,"failed":[],"state":"done","total":2}
    azcloud --profile drill get d1.bin back-d1.bin
    azcloud --profile drill get d2.bin back-d2.bin
    azcloud --profile drill stat d3.bin      # must fail: not_found
    md5 -q back-d1.bin back-d2.bin | diff - drill.md5 && cmp d1.bin back-d1.bin && cmp d2.bin back-d2.bin && echo READ-BACK OK
    ```

       Pass: `state` done, `failed` empty, `done` equal to `total`, `total` the number of live objects s1 held (2 when
       the drill account is the only one with data), `bytes` 67108864 + 1048576; both files come back with the same
       bytes (`READ-BACK OK`); d3 answers `not_found`. A `total` of 3, or a d3 that reads, means the deletion was
       lost: the copy's newest metadata snapshot did not carry it. Then write one more file (`azcloud --profile drill
       put d2.bin d4.bin`): `azctl backup status` shows the copied count grow within a minute, into the new group's
       directory.

    f. Back onto the stage-0 server, the same way: a join code for the T640 as the scratch server's replacement, boot,
       approve with `--replaces s1b`, `dns sync`, then step e again: the second restore and read-back on the real
       hardware (it reads the root and the scratch group's directory, the newer group first, so d4 comes back too).
       Clean up: cancel the scratch server, `azctl account delete <drill account id>`, the local *.bin files. Write the date and
       the outputs of c and of both e runs into the operator log.

## What the screen of a server says

Every server of ours has a page on its screen: at the rack, in the provider's web console, in iDRAC or iLO. It
is there with every image (x86 and ARM64, the disk image and the ISO, started by a BIOS or by UEFI) and needs
no settings. First the boot loader says `Azlin Storage 0.3.2 is starting`, then the page stands above the
server's log lines:

```text
 Azlin Storage 0.3.2 (x86-64)
 Name:     not set up yet
 Address:  no address yet, trying
 Now:      waiting for its settings, for 1 min 35 s
 Needs:    a file with its settings, on one of its disks or from the provider
 To do:    Set this server up in AzCtl on your computer. It looks for its settings again
           and again and needs no restart. Check the network cable, and that this network
           gives out addresses (DHCP).
```

- The seconds behind `Now:` go on every second. **Seconds that stand still are a server that hangs**: restart it.
- `Fault:` is a crash of this server from before this start. It stays until the next start. `Warning:` is the newest
  warning of the log, with its age.
- `Now: started from the ISO, ready to be set up`: go on in AzCtl. `Now: started from an ISO without settings`: this is
  the released ISO and not the one that AzCtl makes for a server. `started from the ISO, and AzCtl cannot reach it` and
  `started from the ISO, not from its disk`: the line `Reason:` says why.
- The same log lines go to every serial port the server has (serial-over-LAN too). A port that nobody reads
  holds nothing up.
- A dark screen is a fault of the image, not of the server: `python3 scripts/read_screen.py` starts an image in
  machines with a screen and no serial port and reads what is on it.

## Hard reset of a node

When AzCtl cannot reach a node over `wg0` (the overlay is broken, the node's keys are lost, the boot disk is
damaged) there is no other door: storage nodes have no SSH and no public admin port.

1. **Reach the console**: the provider's web console, iDRAC or iLO, serial-over-LAN, or the provider's rescue boot.
2. **Reinstall**: make a fresh join code (`azctl server join-code --replaces <node>`, after unit S12), and set the server
   up again in the provider's rescue system, or from an ISO that AzCtl makes for it. Both list the disks and write only
   to the one that you picked.
3. The server comes up **pending, with a new key**. Compare the fingerprint, then `azctl server approve <new>
   --replaces <node>` (after unit S12): the old node's key is refused everywhere at once.
4. **Its data disks**: the new node finds the disks the old one wrote. At approval AzCtl asks whether to adopt
   them (their shards are checked against the metadata group, and what does not match is rebuilt from parity) or to
   wipe them (burn-in, then backfill). Adopting is faster; wiping is the choice when the old node may have been
   tampered with.

## A disk dies, or shows trouble

```sh
azctl disk life s1                          # the verdict per disk; the five SMART counters that drain a disk
azctl repair status                         # groups short of k + m, heal order, ETA
azctl disk replace <serial> --dry-run       # drain the disk (--dead: out at once) and take the new one
```

- A dead disk heals into the free space of the other disks within the repair budgets; nothing waits for a new
  disk.
- **To swap it physically**: `disk replace <serial>` (or `--dead`), wait until `disk life` says "safe to remove:
  <slot>, serial <serial>", pull it, insert the new disk, `azctl disk rescan s1`. The new disk burns in and goes
  `In` by itself: a disk added to a approved server needs no new approval. `azctl map plan` shows what moves.
- **A disk pulled by mistake** (or whose cable came loose) and plugged back is the disk it was: plug it back and run
  `azctl disk rescan s1`.
  - init lets go of the dead mount and mounts the disk again.
  - The node takes it back under its map id once its id file names that disk (an empty mount point or another disk
    is never taken for it). Its burn-in marker is judged again, and its index is kept or rebuilt from the needles.
  - Every needle carries its checksum, and a deep scrub of the disk starts at once.
  - What was rebuilt elsewhere while it was out is deleted as strays.
  - The rescan says "took back disk N" or why not. This works only while the disk is still `In` or `Draining`;
    once `disk replace --dead` took it out, it is a new disk.
- **A disk that still works** (worn, or a bigger one in its place): `azctl disk replace <serial>` without `--dead`.
  Its data is copied off while it keeps serving; pull it once `disk life` says "safe to remove".

AzCtl: Runbooks / Replacing a disk that still works.

## Draining a disk or a server

Taking a working disk or server out on purpose (old, slow, moving). Its data moves while it serves; nothing is less
protected meanwhile.

```sh
azctl disk state <disk> draining     # one disk, in the draft; or `azctl server drain s1` for every disk of the server
azctl map plan                       # what moves, how long, and whether the other disks have room
azctl map apply                      # signs and publishes the draft
azctl disk life s1                   # the drain's progress, until the disk is drained
                                     # pull it once disk life says "safe to remove"
azctl server remove s1               # a whole server, once its drain has finished; then `azctl map apply`
```

Disk states change through the metadata group by themselves. Removing a server is a membership change, so it needs
the map key (Touch ID).

## Filling the free bays

When the disks reach 70 % full: insert the new disks, `azctl disk rescan s1`. Each burns in and goes `In` by itself;
`azctl map plan` shows the bytes that move and how long, and `azctl map progress` follows the backfill.

## Repair, scrub, compaction

```sh
azctl repair status                         # the backlog
azctl repair now [--disk D | --pg P]        # a pass now, that disk's or group's work first
azctl repair pause --for 4h                 # survey, scrub and health go on; it ends by itself
azctl repair resume
azctl scrub start --disk D [--deep]         # the light round again, or every byte against its hashes
azctl disk compact <disk> --dry-run         # rewrite a disk's volumes while its groups read via parity
```

## Storage classes and re-encoding (after unit S24)

A storage class is a coding scheme `k + m` and a placement rule. Buckets name their class.

```sh
azctl map show                              # classes, their schemes, what each survives
azctl map set classes.wide "6+3 3/1" && azctl map plan   # AzCtl refuses a class that cannot survive its failure domain
azctl map set classes.standard.k 6 && azctl map set classes.standard.m 3 && azctl map apply   # new packs use it at once
azctl map progress --classes                # the re-encode job: packs left, bytes, ETA, paused or running
azctl map reencode pause standard | resume standard
```

- Changing a scheme is a map epoch signed with the map key. The storage nodes re-encode the old packs in the
  background, throttled behind repair and client traffic; a pack is never without one complete copy.
- **Every node checks a new epoch's classes too.** A node that refuses an epoch keeps the previous one, shows
  `map_rejected` in its status line and pages. Fix the class and sign again; never force it.

## The off-site copy and the control databases' backup

The node copies every committed object (ciphertext) and its metadata snapshots to the WebDAV target, minutes behind;
`offsite-lag` pages when it falls behind.

```sh
azctl offsite status --node <node>
azctl config set offsite.target <url> && azctl config set offsite.login -   # the target and its login, sealed to each node in its signed configuration
azctl backup export --offsite           # every control-database table, encrypted to the secrets repo's recipients
azctl backup schedule                   # the same every day at envs.<env>.backup_at (03:30)
azctl backup drill --from <file>        # restores into a scratch database and compares
azctl offsite repair --node <node> --bucket <bucket> --key <key>   # an object whose shards no longer read, from the copy
```

| What | Copy | Behind by | Comes back by |
|---|---|---|---|
| Objects (ciphertext) and metadata snapshots | the off-site WebDAV copy at another provider, written by each node | minutes; `offsite-lag` pages past an hour | "Losing the server"; `azctl offsite repair` for one object |
| The control databases | daily, by the nodes named in `node_config` `turso_export_nodes`, into the off-site `backups/`, encrypted to the operator's keys | up to a day; `backup-stale` pages past 26 hours | "A control database is lost" |
| Locked drives moved off the cluster | one offline disk per archive, by hand | - | "Archiving a locked drive" |

- Exports older than `envs.<env>.backup_keep_days` (30 by default) leave the copy when the next one is made; the
  newest always stays.
- The export node gets a read-only token for the databases it exports, in its sealed endpoints document. Remaining
  risk: a compromised export node can read those databases until that token ends.
- **When the copy ends**: once three servers in three buildings hold the data, the object copy is deleted 30 days
  later. Only maps, metadata snapshots and the control databases' exports keep going to a small off-site store.

## Moving or rotating a control database (after unit S4)

```sh
azctl db status                          # the eight databases: URL, epoch of the endpoints document, which nodes reach each
azctl db rotate <db>                     # new tokens
azctl db move <db> --to libsql://...     # a new database (another Turso database, or a self-hosted sqld)
```

1. For a move, AzCtl creates the new database and copies the data. For a rotation, it mints new tokens.
2. AzCtl signs a new endpoints document: the new URL as primary, the old one as a read-only fallback for a grace
   period, the new tokens sealed to each node.
3. It pushes the document over `wg0` to every node it reaches and writes it into the old `ctl`. Nodes pass it on.
4. Each node switches when it receives it (its status line shows the databases `ok`). After the grace period AzCtl
   revokes the old tokens and deletes the old database.

## A control database is lost

When a database is gone for good (deleted, emptied, corrupted, the account gone). A plain outage is "Turso down"
under Outages: wait. Lost is everything written after the newest export, under a day.

1. **Change nothing.** Nodes serve from their cache for 24 hours, then writes that need the database stop
   (`control-stale`). No rollout, no map change, no key rotation until step 5.
2. **The export**: the newest of `<config>/backups/live/` and the off-site `backups/`; `azctl backup drill --from
   <file>` must say "restores".
3. **A new database**: `azctl db move <db> --to <new> --from-export <file>` loads the export into a new database
   and pushes the new endpoints document over `wg0`. A new name needs no new image: database URLs are not compiled
   into the image.
4. **The nodes** switch when the document reaches them. A node whose `wg0` does not answer: "Hard reset of a node".
5. **What the export cannot hold**:
   - `ctl` and `rel`: AzCtl keeps every map epoch and signed row it published and signs them in again
     (`azctl map apply`, which republishes the newest epoch); a release is rebuilt from its signed tag (D59).
   - `ops`: the operator log, inventory and assets since the export, from the operator's notes.
   - `accounts` and `biz`: payments after the export, from each provider's dashboard (PRICES.md).
   - `fleet`, `tele`, `bulk`: rebuild themselves from the nodes.
   - Account and session state is not in these databases: it lives in the metadata group, which is unaffected.
6. **Then**: `azctl backup export --offsite` at once, and the restore drill (step 12 of "The first server") when
   things are calm.

AzCtl: Runbooks / A control database is lost or damaged.

## Losing the server

Steps 2 and 3 come with unit S12. Until then `azctl node replace <old> <new server>` puts a new server into the place of
the dead node.

1. Power the lost server off if it still runs.
2. Order a new one and make its join code as the replacement: `azctl server join-code --name <new> --replaces <lost> --dc
   <dc> --provider <provider> --public-ip <ip> --boot <virtual-media|rescue>` (`--dry-run` first).
3. Boot it, compare the fingerprint, `azctl server approve <new> --role storage,voter --replaces <lost>`. The lost
   server's key is refused everywhere and its disks leave the map.
4. `azctl map apply` (DNS), then `azctl offsite restore --node <new> --wait`: every live object of the copy goes
   through the new server's normal write path.

- **What is lost**: objects written within the copier's lag. With more than one server the peers rebuild the lost
  server's shards instead, and nothing is restored from the copy. The exception is what was written while another server
  was away and was not yet home ("One server of three is away").
- **Groups**: the replacement forms a new metadata group that copies into a directory of its own,
  `groups/<generation>-<id>/`, and never goes on from another group's cursor. A restore reads every group, the
  newer generation first, so the lost group's higher numbers never beat the replacement's.
- **A third dead disk at stage 0**: a stripe written seconds before three disks of its group die together, before
  the copier read it, exists nowhere else and is lost (`stripes-lost` pages). Everything older comes back from the
  copy by itself.
- **Pace**: the storage boxes set it, at about 1 Gbit/s per box: about 3 days at 100 users, 10 days for a full
  server.

## One server of three is away

Data is safe against the loss of one server as soon as its pieces are home. Data written while a server is away is safe
against the loss of another server only after the repair.

- **All servers in one datacenter**: reading and writing go on at once.
- **Three datacenters with one server each**: reading goes on at once. Writing may wait up to 5 minutes; the apps keep what
  is not confirmed and send it again.
- **When the server is back**, wait two minutes, then look at `azctl repair status` until every group is in place on every
  server. The answer shows the last pass of each server, so an earlier look can still show the time before the outage.
  Only then restart, update or switch off the next server. Until then what was written during the outage lies on two
  servers only.
- **For an update with `azctl rollout` or `azctl image push`** look in the same way before each server.
- **When a second server fails before that**, some of the new files cannot be read. Bring that server back **with its
  disks**: everything is there again. Do not wipe or replace it while the backlog is open: that data may exist nowhere
  else.

## A datacenter goes down (three datacenters and more)

- **Automatic**: after 5 minutes, new writes put all `k + m` shards into the remaining datacenters, acknowledged at
  k + 1; they move home when the datacenter returns. Existing data reads at k: no margin, so every affected group
  pages after an hour.
- **For an outage expected to last days** the plan has `azctl map set datacenters.<dc>.state out`. **There is no command
  for it yet: while the only server of a datacenter is away, nothing is rebuilt, however long it takes.** So bring that
  server back, with its disks, and do not switch off another one meanwhile. The command will rebuild the data in the remaining datacenters under the relaxed rule, moving about three quarters of the stored bytes across the link
  between them, and the same command with `in` takes the datacenter back.
- **A datacenter lost for good** needs a fourth to restore the 2-per-datacenter rule; until then the relaxed rule
  holds.
- The metadata group keeps working while a majority of its voters (two of three) is up.

## Growing past one server (after unit S27)

The order: 1 server -> 3 servers in 3 datacenters -> 3 × 2 -> 3 × 3. Datacenters grow in step, because each holds a
third of everything. Three buildings are better than three servers in one building.

1. For each new server: `azctl server join-code --dc <dc>`, boot, compare, `azctl server approve <id>
   --storage`.
2. **Voters**: one per datacenter. `azctl server approve <id> --role storage,voter` on one server in each datacenter, then `azctl
   server unvote <old>` where the old layout had more than one voter in a datacenter.
3. **The rule**: `azctl map set classes.standard.rule 2/2` (one server per datacenter) or `--rule 2/1` (two or more),
   `azctl map plan` (what moves, how long), then apply. AzCtl and the nodes refuse a rule the layout cannot survive.
4. `azctl map set seeds <one per datacenter>` and `azctl map apply`.
5. The off-site object copy ends 30 days after three buildings hold the data.

## Region replication (after unit S25)

```sh
azctl map set regions.us1.connect <other cluster's connection string> && azctl map apply   # both operators sign each other's anchors
azctl ping --regions                                    # per replicated space: lag, last error
azctl account promote <space> --region <cluster> --dry-run   # failover: the replica becomes the writing region
```

- A space replicates only when its entitlement allows it and its admin chose replica regions. Asynchronous spaces lag
  by seconds; `region-lag` alerts.
- **Failover is never automatic.** Promote only when the home region is gone for longer than the space can wait,
  and only one region at a time. An account admin can promote their own space; the operator promotes for the whole
  region (`azctl account promote <account> --region <cluster>`).
- Commits that never reached the replica come back when the devices that made them reconnect and push them again.
- Moving a bucket to another region is the same: link, replicate, promote, then `azctl account replica drop` the old
  copy.

## Releases and upgrades

RELEASES.md has the whole flow: build, prepare, sign (the owner's computer), approve (the phone), publish,
`rollout start|halt|resume|status`, `rollback`. Rollouts are staged and halt on error signals (D43). A node that
fails a new release resets into the previous slot by itself (D5). Formats are versioned; fixes go forward, never a
downgrade.

**Room on the metadata SSD comes first.** The leader of a metadata group refuses every proposal while its own metadata
disk is nearly full (`disk_full`, the `meta-disk-full` page): the whole group takes no new writes until that disk has
room or another node leads, and the other nodes' disks do not matter. A release that adds a table to meta.db also
writes at its first start, and SQLite needs a free page for it: on a full SSD that start fails ("database or disk is
full", the error names the disk), the node goes back to the previous release, and the upgrade can come again once there
is room. So free space on the metadata SSD of the leader (and of every node a rollout reaches) before `rollout start`.

## A node's clock is refused (`time-sync`)

init sets the clock from at least two time servers that agree. One server alone sets it only when it is within seconds
of the clock or the clock is dead (older than the release's build date: any plausible answer then sets it). A clock that
looks sane moves at most two days at the first sync of a boot and an hour after it. A step past that is refused, the sync
fails for the rest of the boot, jobs that judge by the clock stay paused, and the boot log says `time_step_refused:
<server> says <time> while this clock says <time>: more than <window> s away, the clock stays` (`azctl node logs <node>
--boot`). Servers given by address in node.toml's `ntp` are asked before the names.

1. **Which clock is wrong**: compare the times in that line with a clock you trust. Two servers that agree against a node
   that is days off: the node's.
2. **The node's**: correct its hardware clock (the BMC or the firmware setup; init does not write it) and reboot the node.
   A hardware clock older than the release's build date needs nothing: the next boot takes any plausible answer.
3. **The servers'**: name others in node.toml's `ntp`, preferably one by address, and reboot.

## A `meet.azlin.io` release is wrong

The public meet service is a Worker on Azlin's Cloudflare account, deployed from AzCtl (after unit A2).

1. **Back to the version before**: Cloudflare's dashboard, the Worker, Deployments, Rollback; or AzCtl's deploy step
   with the previous build.
2. Its database (rooms and tickets, all with a time to live) needs nothing.
3. **Fix forward**: a new build, on trial first.

## Floods and DDoS

- **What happens by itself**: XDP drops everything without a valid gate MAC; budgets tighten and every Initial gets a
  Retry in "under flood" mode; the watcher reports *flood, node fine* rather than *node down*.
- **What you do**:
  - `azctl ping storage.azlin.io` (does every server still answer?);
  - `azctl logs stats --node <node> --since 1h` (drops per reason, softirq, active clients);
  - if a seed is the target: `azctl map set seeds <new seed list>`, then `azctl map apply`;
  - above the uplink: the provider's scrubber (layer 0). Ask the provider to enable or extend it; check whether
    their contract null-routes an attacked IP.

## Archiving a locked drive (manual, rare)

A drive unpaid past its read-only time (14 days writable after its period, then 90 days read-only, locked on day
104) is locked by its metadata group from the entitlement's dates: nothing is read or written, and its files stay on
the servers. Moving them off the cluster is a manual step, for extreme cases only (the cluster needs the space). It
keeps **one** copy, on one offline disk; nothing here deletes a customer's data, and the drive comes back when its
owner proves it is theirs and pays. What the customer is promised, in these words (`azlin_token::policy::unpaid_promise`,
from the contract's constants): "14 days after the paid period ends, the drive becomes read-only. 90 days after
that (day 104), it is locked and its files are moved to one offline copy. Paying restores them." No time of keeping
is promised: nothing deletes an archive on its own; the operator decides, and wipes a disk by hand.

```sh
azctl account archive list                                         # every unpaid drive's timeline; locked ones and their archives
azctl account archive export <account> --to /Volumes/<disk> --dry-run    # then without --dry-run: one file per object, a manifest, a signed summary
azctl account archive verify <account>                               # reads it back: the signature, the manifest, every object's hash
azctl account archive release-live <account> --dry-run               # then without: the live copy goes; the disk is now the only copy
azctl account archive import <account> --from /Volumes/<disk>/<archive folder> --dry-run   # bring it back once its owner proved it and paid
```

Write the disk's name on it and store it safely: it is the only copy.

**A drive that its owner closes** (AzDrive, signed with the recovery code; `azlin_token::close`) is erased 14 days later,
unless one of its devices calls it off. The servers do it by themselves. Only a copy on a disk is work for a person:
`azctl account archive list` names it as a task; erase the folder and every copy of the disk, then
`azctl account archive erased <account>`. Not paying never closes a drive.

## Content reports and links (DSA)

Links open only in the Azlin apps; the server serves a link's granted objects and counts downloads, never logs them.

```sh
azctl account content list                     # open reports
azctl account content decide <id> --action block --reason "<reason>"   # decision recorded; --block blocks the reported link
azctl account link block <link-id> --reason "..." [--report <id>]
azctl account link unblock <link-id>
```

- Blocks are signed rows in `ctl`; every node refuses the listed links within a minute.
- `azctl account content add` keeps a reported link's key (its fragment) sealed to this keychain's moderation key
  (`<env>/moderation-key`, made on first use), never in the clear; `azctl account content show <id>` opens it here. A second
  operator machine needs the same keychain entry.

## A hacked user (D42)

```sh
azctl account show <id>              # lockdowns, restores, device and member changes, revocations, token reuse
azctl account revoke <account> --device <d>   # immediate: the metadata group refuses the next request
```

The user's own lockdown (the `account_lockdown` verb, from any of their devices) revokes every other device's token family,
freezes deletes for 24 h and lets the owner restore. `azctl account show` is the audit trail.

## Money: payments, chargebacks, vouchers

The payments service (`pay.azlin.io`, its own machine) takes the providers' webhooks and return pages, signs
entitlements with the payments key and submits them to the metadata group. Its operation, chargebacks and SEPA
returns, refunds, vouchers and cash, prices and taxes are in PRICES.md. What matters here:
- payments service down: new payments wait to be confirmed; every existing account keeps working;
- payment events never name an account (D37): there is no account to lock. An unpaid account turns read-only by itself
  when no period token arrives after the grace period.

## Authority requests (police, prosecutors, courts; D50)

```sh
azctl account request add --authority "LKA Berlin" --legal-basis "§ 100j StPO" --scope "a_x" --deadline 2026-10-20 [--gag-order]
azctl account request list             # open ones, deadline first; overdue marked
azctl account request show 1           # the request and what we hold for each id in its scope
azctl account request respond 1 --decision "partially complied" --provided "plan, creation date, status of a_x" --dry-run
```

Hand over only what exists: pseudonymous ids, sizes, coarse times. No names, email addresses, IP addresses or
payer-account links are kept (D37), and contents are end-to-end encrypted. A gag order means the customer is not
told. Early deletion happens only by court order, recorded here; azctl has no command that purges early. Requests
live in `ops`.

## Outages

| What | What happens | What you do |
|---|---|---|
| Turso down | nodes serve from their cache; writes that need a control database stop after 24 h (`control-stale`); accounts and sessions are unaffected (metadata group) | nothing for the first day |
| A control database lost for good | the same, until a new database holds the newest export | "A control database is lost" |
| The DNS provider of `azlin.io` down | clients use the fallback name at the second DNS provider and their cached maps | nothing immediate |
| Cloudflare down | storage is unaffected; `meet.azlin.io` is down; customers' mail Workers are down (senders retry) | nothing for storage |
| The server's provider suspends the account, or the server is lost | at stage 0 nothing serves until a new server runs; the off-site copy at another provider holds the ciphertext | "Losing the server" |
| A datacenter down | writes go to the others after 5 minutes | "A datacenter goes down" |
| A release is wrong | `azctl rollout halt`; `azctl rollback <version>` | fix forward with a higher version |
| The payments service down | no new payments are confirmed | restart it; payments made meanwhile are confirmed from the providers when it is back |
| A notice in Discord or the second channel | names the node or server and the problem | AzCtl's Alerts page or `azctl alerts list`; then `azctl check` and `azctl repair status` |
| No notice for a while, and the other prober pages | a prober, its machine or its channels are gone | `azctl watch --dry-run` shows what it would send; restart the prober |

## What renews itself, and what to look at

| What | Ends | Renewed by | Watch |
|---|---|---|---|
| The metadata group's credential key | 30-day epochs | the voters, through Raft | `credential-key-ending` (only if renewal stalls) |
| WireGuard preshared keys (planned, not built) | every hour | the nodes (ML-KEM-1024 exchange) | `wg-psk-stale` (does not exist yet) |
| Database tokens | their expiry | `azctl db rotate`, by hand or on AzCtl's reminder | `db-token-ending` (14 days left) |
| The issuer keys of a year | 31 December | by hand, before the new year (above) | `azctl keys status` |
| A release's manifest | its expiry (D40) | the next release | `release-expiring` |

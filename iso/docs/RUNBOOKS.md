# Runbooks

Every command below takes `--env trial|live` (`live` asks for confirmation on anything that changes
the fleet; `--yes` answers it, for scripts). `--dry-run` on the Hetzner and Cloudflare commands prints
the API calls instead of making them. The full argument list of every command is in
[COMMANDS.md](COMMANDS.md).

## Daily

```sh
azctl status                  # blocks, nodes, health, repair, capacity, releases, open pages
azctl alerts list             # the watcher's open alerts with what to do, the mutes, the week's resolved ones
azctl report [--discord]      # the daily report: uptime, errors by kind, repairs, worsening disks, capacity date, signups, reports, expiries, pending releases; --discord only says it is ready
azctl logs --since 24h [--level warn] [--node n2] [--raw]
azctl disks                   # SMART, worst first
azctl repair b1               # progress and ETA per node
azctl capacity                # fill against the 40 / 50 / 85 % thresholds and the order-by date
azctl trace n2-1234           # one request id in the node's events and live ring
```

## Alerts

The watcher Worker evaluates the alert rules every 5 minutes (`azctl alerts rules` lists them) and
sends a short notice to Discord and to a second channel: `Azlin warning: node 3 (block 1) stopped
reporting. Open AzCtl.` A notice names only the node or block id and the problem; everything else
is in AzCtl's Alerts page (`azctl alerts list`), read with your own credentials. A block that
cannot serve, or has lost redundancy and a second problem appeared, is critical; one node down is
a warning after 10 minutes.

```sh
azctl secrets set live/watcher.discord_webhook ...   # the first channel
azctl secrets set live/watcher.alert_webhook ...     # the second: a plain JSON webhook (ntfy, a Matrix hook, a mail relay)
azctl secrets set live/watcher.alert_second always   # every notice on both (default fallback: the second only when Discord did not take it)
azctl secrets set live/watcher.healthchecks_ping ... # the dead-man switch
azctl secrets set live/watcher.control_token ...     # azctl jwt --env live --rw --expires 90d
azctl secrets push watcher --env live                # installs them as Worker secrets (never [vars])
azctl alerts test                                    # the Worker sends a test notice on its next run
azctl alerts mute node-down --for 2h --node 7        # maintenance: the page opens, nobody is told
azctl alerts unmute node-down --node 7
azctl watch --dry-run                                # the same rules from your laptop, nothing sent
```

E-mail as the second channel: Cloudflare Email Routing on the zone, the address verified there, a
`[[env.live.send_email]]` binding `ALERT_MAIL` in `azworker/watcher/wrangler.toml`, and
`watcher.alert_mail_from` / `watcher.alert_mail_to`. Give healthchecks.io an e-mail integration
too: it notifies when the pings stop (the cron, the Worker or Turso is gone) or a run pinged
`/fail` (no channel took a due notice, or a table or column the rules read is missing), and a
Discord outage must not silence both. Run `azctl schema apply` before deploying a watcher that
knows new columns; until then its runs ping `/fail`, and `azctl --env <env> watch --dry-run`
prints which table or column is missing.

## Secrets (D26)

```sh
azctl secrets init                             # age identity in the keychain + printed backup; repo layout trial/ live/
azctl secrets set trial/hetzner.robot_user ... # Robot: robot_user, robot_password; Cloud: cloud_token
azctl secrets set trial/cloudflare.token ...   # DNS and load balancer; zone_id
azctl secrets set trial/release.r2_endpoint ...        # optional R2 mirror: r2_endpoint, r2_access_key, r2_secret_key
azctl secrets set trial/watcher.discord_webhook ...  # alerts (see Alerts above)
azctl secrets set trial/watcher.healthchecks_ping ...  # the dead-man's switch
azctl secrets set trial/token-server.webhook_secret ...  # the payment provider's endpoint secret: the
                                               # token server refuses (401) every webhook without it
azctl secrets set trial/token-server.turso_api_token ...  # node tokens: a Turso Platform API token
                                               # (the trial group, db:mint-token); turso_org, turso_database
azctl secrets list | get <name> | edit <file> | rotate <name> | add-recipient <age-pubkey>
azctl secrets push token-server --env trial    # installs the Worker's secrets with wrangler
azctl secrets push watcher --env trial         # the watcher Worker's (watcher.yaml)
```

**The token Worker in production (RCONTROL17).**
- **Rate limits:** the Worker's own limit is per isolate (RC10). Set Cloudflare rate-limiting
  rules on the token hostname: `/v1/checkout`, `/v1/recovery/*`, `/v1/drives/*/claim` and
  `/v1/drives/*/diagnostics`, about 20 requests per 10 minutes per IP each, action block.
- **Logs:** the Worker writes its errors with `console.error` (RC6), naming no drive and no
  checkout. Keep Workers Logs / Logpush off for the token Worker (D37: stored request logs would
  join a checkout's poll and the first refresh by IP and time); `wrangler tail --env live`
  shows them live. Failures of the periodic work also become error events of node 0, which the
  watcher alerts on (`token-server-errors`); the tick's own row in `service_status` lets it alert
  when the upkeep stops (`token-server-stalled`) and before the server's Turso token ends.
- **Seal targets:** the token server and `azctl` seal secrets only to block and node rows a
  master signed, or to the keychain's block key (RC1, RC2). "nothing sealed for block(s) [..]: no
  master signed their rows" in the log or a page means a `blocks` / `nodes` row was changed in
  Turso, or not signed yet: `azctl secrets status`, then `azctl secrets anchor --all` (signs the
  rows a held generation signed); never sign a row you did not write.
- **The watcher's control-plane alerts** (RC7): `cert-expiring:b<id>` (14 days left: `azctl cert
  renew`), `secrets-ending:b<id>` (the next epoch has no sealed secret: `azctl block
  secret-rotate <block>`), `node-token-ending:n<id>` (5 days left: `azctl node token renew`),
  `token-server-errors` (`wrangler tail`), `watcher-token-ending` and
  `token-server-token-ending` (14 days left: a new `azctl jwt`, then `secrets push`).

## Signed rows (AZLINSEC17): the order of an upgrade

Every row a node acts on carries a token-master generation's signature, and a node refuses a row
that grants and is not signed. The order on trial and live:

```sh
azctl schema apply --env trial                 # sig / version / revoked_sig columns, claim_key, drive_pool
azctl secrets push token-server --env trial    # WEBHOOK_SECRET among them
(cd iso/azworker/token && npx wrangler deploy --env trial)   # the token server signs what it writes
azctl rollout start <release> --env trial      # signs every existing row first (and MACs the token
                                               # server's, adopting the old ones once), then the
                                               # nodes, each anchored once it runs the release
```

`azctl secrets anchor --all` and `azctl secrets rotate token-master` sign every row again too. A row
a node refuses is in its events (`row refused: ...`, `azctl logs --node <n>`).

The token server's own rows (`drive_tokens`, `drives.recovery_pubkey`) carry a token master's MAC
(AZLINSEC17 F25). The token server refuses a row without one with a 503 ("not verified yet"; apps
retry), so between the Worker deploy and the rollout a device from before the upgrade cannot refresh;
keep the two close. The rollout's signing adopts the rows from before the signatures and MACs once
and notes it in the keychain (`<env>/rows-adopted`); later signings (rollout, anchor, rotation) sign
and MAC again only rows a generation the keychain holds signed or MAC'd, and print how many they
left (`left`, `token_rows.left` in the JSON; AZLINSEC17 F33). Rows an older release wrote after that
first signing (the order above not kept) are adopted by `AZLIN_ADOPT_ROWS=1 azctl secrets anchor
--all`; do that only when the rows left are explained by the order, since it adopts a Turso writer's
too.

## The issuer keys of a new year (AZLINSEC17 F31)

The token server signs period tokens with the blind-RSA keys of the clock's year. The Worker cannot
make keys: before 1 January, add next year's and push them (the older years stay, for the tokens
they signed):

```sh
azctl token keys --file <secrets>/issuer-keys.json --year 2027   # adds 2027's, keeps the rest
azctl secrets push token-server --env live                       # ISSUER_KEYS
```

Without them the Worker keeps issuing with the newest earlier year's keys and logs "ISSUER_KEYS has
no keys for <year>"; `azctl secrets status` shows whether the year is complete.

## Rotating keys (§4.9, §7.2, §18.9)

```sh
azctl secrets status                                   # generations, what each node trusts, admin tokens, epochs
azctl secrets rotate token-master --dry-run            # the plan: generation g -> g+1, the blocks, the overlap
azctl secrets rotate token-master --yes                # token server first, then one Turso transaction; effective
                                                       # within a node poll, the old generation works 13 h more;
                                                       # every row is signed again a minute later (AZLINSEC17 F34)
azctl secrets rotate node-admin n2 --dry-run           # or --all
azctl secrets rotate node-admin --all --yes            # through each node, authorised by its current token
azctl secrets anchor --all --dry-run                   # pin the current generation on every node (node.toml);
                                                       # the rollout does it for every upgraded node by itself
azctl block secret-rotate --block b1                   # monthly: the next epoch, sealed and signed
```

- **The token master** may have leaked (the keychain, the secrets repo, the token server): rotate it. A
  failed push to the token server stops the rotation before anything changed. An interrupted run leaves
  the new master in the keychain as `<env>/token-master-next`; the next run finishes it.
- **The admin tokens** may have leaked (a laptop): rotate them while the keychain still has the current
  ones. A node that does not confirm keeps its old token, and so does the keychain (the run says which);
  run it again when the node answers. Without the current token only the hard reset below helps.
- **Turso may have leaked:** after a master rotation, `secrets anchor --all`, so no node follows a
  generation someone else vouched for with the old master (§18.9).

## Hard reset of a node (rescue system; §18.9)

When a node's admin token is lost, its trust is wrong (`secrets status` shows a node trusting a
generation the keychain does not hold), or it does not answer at all:

```sh
azctl node rescue n2                                  # optional: the rescue system, for a look at the disks
azctl node move n2 <its own server number> --boot-disk /dev/sda --keep-data --dry-run
azctl node move n2 <its own server number> --boot-disk /dev/sda --keep-data --yes
```

`node move` onto the node's own (Robot) server is the hard reset: rescue system and hardware reset through
the Robot API, the image onto the boot disk, the node's own node.toml (from `~/.config/azlin/nodes/n2.toml`)
with a **new admin token** (the keychain keeps the old one until `/health` answers) and the keychain's
current `master_keys`, the `azlin-data*` disks kept, the row updated, `/health` awaited. The node keeps its
identity and catches up from the Raft log. A Hetzner Cloud node cannot be re-provisioned in place (`node
move --cloud` creates a new server): move it to a new one (without `--keep-data`: the slot refills).

When the node's seed may have leaked, or `~/.config/azlin/nodes/n2.toml` is gone:

```sh
azctl node replace n2 <server number> --boot-disk /dev/sda [--cancel-old]  # a new identity (n2r) in the
                                                     # slot; the disks are wiped
                                                     # and refilled from the peers (about a week per SX65)
```

Without azctl's Hetzner credentials (the Robot web UI login is the last resort): Robot -> the server ->
Rescue (Linux, your SSH key) -> Reset (hardware), then from the laptop

```sh
# node.toml: ~/.config/azlin/nodes/n2.toml with admin_token_sha256 = sha256 of a new token you keep
scp ~/.config/azlin/nodes/n2.toml root@<ip>:/tmp/node.toml
ssh root@<ip> "BOOT_DISK=/dev/sda BOOT_DATA=1 KEEP_DATA=1 IMAGE_SHA256=<the release row's sha256> bash -s" \
  < iso/image/provision-rescue.sh -- '<image url>' /tmp/node.toml /dev/sdb /dev/sdc /dev/sdd
```

## The first SX65 (trial)

One server is enough to boot the image and run the suites against real hardware; a `1+0` block has no
redundancy and is for testing only (the trial block is 3 x SX65-2 with `2+1`). **Test data only**:
nothing is encrypted on the devices yet (C3). The same layout runs locally: `azctl dev up --processes
--nodes 1 --layout 1+0 && azctl test e2e --processes --no-up`.

An SX65-2 has four 16 TB SATA HDDs and no NVMe (Hetzner's SX table): the image goes onto one of them
and the rest of that disk becomes `azlin-data0`; its NIC is an Intel I210 (`igb`), and Robot's KVM
console (on request) shows the VGA screen the sx65 kernel writes to (`kernel/probes/README.md`).

1. **Accounts and secrets** (once; `--env trial` on every command, or `azctl config set env trial`):
   - Turso: a database `azlin-trial` in a group of its own; a token for `azctl` (`turso db tokens
     create azlin-trial`); a Platform API token scoped to that group and `db:mint-token` only
     (`POST /v1/auth/api-tokens/<name>` with `{"organization", "group", "scopes": ["db:mint-token"]}`,
     or `turso auth api-tokens mint`): node tokens are minted with it, never from the local seed.
   - Cloudflare: the zone of `azlin.io`, a token with DNS edit and Load Balancing.
   - Hetzner: the Robot webservice user. R2 (or any HTTPS URL) for the first image.

   ```sh
   azctl init --env trial          # Turso URL (`turso db show azlin-trial`), the ctl token
   azctl secrets init
   azctl secrets set trial/token-server.turso_api_token <platform token>
   azctl secrets set trial/token-server.turso_org <org slug>
   azctl secrets set trial/token-server.turso_database azlin-trial
   azctl secrets set trial/cloudflare.token ...   # and cloudflare.zone_id, cloudflare.account_id
   azctl secrets set trial/hetzner.robot_user ... # and hetzner.robot_password
   azctl secrets set trial/release.r2_endpoint ...  # and r2_access_key, r2_secret_key
   azctl config set envs.trial.admin_from <your IP>/32   # 9100 and 22 open to this address only
   azctl --env trial schema apply
   ```
2. `azctl block order --type sx65-2 --locations fsn1 --count 1` (Robot; `--dry-run` first; no
   `--uplink-10g`: Robot's firewall is not available with it), or order in the Robot web UI. Wait for
   the delivery mail; `azctl hetzner status` shows the server.
3. `azctl build --all` (Linux, or the Debian container on macOS; it has clang, lld and llvm for
   Limine): `out/sx65.img.zst`, `out/SHA256SUMS`.
4. `azctl release prepare v1 && azctl release sign v1 --dev && azctl release publish v1` (the
   signature names `v1`: nodes take those bytes for no other version, F17). With no block
   serving yet the files go to R2 only and the release rows point there (`sx65` for upgrades,
   `sx65.img` for `node provision`); `node provision` presigns the R2 URL for the rescue system and
   checks the image's SHA-256 from the row. Any other HTTPS URL works with `--image-url URL
   --image-sha256 HEX` (a GitHub release asset).
5. `azctl block create --name b1 --endpoint https://b1.s3-trial.azlin.io --layout 1+0` (three
   servers: `2+1`).
6. **The certificate**: `azctl cert issue --dry-run`, then `azctl cert issue`. Let's Encrypt with
   DNS-01 at Cloudflare (two TXT records `_acme-challenge.s3-trial.azlin.io`, removed afterwards) for
   `*.s3-trial.azlin.io` and `s3-trial.azlin.io`, sealed into `tls_certs` for every block; `azctl cert
   status` shows it. Five certificates for the same names per week: try `--staging` first if in
   doubt (its root is not public: nodes refuse it unless node.toml `[tls] extra_roots` names it).
   Without a certificate yet, provision with `--plain-http` (plain HTTP on :9000 until it is loaded).
7. **The probe** (once, before or after provisioning): Robot -> the server -> Rescue, then the
   commands of `kernel/probes/README.md`; commit `kernel/probes/sx65-2.txt`.
8. `azctl node provision <server-number> --block b1 --slot 0 --boot-disk /dev/sda --dry-run`, then
   without `--dry-run`. `--boot-disk` is required (the rescue system's disk order is not stable; a
   `/dev/disk/by-id/...` name is stable); the data disks default to the other three SATA disks
   (`--data-disk` names them). It mints the node's Turso token at Turso (30 days, its end recorded
   in `node_tokens`), writes node.toml (S3 over TLS on 443; kept under `~/.config/azlin/nodes/`),
   boots the rescue system, runs `image/provision-rescue.sh` over SSH (the image onto the boot disk
   after its hash checks out, node.toml into the ESP, partition 3 of the boot disk and the data
   disks as XFS), reboots and waits for `https://n<server>.s3-trial.azlin.io/health` **at the
   server's IP** (DNS comes in step 10). The console is Robot's KVM (`loglevel=5`).
9. `azctl firewall sync --dry-run`, then `azctl firewall sync`: Robot's firewall with 443 open,
   7000 only from the block's other nodes, 9100 (admin) and 22 (the rescue system) only from
   `admin_from`, the replies the node's own connections need. Run it again after a new node or a
   new admin address.
10. `azctl lb sync` (Cloudflare DNS and the `b1` pool; its health check validates the certificate
    for `b1.s3-trial.azlin.io`) and `azctl dns rdns`.
11. **The token server** (`azctl secrets push token-server --env trial`, then `cd azworker/token &&
    npx wrangler deploy --env trial`): its cron seals the next block-secret epoch ahead and renews
    every node's Turso token 10 days before it ends (`TURSO_*` from step 1); the nodes take a
    renewed token within 10 minutes and write it into node.toml. Without the Worker: `azctl block
    secret-rotate --block b1` monthly and `azctl node token renew` every three weeks.
12. `azctl status`, `azctl disks`, `azctl cert status`, then `azctl bucket create --name d-test
    --block b1 --quota 100GB` and `azctl creds --bucket d-test` for `aws s3api --endpoint-url
    https://b1.s3-trial.azlin.io` / `rclone`; `azctl verify --bucket d-test` afterwards.
13. More servers: `node provision ... --slot 1|2` into a `2+1` block created in step 5 (`1+0` cannot
    grow; move the test bucket with `bucket move`), then `azctl cert renew` (a new block gets the
    certificate the others have, no new order) and `azctl firewall sync`.

**What renews itself, and what to look at:**

| What | Ends | Renewed by | Watch |
|---|---|---|---|
| The block certificate (and the failover domain's, D36) | 90 days (Let's Encrypt's `classic`) | `azctl cert schedule` once on the operator's machine: a daily launchd agent (macOS) or systemd user timer running `cert renew` and `cert renew --failover` (each does nothing until two thirds are over) | nodes report `azlin::tls` events from 30 days before the end; a node serving an expired certificate reports `tls_expired` every hour and the watcher pages `block:<b>:cert-expired`; `azctl cert status` exits 1 when one is due |
| Node Turso tokens | 30 days | the token Worker's cron (10 days ahead); `azctl node token renew` by hand | nodes report `azlin::control_token` events from 7 days before the end |
| Block secrets | 30-day epochs | the token Worker's cron (the next epoch, sealed ahead); `azctl block secret-rotate` by hand | credentials stop verifying about 60 days after the last sealed epoch |

## Adding a block (§7.3)

```sh
azctl capacity                                    # says when (50 % of the fill target)
azctl block order --type sx65-2 --locations fsn1 --count 6 --uplink-10g
azctl block create --name b2 --endpoint https://b2.s3.azlin.io --layout 4+2
azctl node provision <server> --block b2 --slot 0 --boot-disk /dev/sda ... (x6)
azctl cert renew                                  # b2 gets the certificate the other blocks have
azctl firewall sync
azctl lb sync
```

New buckets go to the block with the most free space; nothing moves.

## A dead server (§7.4)

```sh
azctl status b1                   # which node, since when; repair of the survivors' view
azctl node reset n3               # Robot or Cloud reset, found by the node's IP; --hard for a power cycle
azctl node rescue n3              # the rescue system for a look (the node leaves the block until it boots the image)
azctl node replace n3 <new-server> --boot-disk /dev/sda [--cancel-old]
```

`node replace` provisions the new server into the old slot; the leader reconfigures Raft from the `nodes`
rows and the newcomer refills its pieces from its peers. It is network-bound (a full SX65 takes about a
week at 1 Gbit/s), so for a *planned* move prefer the next runbook.

## Sites: where servers stand (§7.14)

```sh
azctl site create --name hetzner-fsn1 --provider hetzner-robot --location fsn1 --target sx65
azctl site create --name own-rack1 --provider own --location "Berlin, rack 1" --target generic-x86
azctl site list | site status                  # nodes, blocks, buckets and fill per site; where new buckets go
azctl node provision <server> --block b3 --slot 0 --site own-rack1    # the site's image, the site on the row
azctl node set-site n2 --site hetzner-fsn1 --target sx65             # for nodes provisioned before sites existed
```

Each site carries the image its hardware boots: a different rack needs a different image, so build and
publish that target (`azctl build --kernels --images --target generic-x86`, `release publish`) before
provisioning there. A block never spans sites.

## Migrating from Hetzner to our own rack without downtime (§7.14)

1. Register the rack (`site create ... --provider own --target <image>`), publish the image for it,
   `block create` the new blocks and `node provision ... --site own-rack1` their servers. The new blocks
   serve like any other; `azctl status` shows them.
2. `azctl site prefer own-rack1`: new buckets land there (`site status` shows the placement table;
   `bucket create` without `--block` follows it).
3. `azctl site drain hetzner-fsn1` prints the plan: which buckets move where. `--move` runs the moves
   (`bucket move`: copy, switch, `PermanentRedirect` from the old block; clients follow at their next
   credential refresh). Writes continue throughout.
4. After 7 days `azctl site drain hetzner-fsn1 --finish` deletes the old copies; `site status` shows
   "0 bucket(s) still here"; cancel the servers.

The reverse (back to Hetzner, or to a second rack) is the same four steps with the names swapped.

## Moving a node to another server (planned, with its disks)

The node's identity is `node.toml` (kept under `~/.config/azlin/nodes/` by `node provision`) and its row;
the data disks carry everything else (volumes, `meta.db`, the Raft log on the first disk) and are
self-describing by label.

```sh
azctl node move n3 <new-server> --boot-disk /dev/sda --keep-data [--site own-rack1] [--data-disk /dev/sdb ...] [--cancel-old]
```

`node move` drains n3, boots the new server into the rescue system, writes the image and n3's own
node.toml with the new addresses, keeps every disk that already has an `azlin-data*` label (`KEEP_DATA=1`
in `provision-rescue.sh`), updates the row and waits for `/health`. Move the disks physically between
steps (the command waits for SSH on the new server), or copy them rescue system to rescue system with
`dd` keeping the labels. The node catches up from the Raft log; repair fetches what was written while it
was away. Without `--keep-data` the disks are formatted and the slot refills from the peers (network-bound,
about a week per SX65 at 1 Gbit/s); that is `node replace` with the same identity.

The block serves degraded within `m` for the duration: with the 2+1 trial block it is a single-failure
window; with 4+2 it is routine.

## Adding a disk, swapping a disk (§7.14)

```sh
# add: a new azlin-data<N> filesystem (Hetzner hardware change, or our own drive in our rack)
mkfs.xfs -L azlin-data4 /dev/sde              # in the rescue system, or on a live node via `node rescue`
azctl disk rescan n3                           # init mounts it; s3d takes new writes on it at once
azctl disk rebalance n3                        # spreads the old pieces until every disk is within 5 % of the mean
azctl disk status n3

# swap: evacuate first, pull afterwards
azctl disk evacuate n3 azlin-data1             # pieces move to the other disks; redundancy never drops
azctl disk status n3                           # "evacuation azlin-data1: running (..)" then "evacuated, can be pulled"
# pull the drive, insert the new one, mkfs.xfs -L azlin-data1, `disk rescan`, `disk rebalance`
```

A disk that fails before its evacuation ends is the dead-disk case: repair rebuilds the missing pieces
from the peers (`azctl repair b1`).

## Moving a bucket (§7.10)

```sh
azctl bucket move d-x --to b3            # switches buckets.block_id and copies; the old block still serves reads, writes get PermanentRedirect
azctl bucket move d-x --to b3 --finish   # after 7 days (or --yes): deletes the old copy
```

Clients pick the new endpoint up at their next credential refresh (the refresh carries the endpoint).

## Overflow on B2 (§7.10, D32)

```sh
azctl overflow up --endpoint https://s3.eu-central-003.backblazeb2.com --bucket azlin-overflow --access-key K --secret-key S [--server-type cx32] [--location fsn1]
azctl overflow drill                      # writes, reads back and deletes test objects; recorded for `trial report`
azctl bucket move <bucket> --to b-overflow --finish
```

## Releases and upgrades

See [RELEASES.md](RELEASES.md): build, prepare, sign, publish, `rollout start|halt|resume|status`,
`rollback`.

## Content reports and public links (DSA)

```sh
azctl reports                              # open reports
azctl reports decide <id> "<reason>" --block   # decision recorded; --block blocks the reported link
azctl link block <link-id> --reason "..." [--report <id>]
azctl link unblock <link-id>
azctl link list
```

Nodes poll `link_blocks` and refuse the listed links and objects.

`azctl reports add` keeps a reported link's key (its `#k=...` / `#m=...&k=...` fragment) sealed
to this keychain's moderation key (`<env>/moderation-key`, made on first use), never in the
clear; `azctl reports show <id>` opens it here (RCONTROL17 RC14). A second operator machine
needs the same keychain entry `<env>/moderation-key`, copied from the first.

## A hacked user (§18.6, §18.7)

```sh
azctl incident drive <id>      # lockdowns, restores, member changes, revocations, token reuse, node events naming the bucket
azctl revoke <drive> [--member <m>]   # immediate cut-off; nodes poll revocations within 30 s
```

The user's own lockdown (`POST /v1/drives/{id}/lockdown`) revokes every other device's token family,
freezes deletes for 24 h and lets the owner restore. `azctl incident drive` is the audit trail.

## Chargebacks and SEPA returns (§18.2, §18.10)

```sh
azctl payments list                    # the reversals of the last 90 days, open ones first (--all: every kind)
azctl payments show 7                  # the event, its checkout, the mandate's other reversals
azctl payments accept 7 --dry-run      # then --yes: the loss of one period is accepted (the plan's rule)
azctl payments stop-mandate 9 --yes    # a repeat: no more period tokens for that mandate
```

Payment events never name a drive (D37): there is no drive to lock. An unpaid drive turns read-only by
itself when no period token arrives after the grace period. Refunds happen at the payment provider.

## Authority requests (police, prosecutors, courts; §18.10)

```sh
azctl authority add --authority "LKA Berlin" --legal-basis "§ 100j StPO" --scope "d_x" --deadline 2026-10-20 [--gag-order]
azctl authority list                   # open ones, deadline first; overdue marked
azctl authority show 1                 # the request and what we hold for each id in its scope
azctl authority respond 1 --decision "partially complied" --provided "tier, creation date, status of d_x" --dry-run
```

Hand over only what exists: no names, email addresses, IP logs or payer-drive links are kept (§18.2), and
contents are end-to-end encrypted. A gag order means the customer is not told. Early deletion happens only
by court order, recorded here; azctl has no command that purges early. Not legal advice (D41).

## Trial exit (§7.13)

`azctl trial report` prints the checklist: 0 lost writes / wrong bytes (verify, chaos, differential runs),
a measured repair after a disk pull, an overflow drill, a rolling upgrade, the restore and lockdown flows,
30 days of reports without a false page. `azctl verify --bucket d-x [--records hashes.json] [--loop]`
reads every object back end to end.

## Vouchers and cash (D57)

```sh
azctl voucher issue --tier 1TB --months 12 --count 10 --pdf vouchers.pdf
```

## Outages

| What | What happens | What you do |
|---|---|---|
| Turso down | nodes serve from `control-cache.json`; writes stop after 24 h without a refresh (`turso-stale`) | nothing for the first day; `azctl status` reads the last heartbeats |
| Cloudflare down (D36) | names stop resolving once caches expire; clients use their cached node IPs; the watcher stops (healthchecks.io pages); the token server Worker is down, credentials last 6-12 h | nothing immediate; `azctl token` natively on a VM if it lasts longer |
| Hetzner suspends the account | buckets unavailable until access returns; B2 standby keeps metadata | the geo-redundancy add-on (D56) is the answer, not a runbook |
| A release is wrong | `azctl rollout halt`; `azctl rollback v1` | then fix forward with a higher version |
| An alert in Discord or the second channel | the notice names the node or block id and the problem | AzCtl's Alerts page or `azctl alerts list`: what to do is next to each; a block that cannot serve: `azctl status b1`, `azctl repair b1`, then the dead-server runbook |
| No alert for a while, healthchecks.io says the watcher is down | the cron, the Worker, its Turso token or Turso is gone, or no channel takes notices | `npx wrangler tail --env live` in `iso/azworker/watcher`; `azctl watch --dry-run` shows what it would send |

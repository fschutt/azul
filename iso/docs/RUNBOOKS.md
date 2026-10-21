# Runbooks

Every command below takes `--env trial|live` (`live` asks for confirmation on anything that changes
the fleet; `--yes` answers it, for scripts). `--dry-run` on the commands that call a provider's API
(Cloudflare, Hetzner) prints the calls instead of making them. The full argument list of every
command is in [COMMANDS.md](COMMANDS.md).

The fleet grows in stages (monetization5.md section 9). Stage 0 is one server in one datacenter:
12 disks, the failure domain is the disk, plus an off-site copy of the ciphertext at another
provider. Stage 0+ is the same server with its free bays filled (17 disks). Then stage 1 (three
servers, one datacenter), stage 1' (three servers in three datacenters), stage 2 (three
datacenters of two), stage 3 (three of three) and stage 4 (a fourth datacenter). Two servers is
skipped on purpose: 4+2 with at most two shards per server needs three. Every server has a
10 Gbit/s link. A runbook that applies to one stage says so; the others apply to all.

Commands that speak Hetzner's APIs (`block order`, `hetzner status`, `node provision`, `node move`,
`node replace`, `node reset`, `node rescue`, `node sync-datacenters`, `firewall sync`, `dns rdns`,
`vswitch`) are for servers rented there: the small VMs of the overflow block, or a Hetzner server in
a later stage. The stage-0 server is not at Hetzner; it is registered with `server add` and booted
from its remote console.

## Daily

```sh
azctl status                  # blocks, nodes, health, repair, capacity, releases, open pages
azctl alerts list             # the watcher's open alerts with what to do, the mutes, the week's resolved ones
azctl report [--discord]      # the daily report: uptime, errors by kind, repairs, worsening disks, capacity date, signups, reports, expiries, pending releases; --discord only says it is ready
azctl logs --since 24h [--level warn] [--node n2] [--raw]
azctl disks                   # SMART, worst first
azctl disk life s1            # each disk's state in the map, its life and the next command for it
azctl repair status           # the backlog by priority, bytes left, rate and ETA
azctl capacity                # fill against the 40 / 50 / 85 % thresholds and the order-by date
azctl map show                # the published epoch, the draft, the servers with their disks by state
azctl offsite status --node s1   # stage 0: the copy's lag, what it copied, the last error
azctl canary --report         # the newest rounds of the production canary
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
azctl secrets set trial/cloudflare.token ...   # DNS and load balancer; zone_id, account_id
azctl secrets set trial/offsite.url ...        # stage 0: the off-site copy's WebDAV target (a Hetzner Storage Box,
                                               # https://u123.your-storagebox.de/azlin/); offsite.user, offsite.password
azctl secrets set trial/ipmi.s1_user ...       # a server's IPMI / iDRAC login (`server add --ipmi-user --ipmi-password` stores it); ipmi.s1_password
azctl secrets set trial/release.r2_endpoint ...        # optional R2 mirror: r2_endpoint, r2_access_key, r2_secret_key
azctl secrets set trial/watcher.discord_webhook ...  # alerts (see Alerts above)
azctl secrets set trial/watcher.healthchecks_ping ...  # the dead-man's switch
azctl secrets set trial/token-server.webhook_secret ...  # the payment provider's endpoint secret: the
                                               # token server refuses (401) every webhook without it
azctl secrets set trial/token-server.turso_api_token ...  # node tokens: a Turso Platform API token
                                               # (the trial group, db:mint-token); turso_org, turso_database
azctl secrets set trial/hetzner.cloud_token ... # only for servers at Hetzner: Cloud: cloud_token (the overflow VMs);
                                               # Robot: robot_user, robot_password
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
azctl map key rotate                                   # the map key: the next generation, vouched for by the current one
```

- **The token master** may have leaked (the keychain, the secrets repo, the token server): rotate it. A
  failed push to the token server stops the rotation before anything changed. An interrupted run leaves
  the new master in the keychain as `<env>/token-master-next`; the next run finishes it.
- **The admin tokens** may have leaked (a laptop): rotate them while the keychain still has the current
  ones. A node that does not confirm keeps its old token, and so does the keychain (the run says which);
  run it again when the node answers. Without the current token only the hard reset below helps.
- **Turso may have leaked:** after a master rotation, `secrets anchor --all`, so no node follows a
  generation someone else vouched for with the old master (§18.9).
- **The map key** may have leaked, or a node refused a map (`map-refused`): `azctl map key rotate`
  re-signs the current map as the next epoch under the new generation; the nodes follow the chain.

## Hard reset of a node (§18.9)

When a node's admin token is lost, its trust is wrong (`secrets status` shows a node trusting a
generation the keychain does not hold), or it does not answer at all. The node's identity is its
node.toml (`server add` keeps it under `<config>/<env>/servers/<name>/`); the data disks carry
everything else and are self-describing by label, so a reset keeps the data.

1. Put a **new admin token** into that node.toml (`admin_token_sha256` = the SHA-256 of a token you
   keep).
2. Boot the server from the ISO again with a fresh config image (the `boot.txt` steps of "The first
   server"): `init` reads the new node.toml, finds the `azlin-data*` disks and starts s3d; the node
   keeps its identity and catches up from the Raft log. Use the IPMI / iDRAC console; a power cycle
   from there is the reset for a node that hangs.
3. `azctl status` and `azctl firewall status` afterwards; `/health` at the server's IP.

Through a provider's rescue system instead (Linux with your SSH key), from the laptop:

```sh
scp <config>/<env>/servers/s1/node.toml root@<ip>:/tmp/node.toml
ssh root@<ip> "BOOT_DISK=/dev/disk/by-id/<boot disk> KEEP_DATA=1 IMAGE_SHA256=<the release row's sha256> bash -s" \
  < iso/image/provision-rescue.sh -- '<image url>' /tmp/node.toml /dev/sdb /dev/sdc ...
```

`KEEP_DATA=1` keeps every disk that already carries an `azlin-data*` label. On a Hetzner Robot
server the same reset is one command, `azctl node move n2 <its own server number> --boot-disk
/dev/sda --keep-data` (rescue system and hardware reset through the Robot API, the image, the
node's own node.toml with a new admin token, the disks kept, `/health` awaited); a Hetzner Cloud
node cannot be re-provisioned in place (`node move --cloud` creates a new server).

When the node's seed may have leaked, or its node.toml is gone, the node gets a new identity: a new
server (`server add`), the old one out of the map (`server remove --force`). Its data is refilled
from the other servers from stage 1' on; at stage 0 it is the off-site restore ("A dead server").

## The first server (stage 0)

One server in one datacenter: 12 disks over which 4+2 spreads every chunk's six shards (the failure
domain is the disk: any two dead disks lose nothing, and a dead disk heals into the other disks'
free space), a small SSD for the metadata, a 10 Gbit/s link, and an off-site copy of the ciphertext
at another provider for the case the server itself is lost. The pick is a Rack Rental Dell T640:
12 x 16 TB SATA HDD on "No RAID", 64 GB, a 240 GB enterprise SSD, 10 Gbit/s with 100 TB of
traffic a month, iDRAC with virtual media, cancelable monthly, about EUR 514 a month. The goal of
this stage is about 100 users, then capital. The same layout runs locally: `azctl dev up
--processes --nodes 1 --layout 4+2 --disks-per-node 12 && azctl test chaos --store --quick`.
**Test data only** on trial: nothing is encrypted on the devices yet (C3).

1. **Accounts and secrets** (once; `--env trial` on every command, or `azctl config set env trial`):
   - Turso: a database `azlin-trial` in a group of its own; a token for `azctl` (`turso db tokens
     create azlin-trial`); a Platform API token scoped to that group and `db:mint-token` only
     (`POST /v1/auth/api-tokens/<name>` with `{"organization", "group", "scopes": ["db:mint-token"]}`,
     or `turso auth api-tokens mint`): node tokens are minted with it, never from the local seed.
   - Cloudflare: the zone of `azlin.io`, a token with DNS edit and Load Balancing.
   - The off-site copy: a Hetzner Storage Box (WebDAV), at another provider, in another building
     and under another contract than the server, never at the server's own provider. R2 (or any
     HTTPS URL) for the first ISO.

   ```sh
   azctl init --env trial          # Turso URL (`turso db show azlin-trial`), the ctl token
   azctl secrets init
   azctl secrets set trial/token-server.turso_api_token <platform token>
   azctl secrets set trial/token-server.turso_org <org slug>
   azctl secrets set trial/token-server.turso_database azlin-trial
   azctl secrets set trial/cloudflare.token ...   # and cloudflare.zone_id, cloudflare.account_id
   azctl secrets set trial/offsite.url https://u123.your-storagebox.de/azlin/   # and offsite.user, offsite.password
   azctl secrets set trial/release.r2_endpoint ...  # and r2_access_key, r2_secret_key
   azctl config set envs.trial.admin_from <your IP>/32   # the admin port (9100) and SSH answer this address only
   azctl config set envs.trial.node_firewall true        # the node's own firewall: on. There is no provider firewall
                                                         # in front of a 10 Gbit/s uplink
   azctl --env trial schema apply
   azctl map key init              # the operator's map key; its anchor goes into every node.toml
   ```
2. **Order** the server in the provider's portal (`azctl block order` speaks only Hetzner's Robot
   API). Ask for: the 12 disks on "No RAID" with the controller in HBA mode, so every disk is a
   plain `/dev/sdX` with SMART pass-through and its own cache flush (behind a PERC in "non-RAID"
   mode SMART needs the controller's pass-through, and the cache policy is the controller's);
   enterprise CMR models, by name (SMR is refused at admission); the SSD with power-loss protection
   (every metadata commit waits for its fsync); 10 Gbit/s; iDRAC with virtual media. Used disks
   are fine: enterprise CMR only, admission and burn-in decide, and age only lowers a disk's
   weight in the map.
3. **Build** (Linux, or the Debian container on macOS; it has clang, lld and llvm for Limine):
   `azctl build --all` makes `out/<target>.iso`, the kernels and `out/SHA256SUMS`. The bare-metal
   x86 target is `sx65` (`kernel/sx65.config`); its driver list follows the probes under
   `kernel/probes/`, so probe the new hardware (step 8) and add the drivers it shows and the
   config lacks (the NIC, the SATA or SAS controller) before the first real boot.
4. `azctl release prepare v1 && azctl release sign v1 --dev && azctl release publish v1` (the
   signature names `v1`: nodes take those bytes for no other version, F17). With no block serving
   yet the files go to R2 only and the release rows point there. `boot.txt` (step 6) names the ISO
   of the release the fleet runs (`azctl rollout status`).
5. `azctl block create --name b1 --endpoint https://b1.s3-trial.azlin.io --layout 4+2`: the block
   is the endpoint, the certificate and the metadata group; where shards go is the map's.
6. **Register the server:**

   ```sh
   azctl server add --name s1 --dc nl-1 --provider rackrental --public-ip <ip> \
     --ipmi-addr <iDRAC ip> --ipmi-user <user> --ipmi-password - --link-gbit 10 \
     --rent 514.00 --contract-terms "monthly" --block b1 --slot 0 --boot virtual-media
   ```

   It registers the node, writes `<config>/trial/servers/s1/node.toml` (the map key anchor, the
   cluster `eu1`) and `boot.txt`, stores the iDRAC login in the secrets repo, seals the provider
   details and the costs (`operator_inventory`, `assets`) and adds the server to the map draft. Before the next step, complete that node.toml by hand:
   `[firewall] enabled = true`, `admin_from = ["<your IP>/32"]` (check it: the admin port must not
   answer anyone else), and `[offsite] url`, `user`, `password` (the same values as
   `trial/offsite.*`; the copier starts with them).
7. **The certificate**: `azctl cert issue --dry-run`, then `azctl cert issue`. Let's Encrypt with
   DNS-01 at Cloudflare (two TXT records `_acme-challenge.s3-trial.azlin.io`, removed afterwards) for
   `*.s3-trial.azlin.io` and `s3-trial.azlin.io`, sealed into `tls_certs` for every block; `azctl cert
   status` shows it. Five certificates for the same names per week: try `--staging` first if in
   doubt (its root is not public: nodes refuse it unless node.toml `[tls] extra_roots` names it).
   Without a certificate yet, `[tls] plain_port = 9000` in node.toml serves plain HTTP until one
   is loaded.
8. **Boot** as `boot.txt` says: the config image (node.toml on a FAT volume labelled `AZLINESP`),
   iDRAC Virtual Media with the ISO as the CD and `azlinesp.img` as a removable disk, boot once
   from the virtual CD. `init` reads node.toml, brings the network up, applies the firewall and
   starts s3d. **The probe** (once): the commands of `kernel/probes/README.md` from the provider's
   rescue system or the booted node's console; commit the output under `kernel/probes/`.
9. `azctl server status s1` (waits for the report): "12 data disks found", the SSD, the link, and
   the configuration check: the controller mode, SMART readable on every disk, the write caches,
   the clock.
10. **Admission and burn-in**: `azctl server confirm s1` puts the admitted disks into the draft
    straight into burn-in: 3 to 4 days of writes, reads and self-tests per disk, all 12 at once;
    `azctl disk life s1` shows each disk's progress. Admission refuses SMR and anything that is
    not an enterprise CMR model; a disk whose SMART counters climb during burn-in fails and is
    refused (`disk-attention`): have it swapped, then `azctl disk replace <serial> --dead` enrolls
    the new one (admission, then burn-in). A disk by hand: `azctl disk add s1 --tag <tag>
    --capacity-gb 16000` (a used disk: `--weight-milli` below 1000), `azctl disk burnin s1 <disk>
    --confirm <serial>`.
11. **The map**: `azctl map plan` (the `one-server` rule, at most 6 shards per datacenter and
    server and 1 per disk: what the layout survives, the burn-in gate, the bytes to move), then
    `azctl map apply` signs the draft with the map key and publishes the first epoch;
    `azctl map progress` until the node runs it. A disk still in burn-in is not `In`: `map plan`
    says so and `map apply` refuses.
12. **The firewall**: `azctl firewall status` shows per node what stands in front of it. On a
    10 Gbit/s uplink there is no provider firewall, so the node's own must be on: 443 and the iroh
    port open, 7000 only from the block's peers, 9100 only from `admin_from`. If it is off, or the
    operator's address changed: `azctl firewall set --node s1 --enabled true --admin-from
    <your IP>/32` (run it from that address: a wrong one is undone only through the console).
13. `azctl lb sync` (Cloudflare DNS and the `b1` pool; its health check validates the certificate
    for `b1.s3-trial.azlin.io`). Reverse DNS is set in the provider's portal.
14. **The token server** (`azctl secrets push token-server --env trial`, then `cd azworker/token &&
    npx wrangler deploy --env trial`): its cron seals the next block-secret epoch ahead and renews
    every node's Turso token 10 days before it ends (`TURSO_*` from step 1); the nodes take a
    renewed token within 10 minutes and write it into node.toml. Without the Worker: `azctl block
    secret-rotate --block b1` monthly and `azctl node token renew` every three weeks.
15. `azctl status`, `azctl disks`, `azctl cert status`, then `azctl bucket create --name d-test
    --block b1 --quota 100GB` and `azctl creds --bucket d-test` for `aws s3api --endpoint-url
    https://b1.s3-trial.azlin.io` / `rclone`; `azctl verify --bucket d-test` afterwards.
    `azctl offsite status --node s1` shows the copy following (a lag over an hour pages
    `offsite-lag`). Then `azctl canary --loop` on an always-on host with the operator's
    credentials, and `azctl backup export --offsite` daily (Turso's own encrypted export, next to
    the copy).

**What renews itself, and what to look at:**

| What | Ends | Renewed by | Watch |
|---|---|---|---|
| The block certificate (and the failover domain's, D36) | 90 days (Let's Encrypt's `classic`) | `azctl cert schedule` once on the operator's machine: a daily launchd agent (macOS) or systemd user timer running `cert renew` and `cert renew --failover` (each does nothing until two thirds are over) | nodes report `azlin::tls` events from 30 days before the end; a node serving an expired certificate reports `tls_expired` every hour and the watcher pages `block:<b>:cert-expired`; `azctl cert status` exits 1 when one is due |
| Node Turso tokens | 30 days | the token Worker's cron (10 days ahead); `azctl node token renew` by hand | nodes report `azlin::control_token` events from 7 days before the end |
| Block secrets | 30-day epochs | the token Worker's cron (the next epoch, sealed ahead); `azctl block secret-rotate` by hand | credentials stop verifying about 60 days after the last sealed epoch |
| The off-site copy (stage 0) | never; it runs minutes behind | the copier on the node, following the metadata group's commits | `azctl offsite status --node s1`; `offsite-lag` pages above an hour; the daily report shows the lag |

## Growing: the next stage

Every step is a signed map with a new rule; the servers move the shards in the background while
they serve (`map plan` says the bytes and the time at the link speed, `map progress` how far the
epoch has spread). Chunk size, code, shard format and the metadata stay the same: no rewrite.

| From | To | When | `map rule` |
|---|---|---|---|
| 0 | 0+: the free bays filled, 17 disks | the 12 disks reach 70 %; never run them past 75 %, so a second dead disk still heals | `one-server` |
| 0+ | 1': three servers in three datacenters | the 17 disks reach 70 %, or revenue allows | `three-dcs-one-server` |
| 1' | 2: three datacenters of two | fill, as above | `three-dcs-two-servers` |
| 2 | 3: three of three | fill | `three-dcs` |
| 3 | 4: a fourth datacenter | fill | `many-dcs` |

Two servers is skipped: with two, each holds three shards and losing either leaves fewer than
four. Three servers in one building (stage 1, `three-servers`) only if the building is acceptable;
keep the off-site copy until a second building holds data. The three datacenters may share a metro
(three buildings in FRA or AMS).

**Stage 0 to 0+ (disks into the free bays):** have the provider add the disks (5 more 16 TB on the
T640); `azctl server confirm s1` picks the new disks up from the server's report (or `azctl disk
add` by hand); burn-in runs 3 to 4 days at low priority while the server serves; `azctl map plan`,
`azctl map apply`. Backfill moves 5/17 of the shards onto the new disks as local copies, one read
per shard, no network; the fill drops from 70 % to about 49 %.

**Stage 0+ to 1' (two more servers in two more datacenters):**

```sh
azctl server add --name s2 --dc <dc2> --provider <leaseweb|hetzner|colo|other> --public-ip ... --ipmi-addr ... --link-gbit 10 ...
azctl server add --name s3 --dc <dc3> ...    # a 12-disk box with 10 Gbit/s each, in another building each
# boot each as its boot.txt says; azctl server status s2; azctl server confirm s2 (and s3); wait for the burn-in
azctl map rule three-dcs-one-server          # 2 per datacenter, 2 per server, 1 per disk: survives a server or a
                                             # datacenter, or two dead disks
azctl map plan                               # 4 of each chunk's 6 shards leave the first server: as many bytes as
                                             # are stored, about 7 h per 31 TB at 10 Gbit/s
azctl map apply && azctl map progress
```

Rack Rental sells from the Netherlands only, so the other two come from another provider or from
colocation (own, possibly used, hardware; the lower weight of an old disk is set with `azctl disk
weight`). Once every placement group is at 6 of 6 on the new placement, the off-site copy ends:
take `[offsite]` out of the first server's node.toml; the copy is deleted 30 days later, and only
what cannot be rebuilt from the shards (the map, the metadata snapshots, `azctl backup export`)
still goes to a small box.

**Stage 1' to 2, 2 to 3:** one more server per datacenter: `server add --dc <an existing one>`,
boot, confirm, burn-in, then `azctl map rule three-dcs-two-servers` (later `three-dcs`), `map
plan`, `map apply`. From stage 2 on a server holds one shard per placement group: a server outage
or a rolling upgrade needs no substitutes and writes ack at 5 of 6.

**Stage 3 to 4:** `azctl map dc-add <dc4>` (or `server add --dc <dc4>`, which adds it), the
servers there, `azctl map rule many-dcs`; a datacenter lost for good is rebuilt into the others
with full margin.

**What a server outage does per stage:** at stage 0 it is downtime. At stage 1 a server holds two
shards of most groups, so its outage leaves 4 of 6 and writes use substitutes. From stage 1' on a
datacenter dark for 5 minutes makes new chunks go 3 + 3 into the other two (acked at 5, never at
4); they move home when it is back. `pg-at-risk` pages when a group sits at 4 of 6 for an hour.

## A dead server

```sh
azctl status                      # which node, since when
azctl alerts list                 # node-down after 10 min; block-down when the block cannot serve
azctl server status s2            # its last report and check
```

**Stage 0 (the only server):** the service is down until the server is back. First the IPMI /
iDRAC: the console, a power cycle, then the provider's hardware support (remote reboot and
reinstall are part of the T640's contract). The data disks are self-describing and survive a
controller, board or power-supply swap: boot the repaired chassis with the node's own node.toml
(the hard reset above) and the node is back with its data. If the server is lost for good (fire,
theft, the contract): a new server (`server add`, boot, confirm, burn-in, `map apply`), then

```sh
azctl offsite restore --node s1 --wait   # every live object of the copy, written anew through the normal write path
```

at the Storage Box's pace (about 1 Gbit/s: about 3 days at 100 users, 10 for a full server). The
copy loses at most its lag (minutes; `offsite-lag` pages above an hour). Turso holds the map, the
accounts and the disk ledger; `azctl backup restore` if it is gone too.

**A dead disk (every stage):** nothing to do at once. Its placement groups heal into the other
disks' free space (5 to 31 h on the T640, depending on fill and load); `azctl repair status` shows
the ETA. Then `azctl disk replace <serial> --dead`, have the provider swap the drive, and the new
disk goes through admission and burn-in before backfill fills it. A third dead disk before the
first two have healed leaves about 9 % of the groups at 3 of 6: those chunks read as errors, never
wrong bytes, until `azctl offsite repair` brings them back from the copy (`chunks-lost`).

**Stage 1' and later:** the block serves on (readable at 4 of 6; from stage 2 writes ack at 5 of 6
without substitutes). `azctl server remove s2 --force` takes the dead server's disks out of the
map. At stage 1' the rule allows two shards per datacenter, so the lost server's groups cannot
rebuild into the other two datacenters: they read at 4 of 6 until a replacement stands in the same
datacenter (new writes go 3 + 3 after 5 minutes; `dc-loss`), so order it at once. From stage 2 on
the rebuild happens inside the datacenter with full margin. The replacement: `server add --dc <the
same>`, boot, confirm, burn-in, `map apply`. A repaired server with its disks comes back as itself
(the hard reset): its shards are still valid and repair fetches what was written while it was away.

## Sites: where servers stand (§7.14)

```sh
azctl site create --name nl-1 --provider own --location "Rack Rental, Netherlands" --target sx65
azctl site create --name own-rack1 --provider own --location "Berlin, rack 1" --target sx65
azctl site list | site status                  # nodes, blocks, buckets and fill per site; where new buckets go
azctl node set-site n2 --site nl-1 --target sx65
```

A site carries the image its hardware boots and a placement weight for new buckets. `--provider`
knows `hetzner-robot`, `hetzner-cloud` and `own`; it decides only which provider API the Hetzner
commands call, so a server rented anywhere else is `own`. A server's provider, datacenter and costs
for the map and the books come from `server add`. A different rack may need a different image:
probe it, build and publish that target (`azctl build --kernels --images --target <t>`, `release
publish`) before booting there. A block never spans sites.

## Moving to another provider or into colocation without downtime (stage 1' and later)

Shards move with the map: `server add` the new servers in their datacenters, boot, confirm and burn
them in, `azctl map plan` and `map apply` (the rule unchanged when the datacenter count stays),
then `azctl server drain <old>` (its shards move away while it still serves reads), `azctl server
remove <old>` once the drain is published and done, and cancel it. At stage 0 the move is either
the step to stage 1' with the new servers elsewhere and a drain of the first, or a new server and
`azctl offsite restore` (downtime).

Buckets of a block that stays whole (another site's block, the overflow block) move per bucket:

1. `site create ... --target <image>`, publish the image, `block create` the new blocks and boot
   their servers. The new blocks serve like any other; `azctl status` shows them.
2. `azctl site prefer <new site>`: new buckets land there (`site status` shows the placement table;
   `bucket create` without `--block` follows it).
3. `azctl site drain <old site>` prints the plan: which buckets move where. `--move` runs the moves
   (`bucket move`: copy, switch, `PermanentRedirect` from the old block; clients follow at their next
   credential refresh). Writes continue throughout.
4. After 7 days `azctl site drain <old site> --finish` deletes the old copies; `site status` shows
   "0 bucket(s) still here"; cancel the servers.

## Moving a node to another chassis (planned, with its disks)

The node's identity is its node.toml (`<config>/<env>/servers/<name>/`) and its row; the data
disks carry everything else (the shards, the disk indexes, `meta.db`, the Raft log's copy) and are
self-describing by label. Their burn-in markers are this node's, so they stay `In` only under the
same identity. From stage 1' on prefer `server drain`, `server remove` and a new server: no window
of lower redundancy. Otherwise: move the disks, boot the new chassis from the ISO with the node's
own node.toml (its new addresses in `[[net]]` if they are static), wait for `/health`; the node
catches up from the Raft log and repair fetches what was written while it was away. On a Hetzner
Robot server `azctl node move n3 <new server> --boot-disk /dev/sda --keep-data` does this through
the rescue system (`KEEP_DATA=1` in `provision-rescue.sh`); without `--keep-data` the disks are
formatted and refilled from the peers.

At stage 0 the move is downtime for its duration; at stage 1 the block serves within `m` (4 of 6);
from stage 2 on it is routine.

## Adding a disk, swapping a disk

```sh
# add: a free bay (stage 0 to 0+), or a drive the provider swapped in
azctl server confirm s1                        # the server's newest report: the new disk is admitted (enterprise CMR;
                                               # SMR refused) and goes into burn-in
azctl disk add s1 --tag <tag> --capacity-gb 16000   # the same by hand; --weight-milli below 1000 for an old disk
azctl disk life s1                             # burn-in progress (3 to 4 days), then passed
azctl map plan && azctl map apply              # the disk becomes In; backfill fills it with local copies

# swap: drain first, pull afterwards
azctl disk replace <serial>                    # the disk drains: its shards move away while it serves reads; --dead: out at once
azctl disk life s1                             # "draining (..)", then out and safe to pull
# pull the drive, insert the new one: its serial appears in the server's next report and `disk replace`
# has enrolled it (admission, then burn-in)
azctl disk weight <disk> 700                   # an old disk's share; `disk state <disk> new|burn-in|in|draining|out` by hand
```

A disk the monitor flags (SMART 5 / 197 / 198 climbing, read errors, scrub errors, persistent
latency) drains by itself and pages `disk-attention`; `azctl disk life` names the disk, its bay and
serial, and the next command. A disk that dies before its drain ends is the dead-disk case above.

## Moving a bucket (§7.10)

```sh
azctl bucket move d-x --to b3            # switches buckets.block_id and copies; the old block still serves reads, writes get PermanentRedirect
azctl bucket move d-x --to b3 --finish   # after 7 days (or --yes): deletes the old copy
```

Clients pick the new endpoint up at their next credential refresh (the refresh carries the endpoint).

## Overflow on B2 (§7.10, D32)

The overflow block is small VMs in front of remote S3; Hetzner Cloud is the candidate for the VMs
(`--server-type cx32 --location fsn1`).

```sh
azctl overflow up --endpoint https://s3.eu-central-003.backblazeb2.com --bucket azlin-overflow --access-key K --secret-key S [--server-type cx32] [--location fsn1]
azctl overflow drill                      # writes, reads back and deletes test objects; recorded for `trial report`
azctl bucket move <bucket> --to b-overflow --finish
```

## Releases and upgrades

See [RELEASES.md](RELEASES.md): build, prepare, sign, publish, `rollout start|halt|resume|status`,
`rollback`. At stage 0 a rollout costs about a minute of downtime (the one node kexecs); from
stage 2 on it is routine.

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
azctl authority add --authority "LKA Berlin" --legal-basis "§ 100j StPO" --scope "d_x" --deadline <date> [--gag-order]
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
| The server is gone (stage 0: hardware, fire, theft, the provider suspends the account) | the service is down; the off-site copy holds every object up to its lag | the dead-server runbook: a new server at any provider, `azctl offsite restore`; from stage 1' on the other datacenters serve |
| The Storage Box unreachable or full (stage 0) | writes go on, the copy lags; `offsite-lag` pages after an hour | `azctl offsite status --node s1`: fix the box, or point `[offsite]` at another |
| A release is wrong | `azctl rollout halt`; `azctl rollback v1` | then fix forward with a higher version |
| An alert in Discord or the second channel | the notice names the node or block id and the problem | AzCtl's Alerts page or `azctl alerts list`: what to do is next to each; a block that cannot serve: `azctl status b1`, `azctl repair status`, then the dead-server runbook |
| No alert for a while, healthchecks.io says the watcher is down | the cron, the Worker, its Turso token or Turso is gone, or no channel takes notices | `npx wrangler tail --env live` in `iso/azworker/watcher`; `azctl watch --dry-run` shows what it would send |

# Runbooks

How to operate storage v1 at stage 0: one server, 4+2 over its 12 disks, an off-site copy at another
provider. **None of this has run on real hardware yet**: every flow below is proven on the local
stack (process mode, or one QEMU VM with 12 disks) unless it says otherwise; [STATUS.md](../STATUS.md)
says which.

Every command below takes `--env trial|live` (`live` asks for confirmation on anything that changes
the fleet; `--yes` answers it, for scripts) and `--dry-run` on anything that changes something. The
full argument list of every command is in [COMMANDS.md](COMMANDS.md), the JSON each one answers in
[AZCTL-JSON.md](AZCTL-JSON.md). AzCtl (`apps/azctl`) runs the same commands from its pages.

## Daily

```sh
azctl check                   # "is everything OK?": sampled chunks verified on the server, placement groups, SMART, map epochs, the off-site copy; green, amber or red with reasons
azctl alerts list             # the watcher's open alerts with what to do, the mutes, the week's resolved ones
azctl report [--discord]      # the daily report: uptime, errors by kind, repairs, worsening disks, signups, reports, expiries, pending releases
azctl repair status           # the repair backlog by priority (4 of 6 first), bytes left, ETA
azctl disk life               # every disk: burn-in, SMART verdict, drain progress, "safe to remove", the next command
azctl offsite status --node n1   # the off-site copier: its lag, what it copied, the last error
azctl map show                # the published epoch, the draft, the disks by state
azctl logs --since 24h [--level warn] [--node n1] [--raw]
azctl prices show             # the active price ladder and the capacity gate per tier
```

## Alerts

The watcher Worker evaluates the alert rules every 5 minutes (`azctl alerts rules` lists them) and
sends a short notice to Discord and to a second channel: `Azlin warning: node 3 (block 1) stopped
reporting. Open AzCtl.` A notice names only the node or block id and the problem; everything else
is in AzCtl's Alerts page (`azctl alerts list`), read with your own credentials. Lost chunks
(`chunks-lost`), a placement group at 4 of 6 for over an hour (`pg-at-risk`), a dead disk
(`disk-failed`) and an off-site copy that falls behind (`offsite-lag`) are the pages of stage 0;
`azctl alerts rules` lists every rule.

```sh
azctl secrets set live/watcher.discord_webhook ...   # the first channel
azctl secrets set live/watcher.alert_webhook ...     # the second: a plain JSON webhook (ntfy, a Matrix hook, a mail relay)
azctl secrets set live/watcher.alert_second always   # every notice on both (default fallback: the second only when Discord did not take it)
azctl secrets set live/watcher.healthchecks_ping ... # the dead-man switch
azctl secrets set live/watcher.control_token ...     # a Turso database token: turso db tokens create <db> -e 90d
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
azctl secrets set trial/cloudflare.token ...   # DNS and load balancer; zone_id
azctl secrets set trial/watcher.discord_webhook ...  # alerts (see Alerts above)
azctl secrets set trial/watcher.healthchecks_ping ...  # the dead-man's switch
azctl secrets set trial/token-server.webhook_secret ...  # the payment provider's endpoint secret: the
                                               # token server refuses (401) every webhook without it
azctl secrets set trial/token-server.turso_api_token ...  # node tokens: a Turso Platform API token
                                               # (the trial group, db:mint-token); turso_org, turso_database
azctl secrets list | get <name> | edit <file> | rotate <name> | add-recipient <age-pubkey>
azctl secrets push token-server --env trial    # installs the Worker's secrets through Cloudflare's API
                                               # (trial/cloudflare.token and account_id)
azctl secrets push watcher --env trial         # the watcher Worker's (watcher.yaml)
```

**The token Worker in production.**
- **Rate limits:** the Worker's own limit is per isolate. Set Cloudflare rate-limiting
  rules on the token hostname: `/v1/checkout`, `/v1/recovery/*`, `/v1/drives/*/claim` and
  `/v1/drives/*/diagnostics`, about 20 requests per 10 minutes per IP each, action block.
- **Logs:** the Worker writes its errors with `console.error`, naming no drive and no
  checkout. Keep Workers Logs / Logpush off for the token Worker (D37: stored request logs would
  join a checkout's poll and the first refresh by IP and time); `wrangler tail --env live`
  shows them live. Failures of the periodic work also become error events of node 0, which the
  watcher alerts on (`token-server-errors`); the tick's own row in `service_status` lets it alert
  when the upkeep stops (`token-server-stalled`) and before the server's Turso token ends.
- **Seal targets:** the token server and `azctl` seal secrets only to block and node rows a
  master signed, or to the keychain's block key. "nothing sealed for block(s) [..]: no
  master signed their rows" in the log or a page means a `blocks` / `nodes` row was changed in
  Turso, or not signed yet: `azctl secrets status`, then `azctl secrets anchor --all` (signs the
  rows a held generation signed); never sign a row you did not write.
- **The watcher's control-plane alerts**: `cert-expiring:b<id>` (14 days left: `azctl cert
  renew`), `secrets-ending:b<id>` (the next epoch has no sealed secret: `azctl block
  secret-rotate <block>`), `node-token-ending:n<id>` (3 days left: `azctl node token renew`),
  `token-server-errors` (`wrangler tail`), `watcher-token-ending` and
  `token-server-token-ending` (14 days left: a new Turso database token, `turso db tokens create
  <db> -e 90d`, into `<env>/watcher.control_token` or `<env>/token-server.control_token`, then `secrets push`;
  the watcher's reaches only its tables, WATCHER_READS / WATCHER_WRITES in azlin-proto's watcher.rs, as Setup makes it).

## Signed rows: the order of an upgrade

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

The database comes first. A token server whose database is behind the schema it expects
(`schema_meta`) does not read what is not there as "nothing": what it reads from a missing table
or column answers 503, no payment runs an `alter table`, and its tick (hourly) records `schema
behind: <epoch>.<version> < <epoch>.<version>` as an error of the token server, which pages as
`token-server-errors`. `azctl schema apply` is the remedy; the expected version is
`azlin_proto::hrana::SCHEMA_VERSION`, which azctl's `schema::VERSION` is.

`azctl secrets anchor --all` and `azctl secrets rotate token-master` sign every row again too. A row
a node refuses is in its events (`row refused: ...`, `azctl logs --node <n>`).

The token server's own rows (`drive_tokens`, `drives.recovery_pubkey`) carry a token master's MAC . The token server refuses a row without one with a 503 ("not verified yet"; apps
retry), so between the Worker deploy and the rollout a device from before the upgrade cannot refresh;
keep the two close. The rollout's signing adopts the rows from before the signatures and MACs once
and notes it in the keychain (`<env>/rows-adopted`); later signings (rollout, anchor, rotation) sign
and MAC again only rows a generation the keychain holds signed or MAC'd, and print how many they
left (`left`, `token_rows.left` in the JSON). Rows an older release wrote after that
first signing (the order above not kept) are adopted by `AZLIN_ADOPT_ROWS=1 azctl secrets anchor
--all`; do that only when the rows left are explained by the order, since it adopts a Turso writer's
too.

## The issuer keys of a new year

The token server signs period tokens with the blind-RSA keys of the clock's year. The Worker cannot
make keys: before 1 January, add next year's and push them (the older years stay, for the tokens
they signed):

```sh
azctl token keys --file <secrets>/issuer-keys.json --year 2027   # adds 2027's, keeps the rest
azctl secrets push token-server --env live                       # ISSUER_KEYS
```

Without them the Worker keeps issuing with the newest earlier year's keys and logs "ISSUER_KEYS has
no keys for <year>"; `azctl secrets status` shows whether the year is complete.

## Rotating keys (STATUS.md §4.4)

```sh
azctl secrets status                                   # generations, what each node trusts, admin tokens, epochs
azctl secrets rotate token-master --dry-run            # the plan: generation g -> g+1, the blocks, the overlap
azctl secrets rotate token-master --yes                # token server first, then one Turso transaction; effective
                                                       # within a node poll, the old generation works 13 h more;
                                                       # every row is signed again a minute later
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
  generation someone else vouched for with the old master.
- **The admin tokens expire** after 90 days (ENTERPRISE27 B01). Every command that reaches a node
  rotates its token once a third of its life has passed; one that expired anyway (a node nobody
  looked at for two months) is renewed through the token master the next time azctl or AzCtl reaches
  it, so the keychain may ask. The admin port speaks TLS only, with the node's own key, which azctl
  takes from the node's signed `nodes` row: a node with another key never sees the token. Failed
  logins show as `admin_login` events.

## The control plane's certificate is refused

The nodes trust Turso only under the roots compiled in (Amazon Root CA 1-4, Starfield G2). When Turso
moves to another CA, every node refuses it: a `tls_pin` event (sent once the node reaches Turso
again), `control_error` in `/admin/status` naming `[tls] control_roots`, then `turso-stale` and
`node-down`. Nodes keep serving from `control-cache.json` for 24 h.

- Check the new chain (`openssl s_client -connect <db>.turso.io:443 -showcerts`) against what Turso
  announced.
- Fast: give each node the new root in node.toml `[tls] control_roots` (PEM): `node move <node>
  <its server> --keep-data` after adding it to `~/.config/azlin/nodes/<node>.toml`. `--keep-data`
  keeps every disk labelled `azlin-data*` (and `azlin-meta`) and formats only a disk that is
  positively blank: one it cannot identify (a damaged superblock: `xfs_repair` it), one that holds
  somebody else's data, or two with one label stop the run before a byte is written, name the disk
  and say what to do (`wipefs -a` it if it is meant to go).
- Lasting: add the root to `iso/crates/azinit/roots/`, release, and `azctl image push <slug> <version>
  --node <node>` through the admin port while the nodes cannot read Turso.
- The encrypted DNS fallback (Quad9, Cloudflare) has its own `tls_pin` events; the plain fallback still
  answers, and node.toml `dns_fallback` names other servers.

## The first server (stage 0)

Designed and run end to end on the local stack only. The stage-0 server (a rented Dell T640) is the
profile `t640-x86-v4-xfs12disk` (a draft) and boots the x86 image `generic-x86-v1`: `azctl image media
generic-x86-v1 <version> --iso` gives the active image's ISO from the control database, checked against its
signed manifest, which iDRAC mounts as virtual media (UEFI); `node.toml` goes on a second virtual medium, a
small FAT image labelled `AZLINESP`, attached as a USB disk. Its console is iDRAC's virtual console and its
serial-over-LAN (COM2, last on the ISO's command line). Its driver list is from Dell's documentation until
the first boot's capture confirms it (`kernel/probes/`); the provider's answers to the questions in
monetization5 §0.3 item 7 are still open.

1. **Accounts and secrets** (once; `--env trial` on every command, or `azctl config set env trial`):
   - Turso: a database `azlin-trial` in a group of its own; a token for `azctl` (`turso db tokens
     create azlin-trial`); a Platform API token scoped to that group and `db:mint-token` only
     (`turso auth api-tokens mint`): node tokens are minted with it, never from the local seed.
   - Cloudflare: the zone of `azlin.io`, a token with DNS edit; for TLS a delegated challenge zone and
     a token that may write only that zone (step 7).
   - The off-site target: a WebDAV account at another provider than the server's (monetization5 §9.3);
     any server that speaks WebDAV class 1 will do ([OFFSITE.md](OFFSITE.md) says what it needs and how
     to try one).

   ```sh
   azctl init --env trial          # Turso URL (`turso db show azlin-trial`), the ctl token
   azctl secrets init
   azctl secrets set trial/token-server.turso_api_token <platform token>
   azctl secrets set trial/token-server.turso_org <org slug>
   azctl secrets set trial/token-server.turso_database azlin-trial
   azctl secrets set trial/cloudflare.token ...   # and cloudflare.zone_id, cloudflare.account_id
   azctl secrets set trial/offsite.url ...        # and offsite.user, offsite.password: the node's off-site copy and `backup export --offsite`
   azctl --env trial providers add dc1 --type manual   # where the T640 is rented: no API ([PROVIDERS.md](PROVIDERS.md))
   azctl --env trial schema apply
   azctl --env trial map key init  # the operator's map key (keychain); its public half anchors every node
   ```
2. **A release** with the server's image ([RELEASES.md](RELEASES.md)): the server's hardware profile registered
   (`azctl profile register t640-x86-v4-xfs12disk`; a draft until the capture of step 5 confirms it), `azctl
   release prepare v1 --floor v1 --min-from v1`, CI's unsigned image (`gh workflow run iso-image.yml -f tag=v1`),
   then `azctl image import-ci`, `image reproduce`, `image sign`, `image upload`, `image verify` and `image
   activate` with the phone's approval. Until the Developer ID and the paired phone exist only dev images
   can be made, and a release build takes none of them.
3. **Register the server:**
   `azctl server add --name s1 --dc ams1 --profile t640-x86-v4-xfs12disk --provider dc1 --public-ip <ip> --ipmi-addr <idrac> --ipmi-user
   <user> --ipmi-password - --link-gbit 10 --rent 514.00 --boot virtual-media --dry-run`, then without
   `--dry-run`. It writes `node.toml` (with the map key's anchor) and `boot.txt` into
   `<config>/trial/servers/s1/`, keeps the IPMI login in the secrets repo, seals the provider details and the
   costs (for the books), and adds the server to the map draft.
4. **The off-site copy:** `server add` wrote `[offsite]` into that `node.toml` from
   `trial/offsite.url`, `.user` and `.password` (and `.roots` for a target not under DigiCert's roots);
   without them it refused (`--no-offsite` is for a node that keeps no copy; `--offsite` takes the
   target as `backup export --offsite` does, `AZLIN_OFFSITE_*` over the secrets repo). The password
   lives only in node.toml and the secrets repo, never in Turso. Check the section is there before
   making the config image: `grep -A3 '^\[offsite\]' <config>/trial/servers/s1/node.toml`.
5. **Boot it** as `boot.txt` says: node.toml onto a small FAT volume labelled `AZLINESP`, the ISO and that
   volume as the iDRAC's virtual media, boot once from the virtual CD. Within minutes `azctl server status
   s1` shows the hardware report and the configuration check (HBA mode, CMR disks, the SSD, 10 Gbit/s,
   RAM, clock, firewall). The ISO comes from `azctl image media generic-x86-v1 v1 --iso`, which `boot.txt`
   names: read from the control database and checked against its signed manifest. Before the first data:
   run `iso/kernel/probes/capture.sh` on the server, correct the draft profile from it (`azctl profile
   capture`), merge, and register it confirmed.
6. **Disks:** `azctl server confirm s1` takes the admitted disks into the draft and starts their burn-in
   (3-4 days of writes, reads and self-tests; only an empty disk may start one). `azctl disk life s1`
   shows the progress. A disk without a file system: `azctl disk burnin s1 <serial> --format --confirm
   <serial>`.
7. **TLS:** `azctl cert setup --challenge-zone <zone> --dry-run` prints the CAA and CNAME records to make at
   Cloudflare and checks them; `--enable` once they pass. The token Worker then orders each node's own
   certificate and renews it at two thirds of its life.
8. **The map:** `azctl map plan` (what the layout survives, the burn-in gate), then `azctl map apply`
   (signs the draft with the map key and publishes it). The node opens its disks on its next poll.
9. **The token server:** `azctl secrets push token-server --env trial`, then `cd iso/azworker/token && npx
   wrangler deploy --env trial`. Set `MAP_KEYS` among its vars, or it sells nothing. Its cron seals the
   next block-secret epoch, renews every node's Turso token 4 days ahead and renews the certificates.
10. **Prices:** `azctl prices draft seed`, `azctl prices competitors seed`, `azctl prices plan <draft>`,
    `azctl prices apply <draft>` ([PRICES.md](PRICES.md)).
11. **Check:** `azctl check` (green), `azctl offsite status --node n1` (lag in seconds), a test drive
    through the token server, `azctl backup export --offsite` and `azctl backup drill --from <file>`.
12. **The restore drill, before the first real customer.** A backup nobody has restored is a hypothesis.
    This proves both halves (Turso's export and the object copy) on a scratch server, with n1 kept
    intact. It takes about an hour plus the scratch server's boot.

    a. Test data on n1, one object deleted again (the restore must not bring it back):

    ```sh
    azctl --env trial bucket create --name drill-1 --block <n1's block, from `azctl node list`> --quota 1GB
    azctl --env trial key create --bucket drill-1 --expires 7d     # prints the access key id and secret
    export AWS_ACCESS_KEY_ID=<id> AWS_SECRET_ACCESS_KEY=<secret> AWS_DEFAULT_REGION=us-east-1
    E=https://n1.<domain>
    head -c 67108864 /dev/urandom > d1.bin; head -c 1048576 /dev/urandom > d2.bin; echo gone > d3.bin
    md5 -q d1.bin d2.bin > drill.md5   # Linux: md5sum d1.bin d2.bin | cut -d' ' -f1 > drill.md5
    for f in d1.bin d2.bin d3.bin; do aws --endpoint-url $E s3 cp $f s3://drill-1/$f; done
    aws --endpoint-url $E s3 rm s3://drill-1/d3.bin
    ```

    b. Wait until the copy has them: `azctl offsite status --node n1` prints `lag <n> s` with n under 60
       and `last error null`. A lag that keeps growing, or an error, stops the drill: fix the copy first.

    c. Turso's half:

    ```sh
    azctl backup export --offsite
    # turso-trial-<date>.azlb: <n> tables, <rows> rows, <bytes> bytes, copied to https://<box>/azlin/backups/turso-trial-<date>.azlb
    azctl backup drill --from turso-trial-<date>.azlb
    # export of trial made <date>: restores   (and every table line ends in "ok"; exit code 0)
    ```

    d. The scratch server takes n1's place, exactly as after a real loss. Power n1 off first
       (iDRAC: Power Control, Power Off System): the replace fences it, and one server must hold the
       slot. Then register the scratch server as n1's replacement, under n1's name so the endpoint
       stays (a virtual server in its provider's rescue system will do):

    ```sh
    azctl --env trial server add --name n1 --replace n1 --dc <dc> --provider <provider> \
      --profile kvm-x86-v3-virtio --public-ip <scratch ip> --boot rescue --dry-run   # the plan: fence n1, register in its block and slot
    azctl --env trial server add --name n1 --replace n1 --dc <dc> --provider <provider> \
      --profile kvm-x86-v3-virtio --public-ip <scratch ip> --boot rescue
    ```

       n1's old rows are gone (it would refuse S3 if it came back), the new n1 is registered in the
       same block and slot with a row signed by the token master, and the old server's disks are out
       in the map draft. Its node.toml has the same `[offsite]`: the scratch server forms a new
       metadata group, which copies into a directory of its own in the copy
       (`groups/<generation>-<id>/`), so it never touches the lost group's files. Boot it as
       `boot.txt` says, then `azctl server confirm n1` and `azctl map apply`, and `azctl lb sync`
       (n1's name now points at the scratch server's address).

    e. The object half, onto the scratch server, then the read-back through S3:

    ```sh
    azctl --env trial offsite restore --node n1 --wait --yes
    # {"bytes":68157440,"done":2,"failed":[],"state":"done","total":2}
    aws --endpoint-url $E s3 cp s3://drill-1/d1.bin back-d1.bin
    aws --endpoint-url $E s3 cp s3://drill-1/d2.bin back-d2.bin
    aws --endpoint-url $E s3api head-object --bucket drill-1 --key d3.bin   # must fail: 404 Not Found
    md5 -q back-d1.bin back-d2.bin | diff - drill.md5 && cmp d1.bin back-d1.bin && cmp d2.bin back-d2.bin && echo READ-BACK OK
    ```

       Pass: the restore's `state` done, `failed` empty, `done` equal to `total`, `total` the number
       of live objects n1 held (2 when drill-1 is the only bucket with data), `bytes` 67108864 +
       1048576; then both objects come back through the same endpoint with the same bytes and MD5
       (`READ-BACK OK`), and d3 answers 404. A `total` of 3, or a d3 that reads, means the deletion
       was lost: the copy's newest metadata snapshot did not carry it. Then write one more object
       (`aws --endpoint-url $E s3 cp d2.bin s3://drill-1/d4.bin`): `azctl offsite status --node n1`
       shows the copied count grow within a minute, into the new group's directory.

    f. Back onto the stage-0 server, the same way: `azctl server add --name n1 --replace n1 --dc
       <dc> --provider dc1 --profile t640-x86-v4-xfs12disk --public-ip <T640 ip> --boot virtual-media` (the scratch n1 is
       fenced in its turn; the T640's disks are formatted anew), boot it as `boot.txt` says with the
       normal `[offsite]` login, `server confirm n1`, `map apply`, `lb sync`, then step e again: the
       second restore and read-back on the real hardware (it reads the root and the scratch group's
       directory, the newer group first, so d4 comes back too). Clean up: cancel the scratch server,
       `azctl bucket delete drill-1`, the local *.bin files. Write the date and the outputs of c and
       of both e runs into the operator log.

## A disk dies, or shows trouble

```sh
azctl disk life s1                          # the verdict per disk; the five SMART counters that drain a disk
azctl repair status                         # groups at 4 or 5 of 6, heal order, ETA
azctl disk replace <serial> --dry-run       # drain the disk (--dead: out at once) and enrol the new one
```

A dead disk heals into the free space of the other eleven within the repair budgets (monetization5 §9.2);
nothing waits for a new disk. To swap it physically: `disk replace <serial>` (or `--dead`), wait until
`disk life` says "safe to remove: <slot>, serial <serial>", pull it, insert the new disk, then `azctl disk
rescan s1`, `azctl disk burnin s1 <new serial> --format --confirm <new serial>`, `azctl server confirm s1`,
`azctl map plan`, `azctl map apply`.

A disk pulled by mistake (or whose cable came loose) and plugged back is the disk it was: plug it back and
run `azctl disk rescan s1`. init lets go of the dead mount its shut-down XFS left and mounts the disk again;
the node takes it back under its map id once its id file reads and names that disk (an empty mount point
or another disk is never taken for it), its burn-in marker is judged again and its index is kept, taken
from its copy or rebuilt from the needles. Every needle carries its checksum and a deep scrub of the disk
starts at once, so what the pull tore is found and rebuilt. Its groups count it again; what was rebuilt
elsewhere while it was out is deleted as strays. The rescan says "took back disk N" or why not ("not
back: ..."). Only while the map still has the disk in (or draining): once `disk replace --dead` took it
out, it is a new disk (burn-in, a new id). A disk that fails again after its return: `disk replace`.

A disk that still works (worn, or a bigger one in its place): the same `azctl disk replace <serial>`, without
`--dead`. Its data is copied off while it keeps serving; pull it once `disk life` says "safe to remove", then
go on as above with the new disk. AzCtl: Runbooks / Replacing a disk that still works.

## Draining a disk or a server

Taking a working disk or server out on purpose (old, slow, moving). Its data moves while it serves; nothing
is less protected meanwhile.

```sh
azctl disk state <disk> draining     # one disk; or `azctl server drain s1` for every disk of the server
azctl map plan                       # what moves, how long, and whether the other disks have room
azctl map apply                      # the servers move the data in the background
azctl disk life s1                   # the drain's progress, until the disk is drained
azctl disk state <disk> out          # then map plan, map apply; pull it once disk life says "safe to remove"
azctl server remove s1               # a whole server, once its drain was published and has finished
```

At stage 0 the disk drains into the other eleven: `map plan` says when they lack the room. AzCtl: Runbooks /
Emptying a disk or a server.

## Filling the free bays

When the 12 disks reach 70 % (monetization5 §9.2): insert the disks, `azctl disk rescan s1`, then per new
disk `azctl disk burnin s1 <serial> --format --confirm <serial>`, then `azctl server confirm s1`, `azctl map
plan` (the bytes that move and how long) and `azctl map apply`. The servers move the shards in the
background; `azctl map progress` follows it.

## Repair, scrub, compaction

```sh
azctl repair status                         # the backlog
azctl repair now [--disk D | --pg P]        # a pass now, that disk's or group's work first
azctl repair pause --for 4h                 # survey, scrub and health go on; it ends by itself
azctl repair resume
azctl scrub start --disk D [--deep]         # the light round again, or every byte against its hashes
azctl disk compact <disk> --dry-run         # rewrite a disk's volumes while its groups read via parity
```

## The off-site copy and Turso's backup

The node copies every committed object (ciphertext) and its metadata snapshots to the WebDAV target,
minutes behind; `offsite-lag` pages when it falls behind.

```sh
azctl offsite status --node n1
azctl backup export --offsite               # every Turso table, encrypted to the secrets repo's recipients
azctl backup schedule                       # the same every day at envs.<env>.backup_at (03:30), into <config>/backups/<env>
azctl backup drill --from <file>            # restores into a scratch database and compares
azctl offsite repair --node n1 --bucket <b> --key <k>   # an object whose chunks no longer read, from the copy
```

Each export older than `envs.<env>.backup_keep_days` (30 by default) leaves the copy and the
schedule's folder when the next one is made; the newest always stays. AzCtl: Setup / Backups makes one now,
sets the daily one and test-restores the newest.

What is backed up, and how each part comes back:

| What | Copy | Behind by | Comes back by |
|---|---|---|---|
| Objects (ciphertext) and the metadata snapshots | the off-site WebDAV copy at another provider, written by each node | minutes; `offsite-lag` pages past an hour | "Losing the server" (everything); `azctl offsite repair` (one object) |
| The control database (Turso) | every day by the export node(s) node_config `turso_export_nodes` names, into the off-site `backups/`, encrypted to the secrets repo's recipients; `backup export --offsite` makes one by hand | up to a day; `backup-stale` pages past 26 hours | "The control database is lost" below |
| Locked drives moved off the cluster | one offline disk per archive, by hand | - | "Archiving a locked drive" below |

The daily export of the control database runs on the server(s) you name (OFFSITE.md, "The control
database's daily export"): `azctl node-config turso_export_nodes <node id>` (the stage-0 server; two ids,
comma-separated, for two). Within the hour the token server's upkeep seals that node a read-only token of the
whole database (its own token reaches only the nodes' tables), two days long and renewed every day; the node exports once a
day to the off-site `backups/`, encrypted to the operator's keys, and `backup-stale` pages when the newest
export is over 26 hours old. The off-site copy's sidecars, cursor and snapshots are sealed with
`<env>/offsite.key` (in every new node.toml).
Remaining risk: a compromised export node can read the whole control database with its export token (read
only, until the token ends: at most two days). A fenced node's own token reaches the nodes' tables
until it ends, at most 7 days (Turso revokes no single token).

## The control database is lost (Turso lost)

When Turso cannot give the database back: deleted, emptied, corrupted, or the account is gone. A plain
outage is "Turso down" under Outages: wait. Lost for good is everything written after the newest export
(under a day): drives sold and their payments, checkouts, period tokens issued, the servers' reports, and
every device's newest sign-in.

1. **Change nothing.** The servers serve from `control-cache.json` for 24 hours, then writes stop
   (`turso-stale`). No rollout, no `map apply`, no key rotation until step 7.
2. **The export:** the newest of `<config>/backups/live/` and the off-site `backups/`; `azctl backup drill
   --from <file>` must say "restores".
3. **A new database under the same name and organisation**, in the same group. A release image has the
   control URL compiled in (`AZLIN_CONTROL_URL`), and `libsql://<db>-<org>.turso.io` stays the same only
   that way. Delete a damaged one first (`turso db destroy <db>`). Then AzCtl Setup / Control database, "Make
   a new database at Turso", or `turso db create <db> --group <group>` and `azctl init --env live`. (A new
   name needs a release image built with the new URL and every server started from it, as at its first boot;
   the data disks keep their data.)
4. **Load it:** `azctl backup restore --from <file> --into-env live` (it asks; it refuses a database that
   holds rows unless `--force`), then `azctl --env live schema apply`.
5. **The Workers:** a database token for each (`turso db tokens create <db> -e 90d`) into
   `live/token-server.control_token` and `live/watcher.control_token`, then `azctl secrets push
   token-server --env live` and `azctl secrets push watcher --env live` (AzCtl: Setup / Cloud services, Send
   the secrets).
6. **The servers:** their Turso tokens were made for the old database, so the new one refuses them. Give
   each node a fresh one, once per node: `azctl --env live node token give <node>` (AzCtl: Keys, "New
   database token"). It mints the token, records it in `node_tokens` and hands it to the node over its
   admin port, signed with the token master; the token server renews it from then on. Each should then
   report within minutes (`azctl status`, AzCtl Health). A node whose admin port does not answer: write a
   fresh token (`turso db tokens create <db> -e 30d`) as `control_token` into its saved
   `<config>/live/servers/<name>/node.toml`, save its config disk (Setup / Boot media), attach it in place
   of the old one and restart the server.
7. **Trust and the map:** `azctl secrets status`; a server that logs "row refused" gets `azctl secrets anchor
   --all` (the keychain still holds the generations that signed the export's rows). If a `map apply` ran
   after the export, the servers hold a newer epoch than the database: the next `azctl map apply` says so and
   publishes nothing over it. Run it on the computer that applied those epochs (it keeps every epoch it
   published in `<config>/live/maps/` and publishes them again, checked with the map key), then `azctl map
   draft --discard` and make the change again; without them, restore an export made after that `map apply`.
8. **The customers:** a device that refreshed after the export holds a newer token than the restored row;
   its token carries the token master's tag, so the token server takes it and moves the device's token
   family on to it (a `token_reanchored` line in the drive's log). A device added after the export is not
   in the restored database: its owner adds it again from another device or with the recovery kit. Payments
   taken after the export are missing (`azctl payments list` shows what is there): compare with each
   provider's dashboard and settle them by hand.
9. **Then:** `azctl backup export --offsite` at once, and the restore drill (step 12 of "The first server")
   when things are calm.

AzCtl: Runbooks / The control database is lost or damaged.

## Losing the server

Power the lost server off if it still runs, then register the new one in its place: `azctl server add
--name <lost node> --replace <lost node> --dc <dc> --provider <provider> --public-ip <ip> --boot
<virtual-media|rescue>` (any provider; `--dry-run` first shows the plan). It fences the lost node (its
rows go, so it refuses S3, stops copying, and its peers stop trusting it), registers the new server in
the same block and slot with a row the token master signs, and retires the lost server in the map
draft. Boot it as `boot.txt` says, `azctl server confirm`, `azctl map apply`, `azctl lb sync`, then
`azctl offsite restore --node <name> --wait`: every live object of the copy goes through the new
server's normal write path, in the old block, so the buckets answer at the same endpoint again.
Objects written within the copier's lag are lost. With more than one server the peers rebuild the
slot instead of the restore. A restore run again (after one that reported failures) passes over
every key the server has a version of, a deleted one too: a key a client deleted after the first
run stays deleted (the window left is ST-34 in notes/LEDGER.md).

The replacement forms a new metadata group whose object versions restart (they are its Raft log's
indexes). So every group copies into a directory of its own in the copy, `groups/<generation>-<id>/`
(the root holds the groups from before, as generation 0), and never goes on from another group's
cursor (it refuses one, which shows as an off-site error and pages through `offsite-lag`). A
restore reads every group, the newer generation first and the version within one group second, so
the lost group's higher numbers never beat the replacement's. `[offsite] restore_from` in
node.toml starts a restore at one group's directory (and the newer ones), for a copy whose older
groups should not come back. Proven on the process stack (`azctl test chaos --processes`, the
`offsite-replace-drill` scenario), and by the restore drill (step 12 of "The first server") on
real servers.

The same window holds for a third dead disk at stage 0 (a known property, not a fault): a chunk written
seconds before three disks of its group die together, before the copier has read it, exists nowhere else
and is lost; `chunks-lost` pages for it. The window is the copier's lag (`azctl offsite status`: seconds
while it keeps up, the `offsite-lag` alert past an hour), and only chunks of the 9 % of groups that hold
all three dead disks are exposed. Everything older comes back from the copy by itself (the PG engine asks
the copy for the lost chunks).

## Growing past one server

Designed only (P8, after the first 100 users): two more servers in two more datacenters, the rule
changed to at most 2 shards per datacenter, a new map epoch, the off-site copy dropped once the data is
spread (monetization5 §9). `azctl server add --dc <new dc>`, `azctl map rule`, `azctl map plan`, `azctl
map apply`; `azctl server drain` and `server remove` take a server out.

## What renews itself, and what to look at

| What | Ends | Renewed by | Watch |
|---|---|---|---|
| Each node's own certificate | 90 days (Let's Encrypt) | the token Worker's cron, at two thirds of its life | `node-cert-expiring` (14 days left), `cert-renewal-failing`; `azctl cert status` |
| Node Turso tokens | 7 days | the token Worker's cron (4 days ahead); `azctl node token renew` by hand | `node-token-ending` (3 days left); nodes report `azlin::control_token` events from 3 days before the end |
| Block secrets (the credential epochs) | 30-day epochs | the token Worker's cron (the next epoch, sealed ahead); `azctl block secret-rotate` by hand | `secrets-ending`; credentials stop verifying about 60 days after the last sealed epoch |
| The issuer keys of a year | 31 December | by hand, before the new year (above) | `azctl secrets status` |

## Releases and upgrades

See [RELEASES.md](RELEASES.md): build, prepare, sign, publish, `rollout start|halt|resume|status`,
`rollback`.

## A Worker release is wrong (token server, watcher)

The Workers are deployed from AzCtl (Setup / Cloud services: Deploy, this computer's build or a chosen build
folder) or with `wrangler deploy` in `iso/azworker/<worker>`. Every upload is a new version at Cloudflare.

1. **Back to the version before:** Cloudflare's dashboard, Workers & Pages, the Worker, Deployments,
   Rollback (or `npx wrangler rollback --env live` in the Worker's folder). Or in AzCtl: Choose a build… with
   the folder of the build that ran before, then Deploy; keep the folder of every build you deploy.
2. **The database stays as it is.** `schema apply` only adds tables and columns, so the older Worker runs
   on the newer tables. Never undo a table change.
3. **Check:** `azctl check`, the `token-server-errors` alert clears, a test checkout on trial.
4. **Fix forward:** a new build, on trial first, then live.

AzCtl: Runbooks / A cloud service update is wrong.

## Archiving a locked drive (manual, rare)

A drive unpaid past its read-only time (14 days writable after its period, then 90 days read-only, locked
on day 104) is locked by the token server: nothing is read or written, and its files stay on the servers. Moving them off the
cluster is a manual step, for extreme cases only (the cluster needs the space). It keeps **one** copy, on
one offline disk; nothing here deletes a customer's data, and the drive comes back when its owner proves it
is theirs and pays. What the customer is promised, in these words (`azlin_token::policy::unpaid_promise`,
from the contract's constants): "14 days after the paid period ends, the drive becomes read-only. 90 days after
that (day 104), it is locked and its files are moved to one offline copy. Paying restores them." No time of
keeping is promised:
nothing deletes an archive on its own; the operator decides, and wipes a disk by hand.

```sh
azctl archive list                                         # every unpaid drive's timeline; locked ones and their archives
azctl archive export <drive> --to /Volumes/<disk> --dry-run    # then without --dry-run: one file per object, a manifest, a signed summary
azctl archive verify <drive>                               # reads it back: the signature, the manifest, every object's hash
azctl archive release-live <drive> --dry-run               # then without: the live copy goes; the disk is now the only copy
```

Write the disk's name on it and store it safely: it is the only copy. To bring a drive back once its owner
has proved it and paid (`archive list` shows `restore_pending` and names the disk):

```sh
azctl archive import <drive> --from /Volumes/<disk>/<archive folder> --dry-run   # then without: every object written and read back, then the drive opens
```

AzCtl has no archive page yet.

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
clear; `azctl reports show <id>` opens it here. A second operator machine
needs the same keychain entry `<env>/moderation-key`, copied from the first.

## A hacked user (D45)

```sh
azctl incident drive <id>      # lockdowns, restores, member changes, revocations, token reuse, node events naming the bucket
azctl revoke <drive> [--member <m>]   # immediate cut-off; nodes poll revocations within 30 s
```

The user's own lockdown (`POST /v1/drives/{id}/lockdown`) revokes every other device's token family,
freezes deletes for 24 h and lets the owner restore. `azctl incident drive` is the audit trail.

## Chargebacks and SEPA returns (D37, D50)

```sh
azctl payments list                    # the reversals of the last 90 days, open ones first (--all: every kind)
azctl payments show 7                  # the event, its checkout, the mandate's other reversals
azctl payments accept 7 --dry-run      # then --yes: the loss of one period is accepted (the plan's rule)
azctl payments stop-mandate 9 --yes    # a repeat: no more period tokens for that mandate
```

Payment events never name a drive (D37): there is no drive to lock. An unpaid drive turns read-only by
itself when no period token arrives after the grace period. Refunds happen at the payment provider.

## Authority requests (police, prosecutors, courts; D50)

```sh
azctl authority add --authority "LKA Berlin" --legal-basis "§ 100j StPO" --scope "d_x" --deadline 2026-10-20 [--gag-order]
azctl authority list                   # open ones, deadline first; overdue marked
azctl authority show 1                 # the request and what we hold for each id in its scope
azctl authority respond 1 --decision "partially complied" --provided "tier, creation date, status of d_x" --dry-run
```

Hand over only what exists: no names, email addresses, IP logs or payer-drive links are kept (D37), and
contents are end-to-end encrypted. A gag order means the customer is not told. Early deletion happens only
by court order, recorded here; azctl has no command that purges early. Not legal advice (D41).

## Vouchers and cash (D57)

```sh
azctl voucher issue --tier 1TB --months 12 --count 10 --pdf vouchers.pdf
```

## Outages

| What | What happens | What you do |
|---|---|---|
| Turso down | nodes serve from `control-cache.json`; writes stop after 24 h without a refresh (`turso-stale`) | nothing for the first day; `azctl check` reads the servers directly |
| Turso lost or damaged for good | the same, until a new database holds the newest export | "The control database is lost" above |
| Cloudflare down (D36) | names stop resolving once caches expire; clients use their cached node IPs; the watcher stops (healthchecks.io pages); the token server Worker is down, credentials last 6-12 h | nothing immediate; past a few hours "The token server on a VM" below |
| The server's provider suspends the account or the server is lost | nothing serves until a new server runs; the off-site copy at another provider holds the ciphertext and metadata snapshots | "Losing the server" above |
| A release is wrong | `azctl rollout halt`; `azctl rollback v1` | then fix forward with a higher version |
| A Worker release is wrong | the token server or the watcher misbehaves | "A Worker release is wrong" above |
| An alert in Discord or the second channel | the notice names the node or server and the problem | AzCtl's Alerts page or `azctl alerts list`: what to do is next to each; then `azctl check` and `azctl repair status` |
| No alert for a while, healthchecks.io says the watcher is down | the cron, the Worker, its Turso token or Turso is gone, or no channel takes notices | `npx wrangler tail --env live` in `iso/azworker/watcher`; `azctl watch --dry-run` shows what it would send |

### The token server on a VM (Cloudflare down for hours, D36)

The token server's logic is the same crate natively (`azctl token`), so it can run on any machine
that reaches Turso while the Worker cannot run. What it changes: devices refresh their credentials
again (they last 6-12 h without it); signups, public links and the status page stay paused.

Before it is needed (once, and in the drill):
1. A VM at the server provider (`azctl server add` or by hand), with azctl of the running release.
2. The token server's secrets from the secrets repo on it, in files only root reads: the token
   masters (`token-server.token_master`), `issuer-keys.json`, the webhook secret, the map key's anchor.
3. A name for it that does not resolve through Cloudflare: the failover domain at the second DNS
   provider (`lb sync`, `dns_api = cloud`), with its certificate (`azctl cert issue --failover`).
   `azctl token` speaks plain HTTP: a TLS terminator in front of it is the open part of this path.

During the outage:
```sh
azctl token --listen 127.0.0.1:8081 --state /var/lib/azlin-token \
  --control-url libsql://<db>.turso.io --control-token /etc/azlin/token-server.control_token \
  --token-master /etc/azlin/token-master.txt --issuer-keys /etc/azlin/issuer-keys.json \
  --webhook-secret /etc/azlin/webhook-secret.txt \
  --map-key <anchor> --cluster eu1 --base-url https://token.<failover domain>
```
A secret switch takes a file name (use absolute paths: the working directory of a service is not
yours) or the value itself. A name that is not a readable file stops the server; it is never taken
as the secret. `--webhook-secret` takes 24 characters at least.
Then point the token server's name at the VM at the second DNS provider. Devices find it only where
their token URL resolves there (AzDrive keeps one token URL per drive: that half is AzDrive's). When
Cloudflare is back: stop the VM's server first, then move the name back; the Worker's hourly upkeep
goes on from the rows the VM wrote (one Turso, one schema).

The drill (ENTERPRISE27 M56) runs this against trial and is still to be run.


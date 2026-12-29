# azctl command reference

Generated from a built azctl's `--help` by `scripts/gen_commands_md.py`, one section per subcommand; the text
after a section's help block is written by hand and kept by the generator. From `iso/`:
`python3 scripts/gen_commands_md.py target/debug/azctl` regenerates this file, and with `--check` it exits 1 and
names the commands whose help changed when the file is stale.

Every command also takes `--env trial|live` (the default comes from `azctl config`; the local environment is `dev`), `--yes` (answer confirmations; scripted tests only) and `--json` (one JSON document on stdout instead of text: the machine mode the AzCtl GUI drives, specified in [AZCTL-JSON.md](AZCTL-JSON.md)). Every paid or destructive command takes `--dry-run`: it shows the plan and changes nothing. `azctl <command>` and `azctl ctl <command>` are the same.

The node binary has two roles: `azinit` (PID 1 of the image) and `azinit s3d --node-toml <path> [--data-dir <dir>]... [--max-volume-bytes N] [--fast-raft]`; `azctl dev up` starts it for you.

## `azctl`

Azlin Storage: the operator CLI

```
azctl [OPTIONS] <COMMAND>

Commands:
  init           Interactive first-time setup: Turso, keys, secrets repo; secrets go to the OS keychain
  config         Show or change ctl's configuration (`config set secrets.repo <url|path>`)
  schema         Apply `schema/control.sql` to the environment's database
  db             The control plane's databases (`ctl`, `ops`, `accounts`, `biz`): which token opens which
  block          Blocks: create, list, rotate secrets
  node           Nodes: add (seed + node.toml), list
  bucket         Buckets: create, list, set flags, delete
  key            Long-lived S3 keys for third-party tools
  creds          Temporary credentials for a bucket, minted by ctl (tests and curl)
  dev            The local environment: `dev up --processes`, `dev down`, `dev status`, `dev logs`, `dev keys`, test drives, `dev use-local` for the apps on this computer
  test           The test suites: e2e, chaos, sim, kernel, gui, release, differential
  build          Build artifacts (binaries, kernels, images) locally; `build fetch` fills the input cache
  revoke         Revoke a drive or a member at once (nodes poll revocations)
  node-config    Set a runtime knob nodes read on each poll (§7.7 rule 8), e.g. `delete_rate_per_10s 2000`; without arguments, list them (a sealed value shows only its size)
  status         Fleet overview: blocks, nodes, health, repair, capacity, releases (`status b1` for one block)
  logs           Events from Turso; `--node` adds the live ring; `--since 30d` reads the rollups (`--raw` the archives)
  report         The daily report; `--discord` posts it to the webhook
  disks          SMART table for every disk, worst first
  site           Sites (§7.14): where servers stand, which image they boot, placement preference, draining
  disk           A node's disks at runtime (§7.14): status, evacuate one to pull it, rebalance, pick up a new one; and the disks of the cluster map: add, state, weight, replace
  map            The cluster map: show, plan (the dry run), apply (sign and publish), progress, the rule, datacenters, the operator's map key
  server         Servers of the cluster map: add a new one, its hardware report and check, confirm its disks, drain, remove, list
  profile        Hardware profiles (iso/kernel/profiles): capture one from a real server, register the checked-in ones in the control database, list them with their servers
  repair         Repair: `repair <block>` shows a block's progress; `repair now [--disk D|--pg P]`, `pause [--for 4h]`, `resume` and `status` drive the placement-group engine of every server of the map (status: backlog by priority, bytes left, ETA; backfill and home are the rebalancing after a map change)
  check          "Is everything OK?": every server checks a sample of its chunks where they lie (all 6 shards against their hashes, parity recomputed, the chunk's hash) and reports its placement groups; with each server's configuration check, SMART, the map epochs and the off-site copy, one green, amber or red verdict with its reasons. No data leaves the servers
  scrub          Scrub a disk now: the light round again, or a deep run (every byte against its hashes)
  capacity       Fill per block vs the 40 / 50 / 85 % thresholds and the date to order the next block
  connections    Who is connected: drives, members and devices in Turso, each node's open S3 connections, the load balancer's count
  net            DNS (Turso, the Cloudflare zone, the system resolver), reverse DNS, and per node a ping, a TCP connect, /health and the admin port; every probe timed
  speed          Upload and download throughput through each block's endpoint (and with --nodes each node)
  selftest       A test object end to end: put, head, get and blake3, list, delete, gone; every step timed
  reports        Content reports (DSA): list the open ones, decide one
  payments       Chargebacks, SEPA returns and refunds (§18.10): accept a loss, stop a mandate; never a drive
  golive         Whether this environment may take money: Stripe's key and its rights, the webhook address and its events, the publishable key, the tax setting; then the steps only the holder of the account can do
  prices         Price ladders: the active one and every signed version, drafts, the plan, apply (signed with the operator's key, for new customers), a change for existing customers with its notice, the competitor table, the ladder function
  drives         Abuse (CONTRACT ban v1): ban a drive with a grace period, lift a ban, delete the objects behind a reported share link
  archive        The cold archive of drives locked unpaid past their read-only time: the review list (every unpaid drive's timeline and the next step), a locked drive's files to an offline disk and back. Nothing here deletes a customer's data
  finance        Azlin's own VAT (iso/docs/PRICES.md): revenue, the UStVA, the OSS return, the DATEV export, the evidence, the rates, the deadlines, the costs, a projection
  authority      Requests from police, prosecutors and courts (§18.10): record, see what we hold, respond
  audit          The operator's actions (`rollout_log`): every one of the window, newest first
  trace          Find a request id (`<node>-<seq>`) in the node's events and live ring
  locate         Where data lies: an object's chunks, one chunk or a disk's shards - the disk, server and datacenter of every shard, what the nodes hold, the spread against the rule, the off-site copy. The proof, after a test upload, that the data landed apart and is backed up
  watch          The watcher, natively: evaluate the alert rules once (or every --interval seconds) and send the due notices through this machine's channels
  alerts         The watcher's alerts: the open ones with what to do, a test alert, mutes, silences, the rule table. `azctl alert ...` is the same command
  secrets        The secrets repo (D26): age-encrypted YAML per environment, your identity in the keychain
  providers      The environment's providers: each a name you pick, a provider type (`providers types`) and that type's fields; secret fields go to the secrets repo. `providers status` lists their servers next to ours
  lb             The Cloudflare load balancer and DNS (`lb sync` makes Cloudflare match Turso)
  dns            DNS helpers (`dns rdns` sets reverse DNS for every node IP)
  vswitch        The opt-in vSwitch between the block's servers: `vswitch set` (node.toml [vswitch] through each node's admin port, then the signed rows that move the cluster port onto it), `vswitch status`
  firewall       The providers' firewalls in front of the nodes (§7.1): 443 open, 7000 to the block, 9100 and 22 to the operator (`firewall sync --admin-from <cidr>`)
  cert           The block certificate (D13): `cert issue` (Let's Encrypt, DNS-01 at Cloudflare), `renew` (when two thirds of its life are over), `status`, `import` (certbot's or another's)
  release        Releases (§16.2): prepare (commit a tag's release decisions), allow-downgrade, the keys
  image          Release images: import from CI, reproduce, sign, upload, verify, activate, push, media, retire, gc (iso/docs/RELEASES.md)
  pair           Pair a phone in person (a QR code, then the same six digits on both screens); `pair list`, `pair forget <device id>`. Pairing gives no rights: `approvers add` does
  approvers      The phones that approve release images: the list in the control database, and changes to it (signed by two of: this computer's release key, the offline next key, a current approver on its phone)
  operator-card  The card customers add this storage service with in AzDrive, azdrive and the Sync SDK: a signed text with the name, the address of the token server, the storage hosts and the key of the prices
  rollout        Releases to nodes: `rollout start <version>` (canary first, one node per block), halt, resume, status
  rollback       Every node (of one block) back to a published release at once (§7.7 rule 2)
  incident       What happened to one drive: lockdowns, restores, members, revocations, events (§18.6, §18.7)
  link           Public links: block or unblock one for every node (DSA notice and action, §7.8)
  overflow       The overflow block on an external S3 (§7.10): `overflow up` creates it, `overflow drill` proves it
  canary         The storage canary: writes a few objects into its bucket each round and reads back what it and the round before wrote plus a sample of older ones; rounds go into `canary_runs`, which the watcher pages on (`canary-failed`) and watches for silence (`canary-stalled`)
  offsite        The one-server stage's off-site copy: its state, an object's repair from it, a server's restore from it
  backup         Our own encrypted export of Turso (the control plane): make it, drill it, restore it
  verify         Read every object of a bucket end to end and compare with recorded hashes (D49)
  trial          The trial's exit checklist (§7.13)
  voucher        Vouchers for cash by post (D57): codes into Turso, a PDF of QR codes to print
  jwt            Mint an sqld / Turso-style JWT from the environment's signing seed (local sqld only)

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
  -V, --version    Print version
```

### `azctl init`

Interactive first-time setup: Turso, keys, secrets repo; secrets go to the OS keychain

```
azctl init [OPTIONS]

Options:
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --non-interactive  Non-interactive: take AZLIN_TURSO_URL / AZLIN_TURSO_TOKEN from the environment
      --yes              Answer yes to confirmations (scripted tests against a test account only)
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help             Print help
```

### `azctl config`

Show or change ctl's configuration (`config set secrets.repo <url|path>`)

```
azctl config [OPTIONS] <COMMAND>

Commands:
  show  
  set   

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl config show`

```
azctl config show [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl config set`

```
azctl config set [OPTIONS] <KEY> <VALUE>

Arguments:
  <KEY>    
  <VALUE>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

Keys: `env`, `secrets.repo`, `secrets.clone_dir`, `build.<field>`, `ci.repo`, `ci.workflow`,
`envs.<env>.<field>` (`turso_url`, `domain`, `failover_domain`, `failover_dns` (the provider that
keeps the failover domain's zone; unset: the environment's only provider that keeps DNS records),
`cloudflare_zone`, `token_server`, `healthchecks_ping`, `admin_port`, `admin_from`, `dns`, `ntp`,
`node_firewall` (`true` | `false`: whether `node provision` turns the node firewall on; on when unset, and then
`admin_from` is required), `backup_keep_days` (days the older Turso exports stay off site and in `backup export
--dir`, 1 or more; 30 by default), `backup_at` (`HH:MM`: when `backup schedule`'s daily export runs; 03:30 by
default)). Providers are not set here: `azctl providers add|set|remove` (their secret fields go to
the secrets repo).

### `azctl schema`

Apply `schema/control.sql` to the environment's database

```
azctl schema [OPTIONS] <COMMAND>

Commands:
  apply  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl schema apply`

```
azctl schema apply [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl db`

The control plane's databases (`ctl`, `ops`, `accounts`, `biz`): which token opens which

```
azctl db [OPTIONS] <COMMAND>

Commands:
  check-scope  Try every stored token on every database it must NOT open, and say ONE line: `ALL GOOD`, `STOP: <token> opened <database>` or `NOT SPLIT`
  setup        Make the databases the environment lacks, apply each its schema, check every token and probe the group: ONE verdict line and the GROUP-REVOKE line

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl db check-scope`

Try every stored token on every database it must NOT open, and say ONE line: `ALL GOOD`, `STOP: <token> opened <database>` or `NOT SPLIT`

```
azctl db check-scope [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl db setup`

Make the databases the environment lacks, apply each its schema, check every token and probe the group: ONE verdict line and the GROUP-REVOKE line

```
azctl db setup [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl block`

Blocks: create, list, rotate secrets

```
azctl block [OPTIONS] <COMMAND>

Commands:
  create         
  list           
  placement      Where a block's pieces live (every block's when none is named): the datacenter of each slot, the pieces per datacenter, and whether the block survives the loss of one datacenter (production: 4+2 over 3, 2 each)
  secret-rotate  Seal the block secrets for the current and the next epoch (run monthly, or by cron)
  rekey          A new box key for the block (M11; every fence does it): sealed to each of its nodes, and everything sealed to the old key sealed again to it, so a fenced node's copy of the old key opens nothing new
  remote-set     The remote-s3 backend of an overflow block (§7.10): endpoint, bucket and keys (secret sealed)
  order          Order servers at a provider that sells them through its API (§7.9): lists matching products, asks, orders

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl block create`

```
azctl block create [OPTIONS] --name <NAME> --endpoint <ENDPOINT>

Options:
      --env <ENV>            Environment: trial | live (dev commands use their own `dev` environment)
      --name <NAME>          
      --endpoint <ENDPOINT>  
      --yes                  Answer yes to confirmations (scripted tests against a test account only)
      --json                 One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --layout <LAYOUT>      [default: 2+1]
      --backend <BACKEND>    [default: local]
  -h, --help                 Print help
```

#### `azctl block list`

```
azctl block list [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl block placement`

Where a block's pieces live (every block's when none is named): the datacenter of each slot, the pieces per datacenter, and whether the block survives the loss of one datacenter (production: 4+2 over 3, 2 each)

```
azctl block placement [OPTIONS] [BLOCK]

Arguments:
  [BLOCK]  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl block secret-rotate`

Seal the block secrets for the current and the next epoch (run monthly, or by cron)

```
azctl block secret-rotate [OPTIONS] --block <BLOCK>

Options:
      --block <BLOCK>  
      --env <ENV>      Environment: trial | live (dev commands use their own `dev` environment)
      --yes            Answer yes to confirmations (scripted tests against a test account only)
      --json           One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help           Print help
```

#### `azctl block rekey`

A new box key for the block (M11; every fence does it): sealed to each of its nodes, and everything sealed to the old key sealed again to it, so a fenced node's copy of the old key opens nothing new

```
azctl block rekey [OPTIONS] <BLOCK>

Arguments:
  <BLOCK>  

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

`node replace` and `server add --replace` run it after the old node is fenced; run it by hand after a
node left the block any other way. One Turso transaction seals the new key to the block's nodes and seals
again what the old key opened (the epochs' secrets, access keys, the TLS keys, the sealed config); the
keychain keeps the new key as `<env>/box-secret-next` until the transaction is in. A node polling between
the rows may skip one poll's secrets (seconds).

#### `azctl block remote-set`

The remote-s3 backend of an overflow block (§7.10): endpoint, bucket and keys (secret sealed)

```
azctl block remote-set [OPTIONS] --block <BLOCK> --endpoint <ENDPOINT> --bucket <BUCKET> --access-key <ACCESS_KEY> --secret-key <SECRET_KEY>

Options:
      --block <BLOCK>            
      --env <ENV>                Environment: trial | live (dev commands use their own `dev` environment)
      --endpoint <ENDPOINT>      
      --yes                      Answer yes to confirmations (scripted tests against a test account only)
      --bucket <BUCKET>          
      --json                     One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --access-key <ACCESS_KEY>  
      --secret-key <SECRET_KEY>  The secret key, or `-` to read it from stdin (keeps it off the command line)
  -h, --help                     Print help
```

#### `azctl block order`

Order servers at a provider that sells them through its API (§7.9): lists matching products, asks, orders

```
azctl block order [OPTIONS] --type <SERVER_TYPE>

Options:
      --env <ENV>              Environment: trial | live (dev commands use their own `dev` environment)
      --provider <PROVIDER>    The provider (default: the environment's only one that orders servers)
      --type <SERVER_TYPE>     The provider's server type (its product, e.g. what `block order --dry-run` lists)
      --yes                    Answer yes to confirmations (scripted tests against a test account only)
      --json                   One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --locations <LOCATIONS>  
      --count <COUNT>          [default: 3]
      --uplink-10g             
      --ssh-key <SSH_KEY>      
      --dry-run                
  -h, --help                   Print help
```

### `azctl node`

Nodes: add (seed + node.toml), list

```
azctl node [OPTIONS] <COMMAND>

Commands:
  logs              What a node reported to Turso without ssh (REVIEW-INIT I6): its log lines (the kernel's, init's, s3d's), the newest boot's; with --boot its boots (phase, release, slot, upgrade, last error)
  token             The nodes' Turso tokens (§4.9): `node token renew` mints the next one at Turso's Platform API for every node within 4 days of its end (the token server's upkeep does it hourly)
  provision         Provision a provider's server into a block slot: node add, rescue, reset, the script, /health
  move              Move a node to another server keeping its identity (§7.14); --keep-data keeps the moved disks' contents
  set-site          Record which site a node stands at, which image it boots and which datacenter (building) it stands in (as the provider names the building; the failure domain of `block placement`)
  sync-datacenters  Every node's datacenter from the server providers' lists, by IPv4
  strangers         The rows of servers and clusters in the control database that azctl leaves out, because somebody else wrote them or put them back; and the servers and clusters whose rows are gone
  reset             A reset at the node's provider, by node name (software, `--hard` for hardware)
  rescue            Boot a node into the rescue system for manual work
  replace           Provision a new server into a dead node's slot and change the membership
  add               
  list              

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl node logs`

What a node reported to Turso without ssh (REVIEW-INIT I6): its log lines (the kernel's, init's, s3d's), the newest boot's; with --boot its boots (phase, release, slot, upgrade, last error)

```
azctl node logs [OPTIONS] <NODE>

Arguments:
  <NODE>  A node name (n1) or id

Options:
      --boot           The node's boots instead of its lines
      --env <ENV>      Environment: trial | live (dev commands use their own `dev` environment)
      --follow         Keep printing new lines (JSON lines under --json), following the node across reboots
      --yes            Answer yes to confirmations (scripted tests against a test account only)
      --json           One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --since <SINCE>  Only lines of the last <since>: `30m`, `24h`, `7d` or plain seconds
      --level <LEVEL>  Only lines at this level or worse: error, warn, info, debug
      --limit <LIMIT>  At most this many lines (the newest), or boots [default: 500]
  -h, --help           Print help
```

#### `azctl node token`

The nodes' Turso tokens (§4.9): `node token renew` mints the next one at Turso's Platform API for every node within 4 days of its end (the token server's upkeep does it hourly)

```
azctl node token [OPTIONS] <COMMAND>

Commands:
  renew  A fresh 7-day token, sealed into node_tokens, for every node whose newest one ends within 4 days or that has none on record; the nodes take it within 10 minutes
  give   A fresh token for one node, handed to it over its admin API and signed with the token master: for a node whose own token is refused (a database made again, tokens rotated)

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl node token renew`

A fresh 7-day token, sealed into node_tokens, for every node whose newest one ends within 4 days or that has none on record; the nodes take it within 10 minutes

```
azctl node token renew [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl node token give`

A fresh token for one node, handed to it over its admin API and signed with the token master: for a node whose own token is refused (a database made again, tokens rotated)

```
azctl node token give [OPTIONS] <NODE>

Arguments:
  <NODE>  

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

The token is minted as `node token renew` mints it (Turso's Platform API; a local sqld: the JWT seed),
recorded in `node_tokens`, and sent to the node's `POST /admin/control-token` with the token master's
signature, so a node whose own token the database refuses still takes it. After the control database is
made again (RUNBOOKS.md, "The control database is lost"), run it once per node.

#### `azctl node provision`

Provision a provider's server into a block slot: node add, rescue, reset, the script, /health

```
azctl node provision [OPTIONS] --block <BLOCK> --slot <SLOT> <SERVER>

Arguments:
  <SERVER>  The provider's id of the server; with --create, the name of the virtual server to create

Options:
      --env <ENV>              Environment: trial | live (dev commands use their own `dev` environment)
      --provider <PROVIDER>    The server's provider (default: the environment's only server provider)
      --create <CREATE>        Create a virtual server of this type at the provider instead of using a server it has
      --yes                    Answer yes to confirmations (scripted tests against a test account only)
      --json                   One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --location <LOCATION>    Where --create puts it (default: the provider's `location`)
      --block <BLOCK>          
      --slot <SLOT>            
      --name <NAME>            
      --ip <IP>                
      --ipv6 <IPV6>            
      --data-disk <DATA_DISK>  
      --ssh-key <SSH_KEY>      
      --host-key <HOST_KEY>    The rescue system's SSH host key fingerprint (SHA256:...) as the provider's console shows it, when its API names none: node.toml goes only to a rescue system that shows it
      --site <SITE>            The site the server stands at (its profile is the default)
      --profile <PROFILE>      The server's hardware profile (default: the site's or the node's): the active image of its arch is written. A Cloud server's, or a server without a site, is named here [possible values: kvm-x86-v3-virtio, qemu-arm64-v80-virtio, qemu-x86-v1-virtio, t640-x86-v4-xfs12disk]
      --boot-disk <BOOT_DISK>  The disk the image goes to (required for a dedicated server: `lsblk` in the rescue system; /dev/disk/by-id/... is stable). A Cloud server's is /dev/sda
      --no-boot-disk-data      The boot disk holds only the image (default on a dedicated server: the rest of it is azlin-data0)
      --meta-disk <META_DISK>  The server's SSD for the metadata group (formatted azlin-meta, node.toml [meta]; the Raft log mirrored on azlin-data0). Without it the metadata stays on the data disks, mirrored
      --plain-http             Plain HTTP on :9000 until the block's certificate is loaded (before `azctl cert issue`)
      --no-offsite             Write no [offsite] into node.toml (a node that keeps no off-site copy). Without it the secrets repo's <env>/offsite.url, .user and .password are required
      --wipe-labelled          The server held an azlin node before: format its disks that carry a node's label too. Without it the script stops, before it writes, at a disk that carries one (it is another node's unless that node is gone)
      --dry-run                
  -h, --help                   Print help
```

The node's Turso token is minted at Turso's Platform API (`<env>/token-server.turso_*`; a local
sqld: the JWT seed) and its end recorded in `node_tokens`. node.toml serves S3 over TLS on 443
(`[tls]`). `/health` is awaited at the server's IP with the node's name pinned (DNS comes with `lb
sync`).

#### `azctl node move`

Move a node to another server keeping its identity (§7.14); --keep-data keeps the moved disks' contents

```
azctl node move [OPTIONS] <NODE> <NEW_SERVER>

Arguments:
  <NODE>        
  <NEW_SERVER>  The provider's id of the new server; with --create, the name of the virtual server to create

Options:
      --env <ENV>              Environment: trial | live (dev commands use their own `dev` environment)
      --provider <PROVIDER>    The new server's provider (default: the environment's only server provider)
      --create <CREATE>        Create a virtual server of this type at the provider
      --yes                    Answer yes to confirmations (scripted tests against a test account only)
      --json                   One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --location <LOCATION>    Where --create puts it (default: the provider's `location`)
      --site <SITE>            
      --profile <PROFILE>      [possible values: kvm-x86-v3-virtio, qemu-arm64-v80-virtio, qemu-x86-v1-virtio, t640-x86-v4-xfs12disk]
      --ip <IP>                
      --ipv6 <IPV6>            
      --data-disk <DATA_DISK>  
      --boot-disk <BOOT_DISK>  The new server's boot disk (required for a dedicated server, as for `node provision`)
      --no-boot-disk-data      The boot disk holds only the image (default on a dedicated server: the rest of it is azlin-data0)
      --meta-disk <META_DISK>  The new server's metadata SSD (required when the node's node.toml names [meta] dir)
      --keep-data              The data disks were moved or copied (labels azlin-data*): no mkfs, the node catches up from the log
      --wipe-labelled          The new server held an azlin node before: format its disks that carry a node's label too (as for `node provision`). The node's own server needs no flag
      --ssh-key <SSH_KEY>      
      --host-key <HOST_KEY>    The new server's rescue system's SSH host key fingerprint (SHA256:...) as the provider's console shows it, as for `node provision`
      --cancel-old             
      --dry-run                
  -h, --help                   Print help
```

#### `azctl node set-site`

Record which site a node stands at, which image it boots and which datacenter (building) it stands in (as the provider names the building; the failure domain of `block placement`)

```
azctl node set-site [OPTIONS] <NODE>

Arguments:
  <NODE>  

Options:
      --env <ENV>                Environment: trial | live (dev commands use their own `dev` environment)
      --site <SITE>              
      --profile <PROFILE>        [possible values: kvm-x86-v3-virtio, qemu-arm64-v80-virtio, qemu-x86-v1-virtio, t640-x86-v4-xfs12disk]
      --yes                      Answer yes to confirmations (scripted tests against a test account only)
      --datacenter <DATACENTER>  
      --json                     One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help                     Print help
```

#### `azctl node sync-datacenters`

Every node's datacenter from the server providers' lists, by IPv4

```
azctl node sync-datacenters [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl node strangers`

The rows of servers and clusters in the control database that azctl leaves out, because somebody else wrote them or put them back; and the servers and clusters whose rows are gone

```
azctl node strangers [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --remove     Delete the rows that somebody else wrote. No server is cancelled or erased
      --take-back  Take the rows as they are now: for a control database that you set back yourself
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --dry-run    
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl node reset`

A reset at the node's provider, by node name (software, `--hard` for hardware)

```
azctl node reset [OPTIONS] <NODE>

Arguments:
  <NODE>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --hard       
      --dry-run    
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl node rescue`

Boot a node into the rescue system for manual work

```
azctl node rescue [OPTIONS] <NODE>

Arguments:
  <NODE>  

Options:
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --ssh-key <SSH_KEY>  
      --dry-run            
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

#### `azctl node replace`

Provision a new server into a dead node's slot and change the membership

```
azctl node replace [OPTIONS] <OLD> <NEW_SERVER>

Arguments:
  <OLD>         
  <NEW_SERVER>  

Options:
      --env <ENV>              Environment: trial | live (dev commands use their own `dev` environment)
      --provider <PROVIDER>    The new server's provider (default: the environment's only server provider)
      --boot-disk <BOOT_DISK>  The new server's boot disk (`node provision --boot-disk`)
      --yes                    Answer yes to confirmations (scripted tests against a test account only)
      --data-disk <DATA_DISK>  The new server's data disks, once per disk (`node provision --data-disk`; a dedicated server has no default)
      --json                   One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --meta-disk <META_DISK>  The new server's metadata SSD (`node provision --meta-disk`). Without it the metadata stays on the data disks, mirrored
      --wipe-labelled          The new server held an azlin node before: format its disks that carry a node's label too (as for `node provision`). The old node's own server needs no flag
      --cancel-old             
      --dry-run                
  -h, --help                   Print help
```

#### `azctl node add`

```
azctl node add [OPTIONS] --block <BLOCK> --slot <SLOT> --name <NAME> --cluster-addr <CLUSTER_ADDR> --public-url <PUBLIC_URL>

Options:
      --block <BLOCK>                
      --env <ENV>                    Environment: trial | live (dev commands use their own `dev` environment)
      --slot <SLOT>                  
      --yes                          Answer yes to confirmations (scripted tests against a test account only)
      --json                         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --name <NAME>                  
      --cluster-addr <CLUSTER_ADDR>  
      --public-url <PUBLIC_URL>      
      --ipv4 <IPV4>                  
      --ipv6 <IPV6>                  
      --out <OUT>                    Where to write node.toml (default: ./node-<name>.toml)
      --control-url <CONTROL_URL>    Dev builds only: control URL override written into node.toml
      --data-dir <DATA_DIR>          
      --token <TOKEN>                A Turso token for the node (Turso Cloud), or `-` to read it from stdin; local sqld tokens are minted by ctl
      --site <SITE>                  
      --profile <PROFILE>            [possible values: kvm-x86-v3-virtio, qemu-arm64-v80-virtio, qemu-x86-v1-virtio, t640-x86-v4-xfs12disk]
  -h, --help                         Print help
```

#### `azctl node list`

```
azctl node list [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl bucket`

Buckets: create, list, set flags, delete

```
azctl bucket [OPTIONS] <COMMAND>

Commands:
  move    Move a bucket to another block (§7.10): copy, switch, redirect; `--finish` deletes the old copy after 7 days or the bucket's version retention, if longer (`--yes`: earlier). Refused between two blocks of one cluster, and for a bucket with long-lived access keys
  sweep   Finish a bucket move whose sweep is pending (`bucket list` names it; the watcher pages move-sweep-pending; AzCtl: Buckets, Finish move): runs the sweep that brings the old block's late writes and deletes over, once every node of both clusters reads its entries
  create  
  list    
  set     
  delete  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl bucket move`

Move a bucket to another block (§7.10): copy, switch, redirect; `--finish` deletes the old copy after 7 days or the bucket's version retention, if longer (`--yes`: earlier). Refused between two blocks of one cluster, and for a bucket with long-lived access keys

```
azctl bucket move [OPTIONS] --to <TO> <NAME>

Arguments:
  <NAME>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --to <TO>    
      --finish     
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --dry-run    The plan: what would be copied and switched (or deleted with --finish), and what the run would refuse; nothing is changed
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

A move waits, saying why, until every node of both blocks runs a release that reads its Raft entries
(`node_status.raft_protocol` at least 5: DeleteMoved, PutIfMoved), before anything changes and again before its
write freeze. The freeze is its own knob `bucket_move_freeze:<bucket>` (writes are refused 403 `read_only_moving`, the
owner's deletes go on, the bucket row's read-only state is untouched). After the switch the sweep carries the
old block's late writes and deletes over, only onto the mover's own copies; one that is not done after its tries
stays pending in that knob: the command ends with an error naming it, and the next `bucket move <bucket>` (with
`--to` the new block, or `--finish`) runs it again before anything else, as does `azctl bucket sweep <bucket>` (AzCtl: Capacity,
Buckets, Finish move). `bucket list` names the buckets whose sweep is pending, and the watcher pages
`move-sweep-pending` 15 minutes after the freeze. The old copy is not purged while it is pending. The wait covers
every node of each cluster whose published map lists a node of either block (its voters and servers), not only
the two blocks' nodes. A move that stopped in its freeze (azctl ended before the switch) holds the bucket's writes
until `bucket move --to` resumes it; the watcher pages `move-frozen` after an hour.

Two addresses can lead to one cluster. Then the bucket is there once, and the "old copy" is the bucket itself. So
azctl asks the servers before it copies or deletes anything: it starts an upload at one address and asks the
other for it. If the other one knows the upload, or if it gives no answer, the command stops. The published maps
are checked too: a map that this computer has seen and that is gone or older now stops the command. Every file is read
back from the new block and compared before the switch. `--finish` deletes only where the servers themselves say
that the bucket has moved away, and only while the bucket has files at its new place. A sweep that is run again
asks the same, and it stops when the old copy has no file any more: it would delete every file at the new place.

#### `azctl bucket sweep`

Finish a bucket move whose sweep is pending (`bucket list` names it; the watcher pages move-sweep-pending; AzCtl: Buckets, Finish move): runs the sweep that brings the old block's late writes and deletes over, once every node of both clusters reads its entries

```
azctl bucket sweep [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl bucket create`

```
azctl bucket create [OPTIONS] --name <NAME>

Options:
      --env <ENV>
          Environment: trial | live (dev commands use their own `dev` environment)
      --name <NAME>
          
      --block <BLOCK>
          The block; without it the placement rule picks one (most free space, site weights, no draining site)
      --yes
          Answer yes to confirmations (scripted tests against a test account only)
      --json
          One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --quota <QUOTA>
          [default: 100GB]
      --canary
          
      --retention-days <RETENTION_DAYS>
          [default: 14]
  -h, --help
          Print help
```

#### `azctl bucket list`

```
azctl bucket list [OPTIONS]

Options:
      --block <BLOCK>  
      --env <ENV>      Environment: trial | live (dev commands use their own `dev` environment)
      --yes            Answer yes to confirmations (scripted tests against a test account only)
      --json           One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help           Print help
```

#### `azctl bucket set`

```
azctl bucket set [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --env <ENV>
          Environment: trial | live (dev commands use their own `dev` environment)
      --read-only <READ_ONLY>
          [possible values: true, false]
      --canary <CANARY>
          [possible values: true, false]
      --yes
          Answer yes to confirmations (scripted tests against a test account only)
      --json
          One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --quota <QUOTA>
          
      --retention-days <RETENTION_DAYS>
          
  -h, --help
          Print help
```

#### `azctl bucket delete`

```
azctl bucket delete [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl key`

Long-lived S3 keys for third-party tools

```
azctl key [OPTIONS] <COMMAND>

Commands:
  create  
  revoke  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl key create`

```
azctl key create [OPTIONS] --bucket <BUCKET>

Options:
      --bucket <BUCKET>    
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --perms <PERMS>      `rw`, `ro`, or `wo`: adds new objects and does nothing else, for a server that makes backups [default: rw]
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --prefix <PREFIX>    The folder the key is held to, such as `backups/web1/`. Default: the whole bucket, for `wo` the folder `backups/`
      --expires <EXPIRES>  [default: 365d]
      --backup-host <DIR>  Writes `drive.json` and `credentials.json` into this folder for `azdrive login` and prints no secret. A file that is there is never replaced
  -h, --help               Print help
```

#### `azctl key revoke`

```
azctl key revoke [OPTIONS] <ID>

Arguments:
  <ID>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl creds`

Temporary credentials for a bucket, minted by ctl (tests and curl)

```
azctl creds [OPTIONS] --bucket <BUCKET>

Options:
      --bucket <BUCKET>  
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --drive <DRIVE>    [default: d_ctl]
      --yes              Answer yes to confirmations (scripted tests against a test account only)
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --perms <PERMS>    [default: rw]
  -h, --help             Print help
```

### `azctl dev`

The local environment: `dev up --processes`, `dev down`, `dev status`, `dev logs`, `dev keys`, test drives, `dev use-local` for the apps on this computer

```
azctl dev [OPTIONS] <COMMAND>

Commands:
  settings      What the local settings use: every program and folder, where it was found, its version, and what the checks refuse (the CLI's settings are its variables: AZLIN_AZINIT, ...)
  up            
  down          
  status        
  logs          
  node          One node of the running environment: `stop` (SIGTERM; a VM loses power), `kill` (SIGKILL), `start` (with the arguments `up` gave it), `restart`; `add` (no name): one more server joins the v1 store's cluster map (stage 0) with its disks burned in, and the servers move onto it the shards the next map epoch places there (`dev rebalance` shows the moves)
  disk          The running environment's disks: `add` one to a node while it runs, `evacuate` one
  rebalance     How the data moves: per disk and per node the fill, what moved and what is left, the rate, the time to go, and the state (idle, rebalancing, evacuating). `--watch`: a look every `--every` seconds until the moves are done (with --json one document per line)
  replace-node  `node replace` here: a fresh node (in VM mode a 4th VM) takes the slot of `name` and refills it from the peers. `--keep-old`: a planned drain (the old node is drained, keeps running until the newcomer is ready, then stops); without it the old node is stopped first (a dead node)
  add-server    One more server for the v1 store's growth, in datacenter `--dc` (a name the drills and `server adopt` use): a node with the environment's disks per node in the cluster's block at its next free slot (as `server add --block` registers a rented server), in the balancer's pool, started and its disks burned in: it answers S3 for every bucket. It joins the map, and the metadata group, when the operator takes it in: `server adopt <id> --dc <dc>`, `server confirm <id>`, `map apply`
  add-block     A second block next to the running one (scale-up is a new block, §7.3): `--layout 2+1` (three more nodes) or `1+0` (one; a test layout without parity, for a 4th VM)
  keys          What a client needs: the token server, the S3 endpoint and each node, the relay, the control URL, the test drives (their secrets with --show-secrets)
  drive         Test drives at the local token server: `drive create`, `drive delete <id>`
  use-local     Points every Azlin app on this computer at the local environment (the shared Azlin config's endpoints; a copy of the file first)
  use-default   Points the Azlin apps on this computer back where they were before `dev use-local`
  restart       Restarts parts of the running environment with this azctl and the azinit beside it, keeping its state (the drives, the payments, the books): `token`, `sandbox`, `nodes` or `all`. How a running environment takes a rebuild; the payment sandbox starts empty
  stack         The whole local stack: the databases, the relay, the storage and its services, the Workers, the operator's first steps, a check that it works, AzDrive on test profiles (`up`, `down`, `wipe`, `status`, `restart <part>`, `check`, `open-azdrive`)
  open-azdrive  Starts AzDrive of the azul checkout on the local environment (with its own data folder)

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

Testing an app against the local environment (the AzCtl GUI's Local environment page does the same
with buttons): `azctl dev up --processes`, then `azctl dev keys` (endpoints and test drives),
`azctl dev drive create` (a test drive and its S3 key), `azctl dev use-local` (every Azlin app on
this computer uses the local environment from its next start; `azctl dev use-default` goes back),
`azctl dev open-azdrive` (AzDrive of the azul checkout, on its own data folder). `dev up` and
`dev down` print their progress line by line and, under `--json`, answer with an action document
whose result names the endpoints, processes, pids and log files (iso/docs/AZCTL-JSON.md).

#### `azctl dev settings`

What the local settings use: every program and folder, where it was found, its version, and what the checks refuse (the CLI's settings are its variables: AZLIN_AZINIT, ...)

```
azctl dev settings [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl dev up`

```
azctl dev up [OPTIONS]

Options:
      --env <ENV>
          Environment: trial | live (dev commands use their own `dev` environment)
      --processes
          
      --vms
          
      --yes
          Answer yes to confirmations (scripted tests against a test account only)
      --json
          One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --preset <PRESET>
          A starting shape sized for this machine: `single` (one node on the block store), `stage0` (one server whose disks the cluster map places 4+2 over), `cluster` (several servers on the cluster map); the local settings may change their numbers. It sets the nodes, the layout and the disks; one this machine's memory cannot hold is refused
      --nodes <NODES>
          Default: as many as the layout has slots
      --layout <LAYOUT>
          Default: 2+1
      --no-token
          
      --fast-raft
          
      --disks-per-node <DISKS_PER_NODE>
          Default: 2
      --fault-proxy
          Route cluster traffic through the fault proxy (`azctl proxy`) for partition tests
      --canary-release <CANARY_RELEASE>
          The last node reports this release (canary routing, D53)
      --profile <PROFILE>
          VM mode: the VM profile (default: the one of this machine's arch) [possible values: qemu-arm64-v80-virtio, qemu-x86-v1-virtio]
      --dry-run
          The plan: what starts on which ports (nothing starts)
  -h, --help
          Print help
```

#### `azctl dev down`

```
azctl dev down [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --wipe       Delete the state dir too: the database, the nodes' data, the test drives (asks first)
      --dry-run    
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl dev status`

```
azctl dev status [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --quick      Files and pids only, no node asked; a stopped environment answers too
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl dev logs`

```
azctl dev logs [OPTIONS]

Options:
      --env <ENV>      Environment: trial | live (dev commands use their own `dev` environment)
      --node <NODE>    
      --lines <LINES>  [default: 40]
      --yes            Answer yes to confirmations (scripted tests against a test account only)
      --json           One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help           Print help
```

#### `azctl dev node`

One node of the running environment: `stop` (SIGTERM; a VM loses power), `kill` (SIGKILL), `start` (with the arguments `up` gave it), `restart`; `add` (no name): one more server joins the v1 store's cluster map (stage 0) with its disks burned in, and the servers move onto it the shards the next map epoch places there (`dev rebalance` shows the moves)

```
azctl dev node [OPTIONS] <ACTION> [NAME]

Arguments:
  <ACTION>  
  [NAME]    

Options:
      --dc <DC>    `add`: the datacenter the server stands in (default: stage 0's first server's, dev1)
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

`dev node add` works on the v1 store (the `stage0` and `cluster` presets) and is refused on the block store (a node
never joins a block) and when one more server does not fit this machine's memory beside what runs.

#### `azctl dev disk`

The running environment's disks: `add` one to a node while it runs, `evacuate` one

```
azctl dev disk [OPTIONS] <COMMAND>

Commands:
  add       One more disk for a node while it runs: a new directory disk (processes), or a blank disk hot-plugged into its VM through the QEMU monitor (the VMs of a preset). The node picks it up and takes it in as its store does: the block store spreads the node's pieces over its disks; the v1 store burns it in (a VM's blank disk is formatted first) and the next map epoch places shards on it
  evacuate  Everything off a disk: the block store's evacuation on its node, or in the v1 store the next map epoch with the disk draining (its shards are copied away while it serves reads)

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl dev disk add`

One more disk for a node while it runs: a new directory disk (processes), or a blank disk hot-plugged into its VM through the QEMU monitor (the VMs of a preset). The node picks it up and takes it in as its store does: the block store spreads the node's pieces over its disks; the v1 store burns it in (a VM's blank disk is formatted first) and the next map epoch places shards on it

```
azctl dev disk add [OPTIONS] --node <NODE>

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --node <NODE>  
      --size <SIZE>  A VM's new disk: its size (default 4GiB, sparse)
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --dry-run      The plan: the bay, the directory or the image, the monitor's commands
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

##### `azctl dev disk evacuate`

Everything off a disk: the block store's evacuation on its node, or in the v1 store the next map epoch with the disk draining (its shards are copied away while it serves reads)

```
azctl dev disk evacuate [OPTIONS] --node <NODE> --disk <DISK>

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --node <NODE>  
      --disk <DISK>  Its label (`azlin-data3`)
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --dry-run      
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

#### `azctl dev rebalance`

How the data moves: per disk and per node the fill, what moved and what is left, the rate, the time to go, and the state (idle, rebalancing, evacuating). `--watch`: a look every `--every` seconds until the moves are done (with --json one document per line)

```
azctl dev rebalance [OPTIONS]

Options:
      --env <ENV>      Environment: trial | live (dev commands use their own `dev` environment)
      --watch          
      --every <EVERY>  [default: 3]
      --yes            Answer yes to confirmations (scripted tests against a test account only)
      --json           One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help           Print help
```

#### `azctl dev replace-node`

`node replace` here: a fresh node (in VM mode a 4th VM) takes the slot of `name` and refills it from the peers. `--keep-old`: a planned drain (the old node is drained, keeps running until the newcomer is ready, then stops); without it the old node is stopped first (a dead node)

```
azctl dev replace-node [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --keep-old   
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl dev add-server`

One more server for the v1 store's growth, in datacenter `--dc` (a name the drills and `server adopt` use): a node with the environment's disks per node in the cluster's block at its next free slot (as `server add --block` registers a rented server), in the balancer's pool, started and its disks burned in: it answers S3 for every bucket. It joins the map, and the metadata group, when the operator takes it in: `server adopt <id> --dc <dc>`, `server confirm <id>`, `map apply`

```
azctl dev add-server [OPTIONS] --dc <DC>

Options:
      --dc <DC>    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl dev add-block`

A second block next to the running one (scale-up is a new block, §7.3): `--layout 2+1` (three more nodes) or `1+0` (one; a test layout without parity, for a 4th VM)

```
azctl dev add-block [OPTIONS] --name <NAME>

Options:
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --name <NAME>      
      --layout <LAYOUT>  [default: 2+1]
      --yes              Answer yes to confirmations (scripted tests against a test account only)
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help             Print help
```

#### `azctl dev keys`

What a client needs: the token server, the S3 endpoint and each node, the relay, the control URL, the test drives (their secrets with --show-secrets)

```
azctl dev keys [OPTIONS]

Options:
      --env <ENV>     Environment: trial | live (dev commands use their own `dev` environment)
      --show-secrets  
      --yes           Answer yes to confirmations (scripted tests against a test account only)
      --json          One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help          Print help
```

#### `azctl dev drive`

Test drives at the local token server: `drive create`, `drive delete <id>`

```
azctl dev drive [OPTIONS] <COMMAND>

Commands:
  create  A development sign-up at the local token server (no payment) and a long-lived S3 key for its bucket; `dev keys` lists the drive
  delete  Revokes a test drive and its S3 key, deletes its bucket and forgets it

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl dev drive create`

A development sign-up at the local token server (no payment) and a long-lived S3 key for its bucket; `dev keys` lists the drive

```
azctl dev drive create [OPTIONS]

Options:
      --env <ENV>     Environment: trial | live (dev commands use their own `dev` environment)
      --tier <TIER>   [default: 100GB]
      --name <NAME>   [default: "Test drive"]
      --yes           Answer yes to confirmations (scripted tests against a test account only)
      --json          One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --show-secrets  The S3 secret and the drive token in the answer (else masked)
      --dry-run       
  -h, --help          Print help
```

##### `azctl dev drive delete`

Revokes a test drive and its S3 key, deletes its bucket and forgets it

```
azctl dev drive delete [OPTIONS] <ID>

Arguments:
  <ID>  

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl dev use-local`

Points every Azlin app on this computer at the local environment (the shared Azlin config's endpoints; a copy of the file first)

```
azctl dev use-local [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

The shared Azlin config is `$AZLIN_CONFIG`, else `~/.azlin/config.json`. The run sets its
`endpoints` section's `profile` (`local`), `token`, `s3` and (when the environment has one)
`relay`, keeps every other key and section, and copies the file first to
`~/.azlin/config.json.before-local`. It asks before it writes (the plan shows the section before and
after).

#### `azctl dev use-default`

Points the Azlin apps on this computer back where they were before `dev use-local`

```
azctl dev use-default [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl dev restart`

Restarts parts of the running environment with this azctl and the azinit beside it, keeping its state (the drives, the payments, the books): `token`, `sandbox`, `nodes` or `all`. How a running environment takes a rebuild; the payment sandbox starts empty

```
azctl dev restart [OPTIONS] <PART>

Arguments:
  <PART>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl dev stack`

The whole local stack: the databases, the relay, the storage and its services, the Workers, the operator's first steps, a check that it works, AzDrive on test profiles (`up`, `down`, `wipe`, `status`, `restart <part>`, `check`, `open-azdrive`)

```
azctl dev stack [OPTIONS] <COMMAND>

Commands:
  up            Starts the whole local stack in order (the databases, the relay, the storage servers and their services, the Workers), then the operator's first steps (the map key, the price ladder, the secrets repo, a backup drill); `--check` buys storage through the payment sandbox once everything runs. The parts are what Local testing turns on (the CLI: its variables), with `--with` and `--without` on top
  down          Stops every part of the stack; its data stays until the next start
  wipe          Stops every part of the stack and deletes its state: the databases, the servers' data, the keys, the drives, the logs (asks first; --yes does not)
  status        Each part: running, stopped, starting or failed, its address, its pids, its log
  restart       Starts one part of the running stack again, with what it started with: control-db, relay, fault-proxy, storage, load-balancer, local-ca, payment-sandbox, token-server, apps-db, watcher, meet
  check         "Check it works": a purchase through the payment sandbox on the running stack (a card on the sandbox's page, the webhook, the period tokens, a file in and out of the new drive)
  open-azdrive  Starts AzDrive (the Local testing setting, else the one found) as test profile a or b on the running stack: its own data and its secrets in the profile's keyring file, never the login keychain

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl dev stack up`

Starts the whole local stack in order (the databases, the relay, the storage servers and their services, the Workers), then the operator's first steps (the map key, the price ladder, the secrets repo, a backup drill); `--check` buys storage through the payment sandbox once everything runs. The parts are what Local testing turns on (the CLI: its variables), with `--with` and `--without` on top

```
azctl dev stack up [OPTIONS]

Options:
      --env <ENV>
          Environment: trial | live (dev commands use their own `dev` environment)
      --preset <PRESET>
          The storage's starting shape: single, stage0 (the default), cluster; Local testing may change their numbers
      --nodes <NODES>
          A shape of one's own instead of a preset: the servers
      --yes
          Answer yes to confirmations (scripted tests against a test account only)
      --json
          One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --layout <LAYOUT>
          A shape of one's own: k+m
      --disks-per-node <DISKS_PER_NODE>
          A shape of one's own: the data disks per server
      --processes
          
      --vms
          The servers as VMs (QEMU) instead of processes
      --with <WITH>
          Parts to run whatever the settings say, comma-separated (relay,fault-proxy,...)
      --without <WITHOUT>
          Parts to leave out whatever the settings say, comma-separated
      --port-base <PORT_BASE>
          Every port keeps its distance to this one (the control plane's database's), so a second stack with its own state folder runs beside the first
      --token-worker
          The token server as the Worker build (in workerd, through wrangler)
      --token-native
          The token server as azctl's own, which starts at once
      --check
          Buy storage through the payment sandbox once everything runs
      --dry-run
          The plan: each part in order on its port, what is left out and why (nothing starts)
  -h, --help
          Print help
```

##### `azctl dev stack down`

Stops every part of the stack; its data stays until the next start

```
azctl dev stack down [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl dev stack wipe`

Stops every part of the stack and deletes its state: the databases, the servers' data, the keys, the drives, the logs (asks first; --yes does not)

```
azctl dev stack wipe [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl dev stack status`

Each part: running, stopped, starting or failed, its address, its pids, its log

```
azctl dev stack status [OPTIONS]

Options:
      --ask        Ask each part that runs whether it answers (a Worker that builds runs and does not)
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl dev stack restart`

Starts one part of the running stack again, with what it started with: control-db, relay, fault-proxy, storage, load-balancer, local-ca, payment-sandbox, token-server, apps-db, watcher, meet

```
azctl dev stack restart [OPTIONS] <PART>

Arguments:
  <PART>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl dev stack check`

"Check it works": a purchase through the payment sandbox on the running stack (a card on the sandbox's page, the webhook, the period tokens, a file in and out of the new drive)

```
azctl dev stack check [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl dev stack open-azdrive`

Starts AzDrive (the Local testing setting, else the one found) as test profile a or b on the running stack: its own data and its secrets in the profile's keyring file, never the login keychain

```
azctl dev stack open-azdrive [OPTIONS]

Options:
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --profile <PROFILE>  [default: a]
      --dry-run            
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

#### `azctl dev open-azdrive`

Starts AzDrive of the azul checkout on the local environment (with its own data folder)

```
azctl dev open-azdrive [OPTIONS]

Options:
      --azul <AZUL>  The azul checkout (else $AZUL_DIR, else the one this azctl belongs to)
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --dry-run      
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

### `azctl test`

The test suites: e2e, chaos, sim, kernel, gui, release, differential

```
azctl test [OPTIONS] <COMMAND>

Commands:
  purchase      The whole purchase on the running environment through its payment sandbox: a signed ladder, a card checkout, the webhook, the sealed signup, the period tokens, a file on the new drive, a renewal, a monthly plan, a returned debit, a chargeback, a refund, the books
  money         The money flows on the running environment through its payment sandbox: declined cards and their reasons, a renewal at the locked price, the operator's refunds, a provider that hangs, a sanctioned country, and the books recomputed from the journal's own entries
  contract      The token server's contract with AzDrive's Buy storage on the running environment: the options and tiers in the buyer's country and currency, sanctions, the country's method order behind the operator's switches, the payer's details passed through and kept nowhere
  e2e           up, AzDrive profile, metadata-repo profile, multipart, token server, aws s3api, rclone, down
  chaos         The fault catalogue of §16.4 under load, each scenario ending with the invariant table
  soak          Hours of random faults while a checker writes, reads back and verifies every acknowledged object; a JSON report with the verdict (`local/drills/` reads it)
  gui           The azul apps' own end-to-end suites (token, azcloud, azmail) against the running cluster
  differential  The same random operations against our cluster, s3s-fs and MinIO (§16.5)
  s3tests       The Ceph s3-tests subset (tests/s3tests-subset.txt) with pytest against the dev cluster
  warp          MinIO's warp benchmark against the running environment
  overflow      The overflow block (remote-s3 against s3s-fs as the object storage's stand-in) and bucket move
  providers     The commands that call a provider's API, against the recorded fixtures (no live API)
  cli           Every operator command against the dev environment: exit codes and a line of output each
  client        The AzDrive client crate (`crates/azlin-client`) against the running environment (processes or `dev up --vms`)
  kernel        Boot every built kernel target in QEMU to /health, check size, config, DHCP, disks, power button

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl test purchase`

The whole purchase on the running environment through its payment sandbox: a signed ladder, a card checkout, the webhook, the sealed signup, the period tokens, a file on the new drive, a renewal, a monthly plan, a returned debit, a chargeback, a refund, the books

```
azctl test purchase [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --quick      Only the first purchase: the ladder, the card, the webhook, the period tokens and a file on the new drive (the readiness check of local/fullsim.sh)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl test money`

The money flows on the running environment through its payment sandbox: declined cards and their reasons, a renewal at the locked price, the operator's refunds, a provider that hangs, a sanctioned country, and the books recomputed from the journal's own entries

```
azctl test money [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl test contract`

The token server's contract with AzDrive's Buy storage on the running environment: the options and tiers in the buyer's country and currency, sanctions, the country's method order behind the operator's switches, the payer's details passed through and kept nowhere

```
azctl test contract [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl test e2e`

up, AzDrive profile, metadata-repo profile, multipart, token server, aws s3api, rclone, down

```
azctl test e2e [OPTIONS]

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --processes    
      --vms          
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --no-up        Run against an already running environment (no up/down)
      --keep         Keep the environment running afterwards
      --only <ONLY>  Only these suites (azdrive, metadata, multipart, token, shares, isolation, burglar, aws, rclone, images)
  -h, --help         Print help
```

#### `azctl test chaos`

The fault catalogue of §16.4 under load, each scenario ending with the invariant table

```
azctl test chaos [OPTIONS]

Options:
      --env <ENV>            Environment: trial | live (dev commands use their own `dev` environment)
      --processes            
      --vms                  
      --yes                  Answer yes to confirmations (scripted tests against a test account only)
      --json                 One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --scenario <SCENARIO>  One scenario by name (see --list)
      --list                 
      --random               Let the nemesis pick scenarios for --minutes with --seed
      --minutes <MINUTES>    [default: 10]
      --seed <SEED>          [default: 1]
      --replay <REPLAY>      Replay the schedule of this seed (same as --random --seed)
      --quick                The quick subset with short holds (CI)
      --store                The v1 store's catalogue (stage 0: one server, 4+2 over 12 disks) instead of the block store's; scenarios whose features the node lacks are listed as pending
      --layout <LAYOUT>      [default: 2+1]
      --no-dns               VM mode without DNS (M1)
      --fault-proxy          Start the environment with the fault proxy (partition, latency, loss scenarios)
      --no-up                Run against an already running environment (no up/down)
      --keep                 
  -h, --help                 Print help
```

#### `azctl test soak`

Hours of random faults while a checker writes, reads back and verifies every acknowledged object; a JSON report with the verdict (`local/drills/` reads it)

```
azctl test soak [OPTIONS]

Options:
      --env <ENV>
          Environment: trial | live (dev commands use their own `dev` environment)
      --minutes <MINUTES>
          [default: 60]
      --seed <SEED>
          [default: 1]
      --yes
          Answer yes to confirmations (scripted tests against a test account only)
      --json
          One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --window-minutes <WINDOW_MINUTES>
          Minutes per checker window (each with its own keys and CAS history) [default: 10]
      --faults-per-hour <FAULTS_PER_HOUR>
          [default: 20]
      --no-faults
          No chaos monkey: the load alone
      --heavy
          More workers and small objects (the OOM drill)
      --budget <BUDGET>
          Bytes the checker may write over the run [default: 2GB]
      --report <REPORT>
          Where the JSON report goes
      --no-up
          Run against the running environment; else a stage-0 one is started in process mode
      --keep
          
  -h, --help
          Print help
```

#### `azctl test gui`

The azul apps' own end-to-end suites (token, azcloud, azmail) against the running cluster

```
azctl test gui [OPTIONS]

Options:
      --azul <AZUL>  The azul checkout (else $AZUL_DIR, else the one this azctl belongs to)
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --only <ONLY>  Only these suites (token, azcloud, azmail)
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

#### `azctl test differential`

The same random operations against our cluster, s3s-fs and MinIO (§16.5)

```
azctl test differential [OPTIONS]

Options:
      --env <ENV>           Environment: trial | live (dev commands use their own `dev` environment)
      --processes           
      --ops <OPS>           [default: 2000]
      --yes                 Answer yes to confirmations (scripted tests against a test account only)
      --json                One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --seed <SEED>         [default: 1]
      --no-up               
      --require-references  Every reference server must start (the nightly): a run against one reference whose known differences excuse the most is no comparison (a missing one fails instead of being skipped)
  -h, --help                Print help
```

#### `azctl test s3tests`

The Ceph s3-tests subset (tests/s3tests-subset.txt) with pytest against the dev cluster

```
azctl test s3tests [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --processes  
      --no-up      
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl test warp`

MinIO's warp benchmark against the running environment

```
azctl test warp [OPTIONS]

Options:
      --env <ENV>            Environment: trial | live (dev commands use their own `dev` environment)
      --processes            
      --duration <DURATION>  [default: 1m]
      --yes                  Answer yes to confirmations (scripted tests against a test account only)
      --json                 One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --mode <MODE>          [default: mixed]
      --baseline <BASELINE>  The baseline file: the run fails below 80% of the median of its last passing runs, and a passing run is added to it
  -h, --help                 Print help
```

#### `azctl test overflow`

The overflow block (remote-s3 against s3s-fs as the object storage's stand-in) and bucket move

```
azctl test overflow [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --processes  
      --no-up      
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl test providers`

The commands that call a provider's API, against the recorded fixtures (no live API)

```
azctl test providers [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --no-up      
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl test cli`

Every operator command against the dev environment: exit codes and a line of output each

```
azctl test cli [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --no-up      
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl test client`

The AzDrive client crate (`crates/azlin-client`) against the running environment (processes or `dev up --vms`)

```
azctl test client [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --iroh       Also run the "S3 over iroh" test (needs `azinit` and the crate built with the `iroh` feature)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl test kernel`

Boot every built kernel target in QEMU to /health, check size, config, DHCP, disks, power button

```
azctl test kernel [OPTIONS]

Options:
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --profile <PROFILE>  Profiles to boot, or `all` (default: every VM profile whose image's kernel is in out/); any checked-in profile boots its arch's image with its own consoles (t640-x86-v4-xfs12disk: COM2)
      --keep               
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

### `azctl build`

Build artifacts (binaries, kernels, images) locally; `build fetch` fills the input cache

```
azctl build [OPTIONS] [COMMAND]

Commands:
  fetch         Download every pinned input into the cache (vendored crates, kernel, Limine, Zig, sqld, Debian)
  check-inputs  Newer kernel of the pinned series, kernel CVEs in compiled files, other pinned inputs (§8.4)
  bump-kernel   Download and verify a kernel release and rewrite the pin everywhere (the daily job's PR)

Options:
      --env <ENV>       Environment: trial | live (dev commands use their own `dev` environment)
      --yes             Answer yes to confirmations (scripted tests against a test account only)
      --json            One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --all             
      --host            
      --image-binaries  
      --kernels         
      --images          
      --offline         
      --release         
      --image <IMAGE>   The image lines to build (`generic-x86-v1`, `generic-arm64-v80`; default: both). Each carries every profile of its arch
  -h, --help            Print help
```

#### `azctl build fetch`

Download every pinned input into the cache (vendored crates, kernel, Limine, Zig, sqld, Debian)

```
azctl build fetch [OPTIONS]

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --only <ONLY>  Comma-separated input names (kernel, limine, zig, sqld, crates, image, s3s-fs, minio, warp)
      --sync         Also mirror the cache into the build-cache bucket
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

#### `azctl build check-inputs`

Newer kernel of the pinned series, kernel CVEs in compiled files, other pinned inputs (§8.4)

```
azctl build check-inputs [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --kernel     
      --cves       
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --all        
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl build bump-kernel`

Download and verify a kernel release and rewrite the pin everywhere (the daily job's PR)

```
azctl build bump-kernel [OPTIONS] [VERSION]

Arguments:
  [VERSION]  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl revoke`

Revoke a drive or a member at once (nodes poll revocations)

```
azctl revoke [OPTIONS] <DRIVE>

Arguments:
  <DRIVE>  

Options:
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --member <MEMBER>  
      --dry-run          Show what would be revoked; change nothing
      --yes              Answer yes to confirmations (scripted tests against a test account only)
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help             Print help
```

### `azctl node-config`

Set a runtime knob nodes read on each poll (§7.7 rule 8), e.g. `delete_rate_per_10s 2000`; without arguments, list them (a sealed value shows only its size)

```
azctl node-config [OPTIONS] [KEY] [VALUE]

Arguments:
  [KEY]    
  [VALUE]  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl status`

Fleet overview: blocks, nodes, health, repair, capacity, releases (`status b1` for one block)

```
azctl status [OPTIONS] [BLOCK]

Arguments:
  [BLOCK]  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl logs`

Events from Turso; `--node` adds the live ring; `--since 30d` reads the rollups (`--raw` the archives)

```
azctl logs [OPTIONS]

Options:
      --env <ENV>      Environment: trial | live (dev commands use their own `dev` environment)
  -f, --follow         
      --node <NODE>    
      --yes            Answer yes to confirmations (scripted tests against a test account only)
      --json           One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --level <LEVEL>  
      --since <SINCE>  [default: 24h]
      --raw            
  -h, --help           Print help
```

### `azctl report`

The daily report; `--discord` posts it to the webhook

```
azctl report [OPTIONS]

Options:
      --discord    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl disks`

SMART table for every disk, worst first

```
azctl disks [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl site`

Sites (§7.14): where servers stand, which image they boot, placement preference, draining

```
azctl site [OPTIONS] <COMMAND>

Commands:
  create   Register a site: a provider's location or our own rack, with the image its servers boot
  list     
  status   Sites, their nodes, blocks, buckets and fill, pending moves, and where new buckets go
  set      
  prefer   "We now prefer these servers": this site gets --weight, every other site at most --others
  drain    Plans a site's drain, changing nothing; --move marks the site draining (no new buckets) and moves its buckets to the best other block, --finish deletes the old copies. --dry-run plans whatever else is given
  undrain  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl site create`

Register a site: a provider's location or our own rack, with the image its servers boot

```
azctl site create [OPTIONS] --name <NAME> --provider <PROVIDER> --profile <PROFILE>

Options:
      --env <ENV>            Environment: trial | live (dev commands use their own `dev` environment)
      --name <NAME>          
      --provider <PROVIDER>  The provider of the site's servers (`azctl providers list`), or own for our own rack
      --yes                  Answer yes to confirmations (scripted tests against a test account only)
      --json                 One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --location <LOCATION>  
      --profile <PROFILE>    The hardware profile of the servers at this site: a checked-in profile, registered in the control database (`azctl profile register`) [possible values: kvm-x86-v3-virtio, qemu-arm64-v80-virtio, qemu-x86-v1-virtio, t640-x86-v4-xfs12disk]
      --weight <WEIGHT>      Placement preference for new buckets (0 = never) [default: 100]
      --notes <NOTES>        
  -h, --help                 Print help
```

#### `azctl site list`

```
azctl site list [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl site status`

Sites, their nodes, blocks, buckets and fill, pending moves, and where new buckets go

```
azctl site status [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl site set`

```
azctl site set [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --env <ENV>            Environment: trial | live (dev commands use their own `dev` environment)
      --weight <WEIGHT>      
      --profile <PROFILE>    [possible values: kvm-x86-v3-virtio, qemu-arm64-v80-virtio, qemu-x86-v1-virtio, t640-x86-v4-xfs12disk]
      --yes                  Answer yes to confirmations (scripted tests against a test account only)
      --json                 One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --provider <PROVIDER>  
      --location <LOCATION>  
      --notes <NOTES>        
  -h, --help                 Print help
```

#### `azctl site prefer`

"We now prefer these servers": this site gets --weight, every other site at most --others

```
azctl site prefer [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --weight <WEIGHT>  [default: 200]
      --others <OTHERS>  [default: 50]
      --yes              Answer yes to confirmations (scripted tests against a test account only)
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help             Print help
```

#### `azctl site drain`

Plans a site's drain, changing nothing; --move marks the site draining (no new buckets) and moves its buckets to the best other block, --finish deletes the old copies. --dry-run plans whatever else is given

```
azctl site drain [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --move       
      --finish     
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --dry-run    
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl site undrain`

```
azctl site undrain [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl disk`

A node's disks at runtime (§7.14): status, evacuate one to pull it, rebalance, pick up a new one; and the disks of the cluster map: add, state, weight, replace

```
azctl disk [OPTIONS] <COMMAND>

Commands:
  status        The node's disks: fill, failed, evacuating, evacuations and the last rebalance
  life          Every data disk as its node sees it (signed rows in Turso): burn-in progress, SMART, the monitoring verdict, drain progress, "safe to remove: <slot>, serial <serial>", and the next command for each
  burnin        Burn a disk in: 3 to 4 days of writes, reads and self-tests before it may take data. It overwrites the disk's free space: confirm by typing its serial (`--confirm`)
  burnin-abort  Stop a disk's burn-in (it stays untested)
  evacuate      Move every piece off a disk so it can be pulled (progress in `disk status`)
  rebalance     Spread the pieces over the disks evenly (after adding a disk)
  rescan        Pick up disks that appeared since boot (`azlin-data*` labels; init mounts them)
  add           Add a disk to a server of the map draft by its tag (`New`; burn-in follows). `server confirm` adds the reported disks itself; this is for a disk added by hand
  state         Set a map disk's state in the draft: new, burn-in, in, draining, out (`in` needs a passed burn-in, checked by `map plan`)
  weight        Set a map disk's weight in the draft (1000 = its full share for its capacity)
  replace       Replace the disk with this serial: it drains (`--dead`: out at once) and the new disk in the server's newest report is enrolled (admission, then burn-in)
  compact       Take a map disk out of service and rewrite its volumes (fragmentation cleanup): its groups are read via parity and written to substitutes meanwhile; refused unless every group is whole. `--abort` brings it back at once

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl disk status`

The node's disks: fill, failed, evacuating, evacuations and the last rebalance

```
azctl disk status [OPTIONS] <NODE>

Arguments:
  <NODE>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl disk life`

Every data disk as its node sees it (signed rows in Turso): burn-in progress, SMART, the monitoring verdict, drain progress, "safe to remove: <slot>, serial <serial>", and the next command for each

```
azctl disk life [OPTIONS] [NODE]

Arguments:
  [NODE]  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl disk burnin`

Burn a disk in: 3 to 4 days of writes, reads and self-tests before it may take data. It overwrites the disk's free space: confirm by typing its serial (`--confirm`)

```
azctl disk burnin [OPTIONS] <NODE> <DISK>

Arguments:
  <NODE>  
  <DISK>  The disk's label, tag, serial or kernel name

Options:
      --confirm <CONFIRM>  The disk's serial (or tag), typed: the confirmation of the wipe
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --format             The disk is blank (a new disk without a file system): the node formats it as its next data disk first
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --dry-run            
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

#### `azctl disk burnin-abort`

Stop a disk's burn-in (it stays untested)

```
azctl disk burnin-abort [OPTIONS] <NODE> <DISK>

Arguments:
  <NODE>  
  <DISK>  

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl disk evacuate`

Move every piece off a disk so it can be pulled (progress in `disk status`)

```
azctl disk evacuate [OPTIONS] <NODE> <DISK>

Arguments:
  <NODE>  
  <DISK>  

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl disk rebalance`

Spread the pieces over the disks evenly (after adding a disk)

```
azctl disk rebalance [OPTIONS] <NODE>

Arguments:
  <NODE>  

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl disk rescan`

Pick up disks that appeared since boot (`azlin-data*` labels; init mounts them)

```
azctl disk rescan [OPTIONS] <NODE>

Arguments:
  <NODE>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl disk add`

Add a disk to a server of the map draft by its tag (`New`; burn-in follows). `server confirm` adds the reported disks itself; this is for a disk added by hand

```
azctl disk add [OPTIONS] --tag <TAG> --capacity-gb <CAPACITY_GB> <SERVER>

Arguments:
  <SERVER>  

Options:
      --env <ENV>                    Environment: trial | live (dev commands use their own `dev` environment)
      --tag <TAG>                    
      --capacity-gb <CAPACITY_GB>    
      --yes                          Answer yes to confirmations (scripted tests against a test account only)
      --json                         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --weight-milli <WEIGHT_MILLI>  [default: 1000]
      --cluster <CLUSTER>            [default: eu1]
      --dry-run                      
  -h, --help                         Print help
```

#### `azctl disk state`

Set a map disk's state in the draft: new, burn-in, in, draining, out (`in` needs a passed burn-in, checked by `map plan`)

```
azctl disk state [OPTIONS] <DISK> <STATE>

Arguments:
  <DISK>   
  <STATE>  

Options:
      --cluster <CLUSTER>  [default: eu1]
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --dry-run            
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

#### `azctl disk weight`

Set a map disk's weight in the draft (1000 = its full share for its capacity)

```
azctl disk weight [OPTIONS] <DISK> <WEIGHT_MILLI>

Arguments:
  <DISK>          
  <WEIGHT_MILLI>  

Options:
      --cluster <CLUSTER>  [default: eu1]
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --dry-run            
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

#### `azctl disk replace`

Replace the disk with this serial: it drains (`--dead`: out at once) and the new disk in the server's newest report is enrolled (admission, then burn-in)

```
azctl disk replace [OPTIONS] <SERIAL>

Arguments:
  <SERIAL>  

Options:
      --dead               
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --cluster <CLUSTER>  [default: eu1]
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --dry-run            
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

#### `azctl disk compact`

Take a map disk out of service and rewrite its volumes (fragmentation cleanup): its groups are read via parity and written to substitutes meanwhile; refused unless every group is whole. `--abort` brings it back at once

```
azctl disk compact [OPTIONS] <DISK>

Arguments:
  <DISK>  

Options:
      --abort              
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --cluster <CLUSTER>  [default: eu1]
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --dry-run            
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

### `azctl map`

The cluster map: show, plan (the dry run), apply (sign and publish), progress, the rule, datacenters, the operator's map key

```
azctl map [OPTIONS] <COMMAND>

Commands:
  show      The published epoch, the draft and the servers with their disks by state
  init      Start a draft (on top of the published epoch, or the first epoch with `--rule`)
  rule      Set the draft's rule: one-server, three-servers, three-dcs-one-server, three-dcs-two-servers, three-dcs, many-dcs
  dc-add    Add a datacenter to the draft
  plan      The dry run of the draft: the moves, the bytes and the time, what the layout survives, the burn-in gate
  apply     Sign the draft with the map key and publish it into cluster_maps
  progress  How far the newest epoch has spread over the nodes
  draft     The draft file: `--discard` throws it away
  key       The operator's map key: init, show (the anchor for node.toml), rotate

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl map show`

The published epoch, the draft and the servers with their disks by state

```
azctl map show [OPTIONS]

Options:
      --cluster <CLUSTER>  [default: eu1]
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

#### `azctl map init`

Start a draft (on top of the published epoch, or the first epoch with `--rule`)

```
azctl map init [OPTIONS]

Options:
      --cluster <CLUSTER>  [default: eu1]
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --rule <RULE>        [default: one-server]
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

#### `azctl map rule`

Set the draft's rule: one-server, three-servers, three-dcs-one-server, three-dcs-two-servers, three-dcs, many-dcs

```
azctl map rule [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --cluster <CLUSTER>  [default: eu1]
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

#### `azctl map dc-add`

Add a datacenter to the draft

```
azctl map dc-add [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --metro <METRO>      [default: ""]
      --cluster <CLUSTER>  [default: eu1]
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

#### `azctl map plan`

The dry run of the draft: the moves, the bytes and the time, what the layout survives, the burn-in gate

```
azctl map plan [OPTIONS]

Options:
      --cluster <CLUSTER>      [default: eu1]
      --env <ENV>              Environment: trial | live (dev commands use their own `dev` environment)
      --link-mbps <LINK_MBPS>  The link speed to estimate with, Mbit/s (default: 10 Gbit/s at 80 %)
      --yes                    Answer yes to confirmations (scripted tests against a test account only)
      --json                   One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help                   Print help
```

#### `azctl map apply`

Sign the draft with the map key and publish it into cluster_maps

```
azctl map apply [OPTIONS]

Options:
      --cluster <CLUSTER>        [default: eu1]
      --env <ENV>                Environment: trial | live (dev commands use their own `dev` environment)
      --link-mbps <LINK_MBPS>    
      --yes                      Answer yes to confirmations (scripted tests against a test account only)
      --dry-run                  
      --json                     One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --dev-skip-burnin          The dev environment's process-mode disks have no burn-in: skip the gate there
      --draft-hash <DRAFT_HASH>  The `draft_hash` of the plan that was confirmed: another draft is refused
  -h, --help                     Print help
```

#### `azctl map progress`

How far the newest epoch has spread over the nodes

```
azctl map progress [OPTIONS]

Options:
      --cluster <CLUSTER>  [default: eu1]
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

#### `azctl map draft`

The draft file: `--discard` throws it away

```
azctl map draft [OPTIONS]

Options:
      --discard    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl map key`

The operator's map key: init, show (the anchor for node.toml), rotate

```
azctl map key [OPTIONS] <COMMAND>

Commands:
  init    A first map key in this keychain and its root row in map_keys
  show    The current key's generation and its anchor (`[map] keys` in node.toml)
  rotate  The next generation, vouched for by the current key; the current map is re-signed with it as the next epoch

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl map key init`

A first map key in this keychain and its root row in map_keys

```
azctl map key init [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl map key show`

The current key's generation and its anchor (`[map] keys` in node.toml)

```
azctl map key show [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl map key rotate`

The next generation, vouched for by the current key; the current map is re-signed with it as the next epoch

```
azctl map key rotate [OPTIONS]

Options:
      --cluster <CLUSTER>  [default: eu1]
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

### `azctl server`

Servers of the cluster map: add a new one, its hardware report and check, confirm its disks, drain, remove, list

```
azctl server [OPTIONS] <COMMAND>

Commands:
  add      Register a new server: node.toml, the IPMI login in the secrets repo, the provider details and costs sealed, the map draft, the boot instructions
  status   A server's hardware report and its configuration check (waiting until it reported)
  confirm  Put the server's admitted disks into the draft, straight into burn-in
  drain    Every disk of the server drains: its shards move away while it still serves reads
  remove   The server's disks go out (after a published drain; `--force` for a dead server)
  list     Every server of the draft: disks by state, the last report
  adopt    A node that is registered already (a running fleet, the dev stack) joins the map draft; `server confirm` then takes its disks

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl server add`

Register a new server: node.toml, the IPMI login in the secrets repo, the provider details and costs sealed, the map draft, the boot instructions

```
azctl server add [OPTIONS] --name <NAME> --dc <DC> --profile <PROFILE>

Options:
      --env <ENV>
          Environment: trial | live (dev commands use their own `dev` environment)
      --name <NAME>
          
      --dc <DC>
          The datacenter in the map (a new one is added)
      --yes
          Answer yes to confirmations (scripted tests against a test account only)
      --json
          One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --metro <METRO>
          [default: ""]
      --provider <PROVIDER>
          The server's provider (its name in `azctl providers list`); empty: not recorded [default: ""]
      --provider-ref <PROVIDER_REF>
          [default: ""]
      --site <SITE>
          [default: ""]
      --profile <PROFILE>
          The server's hardware profile: a checked-in profile registered in the control database; the node's signed row names it, and it decides which image the node runs [possible values: kvm-x86-v3-virtio, qemu-arm64-v80-virtio, qemu-x86-v1-virtio, t640-x86-v4-xfs12disk]
      --public-ip <PUBLIC_IP>
          
      --private-ip <PRIVATE_IP>
          
      --ipmi-addr <IPMI_ADDR>
          [default: ""]
      --ipmi-user <IPMI_USER>
          
      --ipmi-password <IPMI_PASSWORD>
          `-` reads it from stdin; else AZLIN_IPMI_PASSWORD (what AzCtl sets)
      --link-gbit <LINK_GBIT>
          [default: 10]
      --notes <NOTES>
          [default: ""]
      --block <BLOCK>
          
      --slot <SLOT>
          
      --boot <BOOT>
          virtual-media or rescue [default: virtual-media]
      --out <OUT>
          Where node.toml and boot.txt go (default: <config>/<env>/servers/<name>)
      --offsite
          The off-site target for node.toml's [offsite] as `backup export --offsite` takes it (AZLIN_OFFSITE_USER / AZLIN_OFFSITE_PASSWORD over the secrets repo's). Without it the secrets repo's `<env>/offsite.url`, `.user`, `.password` are taken, and required
      --price <PRICE>
          Purchase price, e.g. 2499.00 (in --currency)
      --currency <CURRENCY>
          [default: EUR]
      --purchase-date <PURCHASE_DATE>
          YYYY-MM-DD
      --invoice <INVOICE>
          [default: ""]
      --supplier <SUPPLIER>
          [default: ""]
      --rent <RENT>
          Monthly rent of a rented server, e.g. 514.00
      --contract-terms <CONTRACT_TERMS>
          [default: ""]
      --depreciation <DEPRECIATION>
          straight-line, immediate or none [default: none]
      --life-months <LIFE_MONTHS>
          
      --vat <VAT>
          reverse-charge, domestic-19, domestic-7, none [default: reverse-charge]
      --cluster <CLUSTER>
          [default: eu1]
      --no-offsite
          Write no [offsite] into node.toml (a node that keeps no off-site copy). Without it the secrets repo's <env>/offsite.url, .user and .password are required
      --replace <NODE>
          Take over this lost node's block and slot (any provider): it is fenced first, the new node is registered in its place, and its data comes back from the off-site copy or the peers. Keep its --name to keep its endpoint
      --dry-run
          
  -h, --help
          Print help
```

#### `azctl server status`

A server's hardware report and its configuration check (waiting until it reported)

```
azctl server status [OPTIONS] <SERVER>

Arguments:
  <SERVER>  

Options:
      --cluster <CLUSTER>  [default: eu1]
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

#### `azctl server confirm`

Put the server's admitted disks into the draft, straight into burn-in

```
azctl server confirm [OPTIONS] <SERVER>

Arguments:
  <SERVER>  

Options:
      --cluster <CLUSTER>  [default: eu1]
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --dry-run            
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

#### `azctl server drain`

Every disk of the server drains: its shards move away while it still serves reads

```
azctl server drain [OPTIONS] <SERVER>

Arguments:
  <SERVER>  

Options:
      --cluster <CLUSTER>  [default: eu1]
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --dry-run            
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

#### `azctl server remove`

The server's disks go out (after a published drain; `--force` for a dead server)

```
azctl server remove [OPTIONS] <SERVER>

Arguments:
  <SERVER>  

Options:
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --force              
      --cluster <CLUSTER>  [default: eu1]
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --dry-run            
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

#### `azctl server list`

Every server of the draft: disks by state, the last report

```
azctl server list [OPTIONS]

Options:
      --cluster <CLUSTER>  [default: eu1]
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

#### `azctl server adopt`

A node that is registered already (a running fleet, the dev stack) joins the map draft; `server confirm` then takes its disks

```
azctl server adopt [OPTIONS] --dc <DC> <SERVER>

Arguments:
  <SERVER>  

Options:
      --dc <DC>            
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --metro <METRO>      [default: ""]
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --cluster <CLUSTER>  [default: eu1]
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

### `azctl profile`

Hardware profiles (iso/kernel/profiles): capture one from a real server, register the checked-in ones in the control database, list them with their servers

```
azctl profile [OPTIONS] <COMMAND>

Commands:
  list      The checked-in profiles beside their rows in the control database and the servers that name them
  register  Put checked-in profiles into the control database (all of them without a slug). A draft stays unconfirmed; a confirmed profile is never registered again with other devices
  capture   A profile file from the output of iso/kernel/probes/capture.sh, for review and merge

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

Their arguments: `profile register [<slug>...] [--dry-run]`, `profile capture <file> --slug <slug> [--out <file>]`.

#### `azctl profile list`

The checked-in profiles beside their rows in the control database and the servers that name them

```
azctl profile list [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl profile register`

Put checked-in profiles into the control database (all of them without a slug). A draft stays unconfirmed; a confirmed profile is never registered again with other devices

```
azctl profile register [OPTIONS] [SLUG]...

Arguments:
  [SLUG]...  [possible values: kvm-x86-v3-virtio, qemu-arm64-v80-virtio, qemu-x86-v1-virtio, t640-x86-v4-xfs12disk]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl profile capture`

A profile file from the output of iso/kernel/probes/capture.sh, for review and merge

```
azctl profile capture [OPTIONS] --slug <SLUG> <FILE>

Arguments:
  <FILE>  The capture script's output

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --slug <SLUG>  The new profile's slug (<model>-<arch>[-<cpu>]-<storage>)
      --out <OUT>    Where the profile file goes (default: stdout)
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

### `azctl repair`

Repair: `repair <block>` shows a block's progress; `repair now [--disk D|--pg P]`, `pause [--for 4h]`, `resume` and `status` drive the placement-group engine of every server of the map (status: backlog by priority, bytes left, ETA; backfill and home are the rebalancing after a map change)

```
azctl repair [OPTIONS] [BLOCK]
       azctl repair <COMMAND>

Commands:
  now     Run a repair pass now; the disk's or the group's work first
  pause   Pause repair on every server (survey, scrub and health go on); it ends by itself
  resume  
  status  The backlog by priority, bytes left, rate and ETA, per server and together

Arguments:
  [BLOCK]  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl repair now`

Run a repair pass now; the disk's or the group's work first

```
azctl repair now [OPTIONS]

Options:
      --disk <DISK>        
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --pg <PG>            
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --cluster <CLUSTER>  [default: eu1]
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

#### `azctl repair pause`

Pause repair on every server (survey, scrub and health go on); it ends by itself

```
azctl repair pause [OPTIONS]

Options:
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --for <FOR>          How long, e.g. 30m, 4h (at most 7 days) [default: 24h]
      --cluster <CLUSTER>  [default: eu1]
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

#### `azctl repair resume`

```
azctl repair resume [OPTIONS]

Options:
      --cluster <CLUSTER>  [default: eu1]
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

#### `azctl repair status`

The backlog by priority, bytes left, rate and ETA, per server and together

```
azctl repair status [OPTIONS]

Options:
      --cluster <CLUSTER>  [default: eu1]
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

### `azctl check`

"Is everything OK?": every server checks a sample of its chunks where they lie (all 6 shards against their hashes, parity recomputed, the chunk's hash) and reports its placement groups; with each server's configuration check, SMART, the map epochs and the off-site copy, one green, amber or red verdict with its reasons. No data leaves the servers

```
azctl check [OPTIONS]

Options:
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --sample <SAMPLE>    Placement groups each server samples (one chunk each) [default: 20]
      --pg <PG>            Only this placement group
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --deep               Every chunk of the sampled groups
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --cluster <CLUSTER>  [default: eu1]
  -h, --help               Print help
```

### `azctl scrub`

Scrub a disk now: the light round again, or a deep run (every byte against its hashes)

```
azctl scrub [OPTIONS] <COMMAND>

Commands:
  start  Start the disk's light round again, or (`--deep`) a deep run

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl scrub start`

Start the disk's light round again, or (`--deep`) a deep run

```
azctl scrub start [OPTIONS] --disk <DISK>

Options:
      --disk <DISK>        
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --deep               
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --cluster <CLUSTER>  [default: eu1]
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

### `azctl capacity`

Fill per block vs the 40 / 50 / 85 % thresholds and the date to order the next block

```
azctl capacity [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl connections`

Who is connected: drives, members and devices in Turso, each node's open S3 connections, the load balancer's count

```
azctl connections [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl net`

DNS (Turso, the Cloudflare zone, the system resolver), reverse DNS, and per node a ping, a TCP connect, /health and the admin port; every probe timed

```
azctl net [OPTIONS]

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --node <NODE>  Only this node (no block names, no endpoints)
      --no-ping      
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --no-dns       
  -h, --help         Print help
```

### `azctl speed`

Upload and download throughput through each block's endpoint (and with --nodes each node)

```
azctl speed [OPTIONS]

Options:
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --size <SIZE>      Bytes per object, e.g. 8MB [default: 8MB]
      --count <COUNT>    [default: 3]
      --yes              Answer yes to confirmations (scripted tests against a test account only)
      --block <BLOCK>    
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --bucket <BUCKET>  The bucket (default: the dev test bucket, else azlin-selftest-<block>)
      --nodes            
  -h, --help             Print help
```

### `azctl selftest`

A test object end to end: put, head, get and blake3, list, delete, gone; every step timed

```
azctl selftest [OPTIONS]

Options:
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --size <SIZE>      [default: 1MB]
      --block <BLOCK>    
      --yes              Answer yes to confirmations (scripted tests against a test account only)
      --bucket <BUCKET>  The bucket (default: the dev test bucket, else azlin-selftest-<block>)
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --nodes            Also read the object through every node of the block
  -h, --help             Print help
```

### `azctl reports`

Content reports (DSA): list the open ones, decide one

```
azctl reports [OPTIONS] [COMMAND]

Commands:
  all     All reports, newest first
  show    One report, the public link it names and the blocks on that link
  add     Record a notice received by mail (the report form's stand-in) as an open report
  decide  Decide a report: `--block` blocks the reported link (Art. 16-17)

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl reports all`

All reports, newest first

```
azctl reports all [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl reports show`

One report, the public link it names and the blocks on that link

```
azctl reports show [OPTIONS] <ID>

Arguments:
  <ID>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl reports add`

Record a notice received by mail (the report form's stand-in) as an open report

```
azctl reports add [OPTIONS] --url <URL> --reason <REASON>

Options:
      --env <ENV>
          Environment: trial | live (dev commands use their own `dev` environment)
      --url <URL>
          The reported link's URL
      --reason <REASON>
          
      --yes
          Answer yes to confirmations (scripted tests against a test account only)
      --category <CATEGORY>
          csam | copyright | other [default: other]
      --json
          One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --reporter-name <REPORTER_NAME>
          
      --reporter-email <REPORTER_EMAIL>
          
  -h, --help
          Print help
```

#### `azctl reports decide`

Decide a report: `--block` blocks the reported link (Art. 16-17)

```
azctl reports decide [OPTIONS] <ID> <DECISION>

Arguments:
  <ID>        
  <DECISION>  

Options:
      --block      
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --dry-run    
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl payments`

Chargebacks, SEPA returns and refunds (§18.10): accept a loss, stop a mandate; never a drive

```
azctl payments [OPTIONS] <COMMAND>

Commands:
  list               The reversals of the last days (open ones first) with their checkout; `--all` every kind
  case               A customer wants money back: his drive, found by its account key, with the hours and bytes it stored, and the order, its payments, what is known of who paid and what can go back. Without a key: the orders that were ended and whose money is not back. Changes nothing
  show               One event, its checkout, the checkout's other events, its mandate's reversals
  accept             Record that a reversal's loss is accepted (§18.2: a reversal costs at most one period)
  keep               Record that a late payment was served by hand, or is kept on purpose: it no longer counts for the `late-payment` page, which resolves once none is left. No refund is asked. Only a payment that still waits takes it: one a refund booked after it answers is refused, and the refusal names the one that waits
  stop-mandate       No more period tokens for the event's mandate (the plan's rule for a repeat, §18.2)
  restore            Undo a reversal that did not stand (a refund that failed, a dispute the merchant won, a failure event of an earlier attempt that reversed a paid checkout): books the correction and approves the checkout again once no other reversal of it stands
  cash               Cash by post (CONTRACT cash v1): read, activate or reject a customer's activation code
  unsettled          The payments and reversals in another currency still waiting for their euros
  refund             Refunds a payment (`paid` event) at its provider, once per payment; the provider's webhook then books the refund as a reversal. Without `--amount` the order ends: what was not used goes back, and the months it gave end on the drive of `--account`. A part of it (`--amount`) leaves the order running
  import-settlement  The euros of every payment, refund and chargeback in a dLocal or EBANX settlement report (settled in euros), each event once; a report imported again changes nothing
  reconcile          What a dLocal or EBANX settlement report says against the books, offline and read-only: the rows the provider reports that no payment event of ours stands for (a refund or a dispute whose webhook never booked), the rows that wait for `import-settlement` and the ones that differ
  settle             The euros a payment in another currency became, from the provider's settlement report (dLocal, EBANX: their APIs do not say); the books post it with them

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl payments list`

The reversals of the last days (open ones first) with their checkout; `--all` every kind

```
azctl payments list [OPTIONS]

Options:
      --all          Every kind (`paid` and `declined` too)
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --kind <KIND>  One kind: paid | declined | sepa_return | chargeback | refund
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --days <DAYS>  [default: 90]
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

#### `azctl payments case`

A customer wants money back: his drive, found by its account key, with the hours and bytes it stored, and the order, its payments, what is known of who paid and what can go back. Without a key: the orders that were ended and whose money is not back. Changes nothing

```
azctl payments case [OPTIONS] [ACCOUNT]

Arguments:
  [ACCOUNT]  The account key he sent (AzDrive, "Copy account key")

Options:
      --env <ENV>      Environment: trial | live (dev commands use their own `dev` environment)
      --order <ORDER>  The number of the order, from the receipt
      --yes            Answer yes to confirmations (scripted tests against a test account only)
      --json           One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help           Print help
```

#### `azctl payments show`

One event, its checkout, the checkout's other events, its mandate's reversals

```
azctl payments show [OPTIONS] <ID>

Arguments:
  <ID>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl payments accept`

Record that a reversal's loss is accepted (§18.2: a reversal costs at most one period)

```
azctl payments accept [OPTIONS] <ID>

Arguments:
  <ID>  

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --note <NOTE>  
      --dry-run      Show the plan; change nothing
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

#### `azctl payments keep`

Record that a late payment was served by hand, or is kept on purpose: it no longer counts for the `late-payment` page, which resolves once none is left. No refund is asked. Only a payment that still waits takes it: one a refund booked after it answers is refused, and the refusal names the one that waits

```
azctl payments keep [OPTIONS] <ID>

Arguments:
  <ID>  The late `paid` event (`payments list --kind paid`)

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --note <NOTE>  Why (kept with the decision)
      --dry-run      Show the plan; change nothing
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

#### `azctl payments stop-mandate`

No more period tokens for the event's mandate (the plan's rule for a repeat, §18.2)

```
azctl payments stop-mandate [OPTIONS] <ID>

Arguments:
  <ID>  

Options:
      --dry-run    Show the plan; change nothing
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl payments restore`

Undo a reversal that did not stand (a refund that failed, a dispute the merchant won, a failure event of an earlier attempt that reversed a paid checkout): books the correction and approves the checkout again once no other reversal of it stands

```
azctl payments restore [OPTIONS] <ID>

Arguments:
  <ID>  

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --note <NOTE>  Why (kept in the audit row)
      --dry-run      Show the plan; change nothing
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

#### `azctl payments cash`

Cash by post (CONTRACT cash v1): read, activate or reject a customer's activation code

```
azctl payments cash [OPTIONS] <COMMAND>

Commands:
  list      The cash checkouts waiting for their money, and the ones that expired waiting
  show      Read and check a code (`AZC1-...`, any case, spaces or dashes): its MAC, its checkout, the amount, the status
  activate  The cash arrived: mark the checkout paid the provider's way; the customer's app finds its drive at its next poll (nobody tells the customer)
  reject    Reject it; the customer's app shows the reason at its next poll
  refund    The cash went back to the customer (an order that ends, a drive that could not be handed over): book the refund - a signed `refund` event, the mirror of `activate`'s `paid` - so the sales journal and the VAT return take the sale back and the checkout stops issuing months. It sends no money

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl payments cash list`

The cash checkouts waiting for their money, and the ones that expired waiting

```
azctl payments cash list [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl payments cash show`

Read and check a code (`AZC1-...`, any case, spaces or dashes): its MAC, its checkout, the amount, the status

```
azctl payments cash show [OPTIONS] <CODE>

Arguments:
  <CODE>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl payments cash activate`

The cash arrived: mark the checkout paid the provider's way; the customer's app finds its drive at its next poll (nobody tells the customer)

```
azctl payments cash activate [OPTIONS] --received <RECEIVED> <CODE>

Arguments:
  <CODE>  

Options:
      --env <ENV>            Environment: trial | live (dev commands use their own `dev` environment)
      --received <RECEIVED>  The cents that arrived
      --accept-short         Activate although less arrived than the price
      --yes                  Answer yes to confirmations (scripted tests against a test account only)
      --dry-run              Show the plan; change nothing
      --json                 One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help                 Print help
```

##### `azctl payments cash reject`

Reject it; the customer's app shows the reason at its next poll

```
azctl payments cash reject [OPTIONS] --reason <REASON> <CODE>

Arguments:
  <CODE>  

Options:
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --reason <REASON>  One line, up to 300 characters, shown to the customer
      --dry-run          Show the plan; change nothing
      --yes              Answer yes to confirmations (scripted tests against a test account only)
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help             Print help
```

##### `azctl payments cash refund`

The cash went back to the customer (an order that ends, a drive that could not be handed over): book the refund - a signed `refund` event, the mirror of `activate`'s `paid` - so the sales journal and the VAT return take the sale back and the checkout stops issuing months. It sends no money

```
azctl payments cash refund [OPTIONS] <CODE>

Arguments:
  <CODE>  

Options:
      --amount <AMOUNT>    The cents that go back; default what was not used (`payments case`)
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --account <ACCOUNT>  The customer's account key: the months of the order end on his drive; `none` when nobody can say where they are: then they count as used
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --dry-run            Show the plan; post nothing
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

#### `azctl payments unsettled`

The payments and reversals in another currency still waiting for their euros

```
azctl payments unsettled [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl payments refund`

Refunds a payment (`paid` event) at its provider, once per payment; the provider's webhook then books the refund as a reversal. Without `--amount` the order ends: what was not used goes back, and the months it gave end on the drive of `--account`. A part of it (`--amount`) leaves the order running

```
azctl payments refund [OPTIONS] <ID>

Arguments:
  <ID>  The `paid` payment event (`payments list --all`)

Options:
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --payment <PAYMENT>  The provider's payment, where the checkout has several (a renewal's months)
      --amount <AMOUNT>    The amount, in the checkout's currency (`12.50`); default what was not used (`payments case`)
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --account <ACCOUNT>  The customer's account key: the months of the order end on his drive; `none` when nobody can say where they are: then they count as used
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --retry              Ask again for a refund whose answer was lost (its request is on record): the provider gets the same key, so the amount is the one asked before (`--amount`), on the day of that ask; a refund booked since is not asked again. Look at the provider's dashboard first
      --dry-run            Show the plan; ask nothing of the provider
  -h, --help               Print help
```

#### `azctl payments import-settlement`

The euros of every payment, refund and chargeback in a dLocal or EBANX settlement report (settled in euros), each event once; a report imported again changes nothing

```
azctl payments import-settlement [OPTIONS] <PROVIDER> <FILE>

Arguments:
  <PROVIDER>  ebanx | dlocal
  <FILE>      The report (CSV) as the provider sends it

Options:
      --dry-run    Show what it would record; record nothing
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl payments reconcile`

What a dLocal or EBANX settlement report says against the books, offline and read-only: the rows the provider reports that no payment event of ours stands for (a refund or a dispute whose webhook never booked), the rows that wait for `import-settlement` and the ones that differ

```
azctl payments reconcile [OPTIONS] <PROVIDER> <FILE>

Arguments:
  <PROVIDER>  ebanx | dlocal
  <FILE>      The report (CSV) as the provider sends it

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl payments settle`

The euros a payment in another currency became, from the provider's settlement report (dLocal, EBANX: their APIs do not say); the books post it with them

```
azctl payments settle [OPTIONS] --eur <EUR> <ID>

Arguments:
  <ID>  The payment event (`payments unsettled` lists them)

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --eur <EUR>  The euros, as the report says (`59.50`)
      --dry-run    Show the plan; change nothing
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl golive`

Whether this environment may take money: Stripe's key and its rights, the webhook address and its events, the publishable key, the tax setting; then the steps only the holder of the account can do

```
azctl golive [OPTIONS] <COMMAND>

Commands:
  payments  The payments: every line is right, or says what fixes it. Asks Stripe with the stored key and changes nothing

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl golive payments`

The payments: every line is right, or says what fixes it. Asks Stripe with the stored key and changes nothing

```
azctl golive payments [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl prices`

Price ladders: the active one and every signed version, drafts, the plan, apply (signed with the operator's key, for new customers), a change for existing customers with its notice, the competitor table, the ladder function

```
azctl prices [OPTIONS] <COMMAND>

Commands:
  show         The active ladder, every signed version, the changes, the drafts, the capacity, the margins
  draft        The drafts: list, show, seed, compute, set, delete
  compute      The ladder function over the competitor table: every size, the tiers, the margins, the worst case, a what-if and the charts. Changes nothing
  plan         The dry run of a draft against the active version
  apply        Sign a draft as the next version, for new customers from `--from` (default: now)
  rates        The exchange rates the next signed version freezes its other currencies at: the built-in ECB rates unless stored here. `--ecb` fetches today's from the ECB (only when asked)
  schedule     Move the customers of one version to another's prices from a date, after the notice
  competitors  The signed competitor tables: show, seed, apply a file

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

- `prices compute [--floor-fill %] [--floor-margin %] [--cost-per-tb EUR] [--undercut
  200GB:25,2TB:10] [--endings 49,99] [--params FILE] [--competitors V] [--mix 100GB:30,1TB:20]
  [--customers N] [--yearly-permille N] [--fill-permille N] [--offline]`.
- `prices plan <draft> [--from D] [--currencies all|none|PLN,CHF]`: exit 1 when the draft cannot be signed.
- `prices rates [--ecb | --set PLN=4.37 [--date D] [--source S] | --reset] [--dry-run]`: the rates a
  version freezes its other currencies at (PRICES.md §2.6); `--ecb` reads the ECB's file on request only.
- `prices apply <draft> [--from D] [--until D] [--currencies all|none|PLN,CHF]`, `prices schedule --from-version F --to-version T
  --effective D [--announce D] [--tiers ..] [--note ..]`, `prices draft seed|compute|set|delete`,
  `prices competitors seed|apply --file F`: actions (`--dry-run` plans, `--yes` runs; signing asks
  for the operator's key from the keychain, `azctl map key init` makes it).

#### `azctl prices show`

The active ladder, every signed version, the changes, the drafts, the capacity, the margins

```
azctl prices show [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl prices draft`

The drafts: list, show, seed, compute, set, delete

```
azctl prices draft [OPTIONS] <COMMAND>

Commands:
  list     
  show     
  seed     The seed drafts: default (the ladder function), decided, strict, competitive
  compute  The ladder function's tiers as the draft `name`
  set      A ladder written by hand (JSON) as the draft `name`
  delete   

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl prices draft list`

```
azctl prices draft list [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl prices draft show`

```
azctl prices draft show [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl prices draft seed`

The seed drafts: default (the ladder function), decided, strict, competitive

```
azctl prices draft seed [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl prices draft compute`

The ladder function's tiers as the draft `name`

```
azctl prices draft compute [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --env <ENV>                    Environment: trial | live (dev commands use their own `dev` environment)
      --params <PARAMS>              
      --competitors <COMPETITORS>    
      --yes                          Answer yes to confirmations (scripted tests against a test account only)
      --floor-fill <FLOOR_FILL>      
      --json                         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --floor-margin <FLOOR_MARGIN>  
      --cost-per-tb <COST_PER_TB>    
      --undercut <UNDERCUT>          
      --endings <ENDINGS>            
      --dry-run                      
  -h, --help                         Print help
```

##### `azctl prices draft set`

A ladder written by hand (JSON) as the draft `name`

```
azctl prices draft set [OPTIONS] --file <FILE> <NAME>

Arguments:
  <NAME>  

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --file <FILE>  
      --dry-run      
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

##### `azctl prices draft delete`

```
azctl prices draft delete [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl prices compute`

The ladder function over the competitor table: every size, the tiers, the margins, the worst case, a what-if and the charts. Changes nothing

```
azctl prices compute [OPTIONS]

Options:
      --env <ENV>
          Environment: trial | live (dev commands use their own `dev` environment)
      --params <PARAMS>
          Ladder parameters as JSON (default: the suggested ones)
      --competitors <COMPETITORS>
          A signed competitor table's version (default: the newest)
      --yes
          Answer yes to confirmations (scripted tests against a test account only)
      --json
          One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --mix <MIX>
          The what-if's mix, `100GB:30,1TB:20,...` in percent
      --customers <CUSTOMERS>
          [default: 100]
      --yearly-permille <YEARLY_PERMILLE>
          The share paying yearly, permille [default: 400]
      --fill-permille <FILL_PERMILLE>
          The average fill, permille [default: 300]
      --offline
          Compute without the database (the seed competitor table)
      --floor-fill <FLOOR_FILL>
          The fill at which the floor makes no loss, per cent
      --floor-margin <FLOOR_MARGIN>
          The margin the floor keeps at that fill, per cent
      --cost-per-tb <COST_PER_TB>
          What a stored TB costs a month, EUR
      --undercut <UNDERCUT>
          The undercut up to each size, `200GB:25,2TB:10` (per cent)
      --endings <ENDINGS>
          The cents prices end in, `49,99`
  -h, --help
          Print help
```

#### `azctl prices plan`

The dry run of a draft against the active version

```
azctl prices plan [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --env <ENV>                Environment: trial | live (dev commands use their own `dev` environment)
      --from <FROM>              When new customers start buying from it: now, YYYY-MM-DD or an RFC 3339 time
      --currencies <CURRENCIES>  The currencies its euro rows are frozen into: all (every local currency of the payment methods registry), none, or a list like PLN,CHF
      --yes                      Answer yes to confirmations (scripted tests against a test account only)
      --json                     One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help                     Print help
```

#### `azctl prices apply`

Sign a draft as the next version, for new customers from `--from` (default: now)

```
azctl prices apply [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --env <ENV>                Environment: trial | live (dev commands use their own `dev` environment)
      --from <FROM>              
      --until <UNTIL>            When it stops pricing new checkouts (the version before takes over)
      --yes                      Answer yes to confirmations (scripted tests against a test account only)
      --currencies <CURRENCIES>  The currencies its euro rows are frozen into: all, none, or a list like PLN,CHF
      --json                     One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --dry-run                  
      --draft-hash <DRAFT_HASH>  The `draft_hash` of the plan that was confirmed: another draft is refused
  -h, --help                     Print help
```

#### `azctl prices rates`

The exchange rates the next signed version freezes its other currencies at: the built-in ECB rates unless stored here. `--ecb` fetches today's from the ECB (only when asked)

```
azctl prices rates [OPTIONS]

Options:
      --ecb              
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --set <SET>        A rate of your own, `PLN=4.37` (units per euro); repeatable
      --yes              Answer yes to confirmations (scripted tests against a test account only)
      --date <DATE>      The day of the `--set` rates (default: today)
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --source <SOURCE>  Where the `--set` rates come from
      --reset            Forget the stored rates: the built-in ones count again
      --dry-run          
  -h, --help             Print help
```

#### `azctl prices schedule`

Move the customers of one version to another's prices from a date, after the notice

```
azctl prices schedule [OPTIONS] --from-version <FROM_VERSION> --to-version <TO_VERSION> --effective <EFFECTIVE>

Options:
      --env <ENV>                    Environment: trial | live (dev commands use their own `dev` environment)
      --from-version <FROM_VERSION>  
      --to-version <TO_VERSION>      
      --yes                          Answer yes to confirmations (scripted tests against a test account only)
      --effective <EFFECTIVE>        When renewals pay the new prices: YYYY-MM-DD or an RFC 3339 time
      --json                         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --announce <ANNOUNCE>          When customers are told (default: now; never earlier)
      --tiers <TIERS>                Only these tiers (default: every tier of the old version)
      --note <NOTE>                  [default: ""]
      --dry-run                      
  -h, --help                         Print help
```

#### `azctl prices competitors`

The signed competitor tables: show, seed, apply a file

```
azctl prices competitors [OPTIONS] <COMMAND>

Commands:
  show   The newest signed table and its versions
  seed   Sign the seed table (prices read on 2026-10-14) as the next version
  apply  Sign a table from a JSON file as the next version

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl prices competitors show`

The newest signed table and its versions

```
azctl prices competitors show [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl prices competitors seed`

Sign the seed table (prices read on 2026-10-14) as the next version

```
azctl prices competitors seed [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl prices competitors apply`

Sign a table from a JSON file as the next version

```
azctl prices competitors apply [OPTIONS] --file <FILE>

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --file <FILE>  
      --dry-run      
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

### `azctl drives`

Abuse (CONTRACT ban v1): ban a drive with a grace period, lift a ban, delete the objects behind a reported share link

```
azctl drives [OPTIONS] <COMMAND>

Commands:
  bans            Every banned drive: the reason, the grace's end, locked or not
  ban             Ban a drive: its share and presigned links stop at once, it reads (never writes) until the grace ends, then it locks; the app shows the reason and the hours left
  unban           Lift a ban before its end (or within 30 days after it, while the bucket is not purged)
  delete-objects  Delete the objects behind a reported share link (`--share <the link, with its #k=...>`) or given keys (`--key <key>`, repeated); each is blocked for every node too

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl drives bans`

Every banned drive: the reason, the grace's end, locked or not

```
azctl drives bans [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl drives ban`

Ban a drive: its share and presigned links stop at once, it reads (never writes) until the grace ends, then it locks; the app shows the reason and the hours left

```
azctl drives ban [OPTIONS] --reason <REASON> --grace <GRACE> <DRIVE>

Arguments:
  <DRIVE>  

Options:
      --env <ENV>             Environment: trial | live (dev commands use their own `dev` environment)
      --reason <REASON>       Shown to the user: one line, up to 300 characters
      --grace <GRACE>         Hours the drive still reads (0: it locks at once; at most 720), counted from the confirmation
      --yes                   Answer yes to confirmations (scripted tests against a test account only)
      --json                  One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --without-share-blocks  Ban although the drive's share manifests could not be listed: they are not blocked
      --dry-run               Show the plan; change nothing
  -h, --help                  Print help
```

#### `azctl drives unban`

Lift a ban before its end (or within 30 days after it, while the bucket is not purged)

```
azctl drives unban [OPTIONS] <DRIVE>

Arguments:
  <DRIVE>  

Options:
      --dry-run    Show the plan; change nothing
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl drives delete-objects`

Delete the objects behind a reported share link (`--share <the link, with its #k=...>`) or given keys (`--key <key>`, repeated); each is blocked for every node too

```
azctl drives delete-objects [OPTIONS] --reason <REASON> <DRIVE>

Arguments:
  <DRIVE>  

Options:
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --share <SHARE>    
      --key <KEYS>       
      --yes              Answer yes to confirmations (scripted tests against a test account only)
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --reason <REASON>  Why (the drive's log keeps it with the operator)
      --dry-run          Show the plan; change nothing
  -h, --help             Print help
```

### `azctl archive`

The cold archive of drives locked unpaid past their read-only time: the review list (every unpaid drive's timeline and the next step), a locked drive's files to an offline disk and back. Nothing here deletes a customer's data

```
azctl archive [OPTIONS] <COMMAND>

Commands:
  list          The review list: every unpaid drive with its timeline (grace, read-only, the day it locks), every locked one with its archive, and what to do next; the tasks first in mind
  export        Copy a locked drive's files as the nodes hold them (encrypted by its app, never opened) to a new folder on an offline disk: one file per object, a manifest with each one's BLAKE3, a summary signed by the token master. Its live copy stays until `verify` and `release-live`
  verify        Read an export back: the summary's signature, the manifest, every object's BLAKE3, and while the live copy exists, that it holds nothing the archive lacks. Whole, the index records it (MAC'd): what `release-live` needs
  release-live  Drop the live copy of a locked drive after a verified export: its files stay only on the offline disk - a move, not a deletion. The block's leader purges it through Raft
  erased        The offline copy of a drive that its owner closed is erased by hand (`archive list` names the disk and the folder): say so, and the closing is at its end. Its owner sees it by the receipt of the closing
  import        Bring a locked drive's files back from its disk once its owner proved it is theirs and paid (restore pending): every object written and read back, then the drive opens

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

Written by hand (not regenerated yet). The flags: `export <DRIVE> --to <DIR> [--label <LABEL>] [--dry-run]`,
`verify <DRIVE> [--from <DIR>]`, `release-live <DRIVE> [--dry-run]`, `import <DRIVE> --from <DIR> [--dry-run]`.

The life of an unpaid drive: writable 14 days after its period, read-only for 90 days, locked on day 104 by the
token server (the app warns its owner 30, 7 and 1 days before each step and copies its files to the owner's
computer meanwhile). Locked, nothing is read or written, the drive is listed in `drive_archives` and on this list as a task. The operator
exports it to an offline disk, verifies the export, then releases the live copy (the cluster's space comes back;
the disk, the folder and the day are in the index and the drive's log). An archive is the one offline copy, on one
disk, with no promised time of keeping: nothing deletes it on its own, an operator does by hand. When the owner proves the drive is theirs (a signature of its recovery key or of one of
its devices over a challenge of the token server) and pays three months for the time it was kept, the token server opens it
at once if its files never left the servers, else it is `restore_pending` and this list names the disk to import
from. The list's contact column is honest: Azlin keeps no name, email or address with a drive and never links a
payment to one; the app's notices are the only channel.

#### `azctl archive list`

The review list: every unpaid drive with its timeline (grace, read-only, the day it locks), every locked one with its archive, and what to do next; the tasks first in mind

```
azctl archive list [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl archive export`

Copy a locked drive's files as the nodes hold them (encrypted by its app, never opened) to a new folder on an offline disk: one file per object, a manifest with each one's BLAKE3, a summary signed by the token master. Its live copy stays until `verify` and `release-live`

```
azctl archive export [OPTIONS] --to <TO> <DRIVE>

Arguments:
  <DRIVE>  

Options:
      --env <ENV>      Environment: trial | live (dev commands use their own `dev` environment)
      --to <TO>        The mounted disk's folder (`/Volumes/AZ-COLD-07`); the archive is a new folder in it
      --label <LABEL>  The disk's name as written on it; read from the path when it says (`/Volumes/<name>`)
      --yes            Answer yes to confirmations (scripted tests against a test account only)
      --dry-run        Show the plan; change nothing
      --json           One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help           Print help
```

#### `azctl archive verify`

Read an export back: the summary's signature, the manifest, every object's BLAKE3, and while the live copy exists, that it holds nothing the archive lacks. Whole, the index records it (MAC'd): what `release-live` needs

```
azctl archive verify [OPTIONS] <DRIVE>

Arguments:
  <DRIVE>  

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --from <FROM>  The archive's folder; by default the one the index names
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

#### `azctl archive release-live`

Drop the live copy of a locked drive after a verified export: its files stay only on the offline disk - a move, not a deletion. The block's leader purges it through Raft

```
azctl archive release-live [OPTIONS] <DRIVE>

Arguments:
  <DRIVE>  

Options:
      --dry-run    Show the plan; change nothing
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl archive erased`

The offline copy of a drive that its owner closed is erased by hand (`archive list` names the disk and the folder): say so, and the closing is at its end. Its owner sees it by the receipt of the closing

```
azctl archive erased [OPTIONS] <DRIVE>

Arguments:
  <DRIVE>  

Options:
      --dry-run    Show the plan; change nothing
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl archive import`

Bring a locked drive's files back from its disk once its owner proved it is theirs and paid (restore pending): every object written and read back, then the drive opens

```
azctl archive import [OPTIONS] --from <FROM> <DRIVE>

Arguments:
  <DRIVE>  

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --from <FROM>  The archive's folder on the mounted disk
      --dry-run      Show the plan; change nothing
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

### `azctl finance`

Azlin's own VAT (iso/docs/PRICES.md): revenue, the UStVA, the OSS return, the DATEV export, the evidence, the rates, the deadlines, the costs, a projection

```
azctl finance [OPTIONS] <COMMAND>

Commands:
  summary        Revenue, net and VAT by month and country; the thresholds; the next deadlines
  ustva          The UStVA's Kennzahlen of a month or a quarter (YYYY-MM, YYYY-Qn) for Mein ELSTER
  oss            The OSS return of a quarter (YYYY-Qn) and the BZSt portal's CSV
  datev          The DATEV batch (EXTF Buchungsstapel) for the tax advisor; one fiscal year per file
  journal        The bookings between two days, and the check of the whole hash chain
  evidence       Sales whose country evidence needs a look, conflicts, sales in blocked countries
  rates          The rates table, the changes to come, the sales straddling one
  deadlines      The filing calendar with the amounts to pay
  costs          The monthly costs: the providers' servers, finance.toml's items, the month's actual costs from the books per stored TB and per customer; with --model the cost model's break-even and runway
  assets         The asset register (Anlagenverzeichnis) of a year: cost, write-off, book values, disposals
  invoice        Purchase invoices in the books journal (append-only)
  book           A manual booking (capital paid in, a payout reaching the bank, a tax prepayment)
  ledger         The SKR 04 trial balance of a year and the books journal's chain check
  yearend        The year-end: balance sheet, income statement, corporate and trade tax, the UG reserve; --post books the provisions and freezes the year
  ebilanz        The E-Bilanz as XBRL (taxonomy 6.9), with the dry run's checks
  annual         The annual returns' figures: VAT (USt 2 A), corporate tax (KSt 1), trade tax (GewSt 1 A)
  deposit        The balance sheet to deposit with the Unternehmensregister (micro company)
  export         The year's books as files: bookings, asset register, invoices (CSV) and the DATEV batch
  zm             The ZM of a quarter (YYYY-Qn) and ELSTER's CSV import
  jurisdictions  Where our sales outside the EU stand against each country's and US state's own tax: the counters, the alerts, a jurisdiction's registration checklist
  submit         Send a filing to ELSTER through ERiC (a build with the `eric` feature); --dry-run lets ERiC check it only
  project        The revenue-vs-cost projection, and the same months through a merchant of record
  post           Book the payment events the token server has not posted yet
  filed          Record a filing as done, with its figures (ustva | oss | zm | ust_annual | kst | gewst | ebilanz | statements | adoption | deposit | transparency)
  settings       The tax settings: the OSS registration's first day, Ist or Soll, countries sold or blocked

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

- `finance ustva <period> [--input-vat EUR] [--special-prepayment EUR] [--xml FILE] [--corrected]`:
  the Kennzahlen with the purchase side from the books' invoices, the dry run's checks (an error
  exits 1), and with `--xml` ELSTER's XML for Mein ELSTER's upload or `finance submit`.
- `finance invoice add --supplier S --number N --day D --net EUR ...`, `finance invoice storno
  <seq> --reason R`, `finance invoice paid <seq> --day D`, `finance book ...`: records in the
  append-only books journal; a mistake is a storno or an opposite booking, never an edit.
- `finance assets`, `finance ledger`, `finance yearend [--post]`, `finance annual`: the register,
  the trial balance, the statements and taxes, the annual returns' lines; `--post` closes a year.
- `finance ebilanz --out FILE [--elster FILE]`, `finance deposit --out FILE`, `finance export --out
  DIR`, `finance zm <quarter> [--csv FILE]`: the files to file or to hand over.
- `finance submit ustva <period> | ebilanz <year> [--certificate FILE] [--test] [--dry-run]`:
  ERiC's check and the signed transfer (the certificate's PIN asked at the send, never stored;
  needs the `eric` feature, the company's Hersteller-ID and ERiC itself, notes/USER-TODO.md).
- `finance jurisdictions [--code CC] [--fx-ecb]`: the 200 jurisdictions of the table built into
  azlin-tax (PRICES.md §25); an alert (register now) exits 1; `finance settings --register
  CC:rate` then charges that tax at checkout. Checkout refuses only the sanctioned destinations
  (Russia, Belarus, North Korea; Crimea and Sevastopol once the region is known), whatever
  `--sell` says. `--code` lists the registration steps and the optional evidence the checkout
  would need there (a US state, a Canadian province, a postal code for local rates).
- `finance oss <quarter> [--csv FILE]`: the return's lines, corrections and total; `--csv` writes
  the BZSt portal's import file (exit 1 when a correction lacks the figures filed before).
- `finance datev --from YYYY-MM-DD --to YYYY-MM-DD --out FILE`: Windows-1252, the accounts and
  keys of `~/.config/azlin/finance.toml` `[datev]` (confirm them with the advisor, §12).
- `finance journal [--from D] [--to D]`, `finance rates [--check]`: a broken hash chain, or TEDB
  disagreeing with the rates table, is a finding (exit 1).
- `finance project [--months N] [--start N] [--new N] [--growth %] [--churn %] [--yearly %]
  [--fill %] [--vat %]`: overrides `finance.toml` `[project]`.
- `finance post`, `finance filed <kind> <period> [--reference R] [--paid D] [--note ..]`,
  `finance settings [--oss-since D] [--taxation ist|soll] [--sell CC] [--block CC] [--register
  CC:rate]`: actions (`--dry-run` plans, `--yes` runs; a member state can never be blocked).

#### `azctl finance summary`

Revenue, net and VAT by month and country; the thresholds; the next deadlines

```
azctl finance summary [OPTIONS]

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --year <YEAR>  
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

#### `azctl finance ustva`

The UStVA's Kennzahlen of a month or a quarter (YYYY-MM, YYYY-Qn) for Mein ELSTER

```
azctl finance ustva [OPTIONS] <PERIOD>

Arguments:
  <PERIOD>  

Options:
      --env <ENV>
          Environment: trial | live (dev commands use their own `dev` environment)
      --input-vat <INPUT_VAT>
          Kz 66, the input VAT of the period's cost invoices, in EUR
      --special-prepayment <SPECIAL_PREPAYMENT>
          Kz 39, the special prepayment credited (the year's last return), in EUR
      --yes
          Answer yes to confirmations (scripted tests against a test account only)
      --json
          One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --xml <XML>
          Write ELSTER's XML (Anmeldungssteuern) to this file, for Mein ELSTER's upload or ERiC
      --corrected
          A corrected return of a period filed already (Kz 10)
  -h, --help
          Print help
```

#### `azctl finance oss`

The OSS return of a quarter (YYYY-Qn) and the BZSt portal's CSV

```
azctl finance oss [OPTIONS] <QUARTER>

Arguments:
  <QUARTER>  

Options:
      --csv <CSV>  Write the CSV to this file
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl finance datev`

The DATEV batch (EXTF Buchungsstapel) for the tax advisor; one fiscal year per file

```
azctl finance datev [OPTIONS] --from <FROM> --to <TO> --out <OUT>

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --from <FROM>  
      --to <TO>      
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --out <OUT>    
  -h, --help         Print help
```

#### `azctl finance journal`

The bookings between two days, and the check of the whole hash chain

```
azctl finance journal [OPTIONS]

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --from <FROM>  
      --to <TO>      
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

#### `azctl finance evidence`

Sales whose country evidence needs a look, conflicts, sales in blocked countries

```
azctl finance evidence [OPTIONS]

Options:
      --days <DAYS>  [default: 90]
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

#### `azctl finance rates`

The rates table, the changes to come, the sales straddling one

```
azctl finance rates [OPTIONS]

Options:
      --check      Compare the table with the Commission's TEDB
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl finance deadlines`

The filing calendar with the amounts to pay

```
azctl finance deadlines [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl finance costs`

The monthly costs: the providers' servers, finance.toml's items, the month's actual costs from the books per stored TB and per customer; with --model the cost model's break-even and runway

```
azctl finance costs [OPTIONS]

Options:
      --env <ENV>                      Environment: trial | live (dev commands use their own `dev` environment)
      --month <MONTH>                  The month (YYYY-MM; default: this one)
      --model                          Run the cost model (finance.toml [model]): one-time, yearly, monthly fixed, per server, per TB and per customer costs
      --yes                            Answer yes to confirmations (scripted tests against a test account only)
      --customers <CUSTOMERS>          Paying customers for the model (default: counted in Turso)
      --json                           One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --cash <CASH>                    Cash at hand for the runway, in EUR
      --one-time-paid <ONE_TIME_PAID>  How much of the one-time costs is paid already, in EUR
  -h, --help                           Print help
```

#### `azctl finance assets`

The asset register (Anlagenverzeichnis) of a year: cost, write-off, book values, disposals

```
azctl finance assets [OPTIONS]

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --year <YEAR>  
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

#### `azctl finance invoice`

Purchase invoices in the books journal (append-only)

```
azctl finance invoice [OPTIONS] <COMMAND>

Commands:
  add     Record a purchase invoice; a known supplier fills the VAT treatment and category
  storno  Cancel an invoice record (then record the right one)
  paid    An open invoice was paid

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl finance invoice add`

Record a purchase invoice; a known supplier fills the VAT treatment and category

```
azctl finance invoice add [OPTIONS] --supplier <SUPPLIER> --number <NUMBER> --day <DAY> --net <NET>

Options:
      --env <ENV>              Environment: trial | live (dev commands use their own `dev` environment)
      --supplier <SUPPLIER>    
      --number <NUMBER>        The supplier's invoice number
      --yes                    Answer yes to confirmations (scripted tests against a test account only)
      --day <DAY>              The invoice's date (YYYY-MM-DD)
      --json                   One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --net <NET>              The net amount in EUR (negative for a credit note)
      --vat <VAT>              The VAT the invoice states, in EUR (default: 19 % or 7 % for a German one, else 0)
      --treatment <TREATMENT>  domestic-19 | domestic-7 | reverse-charge-eu | reverse-charge-foreign | eu-goods | exempt | none | foreign-vat
      --category <CATEGORY>    hosting | software | domain | bank | payment-fees | insurance | dues | fees | legal | accounting | office | advertising | repair | asset | other
      --from <FROM>            The period the service covers (YYYY-MM-DD)
      --to <TO>                
      --asset <ASSET>          The asset of the register it bought (`server:12`, `disk:<tag>`)
      --paid <PAID>            The day it was paid (default: open)
      --note <NOTE>            What was bought, never a person's name
      --dry-run                
  -h, --help                   Print help
```

##### `azctl finance invoice storno`

Cancel an invoice record (then record the right one)

```
azctl finance invoice storno [OPTIONS] --reason <REASON> <SEQ>

Arguments:
  <SEQ>  

Options:
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --reason <REASON>  
      --dry-run          
      --yes              Answer yes to confirmations (scripted tests against a test account only)
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help             Print help
```

##### `azctl finance invoice paid`

An open invoice was paid

```
azctl finance invoice paid [OPTIONS] --day <DAY> <SEQ>

Arguments:
  <SEQ>  

Options:
      --day <DAY>  
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --dry-run    
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl finance book`

A manual booking (capital paid in, a payout reaching the bank, a tax prepayment)

```
azctl finance book [OPTIONS] --day <DAY> --debit <DEBIT> --credit <CREDIT> --amount <AMOUNT> --doc <DOC> --text <TEXT>

Options:
      --day <DAY>        
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --debit <DEBIT>    The SKR 04 account debited
      --yes              Answer yes to confirmations (scripted tests against a test account only)
      --credit <CREDIT>  The SKR 04 account credited
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --amount <AMOUNT>  EUR (gross when --tax names a VAT)
      --doc <DOC>        The voucher (Belegfeld)
      --text <TEXT>      
      --tax <TAX>        none | input-19 | input-7 | output-19 | output-7
      --dry-run          
  -h, --help             Print help
```

#### `azctl finance ledger`

The SKR 04 trial balance of a year and the books journal's chain check

```
azctl finance ledger [OPTIONS]

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --year <YEAR>  
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

#### `azctl finance yearend`

The year-end: balance sheet, income statement, corporate and trade tax, the UG reserve; --post books the provisions and freezes the year

```
azctl finance yearend [OPTIONS]

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --year <YEAR>  The year (default: last year)
      --post         
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --dry-run      
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

#### `azctl finance ebilanz`

The E-Bilanz as XBRL (taxonomy 6.9), with the dry run's checks

```
azctl finance ebilanz [OPTIONS] --out <OUT>

Options:
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --year <YEAR>      
      --out <OUT>        Where the XBRL instance goes
      --yes              Answer yes to confirmations (scripted tests against a test account only)
      --elster <ELSTER>  Also write ELSTER's transfer around it (for ERiC)
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help             Print help
```

#### `azctl finance annual`

The annual returns' figures: VAT (USt 2 A), corporate tax (KSt 1), trade tax (GewSt 1 A)

```
azctl finance annual [OPTIONS]

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --year <YEAR>  
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

#### `azctl finance deposit`

The balance sheet to deposit with the Unternehmensregister (micro company)

```
azctl finance deposit [OPTIONS] --out <OUT>

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --year <YEAR>  
      --out <OUT>    
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

#### `azctl finance export`

The year's books as files: bookings, asset register, invoices (CSV) and the DATEV batch

```
azctl finance export [OPTIONS] --out <OUT>

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --year <YEAR>  
      --out <OUT>    The directory the files go into
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

#### `azctl finance zm`

The ZM of a quarter (YYYY-Qn) and ELSTER's CSV import

```
azctl finance zm [OPTIONS] <QUARTER>

Arguments:
  <QUARTER>  

Options:
      --csv <CSV>  
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl finance jurisdictions`

Where our sales outside the EU stand against each country's and US state's own tax: the counters, the alerts, a jurisdiction's registration checklist

```
azctl finance jurisdictions [OPTIONS]

Options:
      --code <CODE>  A jurisdiction's checklist and checkout rate (`GB`, `US-TX`)
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --fx-ecb       Fetch today's ECB reference rates (else finance.toml's)
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

#### `azctl finance submit`

Send a filing to ELSTER through ERiC (a build with the `eric` feature); --dry-run lets ERiC check it only

```
azctl finance submit [OPTIONS] <COMMAND>

Commands:
  ustva    The UStVA of a month or quarter (YYYY-MM, YYYY-Qn)
  ebilanz  The E-Bilanz of a year

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl finance submit ustva`

The UStVA of a month or quarter (YYYY-MM, YYYY-Qn)

```
azctl finance submit ustva [OPTIONS] <PERIOD>

Arguments:
  <PERIOD>  

Options:
      --corrected                  A corrected return (Kz 10)
      --env <ENV>                  Environment: trial | live (dev commands use their own `dev` environment)
      --certificate <CERTIFICATE>  The ELSTER certificate (.pfx); its PIN is asked at the send
      --yes                        Answer yes to confirmations (scripted tests against a test account only)
      --json                       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --test                       A test transfer: accepted by ELSTER, never processed
      --dry-run                    
  -h, --help                       Print help
```

##### `azctl finance submit ebilanz`

The E-Bilanz of a year

```
azctl finance submit ebilanz [OPTIONS] <YEAR>

Arguments:
  <YEAR>  

Options:
      --certificate <CERTIFICATE>  
      --env <ENV>                  Environment: trial | live (dev commands use their own `dev` environment)
      --test                       
      --yes                        Answer yes to confirmations (scripted tests against a test account only)
      --dry-run                    
      --json                       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help                       Print help
```

#### `azctl finance project`

The revenue-vs-cost projection, and the same months through a merchant of record

```
azctl finance project [OPTIONS]

Options:
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --months <MONTHS>  
      --start <START>    Paying subscribers at the start
      --yes              Answer yes to confirmations (scripted tests against a test account only)
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --new <NEW>        New subscribers in the first month
      --growth <GROWTH>  Monthly growth of the new subscribers, per cent
      --churn <CHURN>    Monthly churn, per cent
      --yearly <YEARLY>  The share of new subscribers prepaying a year, per cent
      --fill <FILL>      The share of the quota in use, per cent: stored bytes, what the quota counts (D28)
      --vat <VAT>        The country mix's VAT, per cent
  -h, --help             Print help
```

#### `azctl finance post`

Book the payment events the token server has not posted yet

```
azctl finance post [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl finance filed`

Record a filing as done, with its figures (ustva | oss | zm | ust_annual | kst | gewst | ebilanz | statements | adoption | deposit | transparency)

```
azctl finance filed [OPTIONS] <KIND> <PERIOD>

Arguments:
  <KIND>    
  <PERIOD>  

Options:
      --env <ENV>
          Environment: trial | live (dev commands use their own `dev` environment)
      --reference <REFERENCE>
          The BZSt's reference number, the ELSTER transfer ticket
      --paid <PAID>
          The day it was paid (YYYY-MM-DD)
      --yes
          Answer yes to confirmations (scripted tests against a test account only)
      --json
          One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --note <NOTE>
          
      --input-vat <INPUT_VAT>
          
      --special-prepayment <SPECIAL_PREPAYMENT>
          
      --corrected
          The UStVA replaces the one recorded for the period (Kz 10): a new row that is then the return in effect. A period recorded already is otherwise not recorded again; its payment day, reference or note are added to its row
      --dry-run
          
  -h, --help
          Print help
```

#### `azctl finance settings`

The tax settings: the OSS registration's first day, Ist or Soll, countries sold or blocked

```
azctl finance settings [OPTIONS]

Options:
      --env <ENV>
          Environment: trial | live (dev commands use their own `dev` environment)
      --oss-since <OSS_SINCE>
          
      --taxation <TAXATION>
          ist | soll
      --yes
          Answer yes to confirmations (scripted tests against a test account only)
      --json
          One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --sell <SELL>
          A country outside the EU to sell to (repeatable)
      --block <BLOCK>
          A country outside the EU to block at checkout (repeatable)
      --register <REGISTER>
          Registered in a jurisdiction outside the EU: `CC:rate` per mille (GB:200), its VAT charged at checkout from now on; `CC:0` ends it (repeatable)
      --settlement-rate <SETTLEMENT_RATE>
          The tax office allowed a currency without an official rate to be declared at the euros its provider settled (§ 16 (6) S. 3 UStG): `ARS=<the office's letter: office, date, reference>`; from then on checkouts may charge it. `ARS=` withdraws it (repeatable)
      --dry-run
          
  -h, --help
          Print help
```

### `azctl authority`

Requests from police, prosecutors and courts (§18.10): record, see what we hold, respond

```
azctl authority [OPTIONS] <COMMAND>

Commands:
  list     The open requests, deadline first (overdue marked); `--all` the answered ones too
  show     A request and, for every id of its scope, what we hold: what can be handed over
  add      Record a request received by letter, fax or mail
  respond  Record the decision and what was handed over; asks first

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl authority list`

The open requests, deadline first (overdue marked); `--all` the answered ones too

```
azctl authority list [OPTIONS]

Options:
      --all        
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl authority show`

A request and, for every id of its scope, what we hold: what can be handed over

```
azctl authority show [OPTIONS] <ID>

Arguments:
  <ID>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl authority add`

Record a request received by letter, fax or mail

```
azctl authority add [OPTIONS] --authority <AUTHORITY> --legal-basis <LEGAL_BASIS> --scope <SCOPE>

Options:
      --authority <AUTHORITY>      Who asks, e.g. "LKA Berlin"
      --env <ENV>                  Environment: trial | live (dev commands use their own `dev` environment)
      --legal-basis <LEGAL_BASIS>  The legal basis it names, e.g. "§ 100j StPO"
      --yes                        Answer yes to confirmations (scripted tests against a test account only)
      --json                       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --scope <SCOPE>              The ids it asks about: drives (d_...), buckets (d-...), public links
      --deadline <DEADLINE>        YYYY-MM-DD (the end of that day, UTC)
      --gag-order                  The customer must not be told
      --notes <NOTES>              
      --received <RECEIVED>        When it arrived, YYYY-MM-DD (default: now)
      --dry-run                    Show the plan; change nothing
  -h, --help                       Print help
```

#### `azctl authority respond`

Record the decision and what was handed over; asks first

```
azctl authority respond [OPTIONS] --decision <DECISION> --provided <PROVIDED> <ID>

Arguments:
  <ID>  

Options:
      --decision <DECISION>  complied | partially complied | refused | objected
      --env <ENV>            Environment: trial | live (dev commands use their own `dev` environment)
      --provided <PROVIDED>  What was handed over ("nothing" when nothing was)
      --yes                  Answer yes to confirmations (scripted tests against a test account only)
      --json                 One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --notes <NOTES>        
      --dry-run              Show the plan; change nothing
  -h, --help                 Print help
```

### `azctl audit`

The operator's actions (`rollout_log`): every one of the window, newest first

```
azctl audit [OPTIONS]

Options:
      --days <DAYS>      [default: 30]
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --action <ACTION>  Only actions starting with this (`rollout`, `drives-`, `secrets-rotate`)
      --yes              Answer yes to confirmations (scripted tests against a test account only)
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help             Print help
```

### `azctl trace`

Find a request id (`<node>-<seq>`) in the node's events and live ring

```
azctl trace [OPTIONS] <REQUEST_ID>

Arguments:
  <REQUEST_ID>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl locate`

Where data lies: an object's chunks, one chunk or a disk's shards - the disk, server and datacenter of every shard, what the nodes hold, the spread against the rule, the off-site copy. The proof, after a test upload, that the data landed apart and is backed up

```
azctl locate [OPTIONS] <COMMAND>

Commands:
  object  Every chunk of an object's newest version: its shards' disks, servers and datacenters, what the nodes hold, the spread against the rule, and the off-site copy
  chunk   One chunk by its id (32 hex digits)
  disk    The live shards a disk holds (`<node> <disk tag or id>`), a page at a time

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl locate object`

Every chunk of an object's newest version: its shards' disks, servers and datacenters, what the nodes hold, the spread against the rule, and the off-site copy

```
azctl locate object [OPTIONS] <BUCKET> <KEY>

Arguments:
  <BUCKET>  
  <KEY>     

Options:
      --cluster <CLUSTER>  [default: eu1]
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

#### `azctl locate chunk`

One chunk by its id (32 hex digits)

```
azctl locate chunk [OPTIONS] <CHUNK>

Arguments:
  <CHUNK>  

Options:
      --cluster <CLUSTER>  [default: eu1]
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

#### `azctl locate disk`

The live shards a disk holds (`<node> <disk tag or id>`), a page at a time

```
azctl locate disk [OPTIONS] <NODE> <DISK>

Arguments:
  <NODE>  
  <DISK>  

Options:
      --env <ENV>                  Environment: trial | live (dev commands use their own `dev` environment)
      --limit <LIMIT>              [default: 200]
      --after-pg <AFTER_PG>        Continue from this placement group (the last answer's `next_pg`)
      --yes                        Answer yes to confirmations (scripted tests against a test account only)
      --after-chunk <AFTER_CHUNK>  With `--after-pg` and `--after-pos`: continue after this shard of the group (the last answer's `next_chunk`), for a group with more shards on the disk than a page
      --json                       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --after-pos <AFTER_POS>      The position of the shard `--after-chunk` names (the last answer's `next_pos`)
      --cluster <CLUSTER>          [default: eu1]
  -h, --help                       Print help
```

### `azctl watch`

The watcher, natively: evaluate the alert rules once (or every --interval seconds) and send the due notices through this machine's channels

```
azctl watch [OPTIONS]

Options:
      --dry-run              
      --env <ENV>            Environment: trial | live (dev commands use their own `dev` environment)
      --interval <INTERVAL>  
      --yes                  Answer yes to confirmations (scripted tests against a test account only)
      --json                 One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help                 Print help
```

### `azctl alerts`

The watcher's alerts: the open ones with what to do, a test alert, mutes, silences, the rule table. `azctl alert ...` is the same command

```
azctl alerts [OPTIONS] <COMMAND>

Commands:
  list     The open alerts with what to do, the mutes, and the resolved ones of the last days
  test     A test alert: the watcher sends it on its next run through every channel it has
  mute     Mute a class: its pages open and show in AzCtl, nobody is told until the mute ends
  unmute   Lift a mute; an open page of the class is told on the watcher's next run
  resolve  Close an open page by hand, with an audit row: only a page of a class this AzCtl does not know (a newer watcher wrote it) or one a release retired; a page of a known class is closed by its rule
  rules    Every alert class: its severity, when it opens, its notice and what to do
  silence  Silences: alerts matching labels open and show as silenced, but page nobody until the silence ends (at most 90 days)

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl alerts list`

The open alerts with what to do, the mutes, and the resolved ones of the last days

```
azctl alerts list [OPTIONS]

Options:
      --days <DAYS>  [default: 7]
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

#### `azctl alerts test`

A test alert: the watcher sends it on its next run through every channel it has

```
azctl alerts test [OPTIONS]

Options:
      --direct     Also send it now from this machine, through the channels it knows
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl alerts mute`

Mute a class: its pages open and show in AzCtl, nobody is told until the mute ends

```
azctl alerts mute [OPTIONS] <CLASS>

Arguments:
  <CLASS>  

Options:
      --env <ENV>       Environment: trial | live (dev commands use their own `dev` environment)
      --for <DURATION>  How long: 30m, 2h, 1d (at most 30 days) [default: 2h]
      --node <NODE>     Only this node's pages
      --yes             Answer yes to confirmations (scripted tests against a test account only)
      --block <BLOCK>   Only this block's pages
      --json            One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help            Print help
```

#### `azctl alerts unmute`

Lift a mute; an open page of the class is told on the watcher's next run

```
azctl alerts unmute [OPTIONS] <CLASS>

Arguments:
  <CLASS>  

Options:
      --env <ENV>      Environment: trial | live (dev commands use their own `dev` environment)
      --node <NODE>    
      --block <BLOCK>  
      --yes            Answer yes to confirmations (scripted tests against a test account only)
      --json           One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help           Print help
```

#### `azctl alerts resolve`

Close an open page by hand, with an audit row: only a page of a class this AzCtl does not know (a newer watcher wrote it) or one a release retired; a page of a known class is closed by its rule

```
azctl alerts resolve [OPTIONS] <KEY>

Arguments:
  <KEY>  The page's key, as `alerts list` shows it (`node-down:n7`)

Options:
      --dry-run    Show the plan; change nothing
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl alerts rules`

Every alert class: its severity, when it opens, its notice and what to do

```
azctl alerts rules [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl alerts silence`

Silences: alerts matching labels open and show as silenced, but page nobody until the silence ends (at most 90 days)

```
azctl alerts silence [OPTIONS] <COMMAND>

Commands:
  add     A silence: `--match alert=offsite-missing [--match node=7] [--match site=ams1] --for 14d --reason "..."`. Every matcher must hold; labels: alert, node, block, site, severity
  list    The silences in force
  expire  End a silence now: what it held back pages on the watcher's next run

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl alerts silence add`

A silence: `--match alert=offsite-missing [--match node=7] [--match site=ams1] --for 14d --reason "..."`. Every matcher must hold; labels: alert, node, block, site, severity

```
azctl alerts silence add [OPTIONS] --match <LABEL=VALUE> --for <DURATION> --reason <REASON>

Options:
      --env <ENV>            Environment: trial | live (dev commands use their own `dev` environment)
      --match <LABEL=VALUE>  `label=value`, repeated; all must hold
      --for <DURATION>       How long: 2h, 14d (at most 90 days; a silence always ends)
      --yes                  Answer yes to confirmations (scripted tests against a test account only)
      --json                 One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --reason <REASON>      Why: shown next to the silenced alerts
      --author <AUTHOR>      Who (default: AZLIN_OPERATOR, else the login name)
  -h, --help                 Print help
```

##### `azctl alerts silence list`

The silences in force

```
azctl alerts silence list [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl alerts silence expire`

End a silence now: what it held back pages on the watcher's next run

```
azctl alerts silence expire [OPTIONS] <ID>

Arguments:
  <ID>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl secrets`

The secrets repo (D26): age-encrypted YAML per environment, your identity in the keychain

```
azctl secrets [OPTIONS] <COMMAND>

Commands:
  init               Your identity (in the keychain; a new one's private key printed once, to keep) and the repo layout; `--local` without a remote
  edit               Decrypt a file into $EDITOR, re-encrypt on save; plaintext never stays on disk
  get                A value: `trial/cloudflare.token`
  set                
  list               
  push               Install a Worker's secrets from the secrets repo: `push token-server` or `push watcher`
  rotate             A new value for what ctl mints itself: `token-master` (a new generation, §4.9), `node-admin <node>|--all` (through the node, §7.2), `box-keys` (the keys the control database's secrets are sealed to, changed once to P-384 with ML-KEM-1024), `identity` (this computer's key to the secrets repo, changed once the same way); provider keys rotate at the provider
  anchor             The keychain's token-master generation as the nodes' trust anchor (node.toml `master_keys`, through each node's admin token); they drop their pinned trust (§4.9)
  add-recipient      A key that opens the secrets repo and the servers' daily exports of the control database: its public key joins the repo's recipients, every file is encrypted again, and the servers are told (node_config backup_recipients)
  remove-recipient   A key that no longer opens them: it leaves the repo's recipients and the servers' row. What it could read stays readable by it (the repo's history, the exports already made)
  recipients         The computers that open the secrets repo, by fingerprint, and whether their list counts here
  accept-recipients  Seal files for the list of the repo from now on: for a list that another computer of yours changed. Compare its fingerprint with the one that `azctl secrets recipients` shows there
  status             The presence and age of every secret ctl rotates or renews (never a value)
  issuer-keys        The blind-RSA issuer keys of every tier for a year, added to the token server's set

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl secrets init`

Your identity (in the keychain; a new one's private key printed once, to keep) and the repo layout; `--local` without a remote

```
azctl secrets init [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --local      
      --dry-run    The plan: which identity and which repo, nothing made
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl secrets edit`

Decrypt a file into $EDITOR, re-encrypt on save; plaintext never stays on disk

```
azctl secrets edit [OPTIONS] <FILE>

Arguments:
  <FILE>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl secrets get`

A value: `trial/cloudflare.token`

```
azctl secrets get [OPTIONS] <PATH>

Arguments:
  <PATH>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl secrets set`

```
azctl secrets set [OPTIONS] <PATH> <VALUE>

Arguments:
  <PATH>   
  <VALUE>  The value, or `-` to read it from stdin (keeps it off the command line)

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl secrets list`

```
azctl secrets list [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl secrets push`

Install a Worker's secrets from the secrets repo: `push token-server` or `push watcher`

```
azctl secrets push [OPTIONS] <WHAT>

Arguments:
  <WHAT>  

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl secrets rotate`

A new value for what ctl mints itself: `token-master` (a new generation, §4.9), `node-admin <node>|--all` (through the node, §7.2), `box-keys` (the keys the control database's secrets are sealed to, changed once to P-384 with ML-KEM-1024), `identity` (this computer's key to the secrets repo, changed once the same way); provider keys rotate at the provider

```
azctl secrets rotate [OPTIONS] <NAME> [TARGET]

Arguments:
  <NAME>    
  [TARGET]  `node-admin`: the node

Options:
      --all        `node-admin`: every node
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --dry-run    Show the plan; change nothing
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl secrets anchor`

The keychain's token-master generation as the nodes' trust anchor (node.toml `master_keys`, through each node's admin token); they drop their pinned trust (§4.9)

```
azctl secrets anchor [OPTIONS] [NODE]

Arguments:
  [NODE]  

Options:
      --all        Every node
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --dry-run    Show the plan; change nothing
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl secrets add-recipient`

A key that opens the secrets repo and the servers' daily exports of the control database: its public key joins the repo's recipients, every file is encrypted again, and the servers are told (node_config backup_recipients)

```
azctl secrets add-recipient [OPTIONS] <PUBKEY>

Arguments:
  <PUBKEY>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl secrets remove-recipient`

A key that no longer opens them: it leaves the repo's recipients and the servers' row. What it could read stays readable by it (the repo's history, the exports already made)

```
azctl secrets remove-recipient [OPTIONS] <PUBKEY>

Arguments:
  <PUBKEY>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl secrets recipients`

The computers that open the secrets repo, by fingerprint, and whether their list counts here

```
azctl secrets recipients [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl secrets accept-recipients`

Seal files for the list of the repo from now on: for a list that another computer of yours changed. Compare its fingerprint with the one that `azctl secrets recipients` shows there

```
azctl secrets accept-recipients [OPTIONS] <FINGERPRINT>

Arguments:
  <FINGERPRINT>  The fingerprint of the list

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl secrets status`

The presence and age of every secret ctl rotates or renews (never a value)

```
azctl secrets status [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl secrets issuer-keys`

The blind-RSA issuer keys of every tier for a year, added to the token server's set

```
azctl secrets issuer-keys [OPTIONS]

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --year <YEAR>  The year (default: this year)
      --dry-run      Show the plan; change nothing
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

### `azctl providers`

The environment's providers: each a name you pick, a provider type (`providers types`) and that type's fields; secret fields go to the secrets repo. `providers status` lists their servers next to ours

```
azctl providers [OPTIONS] <COMMAND>

Commands:
  types   Every provider type with what azctl does through it and its fields
  list    The environment's providers: their types and fields (secret fields by name only)
  add     Add a provider: a name you pick, its type, the type's fields (`--set field=value`, once per field; `--set field=-` reads a secret from stdin)
  set     Change fields of a provider (`--set field=value`; an empty value clears a field that is no secret, `--set field=-` reads a secret from stdin)
  remove  Remove a provider from this computer's configuration (its secrets stay in the secrets repo)
  status  Every server provider's servers next to ours (the providers with an API)

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

A provider is a name you pick (1 to 32 of a-z, 0-9 and `-`), a provider type and that type's fields.
The fields that are no secrets live in ctl.toml (`[envs.<env>.providers.<name>]`, the type as
`type`); the secret ones in the secrets repo (`<env>/provider-<name>.<field>`), so listing the
providers never needs the keychain. A command that needs a provider takes `--provider <name>`, or
the environment's only provider that can do what it needs; with several it asks for `--provider`.
The types, their fields and what azctl does through each: iso/docs/PROVIDERS.md.

#### `azctl providers types`

Every provider type with what azctl does through it and its fields

```
azctl providers types [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

Per type: its id (`--type <id>`, `type = "<id>"` in ctl.toml), its label, a sentence on what it is,
its capabilities (`servers`, `order`, `create`, `firewall`, `reverse-dns`, `costs`, `dns`,
`object-storage`) and its fields (text, secret, number or choice; required or not; default; help).
Needs no environment and no keychain.

#### `azctl providers list`

The environment's providers: their types and fields (secret fields by name only)

```
azctl providers list [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

Per provider: its name, type and label, its capabilities, the fields that are no secrets (each
with its value or its default), the names of its secret fields, the values of its choice fields,
and the required fields it lacks (secrets are not looked at: that needs the keychain). A type this
azctl does not know is shown as such.

#### `azctl providers add`

Add a provider: a name you pick, its type, the type's fields (`--set field=value`, once per field; `--set field=-` reads a secret from stdin)

```
azctl providers add [OPTIONS] --type <KIND> <NAME>

Arguments:
  <NAME>  

Options:
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --type <KIND>        The provider type (`azctl providers types`)
      --set <FIELD=VALUE>  
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --dry-run            
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

The values are checked against the type's schema first: a field the type does not have, a value a
field does not take and a missing required field are refused. The secrets go to the secrets repo
first, then the rest to ctl.toml (a provider without its secrets would fail every call). Refused
when the environment has a provider of that name already. For example:
`azctl providers add bucket1 --type s3-compatible --set endpoint=https://s3.example.com --set
bucket=azlin-overflow --set access_key=<id> --set secret_key=-`.

#### `azctl providers set`

Change fields of a provider (`--set field=value`; an empty value clears a field that is no secret, `--set field=-` reads a secret from stdin)

```
azctl providers set [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --set <FIELD=VALUE>  
      --dry-run            
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help               Print help
```

#### `azctl providers remove`

Remove a provider from this computer's configuration (its secrets stay in the secrets repo)

```
azctl providers remove [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

Its secrets stay in the secrets repo (`<env>/provider-<name>.yaml`; another computer may still use
them, `azctl secrets edit` removes them).

#### `azctl providers status`

Every server provider's servers next to ours (the providers with an API)

```
azctl providers status [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

Per provider with an API that lists servers: each server's id, IPv4, product, datacenter (or
location), status, whether it is cancelled, and our node at that IPv4 (`-`: none). A provider whose
list could not be read shows why; the others still show. Ends with the number of API calls.

### `azctl lb`

The Cloudflare load balancer and DNS (`lb sync` makes Cloudflare match Turso)

```
azctl lb [OPTIONS] <COMMAND>

Commands:
  sync  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl lb sync`

```
azctl lb sync [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl dns`

DNS helpers (`dns rdns` sets reverse DNS for every node IP)

```
azctl dns [OPTIONS] <COMMAND>

Commands:
  rdns      
  failover  The failover domain (D36, §7.12): `enable`, `disable`, `status`
  check     Which of the failover domain's DNS provider's APIs answers its token (read-only), and whether the provider's choice of API should change
  stale     The names each node serves from a stale answer (its resolver's `dns.stale_names`, through the admin port), with the NXDOMAINs among them
  forget    "This name really does not exist any more - forget it": the signed node_config row `dns_forget:<name>`; the nodes drop its stale answer at their next poll

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl dns rdns`

```
azctl dns rdns [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl dns failover`

The failover domain (D36, §7.12): `enable`, `disable`, `status`

```
azctl dns failover [OPTIONS] <COMMAND>

Commands:
  enable   The node records at the failover domain's DNS provider, the failover certificate, then the signed node_config row: every credential refresh names n<ID>.<failover domain> too
  disable  The node_config row emptied: refreshes stop naming the failover domain (records and certificates stay)
  status   The zone, the token, the row, the records and every block's failover certificate

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl dns failover enable`

The node records at the failover domain's DNS provider, the failover certificate, then the signed node_config row: every credential refresh names n<ID>.<failover domain> too

```
azctl dns failover enable [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

The node records `n<ID>.<failover domain>` at the failover domain's DNS provider (`lb sync`'s
failover part), the failover certificate when a block has none or it is due (`cert issue
--failover`), then the signed `node_config` row `failover_domain`: from the next refresh on, every
node in the answer has its `failover_url` and the `failover` list ends with those URLs. The DNS
provider is the one `envs.<env>.failover_dns` names, else the environment's only provider that
keeps DNS records. The plan (`--dry-run`) names what is missing: such a provider, its `zone_id`
(`azctl providers set <provider> --set zone_id=<zone id>`), its `token` (`--set token=-`), and
`envs.<env>.failover_domain` (default `azlin-dns-failover.com`).

##### `azctl dns failover disable`

The node_config row emptied: refreshes stop naming the failover domain (records and certificates stay)

```
azctl dns failover disable [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

Empties the signed `failover_domain` row: refreshes stop naming the domain. The records and the
certificates stay (harmless; `enable` turns it on again at once).

##### `azctl dns failover status`

The zone, the token, the row, the records and every block's failover certificate

```
azctl dns failover status [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

The domain, its DNS provider, whether the zone and the token are set, whether it is on, the node
records wanted and present at the DNS provider, and every block's failover certificate. Exits 1 when it is on and a
certificate is due or missing.

#### `azctl dns check`

Which of the failover domain's DNS provider's APIs answers its token (read-only), and whether the provider's choice of API should change

```
azctl dns check [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

For a DNS provider whose type offers more than one API (a choice field picks one): each API is
asked for its zones with the provider's token. Read-only; needs no Turso. Per API: answers (how
many zones, whether the failover zone, the provider's `zone_id` or a zone named like the failover
domain, is among them), refuses the token (401/403), gone (404/410), another status, or no answer.
Then the advice: keep the choice, or `azctl providers set <provider> --set <field>=<api>`. Exits 1
when the chosen API is not the one that holds the zone. Run it on day one of a semi-live server. A
type with one API has nothing to check (refused). The choice field picks the API for `lb sync`'s
failover records and `cert issue|renew --failover`'s DNS-01 TXT records.

#### `azctl dns stale`

The names each node serves from a stale answer (its resolver's `dns.stale_names`, through the admin port), with the NXDOMAINs among them

```
azctl dns stale [OPTIONS]

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --node <NODE>  One node (`n3` or `3`); all of them by default
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

The names each node serves from a stale answer (its `/admin/status` `dns.stale_names`, through the
admin port and token): the name, the addresses, when a resolver last answered, since when it is
stale, whether a resolver said NXDOMAIN and whether the name is in the operator's own zones (those
keep their stale answer over an NXDOMAIN; every other name loses it, RFC 8767). Each line names its
`azctl dns forget` command.

#### `azctl dns forget`

"This name really does not exist any more - forget it": the signed node_config row `dns_forget:<name>`; the nodes drop its stale answer at their next poll

```
azctl dns forget [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --node <NODE>  Only this node (`n3` or `3`)
      --all          Every node (the default)
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --dry-run      
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

"This name really does not exist any more - forget it": the signed `node_config` row
`dns_forget:<name>` = `<unix seconds> all` (or `<ids>` with `--node`; neither: every node). Each
node applies it once at its next poll (30 s): the name leaves its resolver's cache and
`dns-cache.json`, a `dns_forget` event goes to Turso, the next lookup asks the resolvers. Asks the
question in those words (`--yes` answers it; the AzCtl GUI asks it in a dialog first). Forgetting a
name again later writes a newer time, which the nodes apply again.

### `azctl vswitch`

The opt-in vSwitch between the block's servers: `vswitch set` (node.toml [vswitch] through each node's admin port, then the signed rows that move the cluster port onto it), `vswitch status`

```
azctl vswitch [OPTIONS] <COMMAND>

Commands:
  set     Put the block's nodes (or one node) on the vSwitch, or take them off it (`--off`). Order the private network at the provider and attach the servers first (the plan says how)
  status  Per node: the signed row, what its VLAN reports, whether the peers dial it there

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

The opt-in vSwitch (PLAN §8.1 "vSwitch"). Order the private network at the provider and attach the
block's servers first (the plan lists the steps as warnings). `set` plans, asks, then: per node `POST /admin/vswitch`
with its admin token (node.toml `[vswitch]`; init brings up `vlan<id>`), waits until every VLAN is
up (60 s each), then writes the signed rows `vswitch_addr:<id>`; a node dials a peer there only when
both have one and it answers. `--off` empties the rows first, then removes the sections. `status`
exits 1 when a node has a row but its VLAN is not up with that address.

#### `azctl vswitch set`

Put the block's nodes (or one node) on the vSwitch, or take them off it (`--off`). Order the private network at the provider and attach the servers first (the plan says how)

```
azctl vswitch set [OPTIONS]

Options:
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --vlan <VLAN>        The VLAN id the provider shows for the private network
      --subnet <SUBNET>    A private subnet: each node gets the subnet plus its id (10.42.0.0/24: n3 is 10.42.0.3)
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --mtu <MTU>          The vSwitch's MTU [default: 1400]
      --block <BLOCK>      Only this block's nodes
      --node <NODE>        Only this node (`n3` or `3`), with `--address` or the subnet
      --address <ADDRESS>  The node's address with its prefix (10.42.0.13/24), with `--node`
      --off                Off the vSwitch: the rows emptied first (the peers go back to the public addresses), then [vswitch] removed
      --dry-run            
  -h, --help               Print help
```

#### `azctl vswitch status`

Per node: the signed row, what its VLAN reports, whether the peers dial it there

```
azctl vswitch status [OPTIONS]

Options:
      --block <BLOCK>  
      --env <ENV>      Environment: trial | live (dev commands use their own `dev` environment)
      --yes            Answer yes to confirmations (scripted tests against a test account only)
      --json           One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help           Print help
```

### `azctl firewall`

The providers' firewalls in front of the nodes (§7.1): 443 open, 7000 to the block, 9100 and 22 to the operator (`firewall sync --admin-from <cidr>`)

```
azctl firewall [OPTIONS] <COMMAND>

Commands:
  sync    The server providers' firewalls in front of the nodes, as each provider's type lays them out (rules per server, or one firewall per block)
  status  Per node: its provider's firewall, the node firewall (node.toml `[firewall]`), and what stands in front of it; a warning for a block with a node that has neither. Read-only
  set     The node firewall (node.toml `[firewall]`) on or off on running nodes, one after the other: each node's admin port takes the change, init applies it within seconds, and the next node waits until the node says it is on (or off)

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl firewall sync`

The server providers' firewalls in front of the nodes, as each provider's type lays them out (rules per server, or one firewall per block)

```
azctl firewall sync [OPTIONS]

Options:
      --block <BLOCK>            Only this block's nodes
      --env <ENV>                Environment: trial | live (dev commands use their own `dev` environment)
      --admin-from <ADMIN_FROM>  Where you work from (a CIDR, repeatable; default: envs.<env>.admin_from)
      --yes                      Answer yes to confirmations (scripted tests against a test account only)
      --dry-run                  
      --json                     One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help                     Print help
```

What a node's firewall lets in is the same at every provider: 443 (S3 over TLS) and 7001/udp (S3
over iroh) open to everyone, 9000 while the block has no certificate, 7000 from each peer (as
ranges once the provider's rule limit is reached), 9100 and 22 from each admin address. How a
provider takes it (rules per server, one firewall per block, its limits, replies and ICMP) is its
type's: iso/docs/PROVIDERS.md. Nodes of a provider whose type has no firewall are skipped. IPv6 is
not filtered (the nodes listen on IPv4 only).

#### `azctl firewall status`

Per node: its provider's firewall, the node firewall (node.toml `[firewall]`), and what stands in front of it; a warning for a block with a node that has neither. Read-only

```
azctl firewall status [OPTIONS]

Options:
      --block <BLOCK>  Only this block's nodes
      --env <ENV>      Environment: trial | live (dev commands use their own `dev` environment)
      --yes            Answer yes to confirmations (scripted tests against a test account only)
      --json           One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help           Print help
```

Read-only. Per node: the provider whose server it is (matched by IPv4; `none` when no provider
with an API lists it) and its firewall as the provider's type reads it (`active`, `disabled`,
`applied`, `not applied`, `unavailable (...)`, `none`), the node firewall (node.toml `[firewall]` in
azctl's copy and the node's `/admin/status` `net.firewall.state`: on, off, failed with the reason),
and what stands in front of it: both, the provider's, the node's, NEITHER (mutual TLS and the admin
token only) or unknown. Per block a
warning naming the nodes with neither. Exits 1 unless every node has one. `node provision` turns the
node firewall on unless `envs.<env>.node_firewall false` says otherwise.

#### `azctl firewall set`

The node firewall (node.toml `[firewall]`) on or off on running nodes, one after the other: each node's admin port takes the change, init applies it within seconds, and the next node waits until the node says it is on (or off)

```
azctl firewall set [OPTIONS]

Options:
      --env <ENV>                Environment: trial | live (dev commands use their own `dev` environment)
      --node <NODE>              This node (`n3` or `3`)
      --block <BLOCK>            Every node of this block
      --yes                      Answer yes to confirmations (scripted tests against a test account only)
      --enabled <ENABLED>        `true` or `false` [possible values: true, false]
      --json                     One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --admin-from <ADMIN_FROM>  Where the admin port answers from while the firewall is on (IPv4 ranges, comma separated; "" opens it to anyone, the token still guards it). Without it each node keeps its own
      --lock-out                 Apply an --admin-from that holds no range with this machine's address (as the node sees it). A node refuses such a list otherwise: the admin port would close to you and only the rescue system would reach the node's settings again
      --dry-run                  
  -h, --help                     Print help
```

The node firewall (node.toml `[firewall]`) on or off on running nodes. The plan names, per node, the
change (`POST /admin/firewall` with its admin token: `enabled`, and `admin_from` when given; without
it each node keeps its own) and the wait until the node's `/admin/status` says `net.firewall.state`
is on (or off); then the next node. The run stops at the first node that does not get there.
`--admin-from` takes IPv4 ranges, comma separated (at most 16; `""` opens the admin port to anyone,
the token still guards it). The plan warns where each admin port answers from once the firewall is
on: run azctl from there, or only the rescue system (node.toml on the ESP) undoes it. Off is
destructive: unless the provider's firewall stands in front, mutual TLS and the admin token are all that
is left. azctl's copy of the node's node.toml follows. The node writes node.toml through init (the
same channel as `POST /admin/vswitch`), and init applies the ruleset or removes it within seconds.
AzCtl: Network > Firewalls, Enable / Disable on each node's row (the confirm shows the plan, the card
the result).

### `azctl cert`

The block certificate (D13): `cert issue` (Let's Encrypt, DNS-01 at Cloudflare), `renew` (when two thirds of its life are over), `status`, `import` (certbot's or another's)

```
azctl cert [OPTIONS] <COMMAND>

Commands:
  issue          Issue `*.<domain>` and `<domain>` and seal the certificate into tls_certs for every block
  renew          Issue again when a block's certificate is two thirds through its life or missing
  status         Every block's certificate: valid until, days left, whether renewal is due
  schedule       `renew` and `renew --failover` every day on this machine: a launchd agent (macOS) or a systemd user timer, written; the plan names the command that loads it
  import         A certificate from elsewhere: the chain and its key as PEM files
  setup          The nodes' own certificates, renewed by the token server: the ACME account and its key for the Worker, then the CAA and `_acme-challenge` CNAME records, printed and checked over DNS. Nothing in DNS is changed; `--enable` switches the renewal on once every check passed
  retire-shared  Delete the shared certificate rows (and their sealed keys) once every node has its own

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl cert issue`

Issue `*.<domain>` and `<domain>` and seal the certificate into tls_certs for every block

```
azctl cert issue [OPTIONS]

Options:
      --env <ENV>              Environment: trial | live (dev commands use their own `dev` environment)
      --staging                Let's Encrypt's staging CA (nodes need its root in node.toml `[tls] extra_roots`)
      --directory <DIRECTORY>  Another ACME directory URL
      --yes                    Answer yes to confirmations (scripted tests against a test account only)
      --failover               The failover domain's certificate (D36): DNS-01 at its DNS provider, into tls_domain_certs
      --json                   One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --dry-run                
  -h, --help                   Print help
```

Needs `<env>/cloudflare.token` (DNS edit) and `cloudflare.zone_id`; the ACME account key is made on
the first run and kept in the keychain as `<env>/acme-account`. Let's Encrypt issues at most five
certificates for the same names per week. `--failover` issues `*.<failover domain>` and the
domain instead (DNS-01 at the failover domain's DNS provider: its `token` and `zone_id`, see `dns
failover enable`) into `tls_domain_certs`; the nodes serve it to handshakes for `n<ID>.<failover domain>` (SNI).

#### `azctl cert renew`

Issue again when a block's certificate is two thirds through its life or missing

```
azctl cert renew [OPTIONS]

Options:
      --env <ENV>              Environment: trial | live (dev commands use their own `dev` environment)
      --staging                
      --directory <DIRECTORY>  
      --yes                    Answer yes to confirmations (scripted tests against a test account only)
      --failover               The failover domain's certificate (D36); not configured: nothing to do
      --json                   One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --force                  Issue even when nothing is due
      --dry-run                
  -h, --help                   Print help
```

A block without a certificate gets the freshest one of another block (its key resealed; no new
order).

#### `azctl cert status`

Every block's certificate: valid until, days left, whether renewal is due

```
azctl cert status [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

Exits 1 when a block's certificate is due (or missing), the failover domain's included when its
zone is configured. A block whose nodes all serve their own certificate for the domain (each valid
for two more weeks, its renewal not failing) needs no shared one: it is not due, and `cert renew`
neither orders nor copies one for it, so the shared certificate stays gone after
`cert retire-shared`.

#### `azctl cert schedule`

`renew` and `renew --failover` every day on this machine: a launchd agent (macOS) or a systemd user timer, written; the plan names the command that loads it

```
azctl cert schedule [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

Writes a daily job for the environment that runs `cert renew` and then `cert renew --failover`
(the second also when the first fails): `~/Library/LaunchAgents/io.azlin.cert-renew.<env>.plist`
on macOS (log in `~/Library/Logs`), `~/.config/systemd/user/azlin-cert-renew-<env>.{service,timer}`
elsewhere. The plan and the answer name the one command that loads it (`launchctl bootstrap ...` or
`systemctl --user enable --now ...`).

#### `azctl cert import`

A certificate from elsewhere: the chain and its key as PEM files

```
azctl cert import [OPTIONS] --cert <CERT> --key <KEY>

Options:
      --cert <CERT>  
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --key <KEY>    
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --dry-run      
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

#### `azctl cert setup`

The nodes' own certificates, renewed by the token server: the ACME account and its key for the Worker, then the CAA and `_acme-challenge` CNAME records, printed and checked over DNS. Nothing in DNS is changed; `--enable` switches the renewal on once every check passed

```
azctl cert setup [OPTIONS]

Options:
      --challenge-zone <CHALLENGE_ZONE>
          The challenge zone the CNAMEs point into (default: the token Worker's CHALLENGE_ZONE)
      --env <ENV>
          Environment: trial | live (dev commands use their own `dev` environment)
      --resolver <RESOLVER>
          The DNS-over-HTTPS resolver the records are checked at (JSON)
      --yes
          Answer yes to confirmations (scripted tests against a test account only)
      --directory <DIRECTORY>
          Another ACME directory URL (default Let's Encrypt's)
      --json
          One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --enable
          Set the signed node_config `tls_domains` once every check passed
      --dry-run
          
  -h, --help
          Print help
```

#### `azctl cert retire-shared`

Delete the shared certificate rows (and their sealed keys) once every node has its own

```
azctl cert retire-shared [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl release`

Releases (§16.2): prepare (commit a tag's release decisions), allow-downgrade, the keys

```
azctl release [OPTIONS] <COMMAND>

Commands:
  prepare          Commit `releases/<tag>/release.toml` (the release decisions every manifest of the tag carries) and tag the commit; CI and the owner's machine then build the tag
  allow-downgrade  Sign a downgrade permission for one older release (`azctl rollback --permission <file>`): init stages a version below a node's floor only with it
  offline-sign     On the offline machine: sign an image's `manifest.json` (then `azctl image sign --signature` on the owner's machine), or a downgrade permission, with the key of a sealed export. What is signed is printed before the passphrase is asked for. Needs no network and no settings
  key              The release keys: a new one with its 2-of-3 shares, one rebuilt from two shares, their state

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl release prepare`

Commit `releases/<tag>/release.toml` (the release decisions every manifest of the tag carries) and tag the commit; CI and the owner's machine then build the tag

```
azctl release prepare [OPTIONS] --floor <FLOOR> --min-from <MIN_FROM> <TAG>

Arguments:
  <TAG>  

Options:
      --env <ENV>                      Environment: trial | live (dev commands use their own `dev` environment)
      --floor <FLOOR>                  The lowest version a node that ran this release may ever run again
      --min-from <MIN_FROM>            The lowest running version that hands over to this release directly
      --yes                            Answer yes to confirmations (scripted tests against a test account only)
      --approvers-min <APPROVERS_MIN>  The lowest approver list a node running this release accepts [default: 1]
      --json                           One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help                           Print help
```

#### `azctl release allow-downgrade`

Sign a downgrade permission for one older release (`azctl rollback --permission <file>`): init stages a version below a node's floor only with it

```
azctl release allow-downgrade [OPTIONS] --out <OUT> <VERSION>

Arguments:
  <VERSION>  

Options:
      --env <ENV>         Environment: trial | live (dev commands use their own `dev` environment)
      --out <OUT>         Where the permission is written
      --dev               With the sealed dev key; else the Keychain's release key
      --yes               Answer yes to confirmations (scripted tests against a test account only)
      --json              One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --passphrase-stdin  The dev key's passphrase from one line of stdin (what the GUI does)
  -h, --help              Print help
```

#### `azctl release offline-sign`

On the offline machine: sign an image's `manifest.json` (then `azctl image sign --signature` on the owner's machine), or a downgrade permission, with the key of a sealed export. What is signed is printed before the passphrase is asked for. Needs no network and no settings

```
azctl release offline-sign [OPTIONS] --key <KEY> --out <OUT> [MANIFEST]

Arguments:
  [MANIFEST]  The manifest, as `azctl image sign --dry-run` checked it on the owner's machine

Options:
      --downgrade <DOWNGRADE>  Sign a downgrade permission for this version instead
      --env <ENV>              Environment: trial | live (dev commands use their own `dev` environment)
      --key <KEY>              The key's sealed export (`release key new --offline-export`)
      --yes                    Answer yes to confirmations (scripted tests against a test account only)
      --json                   One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --out <OUT>              Where the signature goes; a file that is there is never written over
      --passphrase-stdin       
  -h, --help                   Print help
```

#### `azctl release key`

The release keys: a new one with its 2-of-3 shares, one rebuilt from two shares, their state

```
azctl release key [OPTIONS] <COMMAND>

Commands:
  new     A new release key: the seed split 2 of 3 (share A comes with the phone's pairing), share B sealed under its own passphrase into a file, share C printed. The key goes into the macOS Keychain behind a fingerprint; `--dev` makes the sealed dev key of a dev build instead. `--offline-export <file>` makes a whole key on the offline machine (the next key, or the offline signer's)
  import  The release key rebuilt from any two shares (a sealed share file asks for its passphrase), checked against the public key the shares name
  status  The dev key, the compiled-in current and next keys, the Keychain
  forget  Remove the release key from this computer's Keychain: only its shares or its export bring it back

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

Its subcommands: `release key new [--dev] --share-b <file> [--share-c <file>] [--offline-export <file>] [--passphrase-stdin] [--dry-run]`, `release key import [--dev] --share <file> --share <file> [--passphrase-stdin] [--dry-run]`, `release key status` (iso/docs/AZCTL-JSON.md has their documents).

##### `azctl release key new`

A new release key: the seed split 2 of 3 (share A comes with the phone's pairing), share B sealed under its own passphrase into a file, share C printed. The key goes into the macOS Keychain behind a fingerprint; `--dev` makes the sealed dev key of a dev build instead. `--offline-export <file>` makes a whole key on the offline machine (the next key, or the offline signer's)

```
azctl release key new [OPTIONS]

Options:
      --dev
          
      --env <ENV>
          Environment: trial | live (dev commands use their own `dev` environment)
      --share-b <SHARE_B>
          Where share B goes (removable media in the safe)
      --yes
          Answer yes to confirmations (scripted tests against a test account only)
      --json
          One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --share-c <SHARE_C>
          Where share C's text goes for printing (default: the terminal; required under --json)
      --offline-export <OFFLINE_EXPORT>
          
      --passphrase-stdin
          
      --dry-run
          
  -h, --help
          Print help
```

##### `azctl release key import`

The release key rebuilt from any two shares (a sealed share file asks for its passphrase), checked against the public key the shares name

```
azctl release key import [OPTIONS]

Options:
      --dev                
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --share <SHARES>     
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --export <EXPORT>    The rotation: the next key's sealed export becomes the key of this computer
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --share-b <SHARE_B>  With `--export`: where the shares B and C of the key go, as for `release key new`
      --share-c <SHARE_C>  
      --passphrase-stdin   
      --dry-run            
  -h, --help               Print help
```

##### `azctl release key status`

The dev key, the compiled-in current and next keys, the Keychain

```
azctl release key status [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

##### `azctl release key forget`

Remove the release key from this computer's Keychain: only its shares or its export bring it back

```
azctl release key forget [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl image`

Release images: import from CI, reproduce, sign, upload, verify, activate, push, media, retire, gc (iso/docs/RELEASES.md)

```
azctl image [OPTIONS] <COMMAND>

Commands:
  list       The images in the control database, newest first, with their state and approvals
  import-ci  A CI artifact (a run's, from GitHub, or a directory) into the staging directory, checked: SHA256SUMS, the manifest, commit = tag, inputs = pins, a new ordered version, registered profiles with equal device sets, the size cap, every chunk's hash
  reproduce  The local build at the tag (`azctl build --image <slug>`) against CI's artifact
  sign       Every check again from the files, then the signature (`--dev`: the sealed dev key)
  upload     The signed image's chunks into release_blobs, then its rows (state uploaded)
  verify     Everything read back as a node reads it (state verified)
  activate   A verified image goes live; a release image only with a phone's approval
  push       The signed image straight to a node's admin port (a fix during a control-plane outage)
  media      A new server's boot media from the control database, checked against the signed manifest
  retire     The image retired: no node may be told to run it
  gc         The chunks no node can need (a plan unless --apply)

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

Their arguments: `image import-ci <image_slug> <version> (--run <id> | --dir <path>)`, `image reproduce <image_slug> <version>`, `image sign <image_slug> <version> [--dev] [--passphrase-stdin] [--dry-run]`, `image upload|verify|retire <image_slug> <version> [--dry-run]`, `image activate <image_slug> <version> [--approval <file> | --ask-phone] --confirm <version> [--dry-run]`, `image push <image_slug> <version> --node <n> [--approval <file> | --ask-phone] [--dry-run]` (`--ask-phone`: a paired approver's phone is asked now, and the run waits two minutes for it), `image media <image_slug> <version> --iso|--disk`, `image gc [--apply]`.

#### `azctl image list`

The images in the control database, newest first, with their state and approvals

```
azctl image list [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl image import-ci`

A CI artifact (a run's, from GitHub, or a directory) into the staging directory, checked: SHA256SUMS, the manifest, commit = tag, inputs = pins, a new ordered version, registered profiles with equal device sets, the size cap, every chunk's hash

```
azctl image import-ci [OPTIONS] <IMAGE_SLUG> <VERSION>

Arguments:
  <IMAGE_SLUG>  
  <VERSION>     

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --run <RUN>  The GitHub Actions run of iso-image.yml
      --dir <DIR>  A directory holding the artifact instead
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl image reproduce`

The local build at the tag (`azctl build --image <slug>`) against CI's artifact

```
azctl image reproduce [OPTIONS] <IMAGE_SLUG> <VERSION>

Arguments:
  <IMAGE_SLUG>  
  <VERSION>     

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl image sign`

Every check again from the files, then the signature (`--dev`: the sealed dev key)

```
azctl image sign [OPTIONS] <IMAGE_SLUG> <VERSION>

Arguments:
  <IMAGE_SLUG>  
  <VERSION>     

Options:
      --dev                    
      --env <ENV>              Environment: trial | live (dev commands use their own `dev` environment)
      --signature <SIGNATURE>  The signature the offline signer made of this manifest (`release offline-sign`), instead of the key in the Keychain
      --yes                    Answer yes to confirmations (scripted tests against a test account only)
      --json                   One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --passphrase-stdin       
      --dry-run                
  -h, --help                   Print help
```

#### `azctl image upload`

The signed image's chunks into release_blobs, then its rows (state uploaded)

```
azctl image upload [OPTIONS] <IMAGE_SLUG> <VERSION>

Arguments:
  <IMAGE_SLUG>  
  <VERSION>     

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl image verify`

Everything read back as a node reads it (state verified)

```
azctl image verify [OPTIONS] <IMAGE_SLUG> <VERSION>

Arguments:
  <IMAGE_SLUG>  
  <VERSION>     

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl image activate`

A verified image goes live; a release image only with a phone's approval

```
azctl image activate [OPTIONS] <IMAGE_SLUG> <VERSION>

Arguments:
  <IMAGE_SLUG>  
  <VERSION>     

Options:
      --approval <APPROVAL>  The phone's approval (azlin-activate-v1), collected by the GUI
      --env <ENV>            Environment: trial | live (dev commands use their own `dev` environment)
      --ask-phone            Ask a paired approver's phone now and wait for it (two minutes), instead of a file
      --yes                  Answer yes to confirmations (scripted tests against a test account only)
      --confirm <CONFIRM>    The version again: activation is never a slip [default: ""]
      --json                 One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --dry-run              
  -h, --help                 Print help
```

#### `azctl image push`

The signed image straight to a node's admin port (a fix during a control-plane outage)

```
azctl image push [OPTIONS] --node <NODE> <IMAGE_SLUG> <VERSION>

Arguments:
  <IMAGE_SLUG>  
  <VERSION>     

Options:
      --env <ENV>            Environment: trial | live (dev commands use their own `dev` environment)
      --node <NODE>          
      --approval <APPROVAL>  
      --yes                  Answer yes to confirmations (scripted tests against a test account only)
      --ask-phone            Ask a paired approver's phone now and wait for it (two minutes), instead of a file
      --json                 One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --dry-run              
  -h, --help                 Print help
```

#### `azctl image media`

A new server's boot media from the control database, checked against the signed manifest

```
azctl image media [OPTIONS] <IMAGE_SLUG> <VERSION>

Arguments:
  <IMAGE_SLUG>  
  <VERSION>     

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --iso        
      --disk       
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl image retire`

The image retired: no node may be told to run it

```
azctl image retire [OPTIONS] <IMAGE_SLUG> <VERSION>

Arguments:
  <IMAGE_SLUG>  
  <VERSION>     

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl image gc`

The chunks no node can need (a plan unless --apply)

```
azctl image gc [OPTIONS]

Options:
      --apply      
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl pair`

Pair a phone in person (a QR code, then the same six digits on both screens); `pair list`, `pair forget <device id>`. Pairing gives no rights: `approvers add` does

```
azctl pair [OPTIONS] [COMMAND]

Commands:
  list    The phones paired with this computer, and whether each is in the approver list
  forget  This computer no longer lets the phone in (it stays in the approver list until removed)

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --name <NAME>  The name the phone shows for this computer (kept for later pairings)
  -h, --help         Print help
```

#### `azctl pair list`

The phones paired with this computer, and whether each is in the approver list

```
azctl pair list [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl pair forget`

This computer no longer lets the phone in (it stays in the approver list until removed)

```
azctl pair forget [OPTIONS] <DEVICE_ID>

Arguments:
  <DEVICE_ID>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl approvers`

The phones that approve release images: the list in the control database, and changes to it (signed by two of: this computer's release key, the offline next key, a current approver on its phone)

```
azctl approvers [OPTIONS] [COMMAND]

Commands:
  list       The current list (walked from the genesis), the paired phones, this computer
  add        A paired phone becomes an approver
  remove     An approver leaves the list (never the last one: `replace` a lost phone)
  replace    A lost phone leaves and a paired one comes, in one list (this computer and the offline next key sign it)
  sign-next  On the offline machine: the next key's signature line over a kept list

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl approvers list`

The current list (walked from the genesis), the paired phones, this computer

```
azctl approvers list [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl approvers add`

A paired phone becomes an approver

```
azctl approvers add [OPTIONS] <DEVICE_ID>

Arguments:
  <DEVICE_ID>  

Options:
      --env <ENV>         Environment: trial | live (dev commands use their own `dev` environment)
      --no-release        Do not sign with this computer's release key (the offline next key and a phone sign)
      --dev               With the sealed dev key; else the Keychain's release key
      --yes               Answer yes to confirmations (scripted tests against a test account only)
      --json              One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --passphrase-stdin  The dev key's passphrase from one line of stdin
      --sig <SIGS>        Signature lines made elsewhere: the offline next key's (`approvers sign-next`), or the file an earlier run kept
      --ask-phone         Ask a current approver to sign on its phone
      --doc <DOC>         The list an earlier run kept for the offline machine: signed again exactly as it is
  -h, --help              Print help
```

#### `azctl approvers remove`

An approver leaves the list (never the last one: `replace` a lost phone)

```
azctl approvers remove [OPTIONS] <DEVICE_ID>

Arguments:
  <DEVICE_ID>  

Options:
      --env <ENV>         Environment: trial | live (dev commands use their own `dev` environment)
      --no-release        Do not sign with this computer's release key (the offline next key and a phone sign)
      --dev               With the sealed dev key; else the Keychain's release key
      --yes               Answer yes to confirmations (scripted tests against a test account only)
      --json              One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --passphrase-stdin  The dev key's passphrase from one line of stdin
      --sig <SIGS>        Signature lines made elsewhere: the offline next key's (`approvers sign-next`), or the file an earlier run kept
      --ask-phone         Ask a current approver to sign on its phone
      --doc <DOC>         The list an earlier run kept for the offline machine: signed again exactly as it is
  -h, --help              Print help
```

#### `azctl approvers replace`

A lost phone leaves and a paired one comes, in one list (this computer and the offline next key sign it)

```
azctl approvers replace [OPTIONS] <REMOVE> <ADD>

Arguments:
  <REMOVE>  
  <ADD>     

Options:
      --env <ENV>         Environment: trial | live (dev commands use their own `dev` environment)
      --no-release        Do not sign with this computer's release key (the offline next key and a phone sign)
      --dev               With the sealed dev key; else the Keychain's release key
      --yes               Answer yes to confirmations (scripted tests against a test account only)
      --json              One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --passphrase-stdin  The dev key's passphrase from one line of stdin
      --sig <SIGS>        Signature lines made elsewhere: the offline next key's (`approvers sign-next`), or the file an earlier run kept
      --ask-phone         Ask a current approver to sign on its phone
      --doc <DOC>         The list an earlier run kept for the offline machine: signed again exactly as it is
  -h, --help              Print help
```

#### `azctl approvers sign-next`

On the offline machine: the next key's signature line over a kept list

```
azctl approvers sign-next [OPTIONS] --key <KEY> <DOC>

Arguments:
  <DOC>  

Options:
      --env <ENV>         Environment: trial | live (dev commands use their own `dev` environment)
      --key <KEY>         The next key's offline export
      --out <OUT>         Where the line goes (default: stdout)
      --yes               Answer yes to confirmations (scripted tests against a test account only)
      --json              One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --passphrase-stdin  
  -h, --help              Print help
```

### `azctl operator-card`

The card customers add this storage service with in AzDrive, azdrive and the Sync SDK: a signed text with the name, the address of the token server, the storage hosts and the key of the prices

```
azctl operator-card [OPTIONS] [COMMAND]

Commands:
  show     The published card: its name, its number, the fingerprint to tell customers, its link
  publish  Signs a card and publishes it at the token server. A later one replaces it: customers keep their drives

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl operator-card show`

The published card: its name, its number, the fingerprint to tell customers, its link

```
azctl operator-card show [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --out <OUT>  Write the card into this file
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl operator-card publish`

Signs a card and publishes it at the token server. A later one replaces it: customers keep their drives

```
azctl operator-card publish [OPTIONS] --name <NAME>

Options:
      --env <ENV>                    Environment: trial | live (dev commands use their own `dev` environment)
      --name <NAME>                  The name customers see
      --token-server <TOKEN_SERVER>  The address of the token server, https://token.example.com (dev: the local one)
      --yes                          Answer yes to confirmations (scripted tests against a test account only)
      --host <HOSTS>                 A host of the storage, or .example.com for every name below it; more than once for several
      --json                         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --contact <CONTACT>            How customers reach you [default: ""]
  -h, --help                         Print help
```

### `azctl rollout`

Releases to nodes: `rollout start <version>` (canary first, one node per block), halt, resume, status

```
azctl rollout [OPTIONS] <COMMAND>

Commands:
  start   Set `desired_release` canary first, one node per block, behind the health gate; waits for each node to come back on the new release and soak before the next one
  halt    Freeze every rollout (nodes stop picking up desired_release changes; start refuses to run)
  resume  Lift the halt
  status  Desired against running release per node, the halt flag, recent rollout actions

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl rollout start`

Set `desired_release` canary first, one node per block, behind the health gate; waits for each node to come back on the new release and soak before the next one

```
azctl rollout start [OPTIONS] <VERSION>

Arguments:
  <VERSION>  

Options:
      --block <BLOCK>          
      --env <ENV>              Environment: trial | live (dev commands use their own `dev` environment)
      --dry-run                
      --yes                    Answer yes to confirmations (scripted tests against a test account only)
      --json                   One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --wait-secs <WAIT_SECS>  Seconds to wait for a node to report the new release (then the rollout stops) [default: 1800]
      --soak-secs <SOAK_SECS>  Healthy seconds on the new release before the next node (§7.6: 10 minutes) [default: 600]
      --no-wait                Set desired_release on the first node only and return at once
  -h, --help                   Print help
```

#### `azctl rollout halt`

Freeze every rollout (nodes stop picking up desired_release changes; start refuses to run)

```
azctl rollout halt [OPTIONS]

Options:
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --reason <REASON>  [default: "operator halt"]
      --dry-run          
      --yes              Answer yes to confirmations (scripted tests against a test account only)
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help             Print help
```

#### `azctl rollout resume`

Lift the halt

```
azctl rollout resume [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl rollout status`

Desired against running release per node, the halt flag, recent rollout actions

```
azctl rollout status [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl rollback`

Every node (of one block) back to a published release at once (§7.7 rule 2)

```
azctl rollback [OPTIONS] <VERSION>

Arguments:
  <VERSION>  

Options:
      --block <BLOCK>            
      --env <ENV>                Environment: trial | live (dev commands use their own `dev` environment)
      --dry-run                  
      --yes                      Answer yes to confirmations (scripted tests against a test account only)
      --json                     One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --permission <PERMISSION>  The downgrade permission from `azctl release allow-downgrade` (needed when the version is below a node's floor)
  -h, --help                     Print help
```

### `azctl incident`

What happened to one drive: lockdowns, restores, members, revocations, events (§18.6, §18.7)

```
azctl incident [OPTIONS] <COMMAND>

Commands:
  drive  One drive's recent lockdowns, restores, member changes, revocations and node events
  list   Every drive's lockdowns, revocations, restores and token reuse of the last days, and the opt-in client error counts

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl incident drive`

One drive's recent lockdowns, restores, member changes, revocations and node events

```
azctl incident drive [OPTIONS] <ID>

Arguments:
  <ID>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl incident list`

Every drive's lockdowns, revocations, restores and token reuse of the last days, and the opt-in client error counts

```
azctl incident list [OPTIONS]

Options:
      --days <DAYS>  [default: 7]
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

### `azctl link`

Public links: block or unblock one for every node (DSA notice and action, §7.8)

```
azctl link [OPTIONS] <COMMAND>

Commands:
  block    Block a public link (and the object it maps to); nodes refuse it on their next poll
  unblock  Lift the block(s) on a link
  list     Every block, newest first

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl link block`

Block a public link (and the object it maps to); nodes refuse it on their next poll

```
azctl link block [OPTIONS] <LINK_ID>

Arguments:
  <LINK_ID>  

Options:
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --reason <REASON>  [default: "notice (DSA Art. 16)"]
      --report <REPORT>  The content report this acts on, if any
      --yes              Answer yes to confirmations (scripted tests against a test account only)
      --dry-run          
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help             Print help
```

#### `azctl link unblock`

Lift the block(s) on a link

```
azctl link unblock [OPTIONS] <LINK_ID>

Arguments:
  <LINK_ID>  

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl link list`

Every block, newest first

```
azctl link list [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl overflow`

The overflow block on an external S3 (§7.10): `overflow up` creates it, `overflow drill` proves it

```
azctl overflow [OPTIONS] <COMMAND>

Commands:
  up     Create the overflow block: the block row, the sealed remote credentials, 3 cloud VMs (dev: 3 processes)
  drill  Write, read back and delete test objects through the overflow block; recorded for `trial report`

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl overflow up`

Create the overflow block: the block row, the sealed remote credentials, 3 cloud VMs (dev: 3 processes)

```
azctl overflow up [OPTIONS]

Options:
      --env <ENV>                  Environment: trial | live (dev commands use their own `dev` environment)
      --name <NAME>                [default: b-overflow]
      --layout <LAYOUT>            [default: 2+1]
      --yes                        Answer yes to confirmations (scripted tests against a test account only)
      --endpoint <ENDPOINT>        The external S3 endpoint; default: the object-storage provider's `endpoint`
      --json                       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --bucket <BUCKET>            Default: the object-storage provider's `bucket`
      --access-key <ACCESS_KEY>    Default: the object-storage provider's `access_key`
      --secret-key <SECRET_KEY>    Default: the object-storage provider's `secret_key` from the secrets repo (keeps the secret off the command line); `-` reads it from stdin
      --storage <STORAGE>          The provider of type s3-compatible the flags fall back to (default: the environment's only object-storage provider)
      --provider <PROVIDER>        The provider that creates the block's virtual servers (default: the only one that can)
      --server-type <SERVER_TYPE>  The servers' type (default: the provider's `server_type`)
      --location <LOCATION>        Where they go (default: the provider's `location`)
      --dry-run                    
  -h, --help                       Print help
```

#### `azctl overflow drill`

Write, read back and delete test objects through the overflow block; recorded for `trial report`

```
azctl overflow drill [OPTIONS]

Options:
      --block <BLOCK>      
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --objects <OBJECTS>  [default: 20]
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --size <SIZE>        Bytes per object [default: 1048576]
  -h, --help               Print help
```

### `azctl canary`

The storage canary: writes a few objects into its bucket each round and reads back what it and the round before wrote plus a sample of older ones; rounds go into `canary_runs`, which the watcher pages on (`canary-failed`) and watches for silence (`canary-stalled`)

```
azctl canary [OPTIONS]

Options:
      --bucket <BUCKET>        [default: azlin-canary]
      --env <ENV>              Environment: trial | live (dev commands use their own `dev` environment)
      --objects <OBJECTS>      Objects per round (their sizes cycle from empty to past the 4 MiB chunk border) [default: 5]
      --yes                    Answer yes to confirmations (scripted tests against a test account only)
      --json                   One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --sample <SAMPLE>        Older objects read back per round [default: 16]
      --retention <RETENTION>  Objects older than this are deleted [default: 48h]
      --interval <INTERVAL>    Between rounds with --loop [default: 10m]
      --loop                   Round after round, for good
      --report                 The newest rounds from `canary_runs` instead of a round
  -h, --help                   Print help
```

### `azctl offsite`

The one-server stage's off-site copy: its state, an object's repair from it, a server's restore from it

```
azctl offsite [OPTIONS] <COMMAND>

Commands:
  status    The copier's state on a node: the lag, what it copied, the last error, a restore's progress
  repair    Puts back the chunks of an object that no longer read, from their range in the copy
  restore   Writes every live object of the copy into a new server through its normal write path. With --wait, every bucket it wrote is announced to its devices when it is done (see `offsite announce`)
  announce  Announces a restore to the devices of the buckets it covered (signed, one epoch up): they take the older index they meet as this restore and send again what it lacks, instead of refusing it as a rollback. `restore --wait` does it itself

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl offsite status`

The copier's state on a node: the lag, what it copied, the last error, a restore's progress

```
azctl offsite status [OPTIONS] --node <NODE>

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --node <NODE>  
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

#### `azctl offsite repair`

Puts back the chunks of an object that no longer read, from their range in the copy

```
azctl offsite repair [OPTIONS] --node <NODE> --bucket <BUCKET> --key <KEY>

Options:
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --node <NODE>      
      --bucket <BUCKET>  
      --yes              Answer yes to confirmations (scripted tests against a test account only)
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --key <KEY>        
      --dry-run          The plan only: what it reads and writes back (nothing is changed)
  -h, --help             Print help
```

#### `azctl offsite restore`

Writes every live object of the copy into a new server through its normal write path. With --wait, every bucket it wrote is announced to its devices when it is done (see `offsite announce`)

```
azctl offsite restore [OPTIONS] --node <NODE>

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --node <NODE>  
      --wait         Wait until the restore is done, show its totals and announce it
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

#### `azctl offsite announce`

Announces a restore to the devices of the buckets it covered (signed, one epoch up): they take the older index they meet as this restore and send again what it lacks, instead of refusing it as a rollback. `restore --wait` does it itself

```
azctl offsite announce [OPTIONS]

Options:
      --bucket <BUCKET>  A bucket (repeat for more)
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --node <NODE>      Every bucket of this server's block
      --yes              Answer yes to confirmations (scripted tests against a test account only)
      --as-of <AS_OF>    The moment the restored data is from (RFC 3339 or unix seconds), when known
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --dry-run          The plan only: the buckets it would announce
  -h, --help             Print help
```

A restore without `--wait` is announced afterwards with `azctl offsite announce --node <node>`. Until a
bucket is announced its devices refuse the older index as a rollback (the problem `remote-rollback`) and
change nothing; once announced they heal from what they hold.

### `azctl backup`

Our own encrypted export of Turso (the control plane): make it, drill it, restore it

```
azctl backup [OPTIONS] <COMMAND>

Commands:
  export    Exports every table of Turso, compressed and encrypted to the secrets repo's recipients
  schedule  `export --offsite` every day on this machine at the environment's `backup_at` (03:30 by default), into <config>/backups/<env>: a launchd agent (macOS) or a systemd user timer, written; the plan names the command that loads it
  drill     Opens an export, loads it into an in-memory SQLite and checks every table's rows
  restore   Loads an export into the Turso database of another environment (a fresh one)

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl backup export`

Exports every table of Turso, compressed and encrypted to the secrets repo's recipients

```
azctl backup export [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --out <OUT>  The file (default `turso-<env>-<date>.azlb` here)
      --dir <DIR>  A folder for it under its default name, where exports older than the environment's `backup_keep_days` are deleted (the newest always stays)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --offsite    Also upload it to the off-site target (`backups/`), where exports older than the environment's `backup_keep_days` are deleted (the newest always stays)
      --to <TO>    The off-site target's URL (default: the secrets repo's `<env>/offsite.url`)
  -h, --help       Print help
```

The target is any WebDAV server ([OFFSITE.md](OFFSITE.md)): the export probes it first and refuses one
that is not a WebDAV server the copy can use, with the reason.

#### `azctl backup schedule`

`export --offsite` every day on this machine at the environment's `backup_at` (03:30 by default), into <config>/backups/<env>: a launchd agent (macOS) or a systemd user timer, written; the plan names the command that loads it

```
azctl backup schedule [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl backup drill`

Opens an export, loads it into an in-memory SQLite and checks every table's rows

```
azctl backup drill [OPTIONS] --from <FROM>

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --from <FROM>  
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help         Print help
```

#### `azctl backup restore`

Loads an export into the Turso database of another environment (a fresh one)

```
azctl backup restore [OPTIONS] --from <FROM> --into-env <INTO_ENV>

Options:
      --env <ENV>            Environment: trial | live (dev commands use their own `dev` environment)
      --from <FROM>          
      --into-env <INTO_ENV>  The environment whose Turso database receives it
      --yes                  Answer yes to confirmations (scripted tests against a test account only)
      --force                Restore even when the target holds rows
      --json                 One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --maker <KEY>          The short name of the key that signed the backup, when another computer or a server made it. The refusal without it names the key
      --token-master-lost    Restore although the token master in this computer's keychain signed none of the servers in the backup, because the one that did is lost. azctl leaves these servers and clusters out afterwards
  -h, --help                 Print help
```

### `azctl verify`

Read every object of a bucket end to end and compare with recorded hashes (D49)

```
azctl verify [OPTIONS] --bucket <BUCKET>

Options:
      --bucket <BUCKET>    
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --records <RECORDS>  `{"key": "<blake3 hex>"}` from the load generator or a test drive's metadata repo
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --rate <RATE>        Read rate cap (low priority), e.g. 20MB [default: 20MB]
      --limit <LIMIT>      
      --loop               Keep verifying, round after round
  -h, --help               Print help
```

### `azctl trial`

The trial's exit checklist (§7.13)

```
azctl trial [OPTIONS] <COMMAND>

Commands:
  report  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl trial report`

```
azctl trial report [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

### `azctl voucher`

Vouchers for cash by post (D57): codes into Turso, a PDF of QR codes to print

```
azctl voucher [OPTIONS] <COMMAND>

Commands:
  list   The issued vouchers (hashes, never a code) and how many were redeemed
  issue  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl voucher list`

The issued vouchers (hashes, never a code) and how many were redeemed

```
azctl voucher list [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
  -h, --help       Print help
```

#### `azctl voucher issue`

```
azctl voucher issue [OPTIONS]

Options:
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --tier <TIER>        
      --months <MONTHS>    [default: 0]
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --value <VALUE>      Value in cents (instead of months) [default: 0]
      --count <COUNT>      [default: 1]
      --channel <CHANNEL>  [default: cash]
      --pdf <PDF>          
  -h, --help               Print help
```

### `azctl jwt`

Mint an sqld / Turso-style JWT from the environment's signing seed (local sqld only)

```
azctl jwt [OPTIONS]

Options:
      --access <ACCESS>    [default: rw]
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --expires <EXPIRES>  [default: 30d]
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --sub <SUB>          
      --dev                Dev environment: take the seed from the dev state dir
      --public-pem         Print the seed's public key instead, the PEM file sqld verifies with (`--auth-jwt-key-file`)
  -h, --help               Print help
```

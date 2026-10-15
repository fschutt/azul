# azctl command reference

Generated from `azctl --help`, one section per subcommand. Every command also takes `--env trial|live` (the default comes from `azctl config`; the local environment is `dev`), `--yes` (answer confirmations; scripted tests only) and `--json` (one JSON document on stdout instead of text: the machine mode the AzCtl GUI drives, specified in [AZCTL-JSON.md](AZCTL-JSON.md)). Every paid or destructive command takes `--dry-run`: it shows the plan and changes nothing. `azctl <command>` and `azctl ctl <command>` are the same.

The node binary has two roles: `azinit` (PID 1 of the image) and `azinit s3d --node-toml <path> [--data-dir <dir>]... [--max-volume-bytes N] [--fast-raft]`; `azctl dev up` starts it for you.

## `azctl`

Azlin Storage: the operator CLI

```
azctl [OPTIONS] <COMMAND>

Commands:
  init         Interactive first-time setup: Turso, keys, secrets repo; secrets go to the OS keychain
  config       Show or change ctl's configuration (`config set secrets.repo <url|path>`)
  schema       Apply `schema/control.sql` to the environment's database
  block        Blocks: create, list, rotate secrets
  node         Nodes: add (seed + node.toml), list
  bucket       Buckets: create, list, set flags, delete
  key          Long-lived S3 keys for third-party tools
  creds        Temporary credentials for a bucket, minted by ctl (tests and curl)
  dev          The local environment: `dev up --processes`, `dev down`, `dev status`, `dev logs`, `dev keys`, test drives, `dev use-local` for the apps on this computer
  test         The test suites: e2e, chaos, sim, kernel, gui, release, differential
  build        Build artifacts (binaries, kernels, images) locally; `build fetch` fills the input cache
  revoke       Revoke a drive or a member at once (nodes poll revocations)
  node-config  Set a runtime knob nodes read on each poll (§7.7 rule 8), e.g. `delete_rate_per_10s 2000`
  status       Fleet overview: blocks, nodes, health, repair, capacity, releases (`status b1` for one block)
  logs         Events from Turso; `--node` adds the live ring; `--since 30d` reads the rollups (`--raw` the archives)
  report       The daily report; `--discord` posts it to the webhook
  disks        SMART table for every disk, worst first
  site         Sites (§7.14): where servers stand, which image they boot, placement preference, draining
  disk         A node's disks at runtime (§7.14): status, evacuate one to pull it, rebalance, pick up a new one
  repair       Repair progress and ETA per node of a block
  capacity     Fill per block vs the 40 / 50 / 85 % thresholds and the date to order the next block
  connections  Who is connected: drives, members and devices in Turso, each node's open S3 connections, the load balancer's count
  net          DNS (Turso, the Cloudflare zone, the system resolver), reverse DNS, and per node a ping, a TCP connect, /health and the admin port; every probe timed
  speed        Upload and download throughput through each block's endpoint (and with --nodes each node)
  selftest     A test object end to end: put, head, get and blake3, list, delete, gone; every step timed
  reports      Content reports (DSA): list the open ones, decide one
  payments     Chargebacks, SEPA returns and refunds (§18.10): accept a loss, stop a mandate; never a drive
  authority    Requests from police, prosecutors and courts (§18.10): record, see what we hold, respond
  trace        Find a request id (`<node>-<seq>`) in the node's events and live ring
  watch        The watcher, natively: evaluate the alert rules once (or every --interval seconds) and send the due notices through this machine's channels
  alerts       The watcher's alerts: the open ones with what to do, a test alert, mutes, the rule table
  secrets      The secrets repo (D26): age-encrypted YAML per environment, your identity in the keychain
  hetzner      Hetzner's view next to ours
  lb           The Cloudflare load balancer and DNS (`lb sync` makes Cloudflare match Turso)
  dns          DNS helpers (`dns rdns` sets reverse DNS for every node IP)
  firewall     Hetzner's firewall in front of the nodes (§7.1): 443 open, 7000 to the block, 9100 and 22 to the operator (`firewall sync --admin-from <cidr>`)
  cert         The block certificate (D13): `cert issue` (Let's Encrypt, DNS-01 at Cloudflare), `renew` (when two thirds of its life are over), `status`, `import` (certbot's or another's)
  release      Releases (§16.2): prepare (commit the local build's sums), sign, publish, keygen
  rollout      Releases to nodes: `rollout start <version>` (canary first, one node per block), halt, resume, status
  rollback     Every node (of one block) back to a published release at once (§7.7 rule 2)
  incident     What happened to one drive: lockdowns, restores, members, revocations, events (§18.6, §18.7)
  link         Public links: block or unblock one for every node (DSA notice and action, §7.8)
  overflow     The overflow block on an external S3 (§7.10): `overflow up` creates it, `overflow drill` proves it
  verify       Read every object of a bucket end to end and compare with recorded hashes (D49)
  trial        The trial's exit checklist (§7.13)
  voucher      Vouchers for cash by post (D57): codes into Turso, a PDF of QR codes to print
  jwt          Mint an sqld / Turso-style JWT from the environment's signing seed (local sqld only)

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
  -V, --version    Print version
```

### `azctl init`

Interactive first-time setup: Turso, keys, secrets repo; secrets go to the OS keychain

```
azctl init [OPTIONS]

Options:
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --non-interactive  Non-interactive: take AZLIN_TURSO_URL / AZLIN_TURSO_TOKEN from the environment
      --yes              Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl config show`

```
azctl config show [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

Keys: `env`, `secrets.repo`, `secrets.clone_dir`, `build.<field>`, `hetzner.dns_api` (`legacy` |
`cloud`: which Hetzner DNS API holds the failover zone, `legacy` until `azctl dns check` says
otherwise), `envs.<env>.<field>` (`turso_url`, `domain`, `failover_domain`, `hetzner_project`,
`cloudflare_zone`, `token_server`, `healthchecks_ping`, `admin_port`, `admin_from`, `dns`, `ntp`,
`node_firewall` (`true` | `false`: `node provision` turns the node firewall on)).

### `azctl schema`

Apply `schema/control.sql` to the environment's database

```
azctl schema [OPTIONS] <COMMAND>

Commands:
  apply  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl schema apply`

```
azctl schema apply [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

### `azctl block`

Blocks: create, list, rotate secrets

```
azctl block [OPTIONS] <COMMAND>

Commands:
  create         
  list           
  secret-rotate  Seal the block secrets for the current and the next epoch (run monthly, or by cron)
  remote-set     The remote-s3 backend of an overflow block (§7.10): endpoint, bucket and keys (secret sealed)
  order          Order servers at Hetzner (§7.9): lists matching products, asks, orders, waits

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl block create`

```
azctl block create [OPTIONS] --name <NAME> --endpoint <ENDPOINT>

Options:
      --env <ENV>            Environment: trial | live (dev commands use their own `dev` environment)
      --json                 One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --name <NAME>          
      --endpoint <ENDPOINT>  
      --yes                  Answer yes to confirmations (scripted tests against a test account only)
      --layout <LAYOUT>      [default: 2+1]
      --backend <BACKEND>    [default: local]
  -h, --help                 Print help
```

#### `azctl block list`

```
azctl block list [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl block secret-rotate`

Seal the block secrets for the current and the next epoch (run monthly, or by cron)

```
azctl block secret-rotate [OPTIONS] --block <BLOCK>

Options:
      --block <BLOCK>  
      --env <ENV>      Environment: trial | live (dev commands use their own `dev` environment)
      --json           One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes            Answer yes to confirmations (scripted tests against a test account only)
  -h, --help           Print help
```

#### `azctl block remote-set`

The remote-s3 backend of an overflow block (§7.10): endpoint, bucket and keys (secret sealed)

```
azctl block remote-set [OPTIONS] --block <BLOCK> --endpoint <ENDPOINT> --bucket <BUCKET> --access-key <ACCESS_KEY> --secret-key <SECRET_KEY>

Options:
      --block <BLOCK>            
      --env <ENV>                Environment: trial | live (dev commands use their own `dev` environment)
      --endpoint <ENDPOINT>      
      --json                     One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes                      Answer yes to confirmations (scripted tests against a test account only)
      --bucket <BUCKET>          
      --access-key <ACCESS_KEY>  
      --secret-key <SECRET_KEY>  
  -h, --help                     Print help
```

#### `azctl block order`

Order servers at Hetzner (§7.9): lists matching products, asks, orders, waits

```
azctl block order [OPTIONS]

Options:
      --env <ENV>              Environment: trial | live (dev commands use their own `dev` environment)
      --json                   One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --type <SERVER_TYPE>     [default: sx65-2]
      --locations <LOCATIONS>  
      --yes                    Answer yes to confirmations (scripted tests against a test account only)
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
  token      The nodes' Turso tokens (§4.9): `node token renew` mints the next one at Turso's Platform API for every node within 10 days of its end (the token server's upkeep does it hourly)
  provision  Provision a Hetzner server into a block slot: node add, rescue, reset, the script, /health
  move       Move a node to another server keeping its identity (§7.14); --keep-data keeps the moved disks' contents
  set-site   Record which site a node stands at and which image it boots
  reset      Robot reset by node name (software, `--hard` for hardware)
  rescue     Boot a node into the rescue system for manual work
  replace    Provision a new server into a dead node's slot and change the membership
  add        
  list       

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl node provision`

Provision a Hetzner server into a block slot: node add, rescue, reset, the script, /health

```
azctl node provision [OPTIONS] --block <BLOCK> --slot <SLOT> <SERVER>

Arguments:
  <SERVER>  Robot server number; with --cloud, the name of the Cloud server to create

Options:
      --cloud <CLOUD>          Create a Hetzner Cloud server of this type (cx32, ccx23, ...) instead of using a Robot server
      --env <ENV>              Environment: trial | live (dev commands use their own `dev` environment)
      --json                   One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --location <LOCATION>    Cloud location for --cloud [default: fsn1]
      --yes                    Answer yes to confirmations (scripted tests against a test account only)
      --block <BLOCK>          
      --slot <SLOT>            
      --name <NAME>            
      --ip <IP>                
      --ipv6 <IPV6>            
      --image-url <IMAGE_URL>  
      --data-disk <DATA_DISK>  
      --ssh-key <SSH_KEY>      
      --site <SITE>            The site the server stands at (its target is the default image)
      --target <TARGET>        The image to write (default: the site's, else sx65 / cloud-x86)
      --boot-disk <BOOT_DISK>  The disk the image goes to (required for a Robot server: `lsblk` in the rescue system; /dev/disk/by-id/... is stable). A Cloud server's is /dev/sda
      --no-boot-disk-data      The boot disk holds only the image (default on Robot: the rest of it is azlin-data0)
      --image-sha256 <IMAGE_SHA256>  The SHA-256 of --image-url's file (a published release brings its own)
      --plain-http             Plain HTTP on :9000 until the block's certificate is loaded (before `azctl cert issue`)
      --dry-run                
  -h, --help                   Print help
```

The node's Turso token is minted at Turso's Platform API (`<env>/token-server.turso_*`; a local
sqld: the JWT seed) and its end recorded in `node_tokens`. node.toml serves S3 over TLS on 443
(`[tls]`). `/health` is awaited at the server's IP with the node's name pinned (DNS comes with `lb
sync`).

#### `azctl node token`

The nodes' Turso tokens (§4.9)

```
azctl node token [OPTIONS] <COMMAND>

Commands:
  renew  A fresh 30-day token, sealed into node_tokens, for every node whose newest one ends within 10 days or that has none on record; the nodes take it within 10 minutes

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl node token renew`

```
azctl node token renew [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --dry-run    
  -h, --help       Print help
```

#### `azctl node move`

Move a node to another server keeping its identity (§7.14); --keep-data keeps the moved disks' contents

```
azctl node move [OPTIONS] <NODE> <NEW_SERVER>

Arguments:
  <NODE>        
  <NEW_SERVER>  Robot server number; with --cloud, the name of the Cloud server to create

Options:
      --cloud <CLOUD>          
      --env <ENV>              Environment: trial | live (dev commands use their own `dev` environment)
      --json                   One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --location <LOCATION>    [default: fsn1]
      --yes                    Answer yes to confirmations (scripted tests against a test account only)
      --site <SITE>            
      --target <TARGET>        
      --ip <IP>                
      --ipv6 <IPV6>            
      --image-url <IMAGE_URL>  
      --image-sha256 <IMAGE_SHA256>  The SHA-256 of --image-url's file
      --data-disk <DATA_DISK>  
      --boot-disk <BOOT_DISK>  The new server's boot disk (required for a Robot server, as for `node provision`)
      --no-boot-disk-data      The boot disk holds only the image (default on Robot: the rest of it is azlin-data0)
      --keep-data              The data disks were moved or copied (labels azlin-data*): no mkfs, the node catches up from the log
      --ssh-key <SSH_KEY>      
      --cancel-old             
      --dry-run                
  -h, --help                   Print help
```

#### `azctl node set-site`

Record which site a node stands at and which image it boots

```
azctl node set-site [OPTIONS] <NODE>

Arguments:
  <NODE>  

Options:
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --site <SITE>      
      --target <TARGET>  
      --yes              Answer yes to confirmations (scripted tests against a test account only)
  -h, --help             Print help
```

#### `azctl node reset`

Robot reset by node name (software, `--hard` for hardware)

```
azctl node reset [OPTIONS] <NODE>

Arguments:
  <NODE>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --hard       
      --dry-run    
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --ssh-key <SSH_KEY>  
      --dry-run            
      --yes                Answer yes to confirmations (scripted tests against a test account only)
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
      --boot-disk <BOOT_DISK>  The new server's boot disk (`node provision --boot-disk`)
      --cancel-old  
      --env <ENV>   Environment: trial | live (dev commands use their own `dev` environment)
      --dry-run     
      --json        One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes         Answer yes to confirmations (scripted tests against a test account only)
  -h, --help        Print help
```

#### `azctl node add`

```
azctl node add [OPTIONS] --block <BLOCK> --slot <SLOT> --name <NAME> --cluster-addr <CLUSTER_ADDR> --public-url <PUBLIC_URL>

Options:
      --block <BLOCK>                
      --env <ENV>                    Environment: trial | live (dev commands use their own `dev` environment)
      --json                         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --slot <SLOT>                  
      --yes                          Answer yes to confirmations (scripted tests against a test account only)
      --name <NAME>                  
      --cluster-addr <CLUSTER_ADDR>  
      --public-url <PUBLIC_URL>      
      --ipv4 <IPV4>                  
      --ipv6 <IPV6>                  
      --out <OUT>                    Where to write node.toml (default: ./node-<name>.toml)
      --control-url <CONTROL_URL>    Dev builds only: control URL override written into node.toml
      --data-dir <DATA_DIR>          
      --token <TOKEN>                A Turso token for the node (Turso Cloud); local sqld tokens are minted by ctl
      --site <SITE>                  
      --target <TARGET>              
  -h, --help                         Print help
```

#### `azctl node list`

```
azctl node list [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

### `azctl bucket`

Buckets: create, list, set flags, delete

```
azctl bucket [OPTIONS] <COMMAND>

Commands:
  move    Move a bucket to another block (§7.10): copy, switch, redirect; `--finish` deletes the old copy
  create  
  list    
  set     
  delete  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl bucket move`

Move a bucket to another block (§7.10): copy, switch, redirect; `--finish` deletes the old copy

```
azctl bucket move [OPTIONS] --to <TO> <NAME>

Arguments:
  <NAME>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --to <TO>    
      --finish     
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
      --json           One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes            Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl key create`

```
azctl key create [OPTIONS] --bucket <BUCKET>

Options:
      --bucket <BUCKET>    
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --perms <PERMS>      [default: rw]
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --expires <EXPIRES>  [default: 365d]
  -h, --help               Print help
```

#### `azctl key revoke`

```
azctl key revoke [OPTIONS] <ID>

Arguments:
  <ID>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes              Answer yes to confirmations (scripted tests against a test account only)
      --perms <PERMS>    [default: rw]
  -h, --help             Print help
```

### `azctl dev`

The local environment: `dev up --processes`, `dev down`, `dev status`, `dev logs`, `dev keys`, test drives, `dev use-local` for the apps on this computer

```
azctl dev [OPTIONS] <COMMAND>

Commands:
  up            
  down          
  status        
  logs          
  node          One node of the running environment: `stop` (SIGTERM; a VM loses power), `kill` (SIGKILL), `start` (with the arguments `up` gave it), `restart`
  keys          What a client needs: the token server, the S3 endpoint and each node, the relay, the control URL, the test drives (their secrets with --show-secrets)
  drive         Test drives at the local token server: `drive create`, `drive delete <id>`
  use-local     Points every Azlin app on this computer at the local environment (the shared Azlin config's endpoints; a copy of the file first)
  use-default   Points the Azlin apps on this computer back where they were before `dev use-local`
  open-azdrive  Starts AzDrive of the azul checkout on the local environment (with its own data folder)

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

Testing an app against the local environment (the AzCtl GUI's Local environment page does the same
with buttons): `azctl dev up --processes`, then `azctl dev keys` (endpoints and test drives),
`azctl dev drive create` (a test drive and its S3 key), `azctl dev use-local` (every Azlin app on
this computer uses the local environment from its next start; `azctl dev use-default` goes back),
`azctl dev open-azdrive` (AzDrive of the azul checkout, on its own data folder). `dev up` and
`dev down` print their progress line by line and, under `--json`, answer with an action document
whose result names the endpoints, processes, pids and log files (iso/docs/AZCTL-JSON.md).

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
      --nodes <NODES>
          [default: 0]
      --layout <LAYOUT>
          [default: 2+1]
      --no-token
          
      --fast-raft
          
      --disks-per-node <DISKS_PER_NODE>
          [default: 2]
      --fault-proxy
          Route cluster traffic through the fault proxy (`azctl proxy`) for partition tests
      --canary-release <CANARY_RELEASE>
          The last node reports this release (canary routing, D53)
      --target <TARGET>
          VM mode: the kernel target (cloud-x86, sx65, qemu-arm64)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --wipe       Delete the state dir too: the database, the nodes' data, the test drives (asks first)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --dry-run    
  -h, --help       Print help
```

#### `azctl dev status`

```
azctl dev status [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --quick      Files and pids only, no node asked; a stopped environment answers too
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl dev logs`

```
azctl dev logs [OPTIONS]

Options:
      --env <ENV>      Environment: trial | live (dev commands use their own `dev` environment)
      --json           One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --node <NODE>    
      --lines <LINES>  [default: 40]
      --yes            Answer yes to confirmations (scripted tests against a test account only)
  -h, --help           Print help
```

#### `azctl dev keys`

What a client needs: the token server, the S3 endpoint and each node, the relay, the control URL, the test drives (their secrets with --show-secrets)

```
azctl dev keys [OPTIONS]

Options:
      --env <ENV>     Environment: trial | live (dev commands use their own `dev` environment)
      --json          One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --show-secrets  
      --yes           Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl dev drive create`

```
azctl dev drive create [OPTIONS]

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --tier <TIER>  [default: 100GB]
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --name <NAME>  [default: "Test drive"]
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --show-secrets The S3 secret and the drive token in the answer (else masked)
      --dry-run      
  -h, --help         Print help
```

#### `azctl dev drive delete`

```
azctl dev drive delete [OPTIONS] <ID>

Arguments:
  <ID>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --dry-run    
  -h, --help       Print help
```

#### `azctl dev use-local`

Points every Azlin app on this computer at the local environment (the shared Azlin config's endpoints; a copy of the file first)

```
azctl dev use-local [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --dry-run    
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
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
      --dry-run    
  -h, --help       Print help
```

#### `azctl dev open-azdrive`

Starts AzDrive of the azul checkout on the local environment (with its own data folder)

```
azctl dev open-azdrive [OPTIONS]

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --azul <AZUL>  The azul checkout (else $AZUL_DIR, else ../azul next to this repository)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --dry-run      
  -h, --help         Print help
```

### `azctl test`

The test suites: e2e, chaos, sim, kernel, gui, release, differential

```
azctl test [OPTIONS] <COMMAND>

Commands:
  e2e           up, AzDrive profile, metadata-repo profile, multipart, token server, aws s3api, rclone, down
  chaos         The fault catalogue of §16.4 under load, each scenario ending with the invariant table
  gui           AzDrive headless (azul's AZ_E2E runner) against the running cluster
  release       Verify a published release (signature, bytes vs the local build) and run the suites against it
  differential  The same random operations against our cluster, s3s-fs and MinIO (§16.5)
  s3tests       The Ceph s3-tests subset (tests/s3tests-subset.txt) with pytest against the dev cluster
  warp          MinIO's warp benchmark against the running environment
  overflow      The overflow block (remote-s3 against s3s-fs as the B2 stand-in) and bucket move
  providers     The Hetzner / Cloudflare commands against the recorded fixtures (no live API)
  cli           Every operator command against the dev environment: exit codes and a line of output each
  client        The AzDrive client crate (`crates/azlin-client`) against the running environment (processes or `dev up --vms`)
  kernel        Boot every built kernel target in QEMU to /health, check size, config, DHCP, disks, power button
  sim           The deterministic simulation (turmoil): replication and the data path under seeded faults

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl test e2e`

up, AzDrive profile, metadata-repo profile, multipart, token server, aws s3api, rclone, down

```
azctl test e2e [OPTIONS]

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --processes    
      --vms          
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --no-up        Run against an already running environment (no up/down)
      --keep         Keep the environment running afterwards
      --only <ONLY>  Only these suites (azdrive, metadata, multipart, token, aws, rclone)
  -h, --help         Print help
```

#### `azctl test chaos`

The fault catalogue of §16.4 under load, each scenario ending with the invariant table

```
azctl test chaos [OPTIONS]

Options:
      --env <ENV>            Environment: trial | live (dev commands use their own `dev` environment)
      --json                 One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --processes            
      --vms                  
      --yes                  Answer yes to confirmations (scripted tests against a test account only)
      --scenario <SCENARIO>  One scenario by name (see --list)
      --list                 
      --random               Let the nemesis pick scenarios for --minutes with --seed
      --minutes <MINUTES>    [default: 10]
      --seed <SEED>          [default: 1]
      --replay <REPLAY>      Replay the schedule of this seed (same as --random --seed)
      --quick                The quick subset with short holds (CI)
      --layout <LAYOUT>      [default: 2+1]
      --no-dns               VM mode without DNS (M1)
      --fault-proxy          Start the environment with the fault proxy (partition, latency, loss scenarios)
      --no-up                Run against an already running environment (no up/down)
      --keep                 
  -h, --help                 Print help
```

#### `azctl test gui`

The azul apps' own end-to-end suites against the running environment: `token`
(azlin_token_conformance.py), `azcloud` (azcloud_e2e.py: files, folder and `.azlin` sync, S3 over iroh)
and `azmail` (azmail_e2e.py --phase azlin: AzMail's Azlin account on a drive)

```
azctl test gui [OPTIONS]

Options:
      --azul <AZUL>  The azul checkout (else $AZUL_DIR, else ../azul next to this repository)
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --only <ONLY>  Only these suites (token, azcloud, azmail)
      --yes          Answer yes to confirmations (scripted tests against a test account only)
  -h, --help         Print help
```

#### `azctl test release`

Verify a published release (signature, bytes vs the local build) and run the suites against it

```
azctl test release [OPTIONS] <TAG>

Arguments:
  <TAG>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --no-suites  
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl test differential`

The same random operations against our cluster, s3s-fs and MinIO (§16.5)

```
azctl test differential [OPTIONS]

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --processes    
      --ops <OPS>    [default: 2000]
      --yes          Answer yes to confirmations (scripted tests against a test account only)
      --seed <SEED>  [default: 1]
      --no-up        
  -h, --help         Print help
```

#### `azctl test s3tests`

The Ceph s3-tests subset (tests/s3tests-subset.txt) with pytest against the dev cluster

```
azctl test s3tests [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --processes  
      --no-up      
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl test warp`

MinIO's warp benchmark against the running environment

```
azctl test warp [OPTIONS]

Options:
      --env <ENV>            Environment: trial | live (dev commands use their own `dev` environment)
      --json                 One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --processes            
      --duration <DURATION>  [default: 1m]
      --yes                  Answer yes to confirmations (scripted tests against a test account only)
      --mode <MODE>          [default: mixed]
  -h, --help                 Print help
```

#### `azctl test overflow`

The overflow block (remote-s3 against s3s-fs as the B2 stand-in) and bucket move

```
azctl test overflow [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --processes  
      --no-up      
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl test providers`

The Hetzner / Cloudflare commands against the recorded fixtures (no live API)

```
azctl test providers [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --no-up      
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl test cli`

Every operator command against the dev environment: exit codes and a line of output each

```
azctl test cli [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --no-up      
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl test client`

The AzDrive client crate (`crates/azlin-client`) against the running environment (processes or `dev up --vms`)

```
azctl test client [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --iroh       Also run the "S3 over iroh" test (needs `azinit` and the crate built with the `iroh` feature)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl test kernel`

Boot every built kernel target in QEMU to /health, check size, config, DHCP, disks, power button

```
azctl test kernel [OPTIONS]

Options:
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --target <TARGET>  cloud-x86, sx65, qemu-arm64 or all (default: every kernel present in out/)
      --keep             
      --yes              Answer yes to confirmations (scripted tests against a test account only)
  -h, --help             Print help
```

#### `azctl test sim`

The deterministic simulation (turmoil): replication and the data path under seeded faults

```
azctl test sim [OPTIONS]

Options:
      --env <ENV>                Environment: trial | live (dev commands use their own `dev` environment)
      --json                     One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --seeds <SEEDS>            [default: 20]
      --start-seed <START_SEED>  [default: 1]
      --yes                      Answer yes to confirmations (scripted tests against a test account only)
      --ops <OPS>                Operations per simulated client [default: 60]
      --clients <CLIENTS>        [default: 3]
      --layout <LAYOUT>          [default: 2+1]
      --verbose                  
  -h, --help                     Print help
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
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes              Answer yes to confirmations (scripted tests against a test account only)
      --all              
      --host             
      --image-binaries   
      --kernels          
      --images           
      --offline          
      --release          
      --target <TARGET>  
  -h, --help             Print help
```

#### `azctl build fetch`

Download every pinned input into the cache (vendored crates, kernel, Limine, Zig, sqld, Debian)

```
azctl build fetch [OPTIONS]

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --only <ONLY>  Comma-separated input names (kernel, limine, zig, sqld, crates, image, s3s-fs, minio, warp)
      --sync         Also mirror the cache into the build-cache bucket
      --yes          Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --all        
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

### `azctl revoke`

Revoke a drive or a member at once (nodes poll revocations)

```
azctl revoke [OPTIONS] <DRIVE>

Arguments:
  <DRIVE>  

Options:
      --dry-run          Show what would be revoked; change nothing
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --member <MEMBER>  
      --yes              Answer yes to confirmations (scripted tests against a test account only)
  -h, --help             Print help
```

### `azctl node-config`

Set a runtime knob nodes read on each poll (§7.7 rule 8), e.g. `delete_rate_per_10s 2000`

```
azctl node-config [OPTIONS] <KEY> <VALUE>

Arguments:
  <KEY>    
  <VALUE>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

### `azctl logs`

Events from Turso; `--node` adds the live ring; `--since 30d` reads the rollups (`--raw` the archives)

```
azctl logs [OPTIONS]

Options:
      --env <ENV>      Environment: trial | live (dev commands use their own `dev` environment)
  -f, --follow         
      --json           One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --node <NODE>    
      --yes            Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

### `azctl disks`

SMART table for every disk, worst first

```
azctl disks [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

### `azctl site`

Sites (§7.14): where servers stand, which image they boot, placement preference, draining

```
azctl site [OPTIONS] <COMMAND>

Commands:
  create   Register a site: a Hetzner location or our own rack, with the image its servers boot
  list     
  status   Sites, their nodes, blocks, buckets and fill, pending moves, and where new buckets go
  set      
  prefer   "We now prefer these servers": this site gets --weight, every other site at most --others
  drain    No new buckets at this site; --move moves its buckets to the best other block, --finish deletes the old copies
  undrain  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl site create`

Register a site: a Hetzner location or our own rack, with the image its servers boot

```
azctl site create [OPTIONS] --name <NAME>

Options:
      --env <ENV>            Environment: trial | live (dev commands use their own `dev` environment)
      --json                 One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --name <NAME>          
      --provider <PROVIDER>  hetzner-robot | hetzner-cloud | own [default: hetzner-robot]
      --yes                  Answer yes to confirmations (scripted tests against a test account only)
      --location <LOCATION>  
      --target <TARGET>      The image target for servers at this site (sx65, cloud-x86, generic-x86, ...) [default: sx65]
      --weight <WEIGHT>      Placement preference for new buckets (0 = never) [default: 100]
      --notes <NOTES>        
  -h, --help                 Print help
```

#### `azctl site list`

```
azctl site list [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl site status`

Sites, their nodes, blocks, buckets and fill, pending moves, and where new buckets go

```
azctl site status [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl site set`

```
azctl site set [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --env <ENV>            Environment: trial | live (dev commands use their own `dev` environment)
      --json                 One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --weight <WEIGHT>      
      --target <TARGET>      
      --yes                  Answer yes to confirmations (scripted tests against a test account only)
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
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --weight <WEIGHT>  [default: 200]
      --others <OTHERS>  [default: 50]
      --yes              Answer yes to confirmations (scripted tests against a test account only)
  -h, --help             Print help
```

#### `azctl site drain`

No new buckets at this site; --move moves its buckets to the best other block, --finish deletes the old copies

```
azctl site drain [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --move       
      --finish     
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl site undrain`

```
azctl site undrain [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

### `azctl disk`

A node's disks at runtime (§7.14): status, evacuate one to pull it, rebalance, pick up a new one

```
azctl disk [OPTIONS] <COMMAND>

Commands:
  status     The node's disks: fill, failed, evacuating, evacuations and the last rebalance
  evacuate   Move every piece off a disk so it can be pulled (progress in `disk status`)
  rebalance  Spread the pieces over the disks evenly (after adding a disk)
  rescan     Pick up disks that appeared since boot (`azlin-data*` labels; init mounts them)

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

### `azctl repair`

Repair progress and ETA per node of a block

```
azctl repair [OPTIONS] <BLOCK>

Arguments:
  <BLOCK>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

### `azctl capacity`

Fill per block vs the 40 / 50 / 85 % thresholds and the date to order the next block

```
azctl capacity [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

### `azctl connections`

Who is connected: drives, members and devices in Turso, each node's open S3 connections, the load balancer's count

```
azctl connections [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

### `azctl net`

DNS (Turso, the Cloudflare zone, the system resolver), reverse DNS, and per node a ping, a TCP connect, /health and the admin port; every probe timed

```
azctl net [OPTIONS]

Options:
      --env <ENV>      Environment: trial | live (dev commands use their own `dev` environment)
      --json           One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --no-dns         
      --no-ping        
      --node <NODE>    Only this node (no block names, no endpoints)
      --yes            Answer yes to confirmations (scripted tests against a test account only)
  -h, --help           Print help
```

### `azctl speed`

Upload and download throughput through each block's endpoint (and with --nodes each node)

```
azctl speed [OPTIONS]

Options:
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --block <BLOCK>    
      --bucket <BUCKET>  The bucket (default: the dev test bucket, else azlin-selftest-<block>)
      --count <COUNT>    [default: 3]
      --nodes            
      --size <SIZE>      Bytes per object, e.g. 8MB [default: 8MB]
      --yes              Answer yes to confirmations (scripted tests against a test account only)
  -h, --help             Print help
```

### `azctl selftest`

A test object end to end: put, head, get and blake3, list, delete, gone; every step timed

```
azctl selftest [OPTIONS]

Options:
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --block <BLOCK>    
      --bucket <BUCKET>  The bucket (default: the dev test bucket, else azlin-selftest-<block>)
      --nodes            Also read the object through every node of the block
      --size <SIZE>      [default: 1MB]
      --yes              Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl reports all`

All reports, newest first

```
azctl reports all [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl reports add`

Record a notice received by mail (the report form's stand-in) as an open report

```
azctl reports add [OPTIONS] --url <URL> --reason <REASON>

Options:
      --env <ENV>                        Environment: trial | live (dev commands use their own `dev` environment)
      --json                             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --category <CATEGORY>              csam | copyright | other [default: other]
      --reason <REASON>                  
      --reporter-email <REPORTER_EMAIL>  
      --reporter-name <REPORTER_NAME>    
      --url <URL>                        The reported link's URL
      --yes                              Answer yes to confirmations (scripted tests against a test account only)
  -h, --help                             Print help
```

#### `azctl reports decide`

Decide a report: `--block` blocks the reported link (Art. 16-17)

```
azctl reports decide [OPTIONS] <ID> <DECISION>

Arguments:
  <ID>        
  <DECISION>  

Options:
      --dry-run    
      --block      
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

### `azctl payments`

Chargebacks, SEPA returns and refunds (§18.10): accept a loss, stop a mandate; never a drive

```
azctl payments [OPTIONS] <COMMAND>

Commands:
  list          The reversals of the last days (open ones first) with their checkout; `--all` every kind
  show          One event, its checkout, the checkout's other events, its mandate's reversals
  accept        Record that a reversal's loss is accepted (§18.2: a reversal costs at most one period)
  stop-mandate  No more period tokens for the event's mandate (the plan's rule for a repeat, §18.2)

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl payments list`

The reversals of the last days (open ones first) with their checkout; `--all` every kind

```
azctl payments list [OPTIONS]

Options:
      --all          Every kind (`paid` and `declined` too)
      --days <DAYS>  [default: 90]
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --kind <KIND>  One kind: paid | declined | sepa_return | chargeback | refund
      --yes          Answer yes to confirmations (scripted tests against a test account only)
  -h, --help         Print help
```

#### `azctl payments show`

One event, its checkout, the checkout's other events, its mandate's reversals

```
azctl payments show [OPTIONS] <ID>

Arguments:
  <ID>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl payments accept`

Record that a reversal's loss is accepted (§18.2: a reversal costs at most one period)

```
azctl payments accept [OPTIONS] <ID>

Arguments:
  <ID>  

Options:
      --dry-run      Show the plan; change nothing
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --note <NOTE>  
      --yes          Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

### `azctl finance`

The books of the UG and its taxes (iso/docs/TAX-PLAN.md): revenue, the UStVA, the OSS return and
the ZM, the purchase invoices and the asset register, the SKR 04 ledger, the year-end and the
E-Bilanz, the annual returns, the deposit, the exports, the jurisdictions outside the EU, the
deadlines, the costs and the cost model, a projection

```
azctl finance [OPTIONS] <COMMAND>

Commands:
  summary    Revenue, net and VAT by month and country; the thresholds; the next deadlines
  ustva      The UStVA's Kennzahlen of a month or a quarter (YYYY-MM, YYYY-Qn) for Mein ELSTER
  oss        The OSS return of a quarter (YYYY-Qn) and the BZSt portal's CSV
  datev      The DATEV batch (EXTF Buchungsstapel) for the tax advisor; one fiscal year per file
  journal    The bookings between two days, and the check of the whole hash chain
  evidence   Sales whose country evidence needs a look, conflicts, sales in blocked countries
  rates      The rates table, the changes to come, the sales straddling one
  deadlines  The filing calendar with the amounts to pay
  costs          The monthly costs: the Hetzner servers, finance.toml's items, the month's actual costs from the books per stored TB and per customer; with --model the cost model's break-even and runway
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
  azlin-tax (TAX-COUNTRIES.md); an alert (register now) exits 1; `finance settings --register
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

### `azctl prices`

The price ladders (iso/docs/PRICES.md): what new customers pay, signed with the operator's key;
changes for existing customers with notice; the ladder function the operator computes them with.

```
azctl prices [OPTIONS] <COMMAND>

Commands:
  show         The active ladder, every signed version, the changes, the drafts, the capacity, the margins
  draft        The drafts: list, show, seed, compute, set, delete
  compute      The ladder function over the competitor table: every size, the tiers, the margins, the worst case, a what-if and the charts. Changes nothing
  plan         The dry run of a draft against the active version
  apply        Sign a draft as the next version, for new customers from `--from` (default: now)
  schedule     Move the customers of one version to another's prices from a date, after the notice
  competitors  The signed competitor tables: show, seed, apply a file
  report       Write the offline comparison page (HTML with inline charts, no network)

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

- `prices compute [--floor-fill %] [--floor-margin %] [--cost-per-tb EUR] [--undercut
  200GB:25,2TB:10] [--endings 49,99] [--params FILE] [--competitors V] [--mix 100GB:30,1TB:20]
  [--customers N] [--yearly-permille N] [--fill-permille N] [--offline]`.
- `prices plan <draft> [--from D]`: exit 1 when the draft cannot be signed.
- `prices apply <draft> [--from D] [--until D]`, `prices schedule --from-version F --to-version T
  --effective D [--announce D] [--tiers ..] [--note ..]`, `prices draft seed|compute|set|delete`,
  `prices competitors seed|apply --file F`: actions (`--dry-run` plans, `--yes` runs; signing asks
  for the operator's key from the keychain, `azctl map key init` makes it).
- `prices report [--out FILE] [--params FILE] [--offline]`: the offline page with the charts and
  tables (`planning/research/pricing-compare.html`).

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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl authority list`

The open requests, deadline first (overdue marked); `--all` the answered ones too

```
azctl authority list [OPTIONS]

Options:
      --all        
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl authority add`

Record a request received by letter, fax or mail

```
azctl authority add [OPTIONS] --authority <AUTHORITY> --legal-basis <LEGAL_BASIS> --scope <SCOPE>

Options:
      --authority <AUTHORITY>      Who asks, e.g. "LKA Berlin"
      --deadline <DEADLINE>        YYYY-MM-DD (the end of that day, UTC)
      --dry-run                    Show the plan; change nothing
      --env <ENV>                  Environment: trial | live (dev commands use their own `dev` environment)
      --gag-order                  The customer must not be told
      --json                       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --legal-basis <LEGAL_BASIS>  The legal basis it names, e.g. "§ 100j StPO"
      --notes <NOTES>              
      --received <RECEIVED>        When it arrived, YYYY-MM-DD (default: now)
      --scope <SCOPE>              The ids it asks about: drives (d_...), buckets (d-...), public links
      --yes                        Answer yes to confirmations (scripted tests against a test account only)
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
      --dry-run              Show the plan; change nothing
      --env <ENV>            Environment: trial | live (dev commands use their own `dev` environment)
      --json                 One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --notes <NOTES>        
      --provided <PROVIDED>  What was handed over ("nothing" when nothing was)
      --yes                  Answer yes to confirmations (scripted tests against a test account only)
  -h, --help                 Print help
```

### `azctl trace`

Find a request id (`<node>-<seq>`) in the node's events and live ring

```
azctl trace [OPTIONS] <REQUEST_ID>

Arguments:
  <REQUEST_ID>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

### `azctl watch`

The watcher, natively: evaluate the alert rules once (or every --interval seconds) and send the due notices through this machine's channels

```
azctl watch [OPTIONS]

Options:
      --dry-run              
      --env <ENV>            Environment: trial | live (dev commands use their own `dev` environment)
      --interval <INTERVAL>  
      --json                 One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes                  Answer yes to confirmations (scripted tests against a test account only)
  -h, --help                 Print help
```

### `azctl alerts`

The watcher's alerts: the open ones with what to do, a test alert, mutes, the rule table

```
azctl alerts [OPTIONS] <COMMAND>

Commands:
  list    The open alerts with what to do, the mutes, and the resolved ones of the last days
  test    A test alert: the watcher sends it on its next run through every channel it has
  mute    Mute a class: its pages open and show in AzCtl, nobody is told until the mute ends
  unmute  Lift a mute; an open page of the class is told on the watcher's next run
  rules   Every alert class: its severity, when it opens, its notice and what to do
  help    Print this message or the help of the given subcommand(s)

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl alerts list`

The open alerts with what to do, the mutes, and the resolved ones of the last days

```
azctl alerts list [OPTIONS]

Options:
      --days <DAYS>  [default: 7]
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes          Answer yes to confirmations (scripted tests against a test account only)
  -h, --help         Print help
```

#### `azctl alerts test`

A test alert: the watcher sends it on its next run through every channel it has

```
azctl alerts test [OPTIONS]

Options:
      --direct     Also send it now from this machine, through the channels it knows
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl alerts mute`

Mute a class: its pages open and show in AzCtl, nobody is told until the mute ends

```
azctl alerts mute [OPTIONS] <CLASS>

Arguments:
  <CLASS>  

Options:
      --for <DURATION>  How long: 30m, 2h, 1d (at most 30 days) [default: 2h]
      --node <NODE>     Only this node's pages
      --block <BLOCK>   Only this block's pages
      --env <ENV>       Environment: trial | live (dev commands use their own `dev` environment)
      --json            One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes             Answer yes to confirmations (scripted tests against a test account only)
  -h, --help            Print help
```

#### `azctl alerts unmute`

Lift a mute; an open page of the class is told on the watcher's next run

```
azctl alerts unmute [OPTIONS] <CLASS>

Arguments:
  <CLASS>  

Options:
      --node <NODE>    
      --block <BLOCK>  
      --env <ENV>      Environment: trial | live (dev commands use their own `dev` environment)
      --json           One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes            Answer yes to confirmations (scripted tests against a test account only)
  -h, --help           Print help
```

#### `azctl alerts rules`

Every alert class: its severity, when it opens, its notice and what to do

```
azctl alerts rules [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

### `azctl secrets`

The secrets repo (D26): age-encrypted YAML per environment, your identity in the keychain

```
azctl secrets [OPTIONS] <COMMAND>

Commands:
  init           Your age identity (keychain + printed backup) and the repo layout; `--local` without a remote
  edit           Decrypt a file into $EDITOR, re-encrypt on save; plaintext never stays on disk
  get            A value: `trial/cloudflare.token`
  set            
  list           
  push           Install a Worker's secrets from the secrets repo: `push token-server` or `push watcher`
  rotate         A new value for what ctl mints itself: `token-master` (a new generation, §4.9), `node-admin <node>|--all` (through the node, §7.2); provider keys rotate at the provider
  anchor         The keychain's token-master generation as the nodes' trust anchor (node.toml `master_keys`, through each node's admin token); they drop their pinned trust (§4.9)
  status         The presence and age of every secret ctl rotates or renews (never a value)
  issuer-keys    The blind-RSA issuer keys of every tier for a year, added to the token server's set
  add-recipient  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl secrets init`

Your age identity (keychain + printed backup) and the repo layout; `--local` without a remote

```
azctl secrets init [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --local      
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl secrets set`

```
azctl secrets set [OPTIONS] <PATH> <VALUE>

Arguments:
  <PATH>   
  <VALUE>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl secrets list`

```
azctl secrets list [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl secrets rotate`

A new value for what ctl mints itself: `token-master` (a new generation, §4.9), `node-admin <node>|--all` (through the node, §7.2); provider keys rotate at the provider

```
azctl secrets rotate [OPTIONS] <NAME> [TARGET]

Arguments:
  <NAME>    
  [TARGET]  `node-admin`: the node

Options:
      --all        `node-admin`: every node
      --dry-run    Show the plan; change nothing
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
      --dry-run    Show the plan; change nothing
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl secrets status`

The presence and age of every secret ctl rotates or renews (never a value)

```
azctl secrets status [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl secrets issuer-keys`

The blind-RSA issuer keys of every tier for a year, added to the token server's set

```
azctl secrets issuer-keys [OPTIONS]

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --dry-run      Show the plan; change nothing
      --year <YEAR>  The year (default: this year)
      --yes          Answer yes to confirmations (scripted tests against a test account only)
  -h, --help         Print help
```

#### `azctl secrets add-recipient`

```
azctl secrets add-recipient [OPTIONS] <PUBKEY>

Arguments:
  <PUBKEY>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

### `azctl hetzner`

Hetzner's view next to ours

```
azctl hetzner [OPTIONS] <COMMAND>

Commands:
  status  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl hetzner status`

```
azctl hetzner status [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

### `azctl lb`

```

```

### `azctl firewall`

Hetzner's firewall in front of the nodes (§7.1): 443 open, 7000 to the block, 9100 and 22 to the operator (`firewall sync --admin-from <cidr>`)

```
azctl firewall [OPTIONS] <COMMAND>

Commands:
  sync    Robot's firewall per dedicated node, one Cloud Firewall per block of Cloud servers
  status  Per node: Robot's (or the Cloud) firewall, the node firewall, what stands in front of it
  set     The node firewall (node.toml `[firewall]`) on or off on running nodes, one after the other

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl firewall status`

```
azctl firewall status [--block <b1>] [OPTIONS]
```

Read-only. Per node: Robot's firewall (`GET /firewall/{server number}`: active, disabled, in process,
unavailable with Robot's code for a server without one such as the 10G uplink) or the block's Cloud
Firewall (applied or not), the node firewall (node.toml `[firewall]` in azctl's copy and the node's
`/admin/status` `net.firewall.state`: on, off, failed with the reason), and what stands in front of
it: both, Hetzner's, the node's, NEITHER (mutual TLS and the admin token only) or unknown. Per block a
warning naming the nodes with neither. Exits 1 unless every node has one. `envs.<env>.node_firewall
true` makes `node provision` turn the node firewall on.

#### `azctl firewall sync`

Robot's firewall per dedicated node, one Cloud Firewall per block of Cloud servers

```
azctl firewall sync [OPTIONS]

Options:
      --block <BLOCK>            Only this block's nodes
      --admin-from <ADMIN_FROM>  Where you work from (a CIDR, repeatable; default: envs.<env>.admin_from)
      --dry-run                  
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

Robot's firewall is stateless with at most 10 input rules and is not available with the 10G uplink:
443, 9000 while the block has no certificate, 7000 from each peer, 9100 and 22 from each admin
address, replies to the node's TCP, DNS and NTP, ICMP when a rule is left. IPv6 is not filtered (the
nodes listen on IPv4 only).

#### `azctl firewall set`

```
azctl firewall set (--node <n3> | --block <b1>) --enabled true|false [--admin-from <cidr,...>] [--dry-run] [OPTIONS]
```

The node firewall (node.toml `[firewall]`) on or off on running nodes. The plan names, per node, the
change (`POST /admin/firewall` with its admin token: `enabled`, and `admin_from` when given; without
it each node keeps its own) and the wait until the node's `/admin/status` says `net.firewall.state`
is on (or off); then the next node. The run stops at the first node that does not get there.
`--admin-from` takes IPv4 ranges, comma separated (at most 16; `""` opens the admin port to anyone,
the token still guards it). The plan warns where each admin port answers from once the firewall is
on: run azctl from there, or only the rescue system (node.toml on the ESP) undoes it. Off is
destructive: unless Hetzner's firewall stands in front, mutual TLS and the admin token are all that
is left. azctl's copy of the node's node.toml follows. The node writes node.toml through init (the
same channel as `POST /admin/vswitch`), and init applies the ruleset or removes it within seconds.
AzCtl: Network > Firewalls, Enable / Disable on each node's row (the confirm shows the plan, the card
the result).

### `azctl cert`

The block certificate (D13): `cert issue` (Let's Encrypt, DNS-01 at Cloudflare), `renew` (when two thirds of its life are over), `status`, `import` (certbot's or another's)

```
azctl cert [OPTIONS] <COMMAND>

Commands:
  issue   Issue `*.<domain>` and `<domain>` and seal the certificate into tls_certs for every block
  renew   Issue again when a block's certificate is two thirds through its life or missing
  status  Every block's certificate: valid until, days left, whether renewal is due
  import  A certificate from elsewhere: the chain and its key as PEM files

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl cert issue`

```
azctl cert issue [OPTIONS]

Options:
      --staging                Let's Encrypt's staging CA (nodes need its root in node.toml `[tls] extra_roots`)
      --directory <DIRECTORY>  Another ACME directory URL
      --failover               The failover domain's certificate (D36): DNS-01 at Hetzner DNS, into tls_domain_certs
      --dry-run                
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

Needs `<env>/cloudflare.token` (DNS edit) and `cloudflare.zone_id`; the ACME account key is made on
the first run and kept in the keychain as `<env>/acme-account`. Let's Encrypt issues at most five
certificates for the same names per week. `--failover` issues `*.<failover domain>` and the
domain instead (DNS-01 at Hetzner DNS: `<env>/hetzner.dns_token`, `hetzner.failover_zone_id`) into
`tls_domain_certs`; the nodes serve it to handshakes for `n<ID>.<failover domain>` (SNI).

#### `azctl cert renew`

```
azctl cert renew [OPTIONS]

Options:
      --staging                
      --directory <DIRECTORY>  
      --failover               The failover domain's certificate (D36); not configured: nothing to do
      --force                  Issue even when nothing is due
      --dry-run                
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

A block without a certificate gets the freshest one of another block (its key resealed; no new
order).

#### `azctl cert status`

```
azctl cert status [OPTIONS]
```

Exits 1 when a block's certificate is due (or missing), the failover domain's included when its
zone is configured.

#### `azctl cert schedule`

```
azctl cert schedule [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

Writes a daily job for the environment that runs `cert renew` and then `cert renew --failover`
(the second also when the first fails): `~/Library/LaunchAgents/io.azlin.cert-renew.<env>.plist`
on macOS (log in `~/Library/Logs`), `~/.config/systemd/user/azlin-cert-renew-<env>.{service,timer}`
elsewhere. The plan and the answer name the one command that loads it (`launchctl bootstrap ...` or
`systemctl --user enable --now ...`).

#### `azctl cert import`

```
azctl cert import [OPTIONS] --cert <CERT> --key <KEY>

Options:
      --cert <CERT>  
      --key <KEY>    
      --dry-run      
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

### `azctl dns`

DNS helpers (`dns rdns` sets reverse DNS for every node IP)

```
azctl dns [OPTIONS] <COMMAND>

Commands:
  rdns      
  failover  The failover domain (D36, §7.12): `enable`, `disable`, `status`
  check     Which Hetzner DNS API answers the configured token (read-only) and whether `hetzner.dns_api` should change
  stale     The names each node serves from a stale answer (its resolver's `dns.stale_names`)
  forget    "This name really does not exist any more - forget it": the nodes drop its stale answer

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl dns rdns`

```
azctl dns rdns [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl dns failover enable`

```
azctl dns failover enable [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

The node records `n<ID>.<failover domain>` at Hetzner DNS (`lb sync`'s failover part), the failover
certificate when a block has none or it is due (`cert issue --failover`), then the signed
`node_config` row `failover_domain`: from the next refresh on, every node in the answer has its
`failover_url` and the `failover` list ends with those URLs. The plan (`--dry-run`) names what is
missing: `<env>/hetzner.failover_zone_id`, `<env>/hetzner.dns_token`, `envs.<env>.failover_domain`
(default `azlin-dns-failover.com`).

#### `azctl dns failover disable`

```
azctl dns failover disable [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

Empties the signed `failover_domain` row: refreshes stop naming the domain. The records and the
certificates stay (harmless; `enable` turns it on again at once).

#### `azctl dns failover status`

```
azctl dns failover status [OPTIONS]
```

The domain, whether the zone and the token are set, whether it is on, the node records wanted and
present at Hetzner DNS, and every block's failover certificate. Exits 1 when it is on and a
certificate is due or missing.

#### `azctl dns check`

```
azctl dns check [OPTIONS]
```

Which of Hetzner's two DNS APIs answers the configured token: `GET /zones` at the DNS Console's API
(`dns.hetzner.com/api/v1`, `Auth-API-Token: <env>/hetzner.dns_token`) and at the Cloud API's zones
(`api.hetzner.cloud/v1/zones`, `Bearer <env>/hetzner.dns_token`, else `hetzner.cloud_token`).
Read-only; needs no Turso. Per API: answers (how many zones, whether the failover zone
`hetzner.failover_zone_id` or a zone named like the failover domain is among them), refuses the
token (401/403), gone (404/410), another status, or no answer. Then the advice: keep
`hetzner.dns_api`, or `azctl config set hetzner.dns_api cloud|legacy`. Exits 1 when the configured
API is not the one that holds the zone. Run it on day one of a semi-live server.

`hetzner.dns_api` (ctl.toml `[hetzner] dns_api`, `legacy` by default until verified) picks the API
for `lb sync`'s failover records and `cert issue|renew --failover`'s DNS-01 TXT records
(`azctl/src/ctl/hetzner_dns.rs`; the Cloud API's shapes are UNVERIFIED, see
`iso/fixtures/hetzner-cloud-dns/README.md`).

#### `azctl dns stale`

```
azctl dns stale [--node <n3|3>] [OPTIONS]
```

The names each node serves from a stale answer (its `/admin/status` `dns.stale_names`, through the
admin port and token): the name, the addresses, when a resolver last answered, since when it is
stale, whether a resolver said NXDOMAIN and whether the name is in the operator's own zones (those
keep their stale answer over an NXDOMAIN; every other name loses it, RFC 8767). Each line names its
`azctl dns forget` command.

#### `azctl dns forget`

```
azctl dns forget <NAME> [--node <n3|3> | --all] [--dry-run] [OPTIONS]
```

"This name really does not exist any more - forget it": the signed `node_config` row
`dns_forget:<name>` = `<unix seconds> all` (or `<ids>` with `--node`; neither: every node). Each
node applies it once at its next poll (30 s): the name leaves its resolver's cache and
`dns-cache.json`, a `dns_forget` event goes to Turso, the next lookup asks the resolvers. Asks the
question in those words (`--yes` answers it; the AzCtl GUI asks it in a dialog first). Forgetting a
name again later writes a newer time, which the nodes apply again.

### `azctl vswitch`

```
azctl vswitch set --vlan <4000-4091> --subnet <10.42.0.0/24> [--mtu 1400] [--block <b1>] [--dry-run]
azctl vswitch set --node <n3> --address <10.42.0.13/24> --vlan <id> [--dry-run]
azctl vswitch set --off [--block <b1> | --node <n3>] [--dry-run]
azctl vswitch status [--block <b1>]
```

The opt-in vSwitch (PLAN §8.1 "vSwitch"). Order the vSwitch in Robot and attach the block's servers
first (the plan lists the steps as warnings). `set` plans, asks, then: per node `POST /admin/vswitch`
with its admin token (node.toml `[vswitch]`; init brings up `vlan<id>`), waits until every VLAN is
up (60 s each), then writes the signed rows `vswitch_addr:<id>`; a node dials a peer there only when
both have one and it answers. `--off` empties the rows first, then removes the sections. `status`
exits 1 when a node has a row but its VLAN is not up with that address.

### `azctl release`

Releases (§16.2): prepare (commit the local build's sums), sign, publish, keygen

```
azctl release [OPTIONS] <COMMAND>

Commands:
  prepare  Commit `releases/<tag>/SHA256SUMS` of the local build and tag it
  sign     Sign the local build (`AZLIN_RELEASE_KEY` in CI; `--offline` from the secrets repo; `--dev`)
  publish  Upload the signed build to the releases bucket and R2, write the Turso release record
  keygen   Print a new Ed25519 release key pair (base64); the private half goes to `gh secret set`

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl release prepare`

Commit `releases/<tag>/SHA256SUMS` of the local build and tag it

```
azctl release prepare [OPTIONS] <TAG>

Arguments:
  <TAG>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl release sign`

Sign the local build (`AZLIN_RELEASE_KEY` in CI; `--offline` from the secrets repo; `--dev`)

```
azctl release sign [OPTIONS] <TAG>

Arguments:
  <TAG>  The release the signature is for (F17: nodes take it for this version only)

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --offline    
      --dev        
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl release publish`

Upload the signed build to the releases bucket and R2, write the Turso release record

```
azctl release publish [OPTIONS] <TAG>

Arguments:
  <TAG>  

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --offline    
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl release keygen`

Print a new Ed25519 release key pair (base64); the private half goes to `gh secret set`

```
azctl release keygen [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
      --json                   One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes                    Answer yes to confirmations (scripted tests against a test account only)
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
      --dry-run          
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --reason <REASON>  [default: "operator halt"]
      --yes              Answer yes to confirmations (scripted tests against a test account only)
  -h, --help             Print help
```

#### `azctl rollout resume`

Lift the halt

```
azctl rollout resume [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl rollout status`

Desired against running release per node, the halt flag, recent rollout actions

```
azctl rollout status [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
      --env <ENV>      Environment: trial | live (dev commands use their own `dev` environment)
      --dry-run        
      --json           One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes            Answer yes to confirmations (scripted tests against a test account only)
  -h, --help           Print help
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl incident list`

Every drive's lockdowns, revocations, restores and token reuse of the last days, and the opt-in client error counts

```
azctl incident list [OPTIONS]

Options:
      --env <ENV>    Environment: trial | live (dev commands use their own `dev` environment)
      --json         One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --days <DAYS>  [default: 7]
      --yes          Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl link block`

Block a public link (and the object it maps to); nodes refuse it on their next poll

```
azctl link block [OPTIONS] <LINK_ID>

Arguments:
  <LINK_ID>  

Options:
      --dry-run          
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --json             One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --reason <REASON>  [default: "notice (DSA Art. 16)"]
      --report <REPORT>  The content report this acts on, if any
      --yes              Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl link list`

Every block, newest first

```
azctl link list [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl overflow up`

Create the overflow block: the block row, the sealed remote credentials, 3 cloud VMs (dev: 3 processes)

```
azctl overflow up [OPTIONS]

Options:
      --env <ENV>                  Environment: trial | live (dev commands use their own `dev` environment)
      --json                       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --name <NAME>                [default: b-overflow]
      --layout <LAYOUT>            [default: 2+1]
      --yes                        Answer yes to confirmations (scripted tests against a test account only)
      --endpoint <ENDPOINT>        The external S3 endpoint (B2: https://s3.eu-central-003.backblazeb2.com); default: the secrets repo's <env>/backblaze.endpoint
      --bucket <BUCKET>            Default: <env>/backblaze.bucket
      --access-key <ACCESS_KEY>    Default: <env>/backblaze.key_id
      --secret-key <SECRET_KEY>    Default: <env>/backblaze.application_key (keeps the secret off the command line)
      --server-type <SERVER_TYPE>  [default: cx32]
      --location <LOCATION>        [default: fsn1]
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
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --objects <OBJECTS>  [default: 20]
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --size <SIZE>        Bytes per object [default: 1048576]
  -h, --help               Print help
```

### `azctl verify`

Read every object of a bucket end to end and compare with recorded hashes (D49)

```
azctl verify [OPTIONS] --bucket <BUCKET>

Options:
      --bucket <BUCKET>    
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --records <RECORDS>  `{"key": "<blake3 hex>"}` from the load generator or a test drive's metadata repo
      --yes                Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl trial report`

```
azctl trial report [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl voucher list`

The issued vouchers (hashes, never a code) and how many were redeemed

```
azctl voucher list [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --json       One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl voucher issue`

```
azctl voucher issue [OPTIONS]

Options:
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --tier <TIER>        
      --months <MONTHS>    [default: 0]
      --yes                Answer yes to confirmations (scripted tests against a test account only)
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
      --json               One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question is an error unless --yes answers it
      --yes                Answer yes to confirmations (scripted tests against a test account only)
      --sub <SUB>          
      --dev                Dev environment: take the seed from the dev state dir
  -h, --help               Print help
```

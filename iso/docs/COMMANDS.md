# azctl command reference

Generated from `azctl --help`, one section per subcommand. Every command also takes `--env trial|live` (the default comes from `azctl config`; the local environment is `dev`) and `--yes` (answer confirmations; scripted tests only). `azctl <command>` and `azctl ctl <command>` are the same.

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
  dev          The local environment: `dev up --processes`, `dev down`, `dev status`, `dev logs`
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
  reports      Content reports (DSA): list the open ones, decide one
  trace        Find a request id (`<node>-<seq>`) in the node's events and live ring
  watch        The watcher, natively: evaluate the paging rules once (or every --interval seconds)
  secrets      The secrets repo (D26): age-encrypted YAML per environment, your identity in the keychain
  hetzner      Hetzner's view next to ours
  lb           The Cloudflare load balancer and DNS (`lb sync` makes Cloudflare match Turso)
  dns          DNS helpers (`dns rdns` sets reverse DNS for every node IP)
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
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl config show`

```
azctl config show [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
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
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

### `azctl schema`

Apply `schema/control.sql` to the environment's database

```
azctl schema [OPTIONS] <COMMAND>

Commands:
  apply  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl schema apply`

```
azctl schema apply [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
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
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
      --dry-run                
  -h, --help                   Print help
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
      --location <LOCATION>    [default: fsn1]
      --yes                    Answer yes to confirmations (scripted tests against a test account only)
      --site <SITE>            
      --target <TARGET>        
      --ip <IP>                
      --ipv6 <IPV6>            
      --image-url <IMAGE_URL>  
      --data-disk <DATA_DISK>  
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
      --cancel-old  
      --env <ENV>   Environment: trial | live (dev commands use their own `dev` environment)
      --dry-run     
      --yes         Answer yes to confirmations (scripted tests against a test account only)
  -h, --help        Print help
```

#### `azctl node add`

```
azctl node add [OPTIONS] --block <BLOCK> --slot <SLOT> --name <NAME> --cluster-addr <CLUSTER_ADDR> --public-url <PUBLIC_URL>

Options:
      --block <BLOCK>                
      --env <ENV>                    Environment: trial | live (dev commands use their own `dev` environment)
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
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl key create`

```
azctl key create [OPTIONS] --bucket <BUCKET>

Options:
      --bucket <BUCKET>    
      --env <ENV>          Environment: trial | live (dev commands use their own `dev` environment)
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
      --yes              Answer yes to confirmations (scripted tests against a test account only)
      --perms <PERMS>    [default: rw]
  -h, --help             Print help
```

### `azctl dev`

The local environment: `dev up --processes`, `dev down`, `dev status`, `dev logs`

```
azctl dev [OPTIONS] <COMMAND>

Commands:
  up      
  down    
  status  
  logs    

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
  -h, --help
          Print help
```

#### `azctl dev down`

```
azctl dev down [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --wipe       
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl dev status`

```
azctl dev status [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
  -h, --help           Print help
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
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl test kernel`

Boot every built kernel target in QEMU to /health, check size, config, DHCP, disks, power button

```
azctl test kernel [OPTIONS]

Options:
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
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
      --all        
      --json       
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
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

### `azctl disks`

SMART table for every disk, worst first

```
azctl disks [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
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
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl site create`

Register a site: a Hetzner location or our own rack, with the image its servers boot

```
azctl site create [OPTIONS] --name <NAME>

Options:
      --env <ENV>            Environment: trial | live (dev commands use their own `dev` environment)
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
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl site status`

Sites, their nodes, blocks, buckets and fill, pending moves, and where new buckets go

```
azctl site status [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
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
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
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
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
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
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

### `azctl capacity`

Fill per block vs the 40 / 50 / 85 % thresholds and the date to order the next block

```
azctl capacity [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

### `azctl reports`

Content reports (DSA): list the open ones, decide one

```
azctl reports [OPTIONS] [COMMAND]

Commands:
  all     All reports, newest first
  decide  Decide a report: `--block` blocks the reported link (Art. 16-17)

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl reports all`

All reports, newest first

```
azctl reports all [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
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
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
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
  -h, --help       Print help
```

### `azctl watch`

The watcher, natively: evaluate the paging rules once (or every --interval seconds)

```
azctl watch [OPTIONS]

Options:
      --dry-run              
      --env <ENV>            Environment: trial | live (dev commands use their own `dev` environment)
      --interval <INTERVAL>  
      --yes                  Answer yes to confirmations (scripted tests against a test account only)
  -h, --help                 Print help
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
  push           Install the token server's secrets into the Worker (`push token-server --env live`)
  rotate         A new value for what ctl mints itself (token-master); provider keys rotate at the provider
  add-recipient  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl secrets init`

Your age identity (keychain + printed backup) and the repo layout; `--local` without a remote

```
azctl secrets init [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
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
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl secrets list`

```
azctl secrets list [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl secrets push`

Install the token server's secrets into the Worker (`push token-server --env live`)

```
azctl secrets push [OPTIONS] <WHAT>

Arguments:
  <WHAT>  

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl secrets rotate`

A new value for what ctl mints itself (token-master); provider keys rotate at the provider

```
azctl secrets rotate [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl secrets add-recipient`

```
azctl secrets add-recipient [OPTIONS] <PUBKEY>

Arguments:
  <PUBKEY>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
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
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl hetzner status`

```
azctl hetzner status [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

### `azctl lb`

```

```

### `azctl dns`

DNS helpers (`dns rdns` sets reverse DNS for every node IP)

```
azctl dns [OPTIONS] <COMMAND>

Commands:
  rdns  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl dns rdns`

```
azctl dns rdns [OPTIONS]

Options:
      --dry-run    
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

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
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl release sign`

Sign the local build (`AZLIN_RELEASE_KEY` in CI; `--offline` from the secrets repo; `--dev`)

```
azctl release sign [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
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
      --env <ENV>        Environment: trial | live (dev commands use their own `dev` environment)
      --reason <REASON>  [default: "operator halt"]
      --yes              Answer yes to confirmations (scripted tests against a test account only)
  -h, --help             Print help
```

#### `azctl rollout resume`

Lift the halt

```
azctl rollout resume [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl rollout status`

Desired against running release per node, the halt flag, recent rollout actions

```
azctl rollout status [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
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
      --yes            Answer yes to confirmations (scripted tests against a test account only)
  -h, --help           Print help
```

### `azctl incident`

What happened to one drive: lockdowns, restores, members, revocations, events (§18.6, §18.7)

```
azctl incident [OPTIONS] <COMMAND>

Commands:
  drive  One drive's recent lockdowns, restores, member changes, revocations and node events

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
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
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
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
  -h, --help             Print help
```

#### `azctl link unblock`

Lift the block(s) on a link

```
azctl link unblock [OPTIONS] <LINK_ID>

Arguments:
  <LINK_ID>  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl link list`

Every block, newest first

```
azctl link list [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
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
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl overflow up`

Create the overflow block: the block row, the sealed remote credentials, 3 cloud VMs (dev: 3 processes)

```
azctl overflow up [OPTIONS] --endpoint <ENDPOINT> --bucket <BUCKET> --access-key <ACCESS_KEY> --secret-key <SECRET_KEY>

Options:
      --env <ENV>                  Environment: trial | live (dev commands use their own `dev` environment)
      --name <NAME>                [default: b-overflow]
      --layout <LAYOUT>            [default: 2+1]
      --yes                        Answer yes to confirmations (scripted tests against a test account only)
      --endpoint <ENDPOINT>        The external S3 endpoint (B2: https://s3.eu-central-003.backblazeb2.com)
      --bucket <BUCKET>            
      --access-key <ACCESS_KEY>    
      --secret-key <SECRET_KEY>    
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
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

#### `azctl trial report`

```
azctl trial report [OPTIONS]

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
  -h, --help       Print help
```

### `azctl voucher`

Vouchers for cash by post (D57): codes into Turso, a PDF of QR codes to print

```
azctl voucher [OPTIONS] <COMMAND>

Commands:
  issue  

Options:
      --env <ENV>  Environment: trial | live (dev commands use their own `dev` environment)
      --yes        Answer yes to confirmations (scripted tests against a test account only)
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
      --sub <SUB>          
      --dev                Dev environment: take the seed from the dev state dir
  -h, --help               Print help
```

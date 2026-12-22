# Providers

A **provider** is configuration, never code: a name the operator picks (`dc1`, `dns1`, `bucket1`), a
**provider type**, and that type's fields. The fields that are no secrets live in azctl's `ctl.toml`
(`[envs.<env>.providers.<name>]`, the type as `type`); the secret ones (passwords, tokens, keys) live in the
secrets repo as `<env>/provider-<name>.<field>`, encrypted, and are never shown back. Listing the providers
therefore never needs the keychain.

```
azctl providers types                                   # every type: what azctl does through it, its fields
azctl providers add dc1 --type <type> --set user=me --set password=-   # `-`: the secret from stdin
azctl providers list                                    # the environment's providers (secrets by name only)
azctl providers set dc1 --set password=-                # change fields
azctl providers remove dc1                              # out of ctl.toml; its secrets stay in the repo
azctl providers status                                  # every server provider's servers next to ours
```

AzCtl shows the same on **Setup > Providers**: the environment's providers, whether each one's keys are
stored, and **Add**: a name, the type from a list, and the picked type's fields drawn from its schema.

## What a type is

A type is a schema (its fields: name, label, kind `text` / `secret` / `number` / `choice`, required or
not, a default, a sentence of help) and the **capabilities** azctl uses it for:

| Capability | What azctl does through it | Commands |
|---|---|---|
| `servers` | lists the account's servers next to the nodes, boots one into the rescue system, resets it | `providers status`, `node provision`, `node reset`, `node rescue`, `node sync-datacenters` |
| `order` | orders dedicated servers | `block order` |
| `create` | creates virtual servers | `node provision --create <type>`, `node move --create`, `overflow up` |
| `firewall` | the provider's firewall in front of its servers | `firewall sync`, `firewall status` |
| `reverse-dns` | the PTR record of a server's address | `dns rdns` |
| `costs` | the servers' monthly prices | `finance costs` |
| `dns` | the failover domain's node records, its DNS-01 records, the `_acme-challenge` CNAMEs | `lb sync`, `cert issue --failover`, `dns check`, `dns failover` |
| `object-storage` | an S3 bucket | `overflow up` (the overflow block's chunks) |

A command that needs a provider takes `--provider <name>` (`--storage <name>` for the overflow's bucket),
or the environment's only provider that can do what it needs. The failover domain's DNS provider is
`envs.<env>.failover_dns`, or the only provider whose type keeps DNS records; its field `zone_id` names the
zone.

A type whose provider has an API azctl calls has an **adapter**: a module of its own under
`iso/crates/azctl/src/ctl/providers/adapters/`, its recorded API answers under
`iso/fixtures/<type id>*/` (`azctl test providers` replays them; `AZLIN_PROVIDER_API` sends the calls to a
stand-in server under the same folder names). A type without an API has fields only. Where a generic
protocol covers a provider (S3, WebDAV), the generic type is used and the provider's endpoint goes into its
fields: no type of its own is needed.

The off-site copy is any WebDAV server: its target is the secrets repo's `<env>/offsite.url`, `.user`,
`.password` (and `.roots` for a target under another CA than DigiCert), not a provider.

Cloudflare (the Workers, the load balancer, the main zone) and Turso (the control database) are the
platform the system runs on, named in the architecture ([STATUS.md](../STATUS.md)), not providers an operator adds.

**Only a type's module, its recorded answers, a drill that drives its own command line
(`local/drills/providers/<type id>*`) and its section below name a provider.** Everything else speaks of "a
provider of type X" or of what the provider does; `provider_names_tests` greps the repository for it.

A new type: its schema and adapter module in `adapters/` (listed in `adapters/mod.rs`), its fixtures, its
section here, and its id in the test's list of types with a module.

## manual

Servers rented or owned and installed by hand: you order them yourself, `server add` records each one and
writes its boot instructions; azctl calls nothing. Fields: `portal` (where the rental is managed, for the
runbooks) and `support` (how to reach the provider's support for a disk swap), both optional.

## s3-compatible

A bucket at any service that speaks S3: the overflow block keeps its chunks there (`overflow up`). Fields:
`endpoint` (the service's S3 address for the bucket's region), `bucket`, `access_key` (the key's id),
`secret_key` (secret). `overflow up`'s flags (`--endpoint`, `--bucket`, `--access-key`, `--secret-key`)
override them.

## hetzner-robot (Hetzner Robot)

Dedicated servers rented at Hetzner, through the Robot web service (`https://robot-ws.your-server.de`, HTTP
basic with the **web service user**, form bodies). Capabilities: `servers`, `order`, `firewall`,
`reverse-dns`, `costs`. Recorded answers: `iso/fixtures/hetzner-robot/`.

| Field | Kind | |
|---|---|---|
| `user` | text | the web service user (Robot > Settings > Web service and app settings), not the website's login |
| `password` | secret | the web service user's password |

- `block order --type <product>` matches Robot's products (`ex-hdd12` matches `EX-HDD12`) sold in
  `--locations` (`FSN1`, `NBG1`, `HEL1`), orders each server into the rescue system, `--uplink-10g` adds the
  `10G_uplink` add-on. An order is a POST, never retried.
- Provisioning boots the rescue system (`POST /boot/{server}/rescue`) and a hardware reset; the node's
  IPv4 gateway comes from `GET /ip/{ip}`. A server's `dc` (`FSN1-DC14`) is its datacenter.
- The Robot firewall is stateless and takes at most 10 input rules, filters IPv4 only, and is not
  available with the 10G uplink: the rules open 443 and the iroh UDP port, `22-9100` per operator address,
  the replies to the node's own TCP and UDP, icmp, and the cluster port 7000 to the block's peers (as
  ranges once they do not fit one by one).
- The private network between a block's servers is a vSwitch: order it in Robot (Server > vSwitches, a
  VLAN id 4000-4091, free for dedicated servers in one location group), add every server of the block,
  then `azctl vswitch set --vlan <id>`. It carries MTU 1400.
- `finance costs` prices each server at its product's monthly net price from `/order/server/product`.

## hetzner-cloud (Hetzner Cloud)

Virtual servers at Hetzner Cloud (`https://api.hetzner.cloud/v1`, a project's API token). Capabilities:
`servers`, `create`, `firewall`, `costs`. Recorded answers: `iso/fixtures/hetzner-cloud/`.

| Field | Kind | |
|---|---|---|
| `token` | secret | a read and write API token of the Cloud project |
| `location` | text, optional | where new servers go: `fsn1`, `nbg1`, `hel1`, `ash`, `hil`, `sin` |
| `server_type` | text, optional | the type of new servers (`cx32`, `ccx23`, ...) |
| `image` | text, default `ubuntu-24.04` | the image a new server starts with before its rescue system writes the node's own |

- `node provision <name> --create cx32 --location fsn1` creates the server, enables the rescue system and
  resets into it; a cloud server's disk is `/dev/sda`, its volume `/dev/sdb`, its address from DHCP.
- A block's cloud servers share one stateful Cloud Firewall `azlin-<env>-<block>`.
- Their profile is the draft `kvm-x86-v3-virtio` (CX / CPX are KVM with virtio devices).
- `finance costs` takes a server type's price from the server list, else finance.toml's `cloud_types`.
- `local/drills/providers/hetzner-cloud.sh` runs the storage drill on 18 throwaway cloud servers in
  `fsn1`, `nbg1` and `hel1` with the `hcloud` command line.

## hetzner-dns (Hetzner DNS)

DNS zones at Hetzner: the failover domain's node records and the DNS-01 records of its certificate.
Capability: `dns`. Recorded answers: `iso/fixtures/hetzner-dns/` (the DNS Console's API) and
`iso/fixtures/hetzner-cloud-dns/` (the Cloud API's zones).

| Field | Kind | |
|---|---|---|
| `token` | secret | a DNS Console API token for `legacy`, a Cloud project's API token for `cloud` |
| `api` | choice `legacy` / `cloud`, default `legacy` | which API holds the zone |
| `zone_id` | text | the failover domain's zone: its id (the cloud API takes its name too) |

Hetzner moved DNS into the Cloud Console and announced the end of the old API (`dns.hetzner.com/api/v1`,
an `Auth-API-Token`, one record per value). The Cloud API's zones (`api.hetzner.cloud/v1/zones/{zone}/rrsets`,
one RRSet per name and type) are written from Hetzner's documentation and UNVERIFIED against the live API.
`azctl dns check` asks both APIs which one answers the token and holds the zone, and says
`azctl providers set <name> --set api=cloud` when the other one does; AzCtl's Settings > DNS has a button
per API.

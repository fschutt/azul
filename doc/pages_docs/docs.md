# ShareDot Pages documentation

## Quick start

ShareDot Pages deploys static sites and WebAssembly applications from a directory. `azproxy` packs the directory into a signed archive, and Page Proxy (the server-side `azproxy` service on Linux) verifies signatures and serves sites over HTTPS. Proxies receive new releases over SSH or by polling a public share link.

![Deployment flow: a directory is packaged into a signed .sdt file, deployed via SSH or published link, verified by proxies, and served over HTTPS](/docs-flow/pages/publish.svg)

Initialize a site, install Page Proxy on a server, deploy, and provision a TLS certificate:

```
azproxy template init static my-site
azproxy install --ssh root@pages.example.org --name pages --public
azproxy deploy ./my-site --proxy pages --acme --accept-terms
azproxy status pages
```

Point the site's DNS `A`/`AAAA` record at the server before requesting an ACME certificate.

## Package a page

Site directories contain `sdt.toml`, defining hostnames, site kind, routes, headers, and cache rules. `azproxy template init NAME [DIR]` scaffolds a starting directory with commented configuration without overwriting existing files. `azproxy template list` shows available templates: `static`, `spa`, `astro`, `svelte`, `next`, `remix`, `gatsby`, `angular`, and `az-app`.

In AzDrive, right-click a folder and choose New folder from template for the same presets.

`azproxy package` bundles the directory into a `.sdt` archive (ZIP format), signed with your owner key and verified by proxies before serving:

```
azproxy package ./site site.sdt
```

- `--version N`: Build version number (defaults to `highest_local_version + 1`; must strictly increase).
- `--allow PATH`: Explicitly allow a secret-like path as `/PATH` (repeatable).
- `--valid-days N`: Signature validity window in days (`1..=366`). Expired packages are rejected.
- `--limit NAME=VALUE`: Override a limit for this package; run `azproxy help limits` for names.

During packaging, `azproxy` validates every file against `sdt.toml`, writes precompressed `.gz` and `.br` copies when compression saves at least 5%, rejects symlinks, skips `.DS_Store`, and blocks files matching `.env`, `*.pem`, `id_*`, or `.git/`. It re-reads and verifies the output archive with the proxy parser before finalizing. The first run generates your site ID and owner key pair, reused across future builds.

In AzDrive, right-click a site folder and choose Package as page.

## Install the proxy

Install `azproxy` locally:

```
curl -fsSL proxy.azlin.io/install.sh | bash
```

Or in PowerShell:

```
irm proxy.azlin.io/install.sh | iex
```

To inspect the script before running it:

```
curl -fsSLo install.sh proxy.azlin.io/install.sh
less install.sh
bash install.sh
```

The installer selects the binary for your host architecture, verifies file size and SHA-384 checksum (exiting `1` on mismatch without side effects), and installs without `sudo`.

Pages serve in either **link mode** (directly via a share link) or **proxy mode** (via Page Proxy on Linux servers). Install Page Proxy remotely over SSH:

```
azproxy install --ssh root@pages.example.org --name pages
```

Installation runs four idempotent stages:

- Connect: Verify and pin the SSH host key for future runs.
- Copy: Upload the static binary into a private directory.
- Install: Create the `azproxy` system user, state directories, proxy key pair, installed control public key, and systemd unit.
- Check: Confirm the service is running and responsive.

Re-running `install` leaves existing settings (`--port`, `--bind`, HTTPS flags) unchanged unless specified, upgrading changed binaries and restarting the service. Requires `root` or passwordless `sudo`.

- `--ssh USER@HOST[:PORT]`: Target SSH destination (required unless `--server` is given).
- `--server NAME`: Use a saved server entry from AzWorkspace (login, SSH port, host key, and key).
- `--key FILE`: SSH private key path (defaults to `id_ed25519`, `id_ecdsa`, or `id_rsa` under `.ssh`).
- `--name NAME`: Local alias for this proxy (defaults to hostname).
- `--binary FILE`: Custom server binary path (defaults to adjacent `azproxy-<triple>`).
- `--host-key SHA256:...`: Expected SSH host-key fingerprint (prompted interactively if omitted).
- `--port N`: Plain HTTP listen port (default `8080`).
- `--instance NAME`: Install an isolated secondary proxy instance (`azproxy-NAME`) on the same host; requires `--port`.
- `--runner`: Also install the `wasix` application runner on the server.
- `--lan`: Discover a LAN peer by name with `azproxy discover`.
- `--https-bind ADDRESS` and `--public`: Enable HTTPS listeners (see Serve over HTTPS).

To locate LAN machines without fixed IPs, run `azproxy announce` on the server and `azproxy discover` locally. Discovery queries UDP port `47317` for hostname, address, SSH port, and version (`announce` runs for 1 hour unless `--seconds` is specified, without storing state).

The server binary is a static Linux musl build compiled without default features. Run `azproxy list` to inspect proxies managed from this machine.

Each proxy isolates multiple sites under `/var/lib/azproxy/sites/HOST/`, storing per-site links, cached versions, and TLS certificates while sharing the proxy key under `/var/lib/azproxy/`. Requests route by `Host` header (unknown hosts receive HTTP `421`); errors on one site do not affect others.

Site-scoped commands take `--site HOST` (optional when only one site exists). Unknown hosts initialize new sites automatically.

## Follow a link

A proxy can pull updates from a public share link via `azproxy follow`. Include the full URL with the `#pk=...` fragment containing the publisher's public key:

```
azproxy follow 'https://drive.azlin.io/l/abcdefghijkl#pk=9f2c...' --proxy pages
```

Quote the URL so `#` does not start a shell comment.

- `--proxy NAME`: Installed proxy alias to update.
- `--site HOST`: Target site hostname on that proxy.
- `--root DIR`: Apply to a local proxy state directory instead of a remote host.

The proxy stores the publisher key, polls the HTTPS URL every 60 seconds with conditional ETags (`304 Not Modified` costs no body transfer), and validates every downloaded `.sdt` archive in chunks (publisher signature, site match, non-decreasing version) before atomic activation. Redirections are refused, and unreachable or invalid links leave the active version running with exponential backoff retries.

`azproxy deploy LINK --proxy pages` combines following a link with staged traffic allocation as described below.

`azproxy connect` points a proxy at a drive location using a place file for testing or drive-backed publishing:

```
azproxy-place 1
link /home/me/.config/azdrive/drive.json
object pages/site.sdt
follow latest
```

- `link`: Path to an AzDrive link file (use `folder /path` when the drive is a local directory on the server).
- `object`: Target `.sdt` object path to monitor.
- `follow latest`: Activate the newest valid archive found at `object` (the only follow rule currently supported).
- `publisher HEX`: Optional hex public key filter rejecting archives signed by any other key.

## Deploy and roll out

`azproxy deploy` packages a directory (when given a path), verifies the resulting `.sdt` locally, and uploads it via SSH to every proxy in a network, a single `--proxy`, or a local `--root` state directory. Servers verify the signature and monotonic version before accepting.

```
azproxy deploy ./site --proxy pages
azproxy deploy site.sdt --network main --site example.org
```

After supplying directory, site, and target on the initial deploy, `azproxy deploy ./site` reuses the remembered mapping.

![Rollout lifecycle: staged upload at 0% with preview link, 5% canary traffic split, promotion to 100% live, or instant rollback](/docs-flow/pages/rollout.svg)

The first version of a site goes live immediately; subsequent versions start staged so existing visitors stay on the live release until you shift traffic with `--percent`. Each server retains the last 3 versions.

- `azproxy deploy ./site --percent 5`: Route 5% of visitors to the new version while keeping 95% on the live version.
- `azproxy deploy --percent 100`: Promote the staged version on the servers to 100% of visitors.
- `azproxy deploy ./site --percent 0`: Stage the new version on servers without routing traffic to it.
- `azproxy rollback`: Restore the previous version immediately while retaining the newer bundle on disk.
- `azproxy preview --version 15`: Issue a temporary preview link routing one browser to version 15 regardless of traffic split (valid for 60 minutes, configurable via `--minutes` up to 7 days; pass `--version` twice for two links, or `--revoke` to invalidate all links for the site).
- `azproxy site mode HOST auto`: Switch a site so verified bundles go live immediately, or `azproxy site mode HOST staged` to require explicit `--percent` rollout.

Configure `first = "staged"` and default `percent` under `[deploy]` in `sdt.toml` to hold back the very first deployment as well.

`deploy` options:

- `--percent N`: Traffic share (`0..=100`) for the deployed version.
- `--site HOST`: Site hostname.
- `--network NAME`: Target proxy network.
- `--proxy NAME`: Single remote proxy alias.
- `--root DIR`: Local proxy state directory.
- `--version N`: Version number when packaging a directory, or existing server version when shifting traffic without source files.
- `--old N`: Specific baseline version kept for the remaining traffic share.
- `--acme`: Request a Let's Encrypt certificate after upload (requires `--accept-terms`).

## Serve over HTTPS

Enabling `--https-bind` or `--public` during `install` turns on HTTPS. `--public` binds HTTPS on port `443` across all interfaces and redirects HTTP port `80` to HTTPS (plain HTTP is never served on public interfaces). Before a certificate arrives, TLS handshakes fail and port `80` returns `503`. When `ufw` or `firewalld` blocks ports `80` or `443`, `install` prints the commands required to open them without modifying the firewall itself.

Ensure DNS points the site's domain at the server first.

Request automatically renewing Let's Encrypt certificates across proxies using port `80` HTTP-01 challenges:

```
azproxy cert pages.example.org --acme --proxy pages --accept-terms
```

- `--acme`: Enable ACME certificate provisioning via Let's Encrypt.
- `--network NAME`: Provision across every server in the network.
- `--accept-terms`: Confirm acceptance of the authority's Terms of Service (without it, the command prints the terms URL and exits).
- `--email ADDRESS`: Optional ACME account contact address.
- `--staging`: Use the Let's Encrypt staging environment for testing (untrusted by browsers).
- `--renew`: Force immediate certificate renewal.
- `--wait SECONDS`: Poll timeout per server (default `150`, max `900`).
- `--dns-hook COMMAND`: Use DNS-01 verification via an external script invoked as `COMMAND present HOST VALUE` and `COMMAND cleanup HOST VALUE`; re-run before expiry since DNS-hook certificates do not auto-renew.

Upload custom certificate and private key pairs directly:

```
azproxy cert --proxy pages --site pages.example.org --cert fullchain.pem --key privkey.pem
```

`cert` validates key match, validity dates, and hostname coverage both locally and on the server, hot-reloading the certificate on the proxy's next poll without restarting. Certificates only serve matching hostnames.

Page Proxy enforces TLS 1.3 only, negotiating post-quantum key exchange when offered by the client and falling back to classical key exchange otherwise (`--tls-require-post-quantum` on `install` rejects clients without post-quantum support).

## Networks of proxies

A proxy network groups up to 15 proxies serving identical sites across deploys. Proxies may belong to multiple networks.

```
azproxy install --ssh root@eu.example.org --name eu --public --network main
azproxy install --ssh root@us.example.org --name us --public --network main
azproxy deploy ./site --network main --site example.org --acme --accept-terms
azproxy status --network main
```

- `azproxy network create NAME [PROXY...]`: Create a proxy network.
- `azproxy network add NAME PROXY...`: Add proxies so subsequent deploys reach them.
- `azproxy network remove NAME PROXY...`: Detach proxies from a network (detached servers retain and continue serving existing files).
- `azproxy network list` and `azproxy network show NAME`: List networks or inspect members of one network.

Network-related `install` flags:

- `--network NAME`: Add the proxy to `NAME` (creating the network if needed).
- `--location LAT,LON`: Geographic coordinates in decimal degrees so `status --network` can display locations and nearest nodes.
- `--label TEXT`: Human-readable region label (such as `"Frankfurt"`).
- `--dns NAME`: Shared DNS record updated with every member proxy IP.
- `--token -`: Read a Cloudflare API token (`Zone:DNS:Edit`) from standard input to write those records; kept in memory only.

## Control a running proxy

Live proxies accept configuration updates only via records signed by your control key (generated on first run and copied to each proxy during `install`).

- `azproxy control-key`: Print the public control key (e.g., `azproxy control-key > owner-control.pub`).
- `azproxy trust KEYFILE [--replace]`: Configure the trusted control public key on a server (`--replace` overwrites an existing key).
- `azproxy set NAME=VALUE... --proxy NAME [--no-restart]`: Write proxy settings listed under `azproxy help limits`. Any setting omitted from the record reverts to its default.
- `azproxy site list` and `azproxy site show HOST`: Inspect live version, cached versions, rollout mode/shares, preview links, disk size, and cluster consistency.
- `azproxy site remove HOST [--yes]`: Stop serving a site and archive its directory under `sites/.removed/`.
- `--out FILE`: Available on `site remove`, `site mode`, `set`, `preview`, and `rollback` to emit a signed control record locally for manual delivery via `azproxy apply FILE` on the server.
- `--valid-days N`: Set control-record lifetime (`1..=366` days; defaults to `30` via `record-days`).
- `azproxy control-link LINK --proxy NAME`: Poll signed control records from a public link (`--remove` detaches it).
- `azproxy accept FILE [--staged]`: Server-side command invoked by `deploy` to ingest a bundle (exits `0` if live, `2` if rejected).
- `azproxy keygen`: Generate the proxy key pair if missing and print its public key (`install` calls this automatically).

## Status, update and removal

Rejected archives never crash the proxy; `azproxy status` reports rejection details (wrong key, invalid signature, older version, mismatched site, or corruption).

```
azproxy status pages
azproxy status --network main --long
```

- `azproxy status [NAME] [--network NAME] [--site HOST] [--long] [--json]`: Query proxy health and active site versions without printing keys or credentials.
- `azproxy sync`: Trigger an immediate server-side poll against the followed link or place file (exit `0` when active/empty, `2` on validation refusal, `75` on transient fetch failure).
- `azproxy list [--json]`: Print managed proxy aliases, SSH targets, followed sources, and networks.
- `azproxy update [NAME...] [--binary FILE]`: Push the local `azproxy` binary to managed servers while preserving settings; errors on one node do not halt others.
- `azproxy remove NAME`: Stop and unregister a proxy while preserving server files. Add `--uninstall` to delete the service, settings, state directory, keys, sites, and system user, or `--forget` to drop an unreachable host locally. Proxies must leave networks first.

## Send a page for approval

In AzDrive, choose **Package as page**, then **Share link**, then **Send to admin**. Approval links target named recipients rather than anonymous public URLs, carry an expiry and note, and can be revoked at any time.

Administrators review a single summary screen (**What this page asks for**) before activating the release:

- Proposed new or modified database statements.
- Requested visitor sign-in mode.
- External hosts and dependency changes.
- Publisher identity and archive signature validity.

Clicking **Approve** signs a page record pinning that exact bundle version. Any subsequent version adding or modifying SQL requires fresh approval.

## A database for a page

Sites can connect to owner-hosted MySQL 8, MariaDB 10.6+, or libSQL databases (Azlin does not host databases). Credentials and endpoints remain on Page Proxy; the packaged app configures a placeholder address such as `libsql://localhost` that the proxy relay intercepts and routes to the backend.

Only pre-approved SQL statements execute. `azproxy package` extracts SQL statements into statement handles stored inside the `.sdt` without shipping raw SQL text; the relay runs stored statements with bound parameters only and never accepts ad-hoc queries from browsers.

Statement validation enforces one query per statement, no DDL/schema modifications, no file I/O, bounded reads via keys or `LIMIT`, and explicit column/table rules. Identity claims come exclusively from verified sign-in tokens (`set:user.id` binds token claims; `check:user.email` asserts equality with row values), and queries returning columns marked secret are denied.

```
Backends                       shop

  alias   kind     secret                   access      last check
  main    libsql   shop-db (team store)      read-only   2 min ago

  [ Connect ]   [ Check ]   [ Rotate ]
```

```
Statements                     shop

  list_orders    main   read    orders   enabled
  add_order      main   write   orders   enabled   20 a minute
  count_orders   main   read    orders   disabled

  [ Approve ]   [ Disable ]   [ Edit limits ]
```

Clicking **Disable** blocks a statement immediately without redeploying the site.

**Limits.** Site settings bound session duration and write access within hard caps:

```
Limits                         shop

  Session life           15 minutes
  Who may write          signed-in visitors
  Rows a statement returns   at most 500
```

Relay caps per site default to `50` statements per connection over `10` seconds (hard cap `500`), `2` concurrent connections per token (hard cap `8`), and `2,000` statements per site (hard cap `20,000`).

**Bursts.** Up to `8` queries per site run concurrently against the database; excess requests queue (up to `256` reads and `64` writes for `5` seconds max, preserving write order). Timed-out queries fail with HTTP `503` and `Retry-After` without executing. After `1` second in queue, the page displays a `"Busy, one moment"` banner with a countdown and **Retry** button (`[package] busy_banner = false` disables the banner).

**Cache.** Browsers cache approved read responses for `10` seconds (configurable up to `1` hour). A visitor write invalidates cached reads touching the modified tables, and signing in again clears the cache.

**A log that can be checked.** Every write, denial, and cap hit writes to a tamper-evident audit log; reads record per-minute per-statement counts without parameter values or client addresses. AzWorkspace displays and verifies the chain.

```
Audit                          shop     chain intact up to 4,212

  time    statement     decision   reason            rows
  14:02   add_order     allowed                      1
  14:03   drop_orders   refused    not on the list   0

  [ Verify ]   [ Export JSON ]   [ Export CSV ]
```

**More than one database.** Under **Pages › Advanced** in AzWorkspace, sites can configure multi-node topologies. By default, a single primary handles writes while read replicas serve reads once caught up to the visitor's last write. Multi-primary topologies (Galera, Group Replication) increase write availability, and sharding (Citus, Vitess) scales write throughput. Managed databases (AWS RDS, Aurora, PlanetScale, Azure Database for MySQL, Cloud SQL, Neon, and Supabase) connect like any other backend node.

## In AzWorkspace

The Pages section in AzWorkspace tracks active sites, Pages VMs, and share links in **Link** mode (from a pasted share URL) or **Proxy** mode (served by your Pages VMs), along with copyable DNS records for each domain.

Deploying accepts a directory or `.sdt` archive, with an option (**Keep it back until I roll it out**) to stage versions silently. **Roll out**, **Roll back**, and **Preview** sheets display the matching `azproxy` CLI command with a Copy button (see [Workspace documentation](/workspace/docs)).

Owners view site status, approved statements, and audit logs directly in AzWorkspace:

```
Pages

  shop.example.org     relay ok     live v14
  docs.example.org     relay ok     warning: the bundle on a VM is older than the policy
  press.example.org    relay ok     Public read-only
```

Aggregate charts track request rates, error rates, latency, and memory usage per site without storing individual visit logs.

```
Monitor                        shop     last 24 hours

  requests    peak 420 a minute at 14:05
  errors      0.3%
  speed       38 ms (p50), 140 ms (p95)
  memory      212 MB
  surge       1 event, 13:58 to 14:20
```

**Two versions online.** During staged rollouts, Page Proxy serves both the live version and the candidate version concurrently and rolls back automatically if the candidate experiences a higher error rate.

```
Versions                       shop

  v15   10% of visitors   errors 0.4%   rollout step 2 of 4
  v14   90% of visitors   errors 0.1%   live

  [ Start rollout ]   [ Promote ]   [ Pause ]   [ Rollback ]
```

**Pages kept in memory.** Configured pinned pages remain resident in memory, while Page Proxy reserves headroom to absorb sudden traffic spikes on unpinned sites.

```
Health                         Pages VM 1

  relay worker      up, last report 12 s ago
  backend           reachable, 38 ms (p50), 140 ms (p95)
  errors            0.3%
  limit hits        0
  cache use         212 MB of 512 MB
  certificate       valid for 61 more days
```

## Who may visit

Sites select one of six authentication modes in AzWorkspace. Application code calls `azl.signIn()` and never handles a token:

- Anonymous.
- An identity provider that the owner already runs.
- Passkeys at the site.
- Team members only.
- Key as account.
- The site's own users.

In **The site's own users** mode, admins configure the database table, ID column, login column, password-hash column, and hash algorithm (`bcrypt`, `argon2id`, or `phpass`). Page Proxy verifies hashes server-side without exposing them to browsers and issues tokens with configured claims (`azproxy package` rewrites legacy app password checks automatically).

Tokens expire after `15` minutes and carry admin-selected claims such as `user.id`, `user.email`, and `user.group`.

## Reference

`azproxy` subcommands (`azproxy help COMMAND` displays command flags):

- `template list|init`: List templates or scaffold a new site directory.
- `package`: Build and sign a `.sdt` archive from a directory.
- `install`: Install or upgrade Page Proxy on a server over SSH.
- `deploy`: Upload a site archive to proxies and set rollout percentage.
- `follow`: Subscribe a proxy to a public site link.
- `connect`: Bind a proxy to an AzDrive object via a place file.
- `preview`: Generate a temporary preview URL for one browser.
- `rollback`: Switch traffic back to the prior site version.
- `cert`: Provision ACME TLS certificates or install custom certificates.
- `network`: Group proxies into deployment networks.
- `site`: Inspect sites, set rollout mode, or remove a site.
- `set`: Apply signed proxy limit and configuration records.
- `control-key`, `control-link`, `trust`, `apply`: Manage control signing keys and offline signed records.
- `status`, `list`, `update`, `remove`: Query health, upgrade binaries, or unregister proxies.
- `discover`, `announce`: Advertise or discover Page Proxy hosts on the LAN.
- `serve`, `sync`, `accept`, `keygen`: Run local preview server or server-side proxy operations.
- `help limits`: Display configurable proxy limits and defaults.

Run `azproxy serve --file ./site` to test locally on port `8080` (`--lan` binds for local-network devices).

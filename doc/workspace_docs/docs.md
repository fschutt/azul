# Workspace documentation

## Quick start

AzWorkspace is the desktop app for managing your workspace infrastructure: servers, domains, mail, pages, runners, team access, and updates. It connects to servers over SSH and updates DNS providers using a supplied API token, storing private keys in the local device keyring.

![Initial workspace setup flow: sign in, add a server with fingerprint verification, add a domain and DNS records, configure mail, and create the first mailbox](/docs-flow/workspace/setup.svg)

1. Launch AzWorkspace. The first screen offers **Create new account** and **Log in**.
2. On the Overview, the card **Mail on your own address** starts the first setup with **Let's start** (roughly 20 minutes). It walks through seven chapters: Start, Storage, Address, Server, Set up, Connect, and First mail.
3. Select a goal: **Mail on my own address** or **Only look around**.
4. Step through configuring storage, domain name, server connection, SSH key and host-key fingerprint check, mail server installation, DNS records, and the first mailbox.
5. Click **Open the overview** to finish, or **Stop for now** to pause and resume from your current step later.

Accounts use a signing key pair whose private half remains in the device keyring. The device remembers a sign-in for up to `8` hours. Clicking **Sign out** ends it at once and leaves the key in the keyring.

## The sections

Sidebar navigation lists ten sections in order:

- Overview: Overview, Graphs, Alerts.
- Servers: Servers, Versions, Keys, Activity, Graphs.
- Domains: Domains, Names, Graphs.
- Mail: Mailboxes, Set up, Health, Sync, Sending, Reputation, Graphs.
- People: People, Groups, Permissions.
- Runners: Runners, Runs, Secrets, Agents, Compute, Stores.
- Pages: Pages, Pages VMs, Share links, Monitor, Versions, Health.
- Databases: Databases, with a collapsed **Advanced** part.
- Updates: Apps, Channel.
- Settings: Storage, Services, Language.

**Overview** displays health status (**Everything is fine** or the count of items needing attention with actionable links). Click **Check now** to run an immediate check.

Sheets that wrap CLI operations include a **The same in a terminal** panel showing the equivalent `azproxy` or `azci` command with a Copy button.

## Servers

**Add server** has four steps. **Cancel** and **Back** are at the bottom of each one, and the flow keeps its place when you leave it.

1. **Provider**: press **Connect server** for a server you have, or compare the providers below it. Each one shows its price per month, its size, its countries and two lights for inbound and outbound connections. **Open Hetzner** (or the name of the provider) opens the page where you create a server there. You order and pay on that page with your own account.
2. **Server**: the numbered steps for that page and the public key with **Copy key**. AzWorkspace creates the key by itself and keeps its private half in the keychain. For a server you have, **Use my own key** takes a key of yours.
3. **Address**: paste the address. User name (`root`) and port (`22`) are under **Advanced**. When the provider sends a root password, AzWorkspace asks for it once and adds the key.
4. **Check**: compare the fingerprint with the one at your provider and press **Yes, this is my server** (or **No, stop**). AzWorkspace looks at the server and shows one line for each check.

Only administrators of the workspace can add servers.

The **Programs** sheet installs or updates `azproxy` (Web pages) and `azci` (Runner). Click **Install**, **Update**, or **Install both**; AzWorkspace connects over SSH, uploads the binary, configures its systemd service, and verifies health after host-key confirmation. Equivalent CLI: `azproxy install --ssh USER@HOST --key KEYFILE --name NAME --host-key SHA256:...`.

Networks group Pages VMs serving identical sites. Click **New network**, **Add a server**, or **Take it out** (equivalent CLI: `azproxy network create NAME`). AzWorkspace signs the network member list and distributes it to every server in the network.

**Delete server** ends a server that an earlier version of AzWorkspace ordered: type its name, and AzWorkspace deletes it at the provider with the saved token. Without a token, open the provider, delete the server there and press **Confirm deletion**.

## SSH keys

AzWorkspace generates Ed25519 keys in the device keyring or imports user-supplied private keys while recording only name, type, and public fingerprint in workspace metadata. Key files referenced by path are read in place without copying; passphrase-protected keys are rejected.

- **Make a key for me**: Generate a new Ed25519 key in the keyring.
- **Use my own key**: Paste a private key starting with `-----BEGIN OPENSSH PRIVATE KEY-----`, then click **Use this key**.
- **Copy key**: Copy the public key to register at your host or provider.

**Servers › Keys** lists all configured keys. Adding a server generates a key automatically when requested.

## Domains and DNS

Under **Domains**, **Add a domain** registers a domain (such as `example.org`). The **Names** tab inspects its current nameservers and lists required records (`Name`, `Type`, **Should be**, `State`: `Found`, `Waiting`, `Missing`, `Optional`, **Needs a change**, or **Could not ask**).

![DNS provisioning options: Domain Connect, provider API key, guided checklist, or zone file import, all ending with live DNS verification](/docs-flow/workspace/dns.svg)

Four flows apply the records:

- Domain Connect: Click **Continue to** your provider, sign in, approve the prompt without sharing credentials with AzWorkspace, then click **I added them**.
- Provider API key: Paste a Cloudflare key with `Zone: Read` and `DNS: Edit`, click **Check the key**, then **Add the lines** (tokens are not persisted; existing custom records remain untouched unless you click **Replace them**). Porkbun, Gandi, Hetzner, GoDaddy, Epik, Hostinger, OVH, and IONOS keys follow the same flow.
- Checklist: Guided provider-specific instructions (**Add these lines at your provider**).
- **I manage my DNS myself**: Export the required records as a table or zone file (**Copy all**, **Copy the zone file**, **Save as a file**). AzWorkspace polls the authoritative nameservers, a public resolver, or a custom resolver every `30` seconds.

Every flow finishes by querying live DNS and updating record states automatically.

To delegate DNS management to Cloudflare, open **Names** and click **Move the DNS** under **Let Cloudflare look after the DNS**:

1. Supply a Cloudflare API token with Zone Edit, DNS Edit, and Account Settings Read.
2. Click **Make the zone** to import existing records from current nameservers or paste a zone file, then **Add N lines** (imported DNS-only).
3. Update nameservers at your registrar and click **I changed the name servers** (disabled while DNSSEC remains active).
4. AzWorkspace polls every `30` seconds until Cloudflare activates the zone, then verifies all required records.

AzWorkspace never modifies registrar nameservers automatically and never deletes zones.

**Get a domain** purchases domains through Cloudflare Registrar or Epik: inspect pricing, click **Review the purchase**, and click **Buy** (single-submit guard; default spend caps `50 USD` per domain and `100 USD` per day; premium domains excluded by default).

## Mail

AzWorkspace installs Stalwart Mail Server over SSH. **Mail › Set up** executes four steps:

1. **Put the mail program on the server**: Connect over SSH, probe the host, download and verify Stalwart, register the systemd service, configure the domain and mail ports, open firewall ports, and verify startup.
2. **Add the lines to your web address**: Configure required MX, SPF, DKIM, and DMARC records as described under Domains and DNS.
3. **Get a certificate**: Trigger server-side TLS provisioning once DNS propagates (`1`–`2` minutes; click **Look again** to re-check).
4. **Make the first address**: Create the initial mailbox.

Under **Mailboxes**, enter a name and local-part (**Address before the @**), then click **Make the mailbox**. Passwords display once with **Copy the password**; **New password** rotates credentials.

- Health: Diagnostic checks with one-click fixes (**Restart it**, **Open the doors**, **Add the lines**, **Get a certificate**, **Set it up again**).
- Sync: Click **Set up the copy** to mirror mail to Azlin storage, optionally deleting server copies after a configured retention window once archived.
- Sending: Tests outbound port `25` every `4` hours. If blocked by the host provider, generate a support ticket (**Copy the ticket** / **Send this ticket for me** / **I filed it**) or route through an SMTP relay (Amazon SES, Mailgun, Postmark, SendGrid, Brevo, Mailjet, SMTP2GO, Resend, or **My own relay**), with **Test the relay** and **Send directly again**.
- Reputation: Inspects reverse DNS, blocklists, DMARC aggregates, and major provider deliverability portals.

## Pages

**Pages** manages sites, Pages VMs, and share links. **Add a page** takes a `.sdt` file from `~/.azlin/pages`, a name, and a hostname, serving via:

- Link: Served from a pasted share link under **Share links** (the link fragment key stays in the device keyring).
- Proxy: Served by Pages VMs running Page Proxy.

Required DNS records display directly on each site, alongside **Pause**, **Serve again**, **Rename**, and **Remove** controls.

Deploying uploads a release to every Pages VM for the site:

1. Choose **A folder** (packaged and signed locally) or **A .sdt file**.
2. Select target network and hostname.
3. Check **Keep it back until I roll it out** to stage without shifting live traffic.
4. Click **Deploy** to push over SSH and verify signatures on every VM.

**Roll out** shifts a visitor percentage to the staged version (`100%` makes it live). **Roll back** reverts traffic to the prior release. **Preview** generates a single-use browser preview URL (**End the previews** revokes active links), and **Check now** queries live versions across all Pages VMs. Every action shows its matching `azproxy` command (e.g., `azproxy deploy FOLDER --network N --site HOST`).

## Databases

A site has one database. **Databases** lists it with the site that uses it. The collapsed part **Advanced** holds more servers for one site and the SQL defaults; a site that never opens it runs on a single database with working defaults. Azlin hosts no databases; Page Proxy connects to your own or to managed ones.

- Connections: Lists configured databases per network with engine (`MySQL`, `MariaDB`, or `libSQL`), host, pinned TLS cert, secret name (never the credential value), last check time, and read-only status. **Add a connection** saves credentials straight to the keyring or secret store; per-entry actions include **Check**, **Rotate**, and **Mark as private**.
- Statements: Reviews new and changed SQL queries per site version (source file/line, query text, lint status, read/write mode, bindings, tables). **Approve** pins the site release record; **Disable** halts a statement immediately; **Set binding** and **Edit limits** customize query behavior.
- Sign-in: Selects the visitor authentication mode. For site-managed user tables, maps table name, columns, hash algorithm, and claims, with **Save** and **Test sign-in**.
- Columns: **Secret columns** under Advanced names the columns that never reach a visitor.
- Migration: Tracks legacy queries that `azproxy package` could not rewrite automatically, with **Open** and **Mark as done**.
- Audit and Health: Displays the proxy audit chain and database connection health.

Opening Advanced views never accesses the keyring; keyring reads happen only when clicking Connect, Check, Deploy, or Rotate.

**Servers.** Under Advanced, choose how the servers of a site stand to each other, add each one with its name, address and password, and press **Save**. The password goes to your servers and is not kept on this computer. Set up the replication at your database, and put `read_only = ON` into the configuration file of each replica: a replica that takes writes is refused.

- One database: one server reads and writes (default).
- Primary and replicas: the primary takes the writes, the replicas the reads. A replica that is more than `5` seconds behind is not read, and a visitor who has just written reads only from a server that has the change (each server of Page Proxy knows the writes that went through it). When the primary does not answer, reads go on and writes get HTTP `503` with `Retry-After`.
- Multi-primary: MariaDB Galera or MySQL Group Replication with three servers or more. Any member that is in the majority takes writes. This raises availability, not write throughput.
- Sharded: each value of the shard key lives on one server. The key is a claim of the visitor's sign-in, or, for a site without one, an argument of an approved statement. A shard can have replicas. A server with the role Router takes the statements without a key.

**Make primary** turns a replica into the primary. Page Proxy closes the old primary for writes, waits until the replica has everything, opens the replica and tells every server of the network. When a step fails, nothing is switched. Type the name and the password of an administrator of the database for it; they are used once and kept nowhere. The user of the site itself must not have the rights `SUPER` or `READ_ONLY ADMIN`, because a server that is closed does not stop a user who has them. With a managed database, switch at the provider first, and then here without an administrator.

**The primary is gone** is for a server that does not come back. The replica first applies what it has received. Writes that only the old primary had are lost. Keep the old primary switched off until it is set up again as a replica.

**Managed databases.** Page Proxy speaks to MySQL, MariaDB and libSQL. TLS is required by default, and the name of the server is checked against the authorities of the system or against your own one.

**SQL defaults.** Defaults cap each site at `8` concurrent database queries, queuing up to `256` reads and `64` writes for `5` seconds before returning HTTP `503` with `Retry-After`, and keeping the answers of approved reads for `2` seconds. **SQL defaults** under Advanced changes each of them.

## Runners

Runners are servers or workstations executing CI jobs via `azci`. **Add a runner** registers a host. A runner needs no setting; what it may do is under **Advanced** on its card, signed with the key of the network by **Save** and held by the runner itself.

- Runs it takes: **Builds**, **Tests**, **Heavy runs of other machines** and, where the processor has it, **Confidential compute**.
- Secrets its runs get and who may send runs: all by default, or only the ones you tick.
- Agents: **Agent: only sends runs** makes a machine of the network an agent.
- Incoming network join requests display **A runner wants to join** with the candidate's code and fingerprint for verification; clicking **Accept** admits the machine into the runner network immediately (or **Refuse** rejects it), and **Runners** tracks live node presence.

## Secrets and stores

**Secrets** manages secret names and visibility scopes. **New secret** defines a key name (such as `PAGES_DEPLOY_KEY`) at scope `Organization`, `Repository`, `Environment`, or `Runner`, with Show, Edit, **New value**, and permanent Delete actions. Secret values are encrypted with a keyring key and never written to the workspace config file.

Stores hold secret values (**Connect a store**):

- Local file store on this machine.
- Turso database (`libsql://` endpoint requiring a database read-write token; account tokens are rejected).
- Vault KV v2 mounted at `secret/`.

Use **Test the token** to validate, **Use this store** to activate, and **Forget** to unlink a store.

## People and groups

Members hold one of four roles (`Owner`, `Administrator`, `Member`, or `Guest`); role changes prompt for confirmation.

Groups use four types: `Team`, `Department`, `Project`, and built-in `Everyone`. Departments and teams can contain sub-teams and projects; projects contain no child groups and can include guests.

- **New group**, **Add person**, **Add group inside**, Rename, Move, Archive, Restore, and Delete (empty groups only).
- **Until** caps membership duration at `7`, `30`, `90`, or `365` days.
- **Edit rules** restricts group policies (child groups may only tighten parent policies).
- **A guest counts for the groups above its project**: Owner-level policy toggle.
- **Write the groups file** exports a signed group manifest to the drive folder; **Read the groups file** imports a newer signed manifest.

## Updates and versions

**Updates › Apps** manages local Azlin apps with Update, **Revert to** previous version, Uninstall, and **Check for updates**; **Channel** configures stable/beta tracks, update URL, rollout group, background checks, and installation directory.

**Servers › Versions** reports installed versions of Stalwart Mail, `azdrive`, the OS, and TLS certificates from HTTPS checks (displaying cached readings when offline), along with manual server OS update commands.

Clicking **Upgrade…** on **Upgrade the mail server** runs an atomic Stalwart upgrade:

1. Read-only preflight check validating disk space, backup path, and firewall state.
2. Confirm **I read the notes** and click **Upgrade now**.
3. Close port `25`, stop Stalwart, back up mail and configuration (backups are retained permanently), swap the binary, and restart the service.

Failed upgrades roll back automatically; interrupted upgrades offer **Continue the upgrade** or rollback.

## Reference

CLI flags accepted by AzWorkspace:

- `--screen auto|workspace|wizard|apps|settings`: Open directly on a specific view.
- `--theme`, `--language`, `--size`: Override theme, locale, or initial viewport size.
- `--data-dir DIR`: Override workspace state directory.
- `--sample`: Launch a sample workspace populated with simulated servers.
- `--apply KEY`: Install or update a single app by key.

**Azlin Workspace Setup** walks through Welcome, Package manager (if detected), Destination, Apps, Updates (channel, auto-updates, HTTP/HTTPS update URL), Ready to install, Installing, and Done.

Per-workspace resource caps:

- Servers: `100`. Domains: `100`. Pages: `1000`. Versions: `50`. Previews: `8`.
- Runners: `500`. Secrets: `200` (`50` per runner). Agents: `100`.
- People: `5000`. Groups: `2000` (depth `8`, `32` per person, `16` admins per group).
- Networks: `32` (`15` servers each). Pages VMs: `8`.

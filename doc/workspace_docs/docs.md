# Workspace documentation

## Quick start

AzWorkspace is the desktop app for managing your workspace infrastructure: servers, domains, mail, websites, runners, team access, and updates. It connects to servers over SSH and updates DNS providers using a supplied API token, storing private keys in the local device keyring.

![Initial workspace setup flow: sign in, add a server with fingerprint verification, add a domain and DNS records, configure mail, and create the first mailbox](/docs-flow/workspace/setup.svg)

1. Launch AzWorkspace. The first screen offers **Create new account** and **Log in**.
2. The Overview asks **What do you want to do first?** Tick **Mail, calendar and files for my company** and press **Next**.
3. On the card **Mail**, press **Set up email**. The setup has seven chapters: Start, Storage, Address, Server, Set up, Connect, and First mailbox.
4. The setup opens at the domain name. **Back** leads to the mail backup in Azlin Storage. The next pages are the server connection, SSH key and host-key fingerprint check, mail server installation, DNS records, and the first mailbox.
5. Click **Open overview** to finish, or **Pause setup** to pause and resume from your current step later.

Accounts use a signing key pair whose private half remains in the device keyring. AzWorkspace signs you out when you close it, or when it is in the background for more than 5 seconds; the key stays in the keyring. **Sign out** ends the sign-in at once.

## The sections

The sidebar lists the sections that fit what you chose at the start, plus every section that has something in it. **Show all** at its foot lists all ten:

- Overview: Overview, Graphs, Alerts.
- Domains: Domains, DNS records.
- Mail: Mailboxes, Health, Backup, Sending, Deliverability.
- Websites: Requests, Visitors, Load, Statistics, Versions, Health, Changes, Deploy keys.
- People: People, Groups, Permissions.
- Databases: Databases, with a collapsed part **Advanced**.
- Servers: Servers, and Networks from the second network on.
- CI: the runners, CI jobs, Runs, Secrets, Agents, Stores, Durations.
- Updates: Apps, Servers.
- Settings: General, Account, Notifications, Updates, Storage, Advanced.

**Overview** displays health status (**No problems found** or the count of open points with actionable links). Click **Check now** to run an immediate check.

Sheets that wrap CLI operations include a line **In a terminal:** showing the equivalent `azproxy` or `azci` command with a Copy button.

## Servers

**Add server** has five steps. **Cancel** and **Back** are at the bottom, and the flow keeps its place when you leave it.

1. **Provider**: press **Connect server** for a server you have, or compare the providers below it. Each one shows its price per month, its size, its countries and lights that say whether it lets connections in and out. For the purpose **Mail server** a line says whether it sends mail from the first day. The button with the name of the provider opens the page where you create a server there. You order and pay on that page with your own account.
2. **Server**: the numbered steps for that page and the public key with **Copy key**. AzWorkspace creates the key by itself and keeps its private half in the keychain. For a server you have, this step is left out, and **Use my own key** takes a key of yours.
3. **Address**: paste the address. User name (`root`) and port (`22`) are under **Advanced**. When the provider sends a root password, choose **Password** under **First sign-in**: AzWorkspace asks for it once and adds the key.
4. **Check**: compare the fingerprint with the one at your provider and press **Yes, this is my server** (or **No, stop**). AzWorkspace looks at the server and shows one line for each check.
5. **Tasks**: switch on **Websites**, **CI jobs** or **E-mail** and press **Install**. With only **E-mail** the button is **Done**, and the mail server is set up afterwards: open the server and press **Set up mail server**.

Only administrators of the workspace can add servers.

A server opens on a page with four views: **Overview**, **Programs**, **Keys** and **Activity**. **Programs** installs or updates `azproxy` (websites) and `azci` (CI jobs) with **Install**, **Update**, or **Install both**; AzWorkspace connects over SSH, uploads the binary, configures its systemd service, and verifies health after host-key confirmation. Equivalent CLI: `azproxy install --ssh USER@HOST --key KEYFILE --name NAME --host-key SHA256:...`.

Networks group servers that serve identical websites. Click **New network**, **Add server**, or **Remove server** (equivalent CLI: `azproxy network create NAME`). AzWorkspace signs the network member list and distributes it to every server in the network.

**Delete server** ends a server that an earlier version of AzWorkspace ordered: type its name, and AzWorkspace deletes it at the provider with the saved token. Without a token, open the provider, delete the server there and press **Mark as deleted**.

## SSH keys

AzWorkspace generates Ed25519 keys in the device keyring or imports user-supplied private keys while recording only name, type, and public fingerprint in workspace metadata. Key files referenced by path are read in place without copying; passphrase-protected keys are rejected.

- **Create key**: Generate a new Ed25519 key in the keyring.
- **Use my own key**: Paste a private key starting with `-----BEGIN OPENSSH PRIVATE KEY-----`, then click **Use this key**.
- **Copy key**: Copy the public key to register at your host or provider.

**SSH keys** under Settings, Advanced lists all configured keys, and the view **Keys** of a server lists the ones that open it. Adding a server generates a key automatically when requested.

## Domains and DNS

Under **Domains**, **Add domain** registers a domain (such as `example.org`). **DNS records** inspects its current nameservers and lists required records (`Name`, `Type`, `Value`, `Status`: `Found`, `Waiting`, `Missing`, `Optional`, **Wrong value**, or **No answer**).

![DNS provisioning options: Domain Connect, provider API key, guided checklist, or zone file import, all ending with live DNS verification](/docs-flow/workspace/dns.svg)

Four flows apply the records:

- Domain Connect: Click the button that continues to your provider, sign in, approve the prompt without sharing credentials with AzWorkspace, then click **Check DNS records**.
- Provider API key: Paste a Cloudflare key with `Zone: Read` and `DNS: Edit`, click **Check access**, then **Add DNS records** (tokens are not persisted; existing custom records remain untouched unless you click **Replace DNS records**). Porkbun, Gandi, Hetzner, GoDaddy, Epik, Hostinger, OVH, and IONOS keys follow the same flow.
- Checklist: Guided provider-specific instructions (**Add DNS records at your provider**).
- **I manage my DNS myself**: Export the required records as a table or zone file (**Copy all**, **Copy zone file**, **Save as file**). AzWorkspace polls the authoritative nameservers, a public resolver, or a custom resolver every `30` seconds.

Every flow finishes by querying live DNS and updating record states automatically.

To delegate DNS management to Cloudflare, open **DNS records** and click **Move DNS** under **Move DNS to Cloudflare**:

1. Supply a Cloudflare API token with Zone Edit, DNS Edit, and Account Settings Read.
2. Click **Add to Cloudflare** to import existing records from current nameservers or paste a zone file, then add the listed DNS records (imported DNS-only).
3. Update nameservers at your registrar and click **I changed the name servers** (disabled while DNSSEC remains active).
4. AzWorkspace polls every `30` seconds until Cloudflare activates the zone, then verifies all required records.

AzWorkspace never modifies registrar nameservers automatically and never deletes zones.

**Buy domain** purchases domains through Cloudflare Registrar or Epik: inspect pricing, click **Review purchase**, and confirm it (single-submit guard; default spend caps `50 USD` per domain and `100 USD` per day; premium domains excluded by default).

## Mail

AzWorkspace installs Stalwart Mail Server over SSH. While mail is being set up, the page **Mail** lists four steps:

1. **Install mail server**: Connect over SSH, probe the host, download and verify Stalwart, register the systemd service, configure the domain and mail ports, open firewall ports, and verify startup.
2. **Add DNS records**: Configure required MX, SPF, DKIM, and DMARC records as described under Domains and DNS.
3. **Get certificate**: Trigger server-side TLS provisioning once DNS propagates (`1`–`2` minutes; click **Check again** to re-check).
4. **Create first mailbox**: Create the initial mailbox.

Under **Mailboxes**, enter a name and an **Email address**, click **Add address**, then **Create mailbox**. Passwords display once with **Copy password**; **New password** rotates credentials.

- Health: Diagnostic checks with one-click fixes (**Restart mail server**, **Open ports**, **Add DNS records**, **Get certificate**, **Install again**).
- Backup: Click **Set up backup** to mirror mail to Azlin storage, optionally deleting server copies after a configured retention window once archived.
- Sending: Tests outbound port `25` every `4` hours. If blocked by the host provider, generate a support ticket (**Copy ticket** / **Send ticket** / **Mark as sent**) or route through an SMTP relay (Amazon SES, Mailgun, Postmark, SendGrid, Brevo, Mailjet, SMTP2GO, Resend, or **My own relay**), with **Test relay** and **Send directly again**.
- Deliverability: Inspects reverse DNS, blocklists, DMARC aggregates, and major provider deliverability portals.

## Websites

**Websites** manages your sites and what your servers hold of them. There are three ways to begin:

- **Open website file…** takes a `.sdt` file from where it lies, shows its version, publisher and size, asks for the hostname, and **Deploy website** sends it to every server of the network.
- **Add website** takes a file name, a name, and a hostname; the first version is deployed afterwards.
- **New WordPress website** sets up WordPress with its database on your servers.

Required DNS records display directly on each site, alongside **Connect domain**, **Pause**, **Resume**, **Rename**, and **Remove** controls.

Deploying uploads a release to every server for the site:

1. Open the website and click **Deploy**. Choose **Folder** (packaged and signed locally) or **Website file (.sdt)**.
2. Check **Upload without going live** to stage without shifting live traffic.
3. Click **Deploy** to push over SSH and verify signatures on every server.

**Roll out** shifts a visitor percentage to the staged version (`100%` makes it live). **Roll back** reverts traffic to the prior release. **Preview** generates a browser preview URL that lasts a limited time (**End previews** revokes active links), and **Check now** queries live versions across all servers. These sheets show the matching `azproxy` command (e.g., `azproxy deploy FOLDER --network N --site HOST`).

## Databases

A site has one database. **Databases** lists each database with the sites that use it. Azlin hosts no databases; Page Proxy connects to your own or to managed ones. It speaks to MySQL, MariaDB and libSQL. TLS is required by default, and the name of the server is checked against the authorities of the system or against your own one.

- **Add database** takes a name, the address without the password, and optionally the password and the site. The password goes to your servers and is not kept on this computer.
- **Connect website** lets a site use the database under an alias such as `main`, with the access **Read-only** or **Read-write**.
- Each site of a database has **Check connection**, **Statements**, **Audit** and **Disconnect**. **Change password** gives the servers a new password.
- **Statements** lists the approved SQL queries of a site with how often they ran. **Disable** halts a statement immediately, and **Approve** lets it run again.
- **Audit** shows the log of the statements that ran or were stopped, with **Verify log**, **Export JSON** and **Export CSV**.

**SQL defaults.** Defaults cap each site at `8` concurrent database queries, queuing up to `256` reads and `64` writes for `5` seconds before returning HTTP `503` with `Retry-After`, and keeping the answers of approved reads for `2` seconds. **SQL defaults** under **Advanced** changes each of them, and **Secret columns** there names the columns that never reach a visitor.

## CI

Runners are servers or workstations executing CI jobs via `azci`. **Add runner** registers a host. A runner needs no setting; what it may do is under **Advanced** on its card, signed with the key of the network by **Save** and held by the runner itself.

- Accepted runs: **Builds**, **Tests**, **Heavy runs from other runners**, **Native runs from other runners** and, where the processor has it, **Confidential computing**.
- Secrets for its runs and who may send runs: all by default, or only the ones you tick.
- Agents: **Agent: only sends runs** makes a machine of the network an agent.
- Incoming network join requests display **Runner wants to join** with the candidate's code and fingerprint for verification; clicking **Accept** admits the machine into the runner network immediately (or **Refuse** rejects it), and the list of the runners tracks live node presence.

## Secrets and stores

**Secrets** manages secret names and visibility scopes. **New secret** defines a key name (such as `PAGES_DEPLOY_KEY`) at scope `Organization`, `Repository`, `Environment`, or `Runner`, with Show, Edit, **New value**, and permanent Delete actions. Secret values are encrypted with a keyring key and never written to the workspace config file.

Stores hold secret values (**Connect store**):

- Local file store on this machine.
- Turso database (`libsql://` endpoint requiring a database read-write token; account tokens are rejected).
- Vault KV v2 mounted at `secret/`.

Use **Test token** to validate, **Use this store** to activate, and **Remove store** to unlink a store.

## People and groups

Members hold one of four roles (`Owner`, `Administrator`, `Member`, or `Guest`); role changes prompt for confirmation.

Groups use four types: `Team`, `Department`, `Project`, and built-in `Everyone`. Departments and teams can contain sub-teams and projects; projects contain no child groups and can include guests.

- **New group**, **Add person**, **Add subgroup**, Rename, Move, Archive, Restore, and Delete (empty groups only).
- **Until** caps membership duration at `7`, `30`, `90`, or `365` days.
- **Edit rules** restricts group policies (child groups may only tighten parent policies).
- **Guests also belong to parent groups**: Owner-level policy toggle.
- **Save groups file** exports a signed group manifest to the drive folder; **Open groups file** imports a newer signed manifest.

## Updates and versions

The page **Apps** of **Updates** manages local Azlin apps with **Update**, a revert to the previous version, **Uninstall**, and **Check for updates**; **Updates** under **Settings** configures stable/beta tracks, automatic updates and the update URL, and shows the installation directory.

**Programs** on the page of a server reports installed versions of Stalwart Mail, `azdrive`, the OS, and TLS certificates from HTTPS checks (displaying cached readings when offline), along with manual server OS update commands.

Clicking **Upgrade…** on **Upgrade mail server** runs an atomic Stalwart upgrade:

1. Read-only preflight check validating disk space, backup path, and firewall state.
2. Confirm **I read the notes** and click **Upgrade now**.
3. Close port `25`, stop Stalwart, back up mail and configuration (backups are retained permanently), swap the binary, and restart the service.

Failed upgrades roll back automatically; interrupted upgrades offer **Continue upgrade** or **Roll back upgrade…**.

## Reference

CLI flags accepted by AzWorkspace:

- `--screen auto|workspace|wizard|apps|settings`: Open directly on a specific view.
- `--theme`, `--language`, `--size`: Override theme, locale, or initial viewport size.
- `--data-dir DIR`: Override workspace state directory.
- `--sample`: Launch a sample workspace populated with simulated servers.
- `--apply KEY`: Install or update a single app by key.

**Install apps** walks through Welcome, Package manager (if detected), Destination, Apps, Updates (channel, auto-updates, HTTP/HTTPS update URL), Ready to install, Installing, and Done.

Per-workspace resource caps:

- Servers: `100`. Domains: `100`. Websites: `1000`. Versions: `50`. Previews: `8`.
- Runners: `500`. Secrets: `200` (`50` per runner). Agents: `100`.
- People: `5000`. Groups: `2000` (depth `8`, `32` per person, `16` admins per group).
- Networks: `32` (`15` servers each). Servers per website: `8`.

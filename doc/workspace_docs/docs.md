# Workspace documentation

## Quick start

AzWorkspace is the desktop app that runs your own workspace: servers, domains, mail, pages, runners, people and updates. It talks to your servers over ssh and to your DNS provider with a key you give it. Keys stay in the keyring of the device.

![Sign in, add a server, add a domain and its DNS lines, then set up mail and the first address](/docs-flow/workspace/setup.svg)

1. Open AzWorkspace. "Sign in to your workspace" comes first. Choose "Create new account", "Log in" or "Log in with a passkey".
2. The first setup, "Your own mail, your own address", takes about 20 minutes. Its chapters are Start, Storage, Your address, Your server, Set up, Connect and First mail.
3. Choose a goal: "Mail on my own address", or "Only look around".
4. Follow the pages: storage, the web address, the server, its key and fingerprint, the host check, the install, the DNS lines, and the first address.
5. "Open the overview" ends the setup. "Stop for now" keeps your place, and the setup goes on where you left it.

Your account is a signing key pair. The private half stays in the keyring of the device. A later start signs you in without asking. "Sign out" forgets the device.

## The sections

The sidebar has these sections, in this order:

- Overview: Overview, Graphs, Alerts.
- Servers: Servers, Versions, Keys, Activity, Get a server, Graphs.
- Domains: Domains, Names, Graphs.
- Mail: Mailboxes, Set up, Health, Sync, Sending, Reputation, Graphs.
- People: People, Groups, Permissions.
- Runners: Runners, Secrets, Agents, Compute, Stores.
- Pages: Pages, Pages VMs, Share links, and Advanced, collapsed, with the databases.
- Updates: Apps, Channel.
- Settings: Storage, Services, Language.

The Overview says "Everything is fine", or how many things need a look, with a list of action items. A check runs when you press "Check now".

Many sheets show "The same in a terminal": the `azproxy` or `azci` command that does the same step, with a Copy button.

## Servers

Add a server under Servers:

1. Fill in Name, "Its address", "User name" (root by default) and Port (22 by default). Press "Connect".
2. Choose a key: "Make a key for me" or "Use my own key".
3. "Is this your server?" shows the fingerprint of its host key. Compare it with the one your provider shows, then press "Yes, it is mine". "No, stop" ends the connection.
4. Choose what it is for: Mail, Web pages, or Runner.

The Programs sheet installs or updates `azproxy` for web pages and `azci` for a runner. Press Install, Update or "Install both". AzWorkspace signs in over ssh with the key of the server, copies the program, sets up its service and checks that it answers. The host key must be confirmed first. The terminal form is `azproxy install --ssh USER@HOST --key KEYFILE --name NAME --host-key SHA256:...`.

A network groups the Pages VMs that serve the same pages. "New network" makes one, "Add a server" puts a server in, and "Take it out" removes it. The terminal form is `azproxy network create NAME`.

A network is kept on every server of it: AzWorkspace signs the list of servers and gives it to each one.

"Get a server" orders a new one:

- Pick the role, then a provider. Each provider shows whether mail can come in and go out.
- "Order in Azlin" uses the API of the provider: DigitalOcean, Hetzner, Linode or Vultr. Paste a token and press "Check and keep". "See offers" lists the offers, with "Hide what is out of stock", "Europe only" and "Cheapest first". "Choose", then "Confirm the order". "Your orders" shows each order until it is ready.
- "Order on its page" guides you through five steps on the page of the provider: choose the place, "Copy the key", "Open the order page", paste the address and "Add the server", and "Watch the stock".
- "To compare only" lists the offer.

Only an administrator of the workspace may order. An order is sent once. The default caps are 25 for one server and 50 in all. Then "Set up the server" continues as above.

## SSH keys

AzWorkspace makes an Ed25519 key for a new server, or takes one you paste. The private key is kept in the keyring of the device only. The workspace keeps its name, its kind and its fingerprint. A key you point at as a file is used in place and never copied. A key with a passphrase is refused.

- "Make a key for me": A new key, kept in the keyring.
- "Use my own key": Paste a key that starts with `-----BEGIN OPENSSH PRIVATE KEY-----`, then "Use this key".
- "Copy key": Copy the public half, to add it at the provider.

Servers, Keys lists every key. A key is made when you add a server.

## Domains and DNS

Under Domains, "Add a domain" takes a web address, such as example.org. The Names page reads who keeps the names of the domain and lists every line the workspace needs: Name, Type, "Should be" and State. A line is Found, Waiting, Missing, Optional, "Needs a change", or "Could not ask".

![The DNS lines get in by Domain Connect, a key of the provider, a checklist or a zone file, and the app checks each one](/docs-flow/workspace/dns.svg)

The lines get in one of four ways:

- Domain Connect: "Continue to" the provider, log in there and press Approve. The app never sees your password. Then press "I added them".
- A key of the provider: Paste a Cloudflare key with "Zone: Read" and "DNS: Edit", press "Check the key", then "Add the lines". The key is not saved. Lines you made yourself stay as they are unless you press "Replace them". Keys of Porkbun, Gandi, Hetzner, GoDaddy, Epik, Hostinger, OVH and IONOS work the same way.
- Checklist: "Add these lines at your provider", with where to click for each provider.
- "I manage my DNS myself": The lines as a table or a zone file, with "Copy all", "Copy the zone file" and "Save as a file". The app asks the name servers of the zone, a public resolver, or one you name, and checks again every 30 seconds.

Every way ends the same: the app reads DNS and marks each line.

To let Cloudflare keep the names, open the Names page and press "Move the DNS" on the card "Let Cloudflare look after the DNS":

1. Paste a Cloudflare key with Zone Edit, DNS Edit and Account Settings Read.
2. "Make the zone and read the lines". The app reads the usual names from the old name servers. You can paste a zone file too. "Add N lines" imports them as DNS only.
3. Change the name servers at the seller of your domain, then press "I changed the name servers". The button stays off while DNSSEC is on.
4. The app looks every 30 seconds until Cloudflare says the zone is active, then checks every line.

The app never changes the name servers at your seller and never deletes the zone.

"Get a domain" buys one from Cloudflare Registrar or Epik. Check the price, "Review the purchase", then "Buy". A purchase is sent once. The default caps are 50 USD for one purchase and 100 USD a day. Premium names are off by default.

## Mail

The mail server is Stalwart, installed on your server over ssh. The Set up tab lists the steps:

1. "Put the mail program on the server": sign in, look at the server, fetch the mail server and check it, set it up as a service, set up the domain and the mail ports, open the ports, and check that it works.
2. "Add the lines to your web address": the DNS lines, as in Domains and DNS.
3. "Get a certificate": The button appears once the DNS lines are there. The server asks for the certificate itself, in 1 to 2 minutes. "Look again" checks it.
4. "Make the first address".

Under Mailboxes, add a person with Name and "Address before the @", then "Make the mailbox". The password is shown once: "Copy the password". "New password" makes another one.

- Health: What is wrong, with a fix for each: "Restart it", "Open the doors", "Add the lines", "Get a certificate", "Set it up again".
- Sync: "Set up the copy" copies mail to your storage. A setting deletes the copy on the server after it is safe in your storage, after a wait you choose.
- Sending: "Can this server send mail?" checks port 25 every 4 hours. When the provider blocks it, the tab writes the ticket for you: "Copy the ticket" or "Send this ticket for me", then "I filed it". "Send through a relay" sends through Amazon SES, Mailgun, Postmark, SendGrid, Brevo, Mailjet, SMTP2GO, Resend or "My own relay". "Test the relay" checks it, and "Send directly again" turns it off.
- Reputation: Reverse DNS, block lists, DMARC reports, and links to the pages of the big mail providers.

## Pages

The Pages section lists your pages, the Pages VMs that serve them, and the share links. "Add a page" takes a `.sdt` file from `~/.azlin/pages`, a name, and the address. A page is served in one of two modes:

- Link: From a share link you paste under Share links. The key of the link is kept in the keyring.
- Proxy: By your Pages VMs, which run Page Proxy.

The page shows the DNS lines to copy for its address. Pause, "Serve again", Rename and Remove act on one page.

Deploy puts a version on the Pages VMs of the page:

1. Choose "A folder" or "A .sdt file". A folder is packaged and signed on this computer.
2. Choose the network and the address of the site.
3. "Keep it back until I roll it out" puts the version on the servers without showing it. Without it, the version goes live.
4. Press Deploy. AzWorkspace sends the file to every Pages VM of the network over ssh, and each one checks the signature.

"Roll out" gives a share of the visitors the new version, and 100 percent makes it live. "Roll back" returns them to the older version. "Preview" makes a link that shows a version to one browser, shown once; "End the previews" takes the links back. "Check now" asks every Pages VM which version it serves. Each step also shows its `azproxy` command, such as `azproxy deploy FOLDER --network N --site HOST`.

## Databases

The databases of your pages are under Pages, Advanced. The section is collapsed. A site that never opens it runs on one database with the defaults, and the defaults work untouched. Azlin hosts no database: Page Proxy connects to yours or to a managed one.

- Connections: The connections of each network, with their kind (MySQL, MariaDB or libSQL), host, the pinned TLS certificate, the secret that holds the credential (never its value), the last check, and whether the credential is read-only. "Add a connection" puts the credential in the keyring or the secret store at once. Check, Rotate and "Mark as private" act on one connection.
- Network mapping: Which network of pages relays to which connection. A site names only the alias of a connection. A change takes effect at the next deploy.
- Statements: For each version of a page, the new and changed statements, where each came from (file and line), its text, the lint, read or write, the binds and the tables. Approve signs the page record that pins the version. Disable stops a statement at once. "Set binding" and "Edit limits" change one statement.
- Sign-in: The sign-in mode of the site. For the site's own users: the table, the columns, the hash kind and the claims. Save, and "Test sign-in".
- Columns: The secret columns, and the tables owned by a user with their owner column.
- Migration: What the packager could not rewrite in an old app, with Open and "Mark as done".
- Audit and Health: The log of the relay and the state of each connection.

Opening these screens reads no keyring. Connect, Check, Deploy and Rotate are clicks you make.

**Topology.** One choice for each site:

- Single: One database. This is the default.
- Primary and replicas: Writes go to the primary, reads to a replica that has caught up with the last write of the visitor. A replica that lags more than 5 seconds is left out. Promote makes a replica the primary.
- Multi-primary: MariaDB Galera, MySQL Group Replication or Percona XtraDB Cluster, with 3 nodes or more. Any node takes a write. This raises availability, not write throughput.
- Sharded: Citus or Vitess, also TiDB, YugabyteDB and CockroachDB. Each query goes to its shard by a key column that the site config names. This raises write throughput.

**Managed databases.** A connection can be AWS RDS or Aurora, PlanetScale, Azure Database for MySQL, Google Cloud SQL, Neon, Supabase, or Citus on Azure. TLS is required by default, with the certificate pinned or the system roots, and the server name checked.

**SQL defaults.** At most 8 queries of a site run at once. Up to 256 reads and 64 writes wait, for up to 5 seconds, then get the answer 503 with Retry-After. The browser keeps the answers of reads for 10 seconds. Each number can be changed here within its hard cap.

## Runners

A runner is a server or computer that runs CI jobs with `azci`. "Add a runner" adds one, with the tags Builds, Tests and "Compute on". "Computers of your team may hand heavy runs to this runner" lets the team use it. The settings of the runners are signed and published to the drive folder of the workspace.

- Agents: "Add an agent". A new agent waits until you press "Confirm".
- Compute: "Confidential compute", with "Turn on" and "Only while the runner is idle".
- A machine that asks to join the network of your runners shows "A runner wants to join". Compare the code and the fingerprint with the screen of that machine, then press Accept or Refuse. Accept adds the machine to the network at once, and it takes jobs from then on. The Runners list shows each machine and whether it is there.

## Secrets and stores

The Secrets tab holds the names of secrets and who sees them. "New secret" takes a Name, such as `PAGES_DEPLOY_KEY`, and a scope: Organization, Repository, Environment or Runner. Show, Edit, "New value" and Delete act on one secret. A deleted secret does not go to a trash. Values are sealed with a key of the keyring and never stored in the workspace file.

Stores keep the values. "Connect a store" takes one of three kinds:

- File on this computer.
- Turso database: The address starts with `libsql://`. It needs a read-write token of the database; an account token is refused.
- Vault: KV version 2, at `secret/`.

"Test the token" checks a store, "Use this store" makes it the one in use, and Forget removes it.

## People and groups

Each person has a role: Owner, Administrator, Member or Guest. A change of role asks first.

Groups are of four kinds: Team, Department, Project and Everyone. Everyone is built in. A department or a team holds teams and projects. A project holds no group and may take guests.

- "New group", "Add person", "Add group inside", Rename, Move, Archive, Restore and Delete. Delete works on an empty group only.
- A membership can end after 7, 30, 90 or 365 days ("Until").
- "Edit rules" sets the rules of a group. A group can only be stricter than the group above it.
- "A guest counts for the groups above its project": a setting for owners.
- "Write the groups file" writes all groups to one signed file in the drive folder. "Read the groups file" replaces all groups with a newer file.

## Updates and versions

Updates, Apps lists the apps with Update, "Revert to" the version before, Uninstall, and "Check for updates". Channel sets stable or beta, the update source, the rollout group, background updates and the install folder.

Servers, Versions shows the mail program, the sync program `azdrive`, the operating system and the certificate of each server. It reads the newest versions over https, and shows the last answer while offline. System updates of the server are done by hand: the tab shows the command to run.

"Upgrade…" on the card "Upgrade the mail server" upgrades Stalwart:

1. A check that changes nothing: room for the copies, the backup path, and the firewall.
2. Tick "I read the notes", then "Upgrade now".
3. Port 25 is closed, the server stops, mail and settings are backed up, the program is replaced, and the server starts again. The backup is never deleted.

A failed upgrade goes back to the old version by itself. An interrupted upgrade can go on with "Continue the upgrade" or go back.

## Reference

The options of the program:

- `--screen auto|workspace|wizard|apps|settings`: The screen to open.
- `--theme`, `--language`, `--size`: The look of the app.
- `--data-dir DIR`: Where the workspace keeps its files.
- `--sample`: Open a sample workspace with made-up machines.
- `--apply KEY`: Install or update one app.

The installer, "Azlin Workspace Setup", has the steps Welcome, Package manager (when one is found), Destination, Apps, Updates, Ready to install, Installing and Done. Updates sets the channel, automatic updates and the update source, an http or https address.

Limits of one workspace:

- Servers: 100. Domains: 100. Pages: 1000. Versions: 50. Previews: 8.
- Runners: 500. Secrets: 200, 50 for one runner. Agents: 100.
- People: 5000. Groups: 2000, 8 deep, 32 for one person, 16 admins for one group.
- Networks: 32, with 15 servers each. Pages VMs: 8.

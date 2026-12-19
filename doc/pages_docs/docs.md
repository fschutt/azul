# ShareDot Pages documentation

## Quick start

ShareDot Pages puts a static site or a WebAssembly app online from a folder. `azproxy` packages the folder into one signed file. Page Proxy, the same program on a Linux server, checks the signature and serves the site over HTTPS. A proxy gets a new version from you over ssh, or follows a public link where you publish it.

![A folder is packaged into a signed file, sent to the proxies or published at a link, and served over HTTPS](/docs-flow/pages/publish.svg)

Start a site, put the proxy on a server, deploy, and get a certificate:

```
azproxy template init static my-site
azproxy install --ssh root@pages.example.org --name pages --public
azproxy deploy ./my-site --proxy pages --acme --accept-terms
azproxy status pages
```

The name of the site needs an address record that points to the server. Set it at your domain provider before the certificate is asked for.

## Package a page

A page is a folder with a file `sdt.toml` that names the site: its hosts, its kind, its routes, its headers and its cache rules. `azproxy template init NAME [DIR]` writes a folder to start from, with a comment for each setting. `azproxy template list` prints the templates: `static`, `spa`, `astro`, `svelte`, `next`, `remix`, `gatsby`, `angular` and `az-app`. A file that is in the folder already stays as it is.

In AzDrive, right-click and choose New folder from template. The same templates are offered there.

`azproxy package` turns the folder into one file that ends in `.sdt`. The file is a zip. Your owner key signs it, and every proxy checks that signature.

```
azproxy package ./site site.sdt
```

- `--version N`: The version of this build. The default is one more than the highest build of the site that this computer made. Every build of a page needs a higher one.
- `--allow PATH`: A path that looks like a secret and goes into the page on purpose, as `/PATH`. It can be given more than once.
- `--valid-days N`: The file names an end N days from now, from 1 to 366. A proxy takes no file after its end.
- `--limit NAME=VALUE`: Change a cap for this run. `azproxy help limits` lists them.

The command reads every file under the folder, checks it against `sdt.toml`, and puts a gzip copy and a br copy next to each file that gets at least 5 percent smaller. Links are refused, and `.DS_Store` is left out. A file that looks like a secret is refused. These are `.env`, `*.pem`, `id_*` and `.git/`. The file is read back with the reader a proxy uses before it gets its name. The first run makes your key and the id of the site. Both stay the same for every later build.

In AzDrive, right-click a folder and choose Package as page.

## Install the proxy

The program `azproxy` runs on this computer. One command installs it:

```
curl -fsSL proxy.azlin.io/install.sh | bash
```

In PowerShell, the same address gives the script for PowerShell:

```
irm proxy.azlin.io/install.sh | iex
```

To read the script first, download it, look at it, and run it:

```
curl -fsSLo install.sh proxy.azlin.io/install.sh
less install.sh
bash install.sh
```

The script picks the build for the CPU of this computer. It checks the size and the sha384 of the file, and stops with exit code 1 on a mismatch. It never uses sudo.

A page is served in one of two modes. In link mode, the share link is the page. In proxy mode, a computer that runs Page Proxy serves it. `azproxy install` puts the proxy on a Linux server over ssh.

```
azproxy install --ssh root@pages.example.org --name pages
```

The command has four steps:

- Connect: The host key of the server is confirmed first. It is checked on every later run.
- Copy: The program goes to a private folder.
- Install: The user `azproxy`, its folders, the program, the key of the proxy, the public control key of this computer and a systemd service.
- Check: The service is active and answers.

The command can run again and again. What is as wanted is left alone. A program that changed is replaced, and the service restarts. The settings are kept unless `--port`, `--bind` or an HTTPS option is given. The login needs root, or sudo without a password.

- `--ssh USER@HOST[:PORT]`: The server to install on. Give this or `--server`.
- `--server NAME`: A server of the list that AzWorkspace keeps. The login, the ssh port, the host key and the key come from it.
- `--key FILE`: The private key that signs in to the server. The default is the first of `id_ed25519`, `id_ecdsa` and `id_rsa` in your `.ssh` folder.
- `--name NAME`: What to call this proxy on this computer. The default is the host.
- `--binary FILE`: The program for the server. The default is `azproxy-<triple>` beside this program.
- `--host-key SHA256:...`: The fingerprint of the host key, as the provider shows it. Without it, the terminal asks.
- `--port N`: The port of the plain listener. The default is 8080.
- `--instance NAME`: A second proxy on a server that has one. It gets its own service, user, state folder and settings file, named `azproxy-NAME`. Give `--port` too.
- `--runner`: Put the app runner on the server too. It starts the apps of sites of the kind `wasix`.
- `--lan`: The server is a machine on your local network, found by name with `azproxy discover`.
- `--https-bind ADDRESS` and `--public`: Turn HTTPS on, as in Serve over HTTPS.

To find a machine on the local network, run `azproxy announce` on it and `azproxy discover` here. `discover` asks on UDP port 47317 and prints the name, address, ssh port and version of each machine that answers. `announce` answers for an hour unless `--seconds` says otherwise. Nothing is stored.

The program for the server is a static Linux binary. It is built without the default features, for a musl target. `azproxy list` prints one line for each proxy installed from this computer.

One proxy serves many sites, each by its host. A site has its own folder, `/var/lib/azproxy/sites/HOST/`. It holds the link, the versions and the certificate. The key of the proxy stays in `/var/lib/azproxy/` and is shared by all sites. A request is answered by the site its host names. A host that is no site gets the answer 421. A link that is down, or a file that is refused for one site, changes nothing for the others.

The commands that work on one site take `--site HOST`. A proxy with one site needs no `--site`. A new host makes a new site.

## Follow a link

A proxy follows one public link. `azproxy follow` ties the proxy to it. The link is the whole link, with the part after the `#`. That part is the public key of the publisher.

```
azproxy follow 'https://drive.azlin.io/l/abcdefghijkl#pk=9f2c...' --proxy pages
```

The link is quoted, because the `#` starts a comment in a shell.

- `--proxy NAME`: The proxy that follows the link. It is made by `install`.
- `--site HOST`: The site that follows the link, by its host.
- `--root DIR`: Tie a proxy that runs on this computer, in this state folder, instead.

The proxy keeps the key and takes only files that this key signed. It asks the link every 60 seconds with the tag of the file it saw last. The answer 304 means nothing changed. It costs one small request.

A new file is read in pieces and checked with every rule. It must be signed by the key of the link, be for the same site and not be older than the live version. Then it is switched in. The old version answers until then.

A link that is gone, or does not answer, leaves the live version in place. The proxy asks again, with longer waits while it fails. Only https links are followed. A redirect is never followed.

`azproxy deploy LINK --proxy pages` does the same and also gives the version its share, as in the next section.

`azproxy connect` ties a proxy to a place on a drive, for tests and drive links. The place file is text:

```
azproxy-place 1
link /home/me/.config/azdrive/drive.json
object pages/site.sdt
follow latest
```

- `link`: The drive link file of AzDrive. A line `folder /path` stands in for a drive that is a folder on the server.
- `object`: The file the proxy watches.
- `follow latest`: The proxy takes the newest file at `object` that it can verify. This is the one rule of this version.
- `publisher HEX`: Optional. The proxy refuses a file signed by any other key.

## Deploy and roll out

`azproxy deploy` puts one version of a site on the servers and says who sees it. A folder is packaged first. A `.sdt` file is read back here before anything is sent. The file goes over ssh to every server of a network, to one server with `--proxy`, or to the proxy of this computer with `--root`. Each server checks the signature and that the version is not older than the live one.

```
azproxy deploy ./site --proxy pages
azproxy deploy site.sdt --network main --site example.org
```

The first time, give the folder and the target. azproxy remembers the site and the network, so `azproxy deploy ./site` is enough the next time.

![Version 15 is put on the servers, shown to one browser, given to a share of visitors, made live or rolled back](/docs-flow/pages/rollout.svg)

The first version of a site is live for everybody at once. After it, the site is in the mode staged: a new version is put on the servers, the live version keeps answering, and a share says who sees the new one.

- `azproxy deploy ./site --percent 5`: 5 of every 100 visitors get the new version. The rest keep the live one.
- `azproxy deploy --percent 100`: The new version is live for everybody. With no folder and no file, the share goes to the version that is on the servers already.
- `azproxy deploy ./site --percent 0`: The version is on the servers and nobody sees it.
- `azproxy rollback`: Everybody gets the version before again. The new version stays on the servers. The servers keep the last 3 versions.
- `azproxy preview --version 15`: Print a link that shows version 15 to one browser, whatever the share. It works for 60 minutes unless `--minutes` says otherwise, up to 7 days. Give `--version` twice for two links. `azproxy preview --revoke` takes back every link of the site.
- `azproxy site mode HOST auto`: A new verified file goes live at once. `azproxy site mode HOST staged` keeps each new file back until a deploy gives it a share.

With `first = "staged"` under `[deploy]` in `sdt.toml`, the first version is kept back too. `[deploy] percent` sets the default share.

The options of `deploy`:

- `--percent N`: The share of the visitors that get the new version, from 0 to 100.
- `--site HOST`: The site, by its host.
- `--network NAME`: Every server of this network.
- `--proxy NAME`: The one server installed from this computer.
- `--root DIR`: The state folder of a proxy that runs on this computer.
- `--version N`: With a folder, the number of this build. With no folder, the version that gets the share.
- `--old N`: With no folder, the version the rest of the visitors keep.
- `--acme`: After the file is on the servers, ask Let's Encrypt for the certificate of the site. Needs `--accept-terms`.

## Serve over HTTPS

HTTPS is on when `--https-bind` or `--public` is given to `install`. `--public` is HTTPS on every address of the server, port 443, and port 80 for a redirect to HTTPS. Plain HTTP is never served on a public address. Until a certificate is in place, the HTTPS port refuses handshakes and the redirect answers 503. The install changes no firewall; when ufw or firewalld blocks port 443 or 80, the last lines name the command that opens them.

The name of the site needs an address record that points to the server.

Let's Encrypt gives a certificate that renews by itself. Every server answers the authority on port 80, asks for its own certificate and renews it:

```
azproxy cert pages.example.org --acme --proxy pages --accept-terms
```

- `--acme`: Ask Let's Encrypt.
- `--network NAME`: Every server of this network.
- `--accept-terms`: You have read the terms of the authority and agree. Without it the command shows their address and stops.
- `--email ADDRESS`: An address for the authority to write to. Optional.
- `--staging`: The staging service of Let's Encrypt, for trying. No browser trusts its certificates.
- `--renew`: Ask for a new certificate now.
- `--wait SECONDS`: How long to wait for the first try of each server. The default is 150, at most 900.
- `--dns-hook COMMAND`: Prove the name with a text record instead. COMMAND is run as `COMMAND present HOST VALUE` and `COMMAND cleanup HOST VALUE`. The certificate is then a file: run the command again before it runs out.

A certificate you have is put in place the same way, as a file:

```
azproxy cert --proxy pages --site pages.example.org --cert fullchain.pem --key privkey.pem
```

`cert` checks the pair here, sends it over ssh and checks it again on the server. The key belongs to the certificate, the certificate has begun and has not run out, and it names the host of its site. The proxy takes it at its next look, without a restart. A certificate is only served for a host that it names.

TLS is version 1.3 only. A browser that lists a post-quantum key exchange gets one. Any other browser gets a classical key exchange. `--tls-require-post-quantum` on `install` gives that browser no answer.

## Networks of proxies

A network is a list of up to 15 proxies that get the same pages. A deploy to the network puts the same file on each of them. A proxy can be in more than one network.

```
azproxy install --ssh root@eu.example.org --name eu --public --network main
azproxy install --ssh root@us.example.org --name us --public --network main
azproxy deploy ./site --network main --site example.org --acme --accept-terms
azproxy status --network main
```

- `azproxy network create NAME [PROXY...]`: Make a network.
- `azproxy network add NAME PROXY...`: Put proxies in. The next deploy reaches them.
- `azproxy network remove NAME PROXY...`: Take proxies out. A proxy that is out keeps its files and still answers with them.
- `azproxy network list` and `azproxy network show NAME`: List the networks, or show one.

The options of `install` for a network:

- `--network NAME`: After the install, put the server in this network. It is made when there is none.
- `--location LAT,LON`: Where the server is, in decimal degrees. `status --network` shows the places and the nearest servers.
- `--label TEXT`: A name for the place, such as "Frankfurt".
- `--dns NAME`: The name in DNS that has an address record for each server of the network.
- `--token -`: The token of the DNS host (Cloudflare, with the permission Zone DNS Edit) comes on the standard input, and the records of the name are written. The token is kept in memory only.

## Control a running proxy

A running proxy takes changes only as records signed with your control key. The control key is made at the first run on this computer. `install` gives its public half to each proxy. A proxy takes records signed by this key and by nothing else.

- `azproxy control-key`: Print the public control key. Redirect it to a file: `azproxy control-key > owner-control.pub`.
- `azproxy trust KEYFILE [--replace]`: On the server: set the owner key the proxy takes records from. A proxy that has one refuses another unless you give `--replace`.
- `azproxy set NAME=VALUE... --proxy NAME [--no-restart]`: Change the settings of a proxy. The names are the ones of `azproxy help limits`. The record holds every setting: a setting that is not in it goes back to its built-in value.
- `azproxy site list` and `azproxy site show HOST`: For each proxy and each site: the live version, the versions kept, the mode, the rollout, the preview links, the size, and whether all proxies agree.
- `azproxy site remove HOST [--yes]`: Stop serving a site. The proxy moves its folder to `sites/.removed/` and keeps it there.
- `--out FILE`: On `site remove`, `site mode`, `set`, `preview` and `rollback`: write the signed records to a file and send nothing. Give the file to the server by any means and run `azproxy apply FILE` there.
- `--valid-days N`: The records end N days from now, from 1 to 366. Without it a record is valid for 30 days, the setting `record-days`.
- `azproxy control-link LINK --proxy NAME`: Tie a proxy to a public link where you publish signed records. The proxy asks it every poll and applies the new ones. `--remove` unties it.
- `azproxy accept FILE [--staged]`: On the server: take one file into the proxy of this computer. This is what `deploy` runs there. Exit 0 when the file is live, 2 when it was refused.
- `azproxy keygen`: Make the key of the proxy when there is none, and print its public half. `install` runs it.

## Status, update and removal

A file that is refused is a line in `azproxy status`. It is never a crash. A file is refused when it is not for this key, not signed by the publisher, an older version, another site, or damaged.

```
azproxy status pages
azproxy status --network main --long
```

- `azproxy status [NAME] [--network NAME] [--site HOST] [--long] [--json]`: One line for each server: does it answer, and which version of each site it serves. No key and no credential is printed.
- `azproxy sync`: On the server: one look at the link or the place. Exit 0 when a version is live or there is no file yet, 2 when the file was refused, 75 when it could not be reached.
- `azproxy list [--json]`: The proxies installed from this computer, with their login, address, what they follow and their networks.
- `azproxy update [NAME...] [--binary FILE]`: Bring the program on your servers to the one on this computer. The settings stay as they are. A proxy that fails does not stop the others.
- `azproxy remove NAME`: Stop the proxy on a server and take it out of your list. Its files stay on the server. `--uninstall` deletes the service, its settings, its folder with the keys and the pages, and its user. `--forget` does not ask the server, for a machine that is gone. A proxy in a network leaves it first.

## Send a page for approval

In AzDrive, choose Package as page, then Share link, then Send to admin. The link is for named people, or it needs approval. A bare public link is not offered for this. The link has an expiry and a note, and it can be revoked.

The admin reads one screen, What this page asks for. Nothing runs before the admin approves.

- Database statements, new and changed.
- The sign-in mode the page asks for.
- External hosts, and changes to dependencies.
- The publisher, and whether the signature is valid.

Approve signs the page record that pins this version. A later version with new statements comes back to the same screen.

## A database for a page

A page can use a database of its owner: MySQL 8, MariaDB 10.6 or later, or libSQL. Azlin hosts no database. The real address and password stay with Page Proxy and never reach the page. The page talks to the relay of Page Proxy, which plays the database server and judges every command. In the app, a placeholder address such as `libsql://localhost` is typed. Page Proxy puts its own address in its place.

Only approved statements run. `azproxy package` finds the SQL of the app and turns each statement into a handle. The list of statements travels inside the signed `.sdt` file, without the SQL text. The relay runs the stored statement with the values bound, and never runs text from the browser.

Each statement is checked when it is proposed: exactly one statement, no schema change, no file access, a limit or a key on reads, and the tables and secret columns it touches. Identity values come from the sign-in token. A statement can set a value from the token (`set:user.id`) or check that the value of the page matches it (`check:user.email`). A result that carries a column marked secret is refused.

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

Disable takes a statement off at once, without a new build.

**Limits.** Each site has limits. The life of a session and who may write are set within hard caps.

```
Limits                         shop

  Session life           15 minutes
  Who may write          signed-in visitors
  Rows a statement returns   at most 500
```

The relay has caps of its own: 50 statements a connection in 10 seconds (at most 500), 2 open connections a token (at most 8), and 2,000 statements a site (at most 20,000).

**Bursts.** At most 8 queries of a site run on its database at once. The others wait, up to 256 reads and 64 writes, for up to 5 seconds. Writes are never reordered. A query that waits longer gets the answer 503 with Retry-After, and it never ran. After one second of waiting the page shows a small bar, "Busy, one moment", with a countdown and a Retry button. `[package] busy_banner = false` turns the bar off.

**Cache.** The browser keeps the answers of approved reads for 10 seconds, up to one hour. A write of the same visitor drops every answer that read a table the write touches. A new sign-in empties the cache.

**A log that can be checked.** Every write, every refusal and every limit hit goes into a log. Reads are counted per minute and statement. No values and no addresses are logged. AzWorkspace shows the log and says if someone changed it.

```
Audit                          shop     chain intact up to 4,212

  time    statement     decision   reason            rows
  14:02   add_order     allowed                      1
  14:03   drop_orders   refused    not on the list   0

  [ Verify ]   [ Export JSON ]   [ Export CSV ]
```

**More than one database.** Under Advanced in AzWorkspace, a site can use more than one database node. The default is one primary with read replicas: writes go to the primary, and each visitor reads from a replica that has caught up with that visitor's last write. Multi-primary (Galera, Group Replication) raises availability. Sharding (Citus, Vitess) raises write throughput. Managed databases such as AWS RDS, Aurora, PlanetScale, Azure Database for MySQL, Cloud SQL, Neon and Supabase plug in like any other node.

## In AzWorkspace

The Pages section of AzWorkspace lists the pages, the Pages VMs that serve them and the share links. A page is served in one of two modes: Link, from a pasted share link, or Proxy, by your Pages VMs. The page shows the DNS lines to copy for its address.

The deploy sheet takes a folder or a `.sdt` file. "Keep it back until I roll it out" stages the version. The sheets for Roll out, Roll back and Preview show each step as the `azproxy` command of this page, under "The same in a terminal", with a Copy button. The [Workspace documentation](/workspace/docs) describes the screens.

Visitors see the page. In AzWorkspace, the owner sees each site, its statements and its log.

```
Pages

  shop.example.org     relay ok     live v14
  docs.example.org     relay ok     warning: the bundle on a VM is older than the policy
  press.example.org    relay ok     Public read-only
```

Requests, errors, speed and memory of each site are charts. Only summaries are kept, never single visits.

```
Monitor                        shop     last 24 hours

  requests    peak 420 a minute at 14:05
  errors      0.3%
  speed       38 ms (p50), 140 ms (p95)
  memory      212 MB
  surge       1 event, 13:58 to 14:20
```

**Two versions online.** Page Proxy keeps two versions of a site online during a rollout and sends a share of the visitors to the new one. If the new one fails more often than the old one, Page Proxy goes back by itself.

```
Versions                       shop

  v15   10% of visitors   errors 0.4%   rollout step 2 of 4
  v14   90% of visitors   errors 0.1%   live

  [ Start rollout ]   [ Promote ]   [ Pause ]   [ Rollback ]
```

**Pages kept in memory.** A list names the pages that must always be in memory. Page Proxy keeps room free for a page that suddenly becomes popular.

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

One of six sign-in modes is picked in AzWorkspace. The page calls one function, `azl.signIn()`. It never handles a token.

- Anonymous.
- An identity provider that the owner already runs.
- Passkeys at the site.
- Team members only.
- Key as account.
- The site's own users.

With the site's own users, the admin names the table, the id column, the login column, the hash column and the hash kind (bcrypt, argon2id or phpass). The relay reads the row, checks the password on the server, and makes a token whose claims come from the row. The hash never reaches a browser. `azproxy package` rewrites the password checks of an old app into this call.

A token lives 15 minutes and carries the claims the admin chooses, such as `user.id`, `user.email` and `user.group`.

## Reference

The commands of `azproxy`. `azproxy help COMMAND` prints the options of one.

- `template list|init`: The templates, or a folder to start from.
- `package`: The `.sdt` file of a folder.
- `install`: Put the proxy on a server over ssh, or bring it to this version.
- `deploy`: Put a version on the servers and say who sees it.
- `follow`: Tie a proxy to a public link of your page.
- `connect`: Tie a proxy to a place on a drive.
- `preview`: Show a version to one browser.
- `rollback`: Put every visitor back on the version before.
- `cert`: A certificate for HTTPS.
- `network`: The proxies that get the same pages.
- `site`: What the proxies have for each site; remove a site or set its mode.
- `set`: Change the settings of a proxy.
- `control-key`, `control-link`, `trust`, `apply`: The signed records that change a running proxy.
- `status`, `list`, `update`, `remove`: Look after your proxies.
- `discover`, `announce`: Find a machine on the local network.
- `serve`, `sync`, `accept`, `keygen`: What runs on the server.
- `help limits`: Every cap and how to change it.

`azproxy serve --file ./site` serves a page from this computer for a look, on port 8080. `--lan` lets another device of the local network open it.

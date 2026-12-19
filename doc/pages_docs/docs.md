# ShareDot Pages documentation

## Start from a template

In AzDrive, right-click and choose New folder from template. A template builds to static files and has no login form.

- Blank.
- Astro Starter, the default.
- Astro Starlight, for documentation.
- Vite app with the Azlin client, for a database and sign-in.

The templates come from a signed list.

## Package a page

A page is a folder with a file `sdt.toml` that names the site. `azproxy template init static my-site` writes the folder to start from. `azproxy package` turns the folder into one file that ends in `.sdt`. The file is a zip. The key of the publisher signs it, and every proxy checks that signature.

```
azproxy package ./site site.sdt
```

- `--version N`: The version of this build. The default is one more than the highest build of the site that this computer made. Every build of a page needs a higher one.
- `--allow PATH`: A path that looks like a secret and goes into the page on purpose, as `/PATH`. It can be given more than once.
- `--limit NAME=VALUE`: Change a cap for this run. `azproxy help limits` lists them.

The command reads every file under the folder, checks it against `sdt.toml`, and puts a gzip copy and a br copy next to each file that gets at least 5 percent smaller. Links are refused, and `.DS_Store` is left out. A file that looks like a secret is refused. These are `.env`, `*.pem`, `id_*` and `.git/`. The first run makes the key of the publisher and the id of the site. Both stay the same for every later build.

The command prints the key that signed the file. A link to the page ends in `#pk=` and that key.

`azproxy deploy site.sdt --proxy pages` puts the file on a proxy. `azproxy deploy ./site --proxy pages` packages the folder first.

In AzDrive, right-click a folder and choose Package as page. The file is published at a public link.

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
azproxy install --ssh root@pages.example.org --key ~/.ssh/id_ed25519 --name pages
```

The command has four steps:

- Connect: The host key of the server is confirmed first. It is checked on every later run.
- Copy: The program goes to a private folder.
- Install: The user `azproxy`, its folders, the program, the key of the proxy and a systemd service.
- Check: The service is active and answers.

The command can run again and again. What is as wanted is left alone. A program that changed is replaced, and the service restarts. The settings are kept unless `--port`, `--bind` or an HTTPS option is given. The login needs root, or sudo without a password.

- `--ssh USER@HOST[:PORT]`: The server to install on. Required.
- `--key FILE`: The private key that signs in to the server. Required.
- `--name NAME`: What to call this proxy on this computer. The default is the host.
- `--binary FILE`: The program for the server. The default is `azproxy-<triple>` beside this program.
- `--host-key SHA256:...`: The fingerprint of the host key, as the provider shows it. Without it, the terminal asks.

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

`azproxy deploy` puts a file on a proxy by hand, with no link. It is for a page that has no link, or for the hour in which the link is down. `--percent N` gives the new version to N of every 100 visitors.

```
azproxy deploy site.sdt --proxy pages
```

The file goes through the same checks as a file from a link. A file that is refused is said with the reason, and the live version keeps answering.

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

## Serve over HTTPS

HTTPS is on when `--https-bind` is given to `install`. The proxy then listens on that address for HTTPS on port 443. Port 80 redirects to HTTPS. Plain HTTP is never served on a public address.

```
azproxy install --ssh root@pages.example.org --key ~/.ssh/id_ed25519 --name pages --https-bind 0.0.0.0
azproxy cert --proxy pages --site pages.example.org --cert fullchain.pem --key privkey.pem
```

The domain needs an address record that points to the server. It is set at the domain provider. Until a certificate is in place, the HTTPS port refuses handshakes and the redirect answers 503.

`azproxy cert` checks the pair on this computer, sends it over ssh and checks it again on the server. The proxy takes it at its next look, without a restart. Open connections go on with the old certificate.

- Checked: The key belongs to the certificate. The certificate has begun and has not run out. It names the host of its site.
- Not checked: That the chain leads to a root that browsers trust.

A certificate is only served for a host that it names. The proxy never shows the certificate of one site to a visitor of another. A pair that names another host is refused, and nothing is written.

A certificate is a file in this version. Certificates from an authority (ACME) are not in it. Run `cert` again before a certificate runs out. `azproxy status` says the days left.

TLS is version 1.3 only. A browser that lists a post-quantum key exchange gets one. Any other browser gets a classical key exchange. `--tls-require-post-quantum` gives that browser no answer. The TLS provider is not audited, and neither is its ML-KEM code.

## Update and status

A new version is a new build. Package the folder again, and publish the new file at the same link. The proxy takes it at its next look when its version is higher than the live one. The old version keeps answering until the new one is verified.

A file that is refused is a line in `azproxy status`. It is never a crash. A file is refused when it is not for this key, not signed by the publisher, an older version, another site, or damaged.

```
azproxy status --proxy pages
azproxy sync
```

- `status`: Where the proxy listens, how many sites it has, and for each site what it follows, whether a version is live, its certificate and the note of the last look. No key and no credential is printed. `--site HOST` prints one site.
- `sync`: One look at the link or the place. Exit status 0 when a version is live or there is no file yet. 2 when the file was refused. 75 when it could not be reached.

## Send a page for approval

In AzDrive, choose Package as page, then Share link, then Send to admin. The link is for named people, or it needs approval. A bare public link is not offered for this. The link has an expiry and a note, and it can be revoked.

The admin reads one screen, What this page asks for. Nothing runs before the admin approves.

- Database statements, new and changed.
- The sign-in mode the page asks for.
- External hosts, and changes to dependencies.
- The publisher, and whether the signature is valid.

## Who may visit

One of five sign-in modes is picked in AzWorkspace. The page calls one function, `azl.signIn()`. It never handles a token.

- Anonymous.
- An identity provider that the owner already runs.
- Passkeys at the site.
- Team members only.
- Key as account.

## A database for a page

A page can use a database. The real address and password stay on the server and never reach the page. In the app, a placeholder address such as `libsql://localhost` is typed. Page Proxy puts its own address in its place.

A list of statements is approved in AzWorkspace. Page Proxy runs only those statements and refuses the rest.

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

## Limits

Each site has limits. The life of a session and who may write are set within hard caps.

```
Limits                         shop

  Session life           15 minutes
  Who may write          signed-in visitors
  Rows a statement returns   at most 500
```

The proxy has caps of its own. `azproxy help limits` prints each cap, its range and how to change it. A number over its cap is refused with a sentence that names the setting. `--limit NAME=VALUE` changes a cap for one run.

## A log that can be checked

Every write and every refusal goes into a log. AzWorkspace shows it. It says if someone changed it.

```
Audit                          shop     chain intact up to 4,212

  time    statement     decision   reason            rows
  14:02   add_order     allowed                      1
  14:03   drop_orders   refused    not on the list   0

  [ Verify ]   [ Export JSON ]   [ Export CSV ]
```

## What AzWorkspace shows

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

## Two versions online

Page Proxy can keep two versions of a site online. It sends a share of the visitors to the new one. If the new one fails more often, Page Proxy goes back by itself.

```
Versions                       shop

  v15   10% of visitors   errors 0.4%   rollout step 2 of 4
  v14   90% of visitors   errors 0.1%   live

  [ Start rollout ]   [ Promote ]   [ Pause ]   [ Rollback ]
```

## Guides

- [Start a site from a template](/pages/proxy/docs/templates): the 12 templates of `azproxy template`, and the 9 that AzDrive offers.
- [Package a page](/pages/proxy/docs/package): the `.sdt` file, `sdt.toml`, the checks and the owner key.
- [Install the proxy](/pages/proxy/docs/install-proxy): the server, groups of servers (networks), a second proxy on one server, removing a proxy.
- [Connect your domain](/pages/proxy/docs/connect-your-domain): DNS records and the HTTPS certificate.
- [Update and roll back](/pages/proxy/docs/update-and-rollback): two versions online, a share of the visitors, a preview link, going back.
- [Follow a link](/pages/proxy/docs/follow-a-link): a proxy that takes each new file from a public link or a drive, and the signed records that change a proxy.
- [Sites that run an app](/pages/proxy/docs/app-sites): WordPress, PHP and Laravel on the app runner of a proxy.
- [Who may visit](/pages/proxy/docs/access): sign-in modes (anonymous, identity provider, passkeys, team only, key as account), preview links, denied paths, rate limits.
- [A database for a page](/pages/proxy/docs/database): backends and approved statements.
- [Send a page for approval](/pages/proxy/docs/approval): what the admin reads before a page goes live.
- [A log that can be checked](/pages/proxy/docs/audit-log): every write and refusal, with a chain check.
- [Limits](/pages/proxy/docs/limits): every cap of the proxy and of the `.sdt` file, and how to change it.
- [AzWorkspace](/pages/proxy/docs/workspace): what AzWorkspace shows and does for pages.

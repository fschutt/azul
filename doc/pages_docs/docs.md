# ShareDot Pages documentation

## Start from a template

In AzDrive, right-click and choose New folder from template. A template builds to static files and has no login form.

- Blank.
- Astro Starter, the default.
- Astro Starlight, for documentation.
- Vite app with the Azlin client, for a database and sign-in.

The templates come from a signed list.

## Package a page

A page is a folder with an `index.html`. `azproxy package` turns the folder into one file that ends in `.sdt`. The file is sealed to the key of the proxy, so only that proxy reads it. It is also sealed to the key of the publisher, so the publisher can read it back. The publisher's key signs it.

```
azproxy package ./site --proxy pages --out ./drive/pages/site.sdt
```

- `--proxy NAME`: The proxy the file is for. It is made by `install`. Required.
- `--out FILE`: The `.sdt` file to write. An old file is replaced.
- `--version N`: The version of this build. The default is the time now in seconds. Every build of a page needs a higher one.
- `--name TEXT`: The name of the page. The default is the name of the folder.
- `--allow PATH`: A path that looks like a secret and goes into the page on purpose, as `/PATH`. It can be given more than once.

The command reads every file under the folder. Links are refused, and `.DS_Store` is left out. A file that looks like a secret is refused. These are `.env`, `*.pem`, `id_*` and `.git/`. The first run makes the key and the id of the page. Both stay the same for every later build.

In AzDrive, right-click a folder and choose Package as page. The result is the same file.

## Install the proxy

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

## Follow a place

A proxy follows one place. The place is one object of a drive. `azproxy connect` ties the proxy to it. The place file is text:

```
azproxy-place 1
link /home/me/.config/azdrive/drive.json
object pages/site.sdt
follow latest
```

```
azproxy connect my-place.txt --proxy pages
```

- `link`: The drive link file of AzDrive. A line `folder /path` stands in for a drive that is a folder on the server.
- `object`: The file the proxy watches.
- `follow latest`: The proxy takes the newest file at `object` that it can verify. This is the one rule of this version.
- `publisher HEX`: Optional. The proxy refuses a file signed by any other key.

The link and its credentials are read on this computer. They go to the server over ssh with the place. No secret is in an argument list. Credentials that end, such as a 12-hour key, end the reading too. `connect` again renews them.

The proxy looks at once and says what it found. A version is live, the place has no file yet, or the file was refused and why.

## Serve over HTTPS

HTTPS is on when `--https-bind` is given to `install`. The proxy then listens on that address for HTTPS on port 443. Port 80 redirects to HTTPS. Plain HTTP is never served on a public address.

```
azproxy install --ssh root@pages.example.org --key ~/.ssh/id_ed25519 --name pages --https-bind 0.0.0.0
azproxy cert --proxy pages --cert fullchain.pem --key privkey.pem
```

The domain needs an address record that points to the server. It is set at the domain provider. Until a certificate is in place, the HTTPS port refuses handshakes and the redirect answers 503.

`azproxy cert` checks the pair on this computer, sends it over ssh and checks it again on the server. The proxy takes it at its next look, without a restart. Open connections go on with the old certificate.

- Checked: The key belongs to the certificate. The certificate has begun and has not run out. It names at least one host.
- Not checked: That the chain leads to a root that browsers trust.

A certificate is a file in this version. Certificates from an authority (ACME) are not in it. Run `cert` again before a certificate runs out. `azproxy status` says the days left.

TLS is version 1.3 only. A browser that lists a post-quantum key exchange gets one. Any other browser gets a classical key exchange. `--tls-require-post-quantum` gives that browser no answer. The TLS provider is not audited, and neither is its ML-KEM code.

## Update and status

A new version is a new build. Package the folder again, and put the new file in the same place. The proxy takes it at its next look when its version is higher than the live one. The old version keeps answering until the new one is verified.

A file that is refused is a line in `azproxy status`. It is never a crash. A file is refused when it is not for this key, not signed by the publisher, an older version, another site, or damaged.

```
azproxy status --proxy pages
azproxy sync
```

- `status`: Where the proxy listens, what it follows, whether a version is live, and the note of the last look. No key and no credential is printed.
- `sync`: One look at the place. Exit status 0 when a version is live or the place has no file yet. 2 when the file was refused. 75 when the place could not be reached.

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

## Pages kept in memory

A list names the pages that must always be in memory. Page Proxy keeps room free for a page that suddenly becomes popular.

```
Health                         Pages VM 1

  relay worker      up, last report 12 s ago
  backend           reachable, 38 ms (p50), 140 ms (p95)
  errors            0.3%
  limit hits        0
  cache use         212 MB of 512 MB
  certificate       valid for 61 more days
```

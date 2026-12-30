# azproxy

The mini PageProxy. Two builds of one program. The one for your computer installs the other on a server over ssh (`azproxy
install`): the server build is a separate file, made with `--no-default-features --features server` for a static Linux target (musl), and
the install copies that file; it does not copy itself. The server build follows a public link (a `.sdt` file) for each
site, and serves the newest verified version of each file as static pages, over HTTPS. A file can also be put on it by
hand. One proxy serves many sites, each by its host.

Run `azproxy help` for the first run and the seven verbs, `azproxy help all` for every verb and `azproxy help limits` for every cap and how to change it. The format it reads is
in `libs/sdt` (`CUT.md` says which part of the specification this version has).

## From a folder to a file

```text
azproxy template list
azproxy template init static docs
azproxy package docs docs.sdt
azproxy deploy docs.sdt --proxy NAME
```
`template init` writes the folder of a template (`template list` names them: static, spa, one for each framework, az-app, php,
wordpress, laravel): an `azproxy.json` and the sample files of the kind. A file that is in the folder
already stays as it is, and the answer names it. The templates are tables inside `libs/sdt`, so AzDrive writes the same folders.

`package` reads the `azproxy.json` of the folder (the hosts, the kind, the routes, the headers, the cache rules), checks the folder
against it, and writes one zip file: `sdt.toml` (what `azproxy.json` says, with the digest of every file), its signature `sdt.sig`, the files under `files/`, and a gzip copy and a br
copy under `variants/` for each file that gets at least 5 percent smaller. The checks are listed in the design (section 3 of
`azproxy_sdt_design_2026-12-16.md`); each refusal is one sentence that names the file and the way out, and a warning is a line
that starts with `azproxy: warning:`. The file is written under a part name next to its place, read back with the reader that a
proxy uses (every entry and every copy is compared with its digest), and then given its name.

`package` also makes the site smaller; the folder stays as it is. A JPEG, PNG or WebP picture gets a form in AVIF (when nobody sees a
difference: SSIMULACRA 2 of 85 or more) and in WebP without loss, each only when it is at least 10 percent smaller. They lie in the package under
`files/_azl/pic/`, and a browser that names the kind in `Accept` gets it at the address of the picture;
who opens the picture by itself, to keep it, gets the file of the site. A PNG that a script names gets no
form with loss. Styles, scripts and SVG pictures lose their comments and spaces; names stay, and so do licences and every file whose hash is
written somewhere. The place where a photo was taken is taken out of it. What was made is kept by content in `smaller/` in the folder of azproxy (at most
1 GiB), so the next package is quick. New pictures take at most five minutes of one package: the site goes out, and the next package makes the
rest. The answer has one line for each step with the number of files that got smaller, that were small already, that were
left as they are (and why), that were not understood and that failed. `--files` prints a line for each file: its bytes in the folder, the bytes
that a visitor gets, what became of it, and why a browser keeps it for a year. `"optimize": false` in `azproxy.json` turns all of it off,
`"optimize": {"pictures": false}`, `{"texts": false}` and `{"variants": []}` one part.

The owner key signs the file and the id of the first host of the site is made once and kept (`sites/@HOST` in the folder of
azproxy; an id that an earlier command made for the host is taken over), so every build is a version of one site signed by one
publisher. The version is one more than the highest build of the host in `builds/HOST.txt`, or `--version N` above it.

`deploy` puts a file or a folder on a proxy, on every proxy of a network, or on a folder of this computer (`--root`): it checks
the file the way the proxy does, sends it, and says who sees it. A folder is packaged first, in the folder of azproxy
(`builds/HOST.sdt`). The share of visitors that get the new version is `--percent N` (100 by default, or the `percent` of the
`deploy` of `azproxy.json`); `"first": "staged"` there keeps every version on the servers until one of them has been live for everybody (`deploy --percent 100`).
`deploy` also takes a public link (`azproxy deploy 'https://...#pk=...' --proxy NAME`): the proxy follows it as `follow` does (A public link, below).

A project without an `azproxy.json` gets one: `azproxy deploy FOLDER --site HOST` (and `package FOLDER FILE.sdt --site HOST`, and a job with a
deploy key) reads from its files which of the 27 frameworks makes its pages (`libs/sdt/src/framework.rs`, `src/package/recognise.rs`), takes the
folder of the finished pages, and fills in the template of the framework. The rules of `_redirects` and `_headers` go into the file; each line
that has no equal is named with the reason (`src/package/hostfiles.rs`). `--framework NAME` and `--output DIR` say it when the files do not.
Nothing of the project is run: build it first.

azci builds it as well: `azproxy workflow write FOLDER --site HOST` writes `.github/workflows/pages.yml` (the packages by the lock file, the
version of Node, Python or Ruby that the project states, the command of the framework, the folder of the finished pages) and the
`azproxy.json` of a project that has none. Commit both. azci takes the `azproxy.json` of the commit it built and gives it to `azproxy deploy`
with the pages. The text of the workflow is one function, `libs/sdt/src/workflow.rs`.

`package --valid-days N` (from 1 to 366) writes an end into the signed `sdt.toml` (`[build] until`). A proxy refuses the file after that end,
keeps the floor of the versions it has seen, and `azproxy status` shows a live version whose end has passed as expired. Only a proxy of this
version reads the end.

`package OLD.sdt NEW.sdt --site HOST` writes a file that the first form of azproxy made (a sealed container) again as the zip
form. It opens with the owner key, keeps the site id and the publisher, and takes the version above the old one and above every
build of the host. A proxy refuses the first form with the code `sdt-old-form` and this command.

`package REPO [FILE.sdt] --site HOST` takes a folder without `azproxy.json`: the repository of a PHP site. It knows WordPress, Drupal,
Joomla, phpBB, Laravel, Symfony, other composer apps and PHP files without a framework (`src/package/frameworks.rs` has a row for each),
and writes `REPO/.azproxy/`: the report, an `azproxy.json` to edit, and the build. Nothing in the repository is run or changed. The build runs on
PHP 8.3: code for PHP 4, 5 and 7 is changed where PHP 8 no longer reads it (`src/package/legacy.rs` has the table), the functions
that PHP took away come with it (`compat/azl-compat.php`), and what answers in another way is listed with file and line in
`.azproxy/php-review.md`. `compat/check-corpus.sh AZPROXY PHP...` runs a corpus of old idioms before and after.

## Sites

A proxy serves many sites, each by its host (`pages.example.org`). Every site has a folder of its own:

```text
/var/lib/azproxy/
  bridge.key                  the key of the proxy, one for all sites, mode 0600
  sites/
    pages.example.org/
      place.txt, drive.json   what the site follows
      state/                  the status, the live version, the publisher, the certificate status
        numbers/              visitors, requests and pages of each hour and day (azproxy numbers)
      incoming/               a pushed file, before it is checked
      versions/               the decoded versions, the newest few
      tls/bundle.pem          the certificate and key of this host, mode 0600
```

* Every command that works on a site takes `--site HOST`. A host that is new makes a new site, up to the setting `sites`
  (16 by default). A proxy with one site needs no `--site`. `azproxy status` lists every site.
* A request is answered by the site its `Host` names. A host that is no site gets `421`, and a proxy with no site yet
  answers `503`. On HTTPS the name in the handshake (SNI) picks the certificate, and the `Host` of the request must be that
  name: the certificate of one site never carries a request for another.
* A certificate is only served for a host it names. `azproxy cert --site HOST` refuses a pair that does not name HOST, and
  a file that was put there by hand is not taken.
* A site has its own follower thread, waits and status. A link that is down or a file that is refused for one site changes
  nothing for the others. A folder that appears in `sites/` is started within a second, and one that goes is stopped.
* Memory: the setting `memory-mb` (2048 by default) is shared among `sites`, so the share of a site is `memory-mb / sites`
  and the shares never add up to more than the total. A file whose index would not fit the share is refused with the two
  settings in the sentence. Both numbers are estimates, not measurements (a row of the index is counted as 192 bytes).
* Bodies in memory: a version keeps the bodies of its files ready as far as half of what the share of its site has left after the
  index allows (the other half is for the second version of a rollout). A file of at most 1 MiB is kept; a file of more than
  16 KiB that has a br or gzip copy is kept as its copies. Every other body is read from the folder of the version at each request.
* One table for a version: the headers of each file (the cache policy of the first `[[cache]]` that matches, `immutable` for a
  name that looks like one with a hash (`azlin_sdt::hashed`; never for a page, nor for a page that stands in for a missing file), `no-cache` for the others, then the rows of `[[header]]`), its tag, the redirects, the rewrites and the
  page for a missing path are made when the version loads. A request meets the denied paths, the redirects, the rewrites that apply
  at once, the files, the rewrites that apply when no file is there, and the page for a missing path, in that order. The name of a
  file that is not there (`/app.js`) never gets the page of a rewrite that waits for a missing file: it is a 404 with `no-store`.
* Answers: a browser that lists `br` or `gzip` gets that copy of a file, each copy under a tag of its own (`"TAG-br"`), the one with
  the higher `q` and `br` when they are equal. A `Range` of one span is a 206 with `Content-Range` and a span after the end is a 416.
  A matching `If-None-Match` is a 304. A page that declares `requires = ["cross-origin-isolation"]` gets
  `Cross-Origin-Opener-Policy: same-origin` and `Cross-Origin-Embedder-Policy: require-corp` on every answer.
* A site of the kind wasix with `[app_cache]` (`src/kept`): the proxy asks the app for a page once, as a visitor without a name (nothing that
  a visitor sends is in that request but the address of the page, and the app sees 192.0.2.1, an address of nobody), and answers everybody
  from memory: br, gzip and the plain form with an `ETag`, `Age` and a 304. After `ttl` it makes the page again in the background; the old
  copy is given meanwhile, and also while the app fails or answers 5xx. Never kept: an answer with a `Set-Cookie` that `allow_cookies` does not name (one that it names is left out of the copy), `private`, `no-store` or
  `no-cache`, a `Vary` that names more than `Accept-Encoding`, `Cookie`, `User-Agent` and `Accept-Language`, a page with a form token, one
  that is larger than `max_entry_kb`, and one that does not say its length and does not look whole (HTML without `</html>`, a feed that does
  not close its first tag, plain text): each visitor asks the app for those himself. A visitor with a cookie that neither `allow_cookies` nor the
  list of counting scripts (`src/kept/rules.rs`) names, or with a login, is answered by the app; one with a cart or a language and without a
  login gets the kept answers of the database for it (`src/peers/ahead.rs`). A good answer to a `POST`, `PUT` or `DELETE` marks every page of the site: they are made
  again, each at most once in 30 seconds, and given as they were until then. Whoever sent it gets the cookie `azp-fresh` for a minute and
  sees the app itself. A new version is started beside the live one and goes live when the pages of `warm` are made (after three minutes
  without them); `state/pages.json` says what became of each, and the first version of a site does not wait. A site keeps at most `max_mb`,
  and `max_variants_per_path` pages of one path with other queries; the copies are on the disk too (`sites/HOST/kept`), but for the pages with a
  query, so a restart begins with them. `stale_if_error` is read and changes nothing: a copy is given for as long as the app fails.
* What many visitors ask for (`src/kept/crowd.rs`, `src/kept/asked.rs`): the proxy counts the different visitors of an address in windows of half
  an hour, in 64 places for each address, by a hash with a key that each start draws anew; no address of a visitor is stored. An address with a
  query that no page links to is kept from about 5 visitors on, with every other rule as for a page that is linked: a name of `bypass_query`, a
  name that stands in links with `rel="nofollow"`, a path of `bypass`, a cookie that may be a sign-in and the answer of the app decide as before,
  each also in another spelling (`%73` for `s`).
  It goes when they are gone. The pages of 20 visitors and more, at most 64 of them, are made again first after a write, before anybody asks, and are
  the last to go when `max_mb` is used up; no page takes the place of one that more visitors ask for: whoever asked gets it, and it is made for
  the memory again after a minute, or as soon as more visitors ask for it than then. Pages for which only visitors speak hold half of `max_mb` at most.
  The pages that they link to are made ahead while the app does nothing else, until a quarter of `max_mb` is left; when a page of a kind (one path
  with the same names in its query) turns out to be none for everybody, or the app does not answer in time, no other of its kind is asked for; a page
  made ahead that nobody asked for is not made again after a write; and a path with a part like `delete` or `like` is never followed. Addresses without a page are counted in
  a sketch of a fixed size: 64 new ones for each visitor in half an hour, and after 2,048 of all visitors it forgets the older half. A new version takes the
  counts over and makes these pages first. `state/asked.json` holds what `azproxy status` shows, and the key `asked` of `azproxy site show HOST
  --json`: the most asked pages with the number of visitors (`*` for a value that looks made for one person), from memory or from the app and why, and the cookies because of which visitors
  get every page from the app.
* `[routes] preview_only` of a site of the kind wasix: paths that go to the app only for a browser that holds an active preview link
  (the cookie `azp-preview`); every other visitor gets 403, as for `deny`.
* `[run.setup]` of a site of the kind wasix: the step that makes the site and its first admin from the owner's one-off order
  (`deploy --setup`, `site setup`). The app starts only when the step says that the site is set up; until then every request gets 503.
  The order is a signed record, sealed to the key of the server, and is kept sealed for a day at most.
* Visitors: the proxy holds at most `connections` connections at the same moment (10,000 by default; the unit lets it open 65536 files).
  One that waits for its next request costs its buffers and no thread, for `keep-alive-seconds`. What needs a thread of its own (the app, a
  file from the disk, a body) is capped by `busy-requests` (1024). One address (an IPv6 address by its /64) has no cap of its own by
  default, because offices and mobile carriers share one address; a lower `per-address` caps each address. The 503 for one more names the
  setting. Behind a balancer, the setting
  `proxy-from` (`install --proxy-from LIST`) lists its addresses: a connection from one of them starts with a PROXY protocol v2 header that
  names the visitor, and the caps and the share of a version use that address. A tunnel or balancer in the own network that is not listed there and
  adds no `X-Forwarded-For`, `Forwarded` or `Via` makes every visitor look like one of that network. A response has
  `write-seconds` plus one second for each 64 KiB of its body for its whole length. A client that takes a few
  bytes at a time is cut off at that time, and its place is free again. `azproxy status` shows the connections that are open and
  the address with the most, counted every five seconds.

## More than one proxy on a server

A server runs one proxy with the names azproxy has always used: the service `azproxy.service`, the user `azproxy`, the
state folder `/var/lib/azproxy` and the settings file `/etc/azproxy/azproxy.conf`. A second proxy on the same server is an
instance:

```text
azproxy install root@pages.example.org --key ~/.ssh/id_ed25519 --instance two --port 8081
```

An instance has names of its own, made from its name: the service `azproxy-two.service`, the user `azproxy-two`, the state
folder `/var/lib/azproxy-two` and the settings file `/etc/azproxy/azproxy-two.conf`. The program file
`/usr/local/bin/azproxy` is the same for every proxy of the server. Installing a new program restarts the proxy that is
installed. The others run the old program until they are installed again.

* The name is from 1 to 24 lower case letters, digits and dashes. The first is a letter, the last is no dash, and two
  dashes do not follow each other. The longest name is 24 characters because the user `azproxy-NAME` must fit the 32
  characters of a user name.
* The name goes into a unit name, a user name and paths. It is checked first, before anything is made from it. A name that
  breaks the rule is refused with that sentence, and nothing is sent to the server.
* `--port N` is needed with `--instance`: two proxies cannot listen on one port. The first proxy of a server has the port
  8080.
* On this computer the proxy is called `HOST-NAME` unless `--name` says otherwise, so it never takes the record of the
  first proxy. A name that belongs to another proxy of the server is refused.
* The record of the proxy gets a last line, `instance NAME`. Every command that works on the proxy reads it
  (`connect`, `follow`, `deploy`, `accept`, `cert`, `status`, `set`, `site remove`, `control-link`), so `--proxy NAME` is all that is
  typed. Without `--instance` nothing changes: the names are the old ones, and the unit text is the same bytes.

## A service of the user

On a server where the login has no root and no `sudo`, the proxy runs as a service of that user:

```text
azproxy install me@pages.example.org --mode user --public --https-port 8443 --redirect-port 8081
```

Every file is in the home of the user: the program `~/.local/bin/azproxy`, the settings `~/.config/azproxy/azproxy.conf`,
the state folder `~/.local/share/azproxy` and the unit `~/.config/systemd/user/azproxy.service`. An instance adds
`-NAME` as above. The table of these paths is `unit::Instance`, and every script reads its paths from there.

* The service is started with `systemctl --user`. The install asks the manager of the user to linger, so the service runs
  when the user is signed out. Where the server does not allow that, the answer names the command for root:
  `loginctl enable-linger USER`.
* A user takes ports from 1024 up on most servers (`net.ipv4.ip_unprivileged_port_start`). The install reads the limit of
  the server and refuses a lower port with the two ways out: higher ports, or the `sysctl` line for root.
* The record of the proxy gets the line `mode user`. A proxy that is installed again keeps its mode, and `--mode` with the
  other mode is refused (`remove NAME` first).
* The app runner (`--runner`) is a service of the system, so `--mode user --runner` is refused.

## The folder, shared with AzWorkspace

The folder of azproxy is `$AZPROXY_HOME`, else `$XDG_CONFIG_HOME/azproxy`, else `~/.config/azproxy`. AzWorkspace asks this
library (`Home`) for it, so a computer has one folder and every fact has one owner:

| In the folder | Held | Written by |
|---|---|---|
| `networks/NAME`, `proxies/NAME`, `builds/`, `folders/` | the networks, the proxies that `install` found, the builds | azproxy (AzWorkspace calls `Home::save_network` and has no copy of the format) |
| `known_hosts` | the host keys that were confirmed | AzWorkspace and `install` (one line is never written twice) |
| `servers/NAME` | a server of the list that AzWorkspace keeps: login, ssh port, host key, a reference to the key | AzWorkspace only (`Home::save_server`); azproxy reads it |

`servers/NAME` has the lines `azproxy-server 1`, `login USER@HOST`, `ssh-port N`, and, when there are any, `host-key SHA256:...` and
`key store NAME` (an entry of the key store of the app) or `key file PATH`, after an optional `written-by PROGRAM`. A key is never
in the file. `azproxy install --server NAME` takes the login, the port, the host key and the key file from it; a flag you give
wins, and the proxy is called after the server unless `--name` says otherwise. A server whose key is in the key store is installed
from AzWorkspace: the app gives the library its own transport, which reads that key into memory for one call.

One program writes at a time. A write takes the lock of the operating system on the file `lock` of the folder (it names the
process and the program while it is held). The system lets the lock go when the process ends, however it ends, so no program
judges whether a holder is alive. A lock that a living process holds is waited on for 5 seconds, then the program stops with
one line, `the folder is in use by PROGRAM (process N); try again`, and exit code 75. The networks, the records of the proxies,
the servers and the host keys are written under it.

## Networks

A network is a name for proxies that get the same pages. It is a file on the owner's computer, `networks/NAME` in the
folder of azproxy. AzWorkspace reads and writes the same file through the library of this program. The `/deploy` of AzDrive
puts a page on one proxy, the one of its record in `proxies/NAME`, and does not read the networks:

A server that is installed without `--network` joins the network `default`, which is made when there is none. `install --network shop`
puts it into `shop` instead. A server that is in a network stays in it when it is installed again. `azproxy network` shows all of them:

```text
azproxy install root@203.0.113.7
azproxy deploy ./site --site pages.example.org
azproxy network
```

* `deploy` needs the folder (or a `.sdt` file) and, the first time, the site. Without `--network` a new site goes to `default`; when there
  are other networks and no `default`, `deploy` names them and stops. The network and
  the folder are remembered for the site (`folders/HOST.txt` in the folder of azproxy), so the next time `azproxy deploy ./site`
  is all. The first version goes live at once; after it the site is in the mode `staged`, so a new version is kept on every
  server until `azproxy deploy --percent N` names who sees it, and the version that is live keeps answering. With
  `"first": "staged"` under `deploy` in `azproxy.json` the first version is kept on the servers too, and so is each next one until a version has
  been live for everybody. `site mode HOST auto` turns the mode
  off for the site. The file is kept in the folder of azproxy (`builds/HOST.sdt`).
* A folder is an application, not only a site, when it has the file `.sdt-app.json` at its top: it names the shell page, the
  runtime files (WebAssembly) with when each loads, what the app may fetch and where its state stays in the visitor's
  browser. The file is not part of the page. `package` and `deploy` check it against the files of the folder and say what
  does not fit (`libs/sdt/CUT.md`, "Apps").
* A site counts its versions: 1, 2, 3 (a deploy takes one more than the highest that this computer built or that a server
  holds). `azproxy deploy --percent 5`, `azproxy site preview` and `azproxy rollback` need no numbers when they are run in the
  folder that was deployed: the servers say which version is staged and which is live, so a version that CI or another computer
  built can be rolled out too. `rollback` puts everybody back on the version before; the new one stays on the servers.
* One file for every proxy. The owner key signs the file; each proxy checks the signature against the publisher it has pinned.
  No key of a proxy is in the file, so a proxy that is added later takes the same file as it is.
* A network has at most 15 proxies: each takes one of the 16 key slots of the sealed file, and one slot is the owner's. A sentence says so when the limit is passed, and a proxy beyond it goes into a second network. A server is in one network at most.
* Each proxy follows the same public link on its own, or gets the same file from a deploy. A new file reaches them within
  `poll-seconds` of each other, not at one moment. Each proxy switches at once and whole, so a visitor sees one version at a
  time from one proxy. Two proxies may show two versions for up to that long.
* **The servers of a network share the work of the apps.** An app that keeps no files on the server runs on all of them, and each request
  goes to the one that has room. An app that keeps files (uploads, plugins, a database in a file) runs on one server, and the others pass its
  requests there; while that server is down the app answers 503. The servers choose it themselves: the one that has the files, or any one
  for a new app. `azproxy set --site HOST --runs-on SERVER --network NAME` moves it; the files have to be brought there first. A server that is alone now
  does not start an app whose files are on another server either: `--runs-on here --proxy NAME` says that they are there. A folder
  with `preview = "empty"` (a cache, backups) does not count, and neither does the folder of the database file when the site has its database
  on another machine (`azproxy relay bind`). `azproxy status --network NAME` says where each app runs and what a person has to decide.
* **The servers of a network trust each other with the visitors and the secrets of all apps.** They run the app requests of each other and
  hand each other the secrets that azproxy made for an app (the key of its login cookies) and the certificates of the sites of the network
  with their keys, which each of these servers shows to visitors. Whoever takes over one server of the network can use that on every other
  one. Not among it: the files an app keeps on another server, secrets that a person set, passwords of databases,
  and new versions, which only the publisher can sign. A server that has to be kept apart goes into another
  network, or none.
* `network remove` and `remove` sign a new list, and the others refuse the server that is out from the moment they have it. It still
  knows the secrets that the apps had; the command names them and how to set new ones.
* The proxies of a network have one text of the owner in common: the signed server list (`serverlist.rs`; its format is the one of the crate
  `libs/mesh`, which azci uses too). It names each server with the id of its key, its addresses and its place, has a serial, and is signed with the
  owner's control key (suite 3). `install`, `network move`, `network remove` and `remove` sign a new one, keep it on this computer
  (`lists/NETWORK.txt`) and give it to every server over ssh. Each server keeps it in `<state>/network/NETWORK.txt`, the one file that says in which
  network the server is, and the servers hand it on among themselves: one that was off when the list changed takes the new one from another server.
  A list that the control key did not sign is refused. A server that was taken out stays out, whatever an older list says, until the owner puts it in
  again.
* The id of a site is made once for the host (`sites/@HOST` in the folder of azproxy), so every proxy takes the file as the
  same site.
* `follow`, `deploy` and `status` with `--network NAME` do it for each proxy, one after the other. A proxy that fails is a
  line on the error output and the others go on. The last line says how many did it, and the exit status is the one of the
  first failure.
* A server that is off does not hold a new version back: `deploy` and `rollback` for a network act on the servers that answer, name the ones
  that did not, and end with exit status 75. With the rollout the servers that took it get a signed release (`released.rs`): the network, the
  site, the versions, the share and the time, signed with the control key. The servers hand it on, so one that was off fetches the version
  from a peer and shows it, or goes back with the others, within `poll-seconds` of its return. A server cannot make a release, only hold one back.
  A release is followed once and never after a later order of the owner, whatever the clocks said (`releases/marks/HOST.txt`). One for everybody names
  the version that goes, so that `deploy --percent 100 --version OLD` also reaches a server that was off.
  `deploy --proxy NAME` makes none: a version that is tried on one server stays there, and the others fetch it and show nothing of it.
* `network move SERVER NAME` puts a server into a network, out of the one where it was, and brings the sites of the new network to it. For example,
  `azproxy network move fra1 shop` takes `fra1` out of `default`. `network create NAME` makes the network first; `default` is made when it is missing.
* `network remove SERVER` takes a server out of its network. A server that is out gets no further file from a deploy. It keeps the files it has
  and still answers with them, and the command names these sites. Take a site off it with `azproxy site remove HOST --proxy SERVER`.
  A server that was moved to another network keeps its sites from before in the same way, and gives nothing of them to the servers of the new network:
  each site carries the id of the network that it was put on, and the id is made anew when a network is founded.
  A server that did not take the new list ends either command with a status that is not 0, and the last line says what to type: until the servers have
  the list, the one that was taken out keeps its access.
* `network delete NAME` deletes a network that has no server. With `--forget` only this computer forgets it, also one with servers, and no server is
  asked. The command says first what goes on without it, and which servers did not hear of a removal, and asks. It is for a network that was deleted and founded again on another computer.
* A file is made in one suite (suite 3, P-384 and ML-KEM-1024 together, for the signature that names the publisher, is the
  default), and the pinned publisher of a proxy is the hash of the public keys of that suite. A mix is refused with a sentence
  that says what to do (see `libs/sdt/CUT.md`).

### A new server in one command

`azproxy install root@IP --key FILE --public --network main --location 37.77,-122.42 --label "San Francisco"` puts the
program on the server and then puts the server in the network `main` (the network is made when there is none) and keeps its
place. The flags are read before the server is touched: a place out of range (the latitude is from -90 to 90, the longitude
from -180 to 180, at most 6 digits after the point), a label of more than 64 characters or a full network named with `--name`
stops the command first. Run it again on a server that is a member and it stays one; a step that fails after the install says
so and the same command finishes it.

* The place is a file beside the record of the proxy (`places/NAME` in the folder of azproxy). It is kept without `--network`
  too, and goes with the record into `removed-proxies/` when the proxy is taken out.
* `azproxy status --network main` shows, beside the line of each server, its place and the nearest servers with the great-circle
  distance between the places in kilometres, and for each site served over HTTPS the server of the network that orders its
  certificate (`orderer.rs`). `--json` carries the same as `members` (name, label, location, nearest) and `orders`.
* `install --network` brings the sites of the network to the new server (`bring.rs`), one line for each: a site that follows
  a public link follows it there too; a site deployed as a file gets the build of this computer (`builds/HOST.sdt`) when that
  build is the version that is live on the other servers, in the same mode; a site whose certificate came from Let's Encrypt
  gets its own order there. A site that this computer deployed to the network and whose live build it does not have comes to the new
  server from the others (next point); any other one is named and left out, so the new server never shows a version the others do not.
  The `deploy` line is printed only for a network with no site.
* A server that was off during a deploy, or joins later, takes the sites of its network from the others (`netsite.rs`). `deploy --network`
  signs a short text for each site: its host, the key that signs its versions, its mode, whether only some visitors see it, and the build
  that was approved. A server keeps the texts (`network-sites/HOST.txt` in the folder of the network, `store/rooms.rs`), makes each site it does not have and takes the highest
  version the others show. `site remove --network` signs that the site is gone, and a server that was off removes it then. A site given to
  one server with `--proxy` stays there. The certificate comes from the others too (`certshare.rs`),
  sealed to the key of the server that asks, and without the key of the ACME account, which comes from your computer alone: for a server that has none, or whose own ends within 30 days. So a renewal on one server
  is one on all, and one that was exchanged early stays exchanged.
* `--dns NAME` gives the network a name in DNS (kept once on your computer, in the notes about this network: `rooms/ID/dns`): an address record for each address of each server,
  so a browser that finds one address dead tries the next. After every `install --network` and `remove` a line names the
  records the name has to have (not proxied, TTL 300). With `--token - < FILE` the records are written at Cloudflare (the token
  needs Zone DNS Edit): the missing ones are made, the ones of a server that left are deleted, and a record of the name that
  azproxy did not write (no comment `azlin`) stays as it is and is named. The token is read from the standard input only, kept
  in memory, and never printed. `status --network` prints a `DNS:` line when the name lacks the address of a server that
  answered, has the address of a server that did not answer, or has an address of no server, with the command that fixes it.
* `remove` takes the server out of each network it is in first: the network file loses it, the servers that stay get the list
  without it, and the DNS name loses its address (with `--token -`; it needs `--yes`, since the standard input holds the
  token).
* `azproxy deploy FOLDER --network main --acme --accept-terms` asks Let's Encrypt for the certificate once the file is on the
  servers, as `cert HOST --acme --network main` does. It is asked for when the name of the site has an address of one of the
  servers and no certificate is in place. A name with no such address gets a line that names the addresses of the servers and
  the `cert` command to type after the record is made. `--staging`, `--email` and `--new-account` are the ones of `cert`.

## A public link

```text
azproxy deploy 'https://drive.azlin.io/l/abcdefghijkl#pk=<64 hexadecimal digits>' --proxy NAME --site HOST
```

`azproxy follow` is another word for the same command.

The part after the `#` is the id of the publisher: 64 hexadecimal digits, the hash of the public keys that sign the page.
`azproxy package` prints it. The proxy keeps it and takes only files that this publisher signed. The part after the `#` is
never sent to the server. `azproxy connect` pins the key of the owner of this computer by default; `--publisher HEX` pins
another key, and `--no-pin` pins none, so that the proxy takes the publisher of the first file it sees.

What the proxy asks, and what it never does:

* `GET /l/<id>` (a 12-character id or a slug), every `poll-seconds` (60 by default), with `If-None-Match` and the
  `ETag` it saw last. `304 Not Modified` means nothing changed: one small request, no body.
* A new file is read in pieces with `Range: bytes=A-B` (4 MiB each, `If-Match` after the first piece, so a file that
  changes in the middle of a read is dropped and read again). The size is checked against `container-bytes` before it is
  read, and every rule of the container is checked before the file is taken.
* `404` and `410` mean the page is gone or the link is paused: the live version keeps answering. A link that does not
  answer, or answers `429` or `503`, is a longer wait: the wait doubles up to `backoff-seconds` (900 by default).
* `401` and `403` may mean the link is not for this reader (yet) or a plan limit. The proxy acts on the status code only,
  never on the words of the body. It shows the first 200 characters of the body in `azproxy status` (the server says: "..."),
  so that the person who reads it can see the reason.
* A redirect is never followed. An answer with no `ETag`, a weak `ETag`, or a `Range` that is not honoured is refused
  with the reason. Only https links are followed (`http` for this computer only, for tests).
* An older version is refused (`refuse-older`, on by default). Roll back by publishing the old files again with a higher
  version. The same version with other content is refused too.

`azproxy deploy FILE.sdt --proxy NAME --site HOST` puts a file on the proxy by hand, over ssh, through the same checks, and the
proxy switches to it within a second. The next look at the link then sees an older file and refuses it, so a deploy is for a
page that has no link, or for the hour in which the link is down. `azproxy accept FILE` is the part that runs on the server
(`--staged` keeps the file on the server and leaves the live version as it is).
A push and the look at the link may meet: the file with the higher version wins, a lock around the switch keeps the live
version whole, and a folder that is still being decoded is not pruned (a test pushes twelve versions while the proxy polls).

`link_sim.rs` is a simulator of the endpoint, written from RFC 9110 (conditional requests, `ETag`, `Range`, `206`, `304`,
`412`, `416`) and from the storage design (`/l/<id or slug>`). Its seven known deviations from the real server are at the
top of the file: for example no TLS, the answer for a paused link is a guess, and the real `ETag` may be a version id.
The tests and the smoke test run against the simulator, not against `drive.azlin.io`, which does not exist yet.

## HTTPS

* TLS 1.3 only. No TLS 1.2. HTTP/2 and HTTP/1.1 on Linux, where the threads that speak HTTP/2 run; HTTP/1.1 elsewhere (`src/hot`, `src/h2`). One connection
  has a thread for at most eight requests at the same moment, and the others wait in it.
* A visitor who comes back shows a ticket and is spared the certificate and its signature, not the key exchange (`src/tickets.rs`). The server
  keeps no list of visitors. A key of the tickets seals for six hours and opens for twelve, and is in memory only. Data in the first message
  of a returning visitor is not taken.
* Plain HTTP is never served on a public address. The plain listener is on `127.0.0.1` or `::1`, and a start with another
  address for it is refused. A public address is the HTTPS listener, and the redirect listener, which answers every
  request with a 308 to the same address on HTTPS for a host that the certificate names, and 421 for any other host.
* Every HTTPS answer says `Strict-Transport-Security: max-age=15552000`, while the certificate is one that another than itself vouches for.
* A certificate comes from a certificate authority, and the servers renew it by themselves (the next section), or it is a file
  that you have: `azproxy cert --proxy NAME --site HOST --cert FILE --key FILE`, or `--network NAME` for every server of a network. The pair is checked on this computer
  and again on the server, with the server's clock: the key must sign and the certificate's public key must check the
  signature, the certificate must be valid now and name a host, and the sizes must be inside the caps. A pair that does
  not load is never written. It is kept in `sites/HOST/tls/bundle.pem` of the state folder, mode 0600.
* Rotation: the loop that follows the place also reads the file again. A new certificate is served from the next
  handshake on; connections that are open keep theirs. A file that does not load leaves the old certificate serving, and
  `azproxy status` says why, how many days are left, and how many handshakes had a hybrid and how many a classical key
  exchange.

### The TLS provider is not audited

The provider is `rustls-rustcrypto-azul`, the owner's fork of the pure-Rust provider, the one `azdrive` and the mail core
use. Its README says that it is not audited and that its ML-KEM crate is not audited either. ring, the other provider in
the tree's lock, has classical groups only and is not part of this program (no `ring` and no `aws-lc` in
`cargo tree -p azlin-azproxy --no-default-features --features server`). Anyone who needs more than "not audited" puts a TLS front with an
audited provider in front of the plain listener and leaves azproxy on the loopback.

### Key exchange

The proxy reads the first message of the browser, which lists the key exchange groups it knows. A browser that lists a
hybrid post-quantum group (P-384 with ML-KEM-1024, or X25519 with ML-KEM-768) is served with one, even when it lists a
classical group first. The TLS layer alone would take the first group of the browser's list, so the proxy keeps two
server configs: one that knows the hybrid groups only, one that knows the classical groups. A browser that lists no
hybrid group gets a classical group, and `azproxy status` counts those. `install --tls-require-post-quantum` refuses such
a browser.

### HTTPS before there is a certificate

A site that has no certificate answers HTTPS with a self-signed pair of the server, `sites/HOST/tls/self-signed.pem` (mode 0600, an ES256
key, 397 days, made new 30 days before its end). The proxy makes it at its first look at the site, so a new server answers before the
name of the site is in DNS: behind a CDN that takes any certificate of the origin (Cloudflare in the mode Full) the site works at once; a
browser that comes directly warns. `azproxy status` says `self-signed` where it says `serving` for a certificate, `site list` says
`self-signed, no certificate yet`, and `deploy --acme` still orders. The first certificate that is put in place (`tls/bundle.pem`) takes
over at the next look, without a restart. While a site answers with a certificate that is its own issuer (this pair, or a file that was made
by hand) its answers have no `Strict-Transport-Security`: a CDN would hand that promise on to visitors for months.

### A certificate from a certificate authority (ACME)

`azproxy cert HOST --acme --network NAME --accept-terms` (or `--proxy NAME` for one server, or `--root DIR` for a proxy that runs
on this computer) asks a certificate authority for the certificate of HOST. The servers then ask and renew by themselves; this
computer is not needed again unless a server is added or the account is made new. It is the proof over HTTP (`http-01`, RFC 8555):
the authority fetches `http://HOST/.well-known/acme-challenge/TOKEN` on port 80, so the redirect listener must be on port 80
(`install --public`, or `--https-bind ADDRESS`, which has it by default), and HOST must point at the server.

* **One account key for the network.** This computer makes one ES256 key for the network (or the one server) and the authority, a
  file of mode 0600 in `<home>/acme/`, and sends it over ssh on the standard input (never as an argument) to
  the file of the same name (`account-ID-AUTHORITY.key`, with the id of the network: one that is founded again under an old name gets an account of its own) in `<state>/acme/` of every server, mode 0600 in a folder of mode 0700,
  owned by the service user. `sites/HOST/acme-account` names the account of the website, and the
  server answers and orders for a website with that one only: a server that was moved may still have the account of its earlier network. It is never printed
  or logged; `status` shows its thumbprint only. The key of each certificate is another key, made on the server that asks, new for
  every order, and it never leaves that server.
* **Any server can answer.** The authority may ask any server of the network, not the one that ordered. So every server answers
  every token for a host that has an `acme.txt` with `TOKEN.THUMBPRINT`: the thumbprint is the hash of the public account key. The
  answer is given for GET on that exact path only, for a token of at most 128 characters of `A-Z a-z 0-9 - _` (anything else is a
  404), with no cache header, and it echoes nothing of the request. Nothing is stored for a token. An answer is good only for
  the account that has this thumbprint.
* **One server orders for the network.** Let's Encrypt gives five certificates for one set of names in seven days, so the servers of a
  network do not each ask. The command picks the server that orders by a hash of the server names and the host (rendezvous hashing, in
  `orderer.rs`: the same pick on every run, and a server that leaves moves the work only when it was the one that ordered), asks that
  server, reads the certificate it got over ssh and puts it on the others as a certificate of theirs. The others are told which server
  orders (`sites/HOST/acme-orderer`) and ask the authority themselves only when they have no certificate once the hold has run out,
  and a week before the end of the one they hold when no newer one came. Run `cert HOST --acme --network NAME` again to bring a renewed
  certificate to the others.
* **Three steps, so that no server asks too early.** The command first asks every server (nothing is written) whether the name points at
  it, HTTPS is on and the redirect listener is on port 80 and taken by azproxy; a server that cannot is named, with the command that
  fixes it, and nothing is changed anywhere. Then every server gets the key, the thumbprint and the settings, and a hold file that
  keeps its first try back (it ends by itself after ten minutes, by the clock of that server). Then the hold is taken away
  server by server, and the command waits (`--wait`, 150 seconds unless said, at most 900) until each server has tried, and says what
  came of it: `issued`, `waiting for the CA's weekly limit`, or the words of the authority.
* **The terms and the contact.** The command shows the address of the terms of service and stops without `--accept-terms`. A contact
  address (`--email`) is optional, there is none unless you type one, and it is never read from a file or a setting.
* **Renewal.** A server renews when a third of the certificate's own lifetime is left (Let's Encrypt gives 90 days now, 64 days from
  2027-02-10 and 45 days from 2028-02-16), or in the window that the authority names when it offers renewal information (ARI,
  RFC 9773); the setting `renew-days` names a number of days instead (two thirds of the lifetime at most). The first try of the server that orders is spread over the renewal window
  (at most 14 days, by a hash of the server's own key and the host, never later than seven days before the end), so that servers do not
  ask in the same hour. A failed try waits 1, 2, 4, 8 and 16 hours, then a day. The old certificate serves until it ends, and a
  certificate is taken from the next handshake on, without a restart. A request to the authority has 30 seconds (its connection 10):
  one that gets no answer ends the try, and the log says which authority and what was waited for (`localhost:14000: waiting for the
  directory of the authority: no answer in 30 s`) after the line that says what was asked for; every try ends with a line, whether
  the certificate is in place, the authority refused it with its words, or it gave no answer.
* **Limits.** Let's Encrypt gives five certificates for one exact set of names in seven days (https://letsencrypt.org/docs/rate-limits/,
  read 2026-12-15). One server orders for a network; the others ask for themselves only when no newer one came a week before the end, each
  at a time of its own within a day. One that the authority refuses for the limit says `waiting for the CA's weekly limit`, uses the
  `Retry-After` of the authority and asks again by itself. The order of a renewal does not name the certificate it replaces, so it counts
  as any other. Before an order a server writes a file of the size of a certificate and takes it away again: on a full disk the authority
  is not asked, because a certificate that cannot be kept is lost with its key. `--staging` uses the staging service, says so, and gives
  certificates no browser trusts.
* **Status.** `azproxy status` shows the days left, the next try and the words of the authority on the line `cert note`, and
  `status --network NAME` and `site list` have a few words in each row: `renews by itself`, `WARNING: renewal failed 2 times`, `URGENT: ...` (a sixth of
  the lifetime or less is left, or there is no certificate).
* **A server that leaves.** A server that is taken out of a network still knows the account key. So the network gets a new account at that moment: the servers that
  stay get the new key, and the old account ends at the authority (`acme_change.rs`). The key goes from this computer to each server, never from one server to
  another, and only to a server that holds the newest server list. It does not matter which of your computers took the server out: the one that has the key
  compares the lists. `remove` deletes the key on the server. A token of a zone (`acme-dns.txt`) is on that server too:
  run `azproxy acme off HOST --proxy NAME` before it leaves, or make a new token at the DNS host and delete the old one.
* **When it orders.** When there is no certificate, with `--renew`, and when the one in place is not what is asked for: another name, proof,
  authority or token than before, a file that no authority gave (one made by hand that is its own issuer), or a last try that failed. New
  settings or a new token take the waits of the old tries away. The same command again orders nothing. A request stays on the server
  (`state/acme-now`, and `state/acme-open` once the proxy has asked) until the certificate that belongs to it is in place: after a failed try
  or a limit it is tried again after the wait, and after a restart at once, whatever the certificate in place has left. The command ends with 0 only when
  every server has the certificate that was asked for; a wait for the weekly limit without it is status 75.
* **Several names.** `--name NAME`, once for each, adds further names to the certificate (16 at most): other hosts, or a wildcard
  (`--name '*.example.org'`, with the proof over DNS). A name stays until `azproxy acme off HOST`, after which the command starts afresh: a
  site whose name was dropped would keep its certificate for weeks and then have none. A name that is only on some of the servers of a
  network is not taken over by itself: the command stops and names the server, because a server that was broken into could ask in that way
  for the key of a site that is on another one. Type the name (`--name`) when it is yours. A name that a wildcard among them covers is left out of the order, as authorities
  ask. With the proof over HTTP every further name must be a site of the server, because it answers for its sites only. The certificate
  goes to every other site of the server that it names and that has none that serves, and to that site again with every renewal
  (`tls/from` there names the host it came from and the SHA-256 of the file, so a file that a person puts there later is told apart). A site that is kept by ACME itself, or that was given a certificate by hand, keeps its own.
* **The proof over DNS (`dns-01`).** For a wildcard, and for a server whose port 80 the authority does not reach. With
  `--dns-01 cloudflare --token - < FILE` the servers write the text record `_acme-challenge.HOST` through the API of Cloudflare, at the
  first order and at every renewal, wait `--dns-wait` seconds and delete it again; no other record is read or changed. The token goes the
  way of the account key, over ssh on the standard input, to `sites/HOST/acme-dns.txt` of every server (mode 0600): make one with the
  permission Zone DNS Edit for this one zone, because whoever reads that file on the server can change the zone. This computer keeps no copy.
  The command first reads what every server has for HOST. Run again without the flags, from this computer or another one, it keeps the
  proof, the names and the token that are there; a server that joined later and has no token is named. Servers of a network that ask at
  one time may be given the same proof by the authority: a record that stands there already is taken as it is, the server that made it
  takes it away, and what a proxy that was stopped in the middle left there is deleted by a later order, a day later or more. For another DNS host,
  `--dns-hook COMMAND` runs `COMMAND present HOST VALUE` and `COMMAND cleanup HOST VALUE`: with `--root DIR` the proxy runs it itself at
  every renewal (its variables are in the same file); for servers it runs on this computer, the certificate is a file on them, and the
  command has to be run again before it ends.
* **Off.** `azproxy acme off HOST --network NAME` (or `--proxy`, `--root`) deletes the settings, the token and the state of the tries on
  every server. The certificate in place serves until it ends. The account key stays, for the other sites.
* **Post-quantum.** The connection to the directory of the authority is the one connection of azproxy that may use a classical key
  exchange group, because the authority takes no hybrid group; it is the host of the directory and no other, and each use is one
  line in the log. Everything else is hybrid or refused.
* **Tests.** The tests run a certificate authority of their own in the process (`ca_test.rs`). `smoke-acme.sh` runs Pebble (the test
  authority of the ACME working group, pinned by its SHA-256, downloaded on the runner only) against two servers on `127.0.0.1` and
  `127.0.0.2`: issue, renewal with the key of the account unchanged, `acme off`, and the messages for a wrong port, a taken port and a name that does not
  point at the server. `smoke-acme.sh --here PROGRAM` runs Pebble against one proxy as an ordinary user, on ports of the loopback: the
  self-signed pair, a renewal that nobody asks for, a wildcard over DNS and its renewal, `acme off`, and the read tools of `azproxy mcp`;
  then two servers of a network over an sshd of that user, with the commands of the owner's computer.
  A real authority is never asked from a test.

## An AI agent (`azproxy mcp`)

`azproxy mcp` gives an agent program six tools over stdin and stdout (the Model Context Protocol, through `libs/agent-kit`): the list of
the sites, the state of the servers, the versions of a site, a deploy that stays staged, a share of the visitors, and the way back. For
Claude Code: `claude mcp add azproxy -- azproxy mcp`; for the proxy of this computer alone: `azproxy mcp --root DIR`.

Each tool runs the verb that a person would type (`site list`, `status`, `site show`, `deploy PATH --percent 0`, `deploy --percent N`,
`rollback`) with the keys of this computer, so it has the same checks and the same refusals. The three that change something answer a call
without `confirm: true` with one sentence that names the effect, and change nothing. An answer is cut at 8,000 bytes, a message at 1 MiB.
No tool prints a key, a token or a preview link, confirms the host key of a server, installs or removes. The first version of a new site
goes live at once, as it does from the command line, and the tool says so before it does it.

## The owner's key

The keys that sign a page and open it again are one entry of the system keyring: service `io.azlin.azproxy`, item
`owner-key`, the text of the key file (versioned by its first line and its suite number). AzDrive reads the same
entry. The entry is there in a build with the cargo feature `desktop` (or `keyring`); the build for a server never has it, and it
is not on by default. Without it, or on a computer whose system says it has no keyring,
the keys are the file `owner.key` in the folder of azproxy (mode 0600), as before.

Only `package`, `deploy` of a folder and `connect` (which pins the owner key) reach for the key. The program makes its keyring at start behind a gate that
is open for those commands and closed for every other one, and it makes its first call when a command needs the key.
A file of the first version moves into the keyring once: the keys are put there, read back and compared, and only then
is the file removed, with one line on the error output. A keyring that does not give the keys back leaves the file. A
keyring and a file that hold different keys stop the command and change nothing.

The release build for the owner's desktop (macOS, Windows, a Linux desktop) has the feature `desktop`: `install` and the
keyring, with azul linked into the program (`keyring-static`), one file with nothing beside it. `build-release.sh OUT_DIR`
makes it for this computer, named for `make-manifest.sh`. So the command line and AzWorkspace on one computer use the same
entry: AzWorkspace reads `io.azlin.azproxy`/`owner-key` and `control-key` too, and moves `owner.key` and `control.key` of the
folder of azproxy into the keyring the same way. On Windows it is made without the feature `server`: `serve`, `sync` and the other
commands of a server answer there that they run on Linux (`not-on-windows`). The build for a server is made with `--no-default-features --features server`, its keys files
(`build-servers.sh` does that). `keyring` (azul linked at run time, `AZ_LINK_PATH`) is for the tests
below. Neither is a default feature: a default feature would link azul into `cargo test -p azlin-azproxy`.

The feature has been compiled on a runner (`cargo check --features keyring`). Its two tests (`keychain_test.rs`, behind
`#[cfg(feature = "keyring")]`) run in one runner step only: `cargo build -p azul-dll --features build-dll` (with the
generated code), then `AZ_LINK_PATH=<folder of libazul> cargo test -p azlin-azproxy --features keyring --lib keychain`.
That step does not use the system keyring. It makes the keyring of the system and never asks it: no entry is read or
written. It also shows that a command that needs no key gets the keyring behind a closed gate, which turns every call away
before the system is asked. The other tests use a keyring in memory, which is not the system keyring. What the system
keyring does (its prompt, its entry) is untested until `azproxy package` runs with this build on a computer that has one.

## The program for a server

`install` copies `azproxy-<triple>` (a static musl build, keys in files) to the server: the file `--binary` names, else the one
beside this program, else the one of the signed manifest of the release. `update` always takes the one of the manifest. That manifest is the one of the install
scripts: `<source>/azproxy/manifest` and `manifest.sig` (the source is `AZLIN_INSTALL_SOURCE`, else `https://tools.azlin.io/install`),
signed by the release key under `azlin-install-manifest v1`, suite 3. Its line `file server-x86_64-linux NAME SHA256 SIZE` (or
`server-aarch64-linux`) names the program; its size and SHA-256 are checked, and it is kept in `programs/` of the folder of
azproxy while the manifest names the same SHA-256. The release key is the one the program was built with
(`AZPROXY_RELEASE_PUBLIC_KEY`); a build without one fetches nothing. `build-release.sh` builds both server programs beside the
desktop program, named for `make-manifest.sh` (`server-x86_64-linux=...`, `server-aarch64-linux=...`).

## The record of a proxy

`azproxy connect` keeps one file per proxy in the folder of azproxy on this computer (`proxies/NAME`). The lines are in a
fixed order: `azproxy-record 1`, `login`, `ssh-port`, `key`, `bind`, `port`, `bridge-public`, `version`, `link`, then, when there
are any, `object`, `drive`, `publisher` and `instance`.

`object` is the file the proxy follows (or the address of a public link). `drive` says in which drive that object is:
`bucket ENDPOINT NAME` for an S3 bucket (the endpoint in lower case, without a closing `/`), or `folder HOST PATH` for a
folder (`localhost` for any address of the computer the program runs on). The line makes a wrong drive impossible to use
by accident. A program that puts a file there compares the line with its own drives. `/deploy` of AzDrive puts the page into
the drive of AzDrive that has this identity and into no drive that only has the same name. It names the drive it used in its
message. It refuses, and puts nothing anywhere, when the record has no `drive` line (written before the line existed:
connect again), when AzDrive has no such drive (a folder of the server is not a folder of this computer), and when the
only such drive is encrypted (a proxy reads plain files). A bucket without the encryption gets an upload of the one file.

The record belongs to a proxy, not to a site: the last `connect` for a proxy wins. When several proxies are installed,
`/deploy NAME` names one.

## Signed records (the first part of the control plane)

After the install the owner changes a proxy with signed records, not with ssh. This part reads, checks and applies a
bundle of them. It does not fetch anything yet.

A record is one line of strict JSON, signed with the owner's control key (suite 3: Ed25519 and ML-DSA-87 together, through
the signature role of `azlin-crypto`). A bundle is the file `azproxy-records 1`, then each record followed by its line
`sig HEX`. The signature covers the bytes of the line, and a line that is not written in the one way a record is written
is refused. Every record names the proxy it is for (the fingerprint of the key of the proxy), a counter `seq` and the
time it was issued.

* `azproxy trust KEYFILE` (on the server) sets the one owner key a proxy takes records from. Another key is refused unless
  `--replace` is given.
* `azproxy apply FILE` (on the server) checks each record: the signature, the proxy, the counter, the date (at most a
  day ahead) and its age (see below). A record that fails a check leaves the proxy as it was and keeps its counter, and the others go
  on. Exit status 0 when every record was applied or was applied before, 2 when one was refused.
* A `page` record with state `removed` moves the folder of the site to `sites/.removed/HOST-TIME`. Nothing is deleted
  but the token of its DNS zone (`acme-dns.txt`): the proxy does that within seconds, or when it starts.
  The proxy stops serving the site within a second. A site that is not there is taken away already.
* A `proxy` record writes the settings of `limits.txt`. They are read when the proxy starts again: over the built-in
  settings and the settings file, under the `--limit` flags of the person at the server. Each setting is checked the way a
  flag is, and a record with one bad setting is refused whole. The next `proxy` record replaces the settings, it does not
  add to them.

The counters are kept in `control/seen.txt`. There is one for the proxy and one for each site, so a bundle with a record
for each of two sites is taken whole (the design said one counter for each kind; that would refuse the second site).
A damaged counter file stops every record. A new empty file would take old records again, so the program never makes one.

### The owner's side

The owner makes the records on the computer that installed the proxy.

* `azproxy control-key` prints the public half of the control key, and makes the key at the first run. The secret half is
  an entry of the keyring (service `io.azlin.azproxy`, item `control-key`) in a build with the `keyring` feature, and the
  file `control.key` (mode 0600) in the folder of azproxy otherwise, or when the system has no keyring. It is never
  printed. `azproxy install` makes the key if there is none and gives the public half to the proxy, which takes it as the
  only key it takes records from. A proxy that has another owner key keeps it, and `install` says so; to change the owner
  on purpose, run `azproxy trust KEYFILE --replace` on the server.
* `azproxy site remove HOST (--proxy NAME | --root DIR) [--out FILE] [--yes]` lists what each server has of the site, signs a removal and sends it. The
  versions, the files of the app and its own keys stay on the server; the certificate and the passwords of other services are deleted. It asks once
  before it does anything, and not at all with `--yes`. Without a terminal and without `--yes` it does nothing.
* `azproxy set NAME=VALUE... (--proxy NAME | --root DIR) [--out FILE] [--no-restart]` signs the settings and sends them.
  Each value is checked here as the proxy checks it, and again on the server. The record holds the settings whole: a
  setting that is not named is at its built-in value. After the settings are applied the service is restarted, unless
  `--no-restart` is given.
* `--proxy NAME` sends the bundle over ssh (the host key is checked first, as for every command). The bundle travels in the
  script on the standard input, so it is in no argument list and no file is made on either computer. The script runs
  `azproxy apply` as the user the proxy runs as. `--root DIR` applies it to a proxy of this computer. `--out FILE` writes
  the bundle and sends nothing: give the file to the server by any means and run `azproxy apply FILE` there.
* The counter of a record is the time now, or one above the last one issued for the same counter, whichever is more. The
  last ones are in `issued/FINGERPRINT.txt` in the folder of azproxy, written before the bundle leaves.
* A record is valid for the setting `record-days` of the proxy (from 1 to 366, default 30) after it was issued. An older
  record is refused as `record-expired`; the line names the record (`page:HOST seq N`), its age and the setting, and the
  owner signs it again. A record that was applied already stays `record-replayed`, whatever its age, so a bundle that is
  made again with the records of before is no error. `--valid-days N` (on `deploy`, `site`, `rollback` and `set`)
  gives the signed records an end of their own, from 1 to 366 days from now, in the member `until` right after `issued`.
  The end is signed with the record. A proxy of an older version refuses such a record as `record-malformed`, so a record
  with an end is applied by a proxy that reads the end; the command says so when it signs one.

### The pull of a control link

The owner publishes a bundle at a public link, the same kind of link a page has. The proxy follows it:

* `azproxy control-link LINK (--proxy NAME | --root DIR)` ties the proxy to the link (`--remove` unties it). The link has no
  `#pk`: records are taken from the owner key the proxy was given.
* The proxy asks the link every `poll-seconds` with the ETag of the last bundle (an answer 304 costs one small request),
  with the same fetch code as the page link, and hands a new bundle to `apply`. The wait doubles up to `backoff-seconds`
  while the link cannot be reached. The bundle is at most 256 KiB; a bundle that is bigger is refused with its size.
* A record that was applied before is no error: a bundle that is made again holds the records of before. `apply` says
  "already applied" for them and its exit status stays 0.
* `--out FILE` of `site remove` and `set` adds the new records to the file that is there (the oldest go when the file
  is full), so that a proxy that was offline takes what it missed. A file of records is for one proxy.
* New settings are read when the proxy starts. A bundle that changes them ends the running proxy with status 75, and
  the service manager starts it again (the unit has `Restart=on-failure` and waits a second). A proxy that was started
  without a service manager is started again by the process above it.
* `azproxy status` has a line `control` with the link and how the last look went. A bundle that was refused as a whole is
  not asked for again until it changes, except when the proxy has no owner key yet: the key that comes later must take it.

What is rough: the records at a public link are not sealed (the settings in them can be read by anyone with the link); a
record dated more than a day ahead of the clock of the proxy is refused and the bundle is not asked for again until it
changes; there is no signed status that goes back to the owner.

Not built yet: sealing a record to the key of the proxy, the record kind `keys`, the page states `live` and `paused`, a key
export for the control key (the backup of the owner key has the same gap), and a check that the proxy is healthy after
the restart.

## What is not here yet

* The rest of the control plane (the pull of a control link).
* The proof over TLS (`tls-alpn-01`). The handshake of that challenge names the host and not the token, so the server that ordered is the
  only one that could answer, and the authority may ask any server of a network; the header of `acme.rs` says where it would go.
* A DNS host other than Cloudflare that the servers write to by themselves (`--dns-hook` with `--root` covers a proxy of this computer).
* The certificate and key in the secrets store (`libs/azlin-secrets`); today they are a 0600 file in the state folder.
* A signed self-update.

## Tests

`cargo test -p azlin-azproxy` (and `--no-default-features --features server` for the program that runs on a server). `smoke.sh` runs the
whole flow against the sshd of a CI runner: install, package, connect, serve, update, HTTPS with a rotation, a public
link through the simulator, a deploy of a file, and a second site with its own page and certificate. `smoke-acme.sh` runs the certificate from an
authority (Pebble) on two servers, issue and renewal, and with `--here` as an ordinary user on one. `smoke-network.sh` runs a network
of two proxies on one server (the first and an instance) with three sites against the same sshd. Runners only.
`smoke-rollout.sh` runs a rollout over two proxies (staged mode, shares of 5 and 50 percent, a preview, counted versions,
`deploy --percent` and `rollback` without numbers) and `smoke-verbs.sh` the verbs of the list (`discover`, `announce`, `remove`). Also runners
only.
`smoke-network-three.py PROGRAM OUT` runs a network of three servers as an ordinary user on one Linux computer: one is off for a while, is killed
while it reads a file, is taken out, moves to a second network. With `--server` it does the same with servers of yours.

To prove azproxy on a real server, x86-64 or ARM, `azproxy-on-host.sh USER@HOST [KEY-FILE]` installs it with the app runner,
deploys a page and a PHP app, rolls a version out and back, starts the services again and takes everything off. It checks that
every program there is one for the processor, and that the kernel refused no call of the apps. With `MEMORY_WASM` it also runs
`memory_app.c`, an app that shares memory with its child processes. The server is changed for real, so use a new one.

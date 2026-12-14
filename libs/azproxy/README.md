# azproxy

The mini PageProxy. Two builds of one program. The one for your computer installs the other on a server over ssh (`azproxy
install`): the server build is a separate file, made with `--no-default-features` for a static Linux target (musl), and
the install copies that file; it does not copy itself. The server build follows a public link (a `.sdt` file) for each
site, and serves the newest verified version of each file as static pages, over HTTPS. A file can also be put on it by
hand. One proxy serves many sites, each by its host.

Run `azproxy help` for the commands and `azproxy help limits` for every cap and how to change it. The format it reads is
in `libs/sdt` (`CUT.md` says which part of the specification this version has).

## Sites

A proxy serves many sites, each by its host (`pages.example.org`). Every site has a folder of its own:

```text
/var/lib/azproxy/
  bridge.key                  the key of the proxy, one for all sites, mode 0600
  sites/
    pages.example.org/
      place.txt, drive.json   what the site follows
      state/                  the status, the live version, the publisher, the certificate status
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
* Memory: the setting `memory-mb` (256 by default) is shared among `sites`, so the share of a site is `memory-mb / sites`
  and the shares never add up to more than the total. A file whose index would not fit the share is refused with the two
  settings in the sentence. Both numbers are estimates, not measurements (a row of the index is counted as 192 bytes).
* A proxy of the first version kept its files in the state folder itself. When the new version starts and finds them, it
  moves them into `sites/HOST/`, where HOST is the first name of the old certificate (or `localhost` when there was none).
  The move is one rename for each item and can be run again after it was cut short.

## More than one proxy on a server

A server runs one proxy with the names azproxy has always used: the service `azproxy.service`, the user `azproxy`, the
state folder `/var/lib/azproxy` and the settings file `/etc/azproxy/azproxy.conf`. A second proxy on the same server is an
instance:

```text
azproxy install --ssh root@pages.example.org --key ~/.ssh/id_ed25519 --instance two --port 8081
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
  (`connect`, `follow`, `push`, `cert`, `status`, `set`, `site remove`, `control-link`), so `--proxy NAME` is all that is
  typed. Without `--instance` nothing changes: the names are the old ones, and the unit text is the same bytes.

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

One program writes at a time. A write takes the file `lock` of the folder (made with `create_new`; it names the process, when
that process started, and the program). A lock whose process is gone, or whose pid another process has now, is taken over. A
lock whose process is alive is waited on for 5 seconds, then the program stops with one line, `the folder is in use by PROGRAM
(process N); try again`, and exit code 75. The networks, the records of the proxies, the servers and the host keys are written under it.

## Networks

A network is a name for proxies that get the same pages. It is a file on the owner's computer, `networks/NAME` in the
folder of azproxy. AzWorkspace reads and writes the same file through the library of this program. The `/deploy` of AzDrive
puts a page on one proxy, the one of its record in `proxies/NAME`, and does not read the networks:

```text
azproxy network create main one two
azproxy deploy ./site --site pages.example.org
azproxy status --network main
```

* `deploy` needs the folder and, the first time, the site. With one network the network is not said, and the folder is
  remembered for the site (`folders/HOST.txt` in the folder of azproxy), so the next time `azproxy deploy ./site` is all.
  The first version goes live at once; after it the site is in the mode `staged`, so a new version is kept on every server
  until `rollout` names who sees it, and the version that is live keeps answering. `site mode HOST auto` turns that off for
  the site. Without `--out` the file is kept in the folder of azproxy (`builds/HOST.sdt`).
* A site counts its versions: 1, 2, 3 (a deploy takes one more than the highest that this computer built or that a server
  holds). `azproxy rollout 5`, `azproxy preview` and `azproxy rollback` need no numbers when they are run in the folder
  that was deployed: the servers say which version is staged and which is live, so a version that CI or another computer
  built can be rolled out too. `rollback` puts everybody back on the version before; the new one stays on the servers.
* One file, one key slot for each proxy. A page that is packaged for a network is sealed to the key of every proxy of it and
  to the key of the owner. Each proxy opens the file with its own key. No key is shared: the secret half of the key of a
  proxy stays on its server.
* A network has at most 15 proxies. A file has 16 key slots and one is the owner's. The limit is the format's, not a
  setting, and a sentence says so when it is passed.
* The proxies do not talk to each other. Each one follows the same public link on its own, or gets the same file by push. A
  new file reaches them within `poll-seconds` of each other, not at one moment. Each proxy switches at once and whole, so a
  visitor sees one version at a time from one proxy. Two proxies may show two versions for up to that long.
* The id of a site is kept for the network and the host (`network-sites/NAME@HOST`), so every proxy takes the file as the
  same site.
* `follow`, `push` and `status` with `--network NAME` do it for each proxy, one after the other. A proxy that fails is a
  line on the error output and the others go on. The last line says how many did it, and the exit status is the one of the
  first failure.
* `network remove NAME PROXY` takes a proxy out and raises the epoch of the network. The next file of each site is sealed
  under a new file key, which that proxy cannot derive. It keeps the files it has and still answers with them. Take the
  site off it with `azproxy site remove HOST --proxy PROXY`.
* `network add NAME PROXY` does not change the epoch. A file that was packaged before has no key slot for the new proxy, so
  package the sites again.
* A key slot is sealed to the key of a proxy with the `seal` role of `azlin-crypto`, suite 3: P-384 and ML-KEM-1024
  together. The key of a proxy is 1,665 bytes (3,330 hexadecimal digits) and a slot is 1,792 bytes, so the head of a file
  grows with the number of proxies: 4 KiB for one or two, 8 KiB for three or four, 32 KiB for sixteen. A file is made in
  one suite, and the keys of the owner and of every proxy must be of it. A mix is refused with a sentence that says what to
  do. `keygen` announces the key of a proxy of the first version under suite 3 and needs no new key, so installing that
  proxy again is enough. Suite 1 stays for the test fixtures and for files that a proxy still opens (see `libs/sdt/CUT.md`).

## A public link

```text
azproxy follow 'https://drive.azlin.io/l/abcdefghijkl#pk=<64 hexadecimal digits>' --proxy NAME --site HOST
```

The part after the `#` is the id of the publisher: 64 hexadecimal digits, the hash of the public keys that sign the page.
`azproxy package` prints it. The proxy keeps it and takes only files that this publisher signed. The part after the `#` is
never sent to the server.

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

`azproxy push FILE.sdt --proxy NAME --site HOST` puts a file on the proxy by hand, over ssh, through the same checks, and the
proxy switches to it within a second. The next look at the link then sees an older file and refuses it, so push is for a
page that has no link, or for the hour in which the link is down. `azproxy accept FILE` is the part that runs on the server.
A push and the look at the link may meet: the file with the higher version wins, a lock around the switch keeps the live
version whole, and a folder that is still being decoded is not pruned (a test pushes twelve versions while the proxy polls).

`link_sim.rs` is a simulator of the endpoint, written from RFC 9110 (conditional requests, `ETag`, `Range`, `206`, `304`,
`412`, `416`) and from the storage design (`/l/<id or slug>`). Its seven known deviations from the real server are at the
top of the file: for example no TLS, the answer for a paused link is a guess, and the real `ETag` may be a version id.
The tests and the smoke test run against the simulator, not against `drive.azlin.io`, which does not exist yet.

## HTTPS

* TLS 1.3 only. No TLS 1.2. HTTP/1.1 only.
* Plain HTTP is never served on a public address. The plain listener is on `127.0.0.1` or `::1`, and a start with another
  address for it is refused. A public address is the HTTPS listener, and the redirect listener, which answers every
  request with a 308 to the same address on HTTPS for a host that the certificate names, and 421 for any other host.
* Every HTTPS answer says `Strict-Transport-Security: max-age=15552000`.
* A certificate is a file you give it (`azproxy cert --proxy NAME --site HOST --cert FILE --key FILE`, or `--network NAME` for every
  proxy of a network), or one that a certificate authority issues over ACME (`--acme`, below). Either way the pair is checked on this computer
  and again on the server, with the server's clock: the key must sign and the certificate's public key must check the
  signature, the certificate must be valid now and name a host, and the sizes must be inside the caps. A pair that does
  not load is never written. It is kept in `sites/HOST/tls/bundle.pem` of the state folder, mode 0600.
* Rotation: the loop that follows the place also reads the file again. A new certificate is served from the next
  handshake on; connections that are open keep theirs. A file that does not load leaves the old certificate serving, and
  `azproxy status` says why, how many days are left, and how many handshakes had a hybrid and how many a classical key
  exchange.

### A certificate from a certificate authority (ACME)

```
azproxy cert --network main --site pages.example.org --acme --dns-hook ./set-txt.sh --email me@example.org --agree-terms
```

This computer asks the authority (Let's Encrypt, unless `--acme-directory URL` says another; the words `letsencrypt` and
`letsencrypt-staging` are short for its two services) for a certificate for the host `--site` names, proves the host with the
DNS-01 challenge of RFC 8555, and sends the pair to every proxy of the network (or to `--proxy NAME`, or to a state folder with
`--root DIR`) the way a certificate from a file goes. The proxies do nothing different: they see a bundle that passes the checks.

* **The proof.** The authority gives a token. This program puts `SHA-256(token + "." + thumbprint of the account key)` as base64url in a text record
  `_acme-challenge.HOST`, and it does that by running your own program: `COMMAND present HOST VALUE` before the authority is told to
  look, `COMMAND cleanup HOST VALUE` after, whether the proof worked or not. `COMMAND` is started as it is, without a shell; HOST was
  checked to be a host name (lower case letters, digits, `-` and `.`, with a dot, not an address) and VALUE is text this program made. It
  has 120 seconds; it is stopped and the failure says so when it does not end. `--dns-wait SECONDS` (30 by default, 900 at most) is the
  time between the end of `present` and the authority's look, for a zone that shows a new record late. A host whose zone you cannot
  change by a program is not served by this: only DNS-01 is built (so a wildcard name is not asked for).
* **Terms.** An authority that has terms of service stops the command until you add `--agree-terms`; the failure prints their address.
  `--email ADDRESS` is the contact of the account.
* **The keys.** The account key is an ES256 key (ECDSA on P-256 with SHA-256), because the authority fixes it: RFC 8555 names no other
  algorithm that every authority takes. It is made once for each authority and kept in `<home>/acme/account-AUTHORITY.key`. The key
  of the certificate is another ES256 key, made new for each certificate (a certificate for browsers is classical, whatever else the
  proxy keeps). Both come from `azlin-crypto` (the suite `compat-acme-es256`, 0x8006), which also fixes the nonce of a signature with
  RFC 6979. Key files are PEM text (PKCS#8), mode 0600 in a folder of mode 0700; a key file that others can read is not used. No key is
  printed or logged, in any failure either. The chain and the key of the last certificate are kept in
  `<home>/acme/certificate-HOST.pem` (mode 0600), so that a run that did not reach every proxy can be run again.
* **Again.** A certificate that was asked for before and has 30 days or more left is put on the proxies again and the authority is not
  asked (`--renew` asks anyway). One that has fewer days left, or none that fits, is asked for as new. A certificate that would not
  serve (it names another host, the key is not its key, it has run out) is not kept.
* **The way to the authority.** HTTPS with the hybrid post-quantum key exchange groups first, like every request of this program. An
  authority that takes none of them is refused with its name and the groups; `--acme-classical` then allows a classical group for that
  one host (logged at each use). `--acme-trust FILE` trusts the root certificates in FILE instead of the usual roots, for a test
  authority of your own.
* **Not built.** Renewal without a person (run the command again before the certificate runs out; `azproxy status` says the days left),
  other challenges, wildcards, more than one name in a certificate, revocation, change of the account key, external account binding.

The tests use an authority that is made in them (`acme_test.rs`: it checks the JWS of every request, the nonces, the account, the
terms, the record in its zone and the certificate request), and `smoke-acme.sh` uses Pebble, the test authority of the Let's Encrypt
project, with its DNS server for the record, on a CI runner. Pebble is downloaded there and checked against its SHA-256. A real
authority is never asked by a test.

### The TLS provider is not audited

The provider is `rustls-rustcrypto-azul`, the owner's fork of the pure-Rust provider, the one `azdrive` and the mail core
use. Its README says that it is not audited and that its ML-KEM crate is not audited either. ring, the other provider in
the tree's lock, has classical groups only and is not part of this program (no `ring` and no `aws-lc` in
`cargo tree -p azlin-azproxy --no-default-features`). Anyone who needs more than "not audited" puts a TLS front with an
audited provider in front of the plain listener and leaves azproxy on the loopback.

### Key exchange

The proxy reads the first message of the browser, which lists the key exchange groups it knows. A browser that lists a
hybrid post-quantum group (P-384 with ML-KEM-1024, or X25519 with ML-KEM-768) is served with one, even when it lists a
classical group first. The TLS layer alone would take the first group of the browser's list, so the proxy keeps two
server configs: one that knows the hybrid groups only, one that knows the classical groups. A browser that lists no
hybrid group gets a classical group, and `azproxy status` counts those. `install --tls-require-post-quantum` refuses such
a browser.

## The owner's key

The keys that sign a page and open it again are one entry of the system keyring: service `io.azlin.azproxy`, item
`owner-key`, the text of the key file (versioned by its first line and its suite number). AzDrive reads the same
entry. The entry is there in a build with the cargo feature `keyring`; that feature links libazul, so the build for a
server never has it, and it is not on by default. Without it, or on a computer whose system says it has no keyring,
the keys are the file `owner.key` in the folder of azproxy (mode 0600), as before.

Only `package` and `connect --pin-owner` reach for the key. The program makes its keyring at start behind a gate that
is open for those two commands and closed for every other one, and it calls nothing until a command needs the key.
A file of the first version moves into the keyring once: the keys are put there, read back and compared, and only then
is the file removed, with one line on the error output. A keyring that does not give the keys back leaves the file. A
keyring and a file that hold different keys stop the command and change nothing.

The build for the owner is `cargo build -p azlin-azproxy --release --features keyring`. The build for a server stays
`--no-default-features` (`libs/deliver/build-server-binaries.sh` does that). `keyring` is not a default feature: a default
feature would link libazul into `cargo test -p azlin-azproxy` of the workflow `server-tools.yml`, and that runner has none.

The feature has been compiled on a runner (`cargo check --features keyring`). Its two tests (`keychain_test.rs`, behind
`#[cfg(feature = "keyring")]`) run in one runner step only: `cargo build -p azul-dll --features build-dll` (with the
generated code), then `AZ_LINK_PATH=<folder of libazul> cargo test -p azlin-azproxy --features keyring --lib keychain`.
That step does not use the system keyring. It makes the keyring of the system and never asks it: no entry is read or
written. It also shows that a command that needs no key gets the keyring behind a closed gate, which turns every call away
before the system is asked. The other tests use a keyring in memory, which is not the system keyring. What the system
keyring does (its prompt, its entry) is untested until `azproxy package` runs with this build on a computer that has one.

## The record of a proxy

`azproxy connect` keeps one file per proxy in the folder of azproxy on this computer (`proxies/NAME`). The lines are in a
fixed order: `azproxy-record 1`, `login`, `ssh-port`, `key`, `bind`, `port`, `bridge-public`, `version`, then, when there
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
* `azproxy apply FILE` (on the server) checks each record: the signature, the proxy, the counter and the date (at most a
  day ahead). A record that fails a check changes nothing, takes no counter, and the others go on. Exit status 0 when
  every record was applied or was applied before, 2 when one was refused.
* A `page` record with state `removed` moves the folder of the site to `sites/.removed/HOST-TIME`. Nothing is deleted.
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
* `azproxy site remove HOST (--proxy NAME | --root DIR) [--out FILE] [--yes]` signs a removal and sends it. It asks once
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
  the service manager starts it again (the unit has `Restart=on-failure` and waits 5 seconds). A proxy that was started
  without a service manager has to be started again by hand.
* `azproxy status` has a line `control` with the link and how the last look went. A bundle that was refused as a whole is
  not asked for again until it changes, except when the proxy has no owner key yet: the key that comes later must take it.

What is rough: the records at a public link are not sealed (the settings in them can be read by anyone with the link); a
record dated more than a day ahead of the clock of the proxy is refused and the bundle is not asked for again until it
changes; there is no signed status that goes back to the owner.

Not built yet: sealing a record to the key of the proxy, the record kind `keys`, the page states `live` and `paused`, a key
export for the control key (the backup of the owner key has the same gap), and a check that the proxy is healthy after
the restart.

## What is not here yet

* The rest of the control plane (the pull of a control link, and uninstall), and an
  optimisation of the pages.
* The renewal of an ACME certificate by itself (a person runs `cert --acme` again), other challenges than DNS-01, wildcards, revocation.
* The certificate and key in the secrets store (`libs/azlin-secrets`); today they are a 0600 file in the state folder.
* The pinned publisher and the exchange of keys at install: the proxy takes the first publisher it sees unless one is
  pinned.
* A signed self-update.

## Tests

`cargo test -p azlin-azproxy` (and `--no-default-features` for the program that runs on a server). `smoke.sh` runs the
whole flow against the sshd of a CI runner: install, package, connect, serve, update, HTTPS with a rotation, a public
link through the simulator, a push, and a second site with its own page and certificate. `smoke-network.sh` runs a network
of two proxies on one server (the first and an instance) with three sites against the same sshd. Runners only.
`smoke-rollout.sh` runs a rollout over two proxies (staged mode, shares of 5 and 50 percent, a preview, counted versions, `rollout` and
`rollback` without numbers) and `smoke-verbs.sh` the verbs of the list (`update`, `discover`, `announce`, `remove`).
`smoke-acme.sh` asks Pebble (the test authority of Let's Encrypt, downloaded there and checked against its SHA-256) for a certificate
with a DNS-01 proof, puts it on two proxies, and checks it with a client that trusts the root of Pebble. Also runners only.

To try azproxy on a Linux computer of your own, `azproxy-on-host.sh USER@HOST [KEY-FILE]` installs it, deploys a page twice,
rolls the second version out and back, and takes azproxy off again. The computer is changed for real, so use a new virtual
machine.

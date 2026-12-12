# azproxy

The mini PageProxy. One program that installs itself on a server over ssh, follows one place of a drive (a `.sdt` file),
and serves the newest verified version of that file as static pages, over HTTPS.

Run `azproxy help` for the commands and `azproxy help limits` for every cap and how to change it. The format it reads is
in `libs/sdt` (`CUT.md` says which part of the specification this version has).

## HTTPS

* TLS 1.3 only. No TLS 1.2. HTTP/1.1 only.
* Plain HTTP is never served on a public address. The plain listener is on `127.0.0.1` or `::1`, and a start with another
  address for it is refused. A public address is the HTTPS listener, and the redirect listener, which answers every
  request with a 308 to the same address on HTTPS for a host that the certificate names, and 421 for any other host.
* Every HTTPS answer says `Strict-Transport-Security: max-age=15552000`.
* A certificate is a file today: `azproxy cert --proxy NAME --cert FILE --key FILE`. The pair is checked on this computer
  and again on the server, with the server's clock: the key must sign and the certificate's public key must check the
  signature, the certificate must be valid now and name a host, and the sizes must be inside the caps. A pair that does
  not load is never written. It is kept in `tls/bundle.pem` of the state folder, mode 0600.
* Rotation: the loop that follows the place also reads the file again. A new certificate is served from the next
  handshake on; connections that are open keep theirs. A file that does not load leaves the old certificate serving, and
  `azproxy status` says why, how many days are left, and how many handshakes had a hybrid and how many a classical key
  exchange.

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

## What is not here yet

* Certificates from a certificate authority over ACME (a certificate is a file you give it).
* The certificate and key in the secrets store (`libs/azlin-secrets`); today they are a 0600 file in the state folder.
* The key of the owner in the keyring, the pinned publisher and the exchange of keys at install: the owner key is a file
  on the owner's computer, and the proxy takes the first publisher it sees unless one is pinned.
* A signed self-update.

## Tests

`cargo test -p azlin-azproxy` (and `--no-default-features` for the program that runs on a server). `smoke.sh` runs the
whole flow against the sshd of a CI runner: install, package, connect, serve, update, HTTPS with a rotation. Runners only.

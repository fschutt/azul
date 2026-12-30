# azworkspace-signer

The signing service for the Domain Connect links of Azlin Workspace.

A DNS provider that follows the Domain Connect specification wants every apply link signed. The key that signs must not be in the app. A key in a program that users download can be taken out. Then anyone could show a consent page that says "Azlin" and points the mail at a stranger's server. So the app sends the query of the link to this service. The service checks it against a short allow-list and signs it.

## What it signs

Only the query of a link for one of our three templates:

- `azlin.io/mail-stalwart`
- `azlin.io/pages-proxy`
- `azlin.io/pages-proxy-2`

The query must be exactly in the form the app builds: the pairs sorted, every value percent-encoded. The `redirect_uri` must be `https://workspace.azlin.io/domainconnect/done`. The names of the parameters must be the variables of one template plus `domain`, `host`, `redirect_uri`, `state` and `groupId`. Each value has a rule: a domain is a domain name, an address is an IPv4 address that is not loopback, unspecified, multicast, broadcast or link-local, a DKIM key is base64 of a length that fits, and so on. A query that breaks one rule is refused with the name of the rule and the parameter. The answer never repeats the value.

This is the real protection. Cloudflare does not check the redirect address. So the service does.

## The calls

| Route | What |
|---|---|
| `POST /domainconnect/sign` | `{"format":1,"query":"..."}` answers `{"format":1,"signatures":[{"algorithm":"rsa-sha256","key":"_dcpubkeyv1","sig":"<base64>"}]}` |
| `GET /domainconnect/done` | the page the provider sends the browser back to. It has no script and does not say whether the user approved. The app trusts only DNS. |
| `GET /logo.svg` | the logo the templates name |
| `GET /healthz` | which keys, how many signed and refused. Counts only. |

Errors: 400 with `{"error":"refused","reason":...,"parameter":...}`, 429 with `Retry-After`, 413, 415, 500. The answer lists one signature per key. A second key (the next name when one is rotated, or another algorithm) is a change of the service and not of the app.

## What it keeps

Counts: signed, refused by reason, rate limited. For each client the number of calls of the minute that is running. It never keeps the query, the domain name, the address of the server or the signature.

## The key

```text
azworkspace-signer keygen --out azlin-dc.key
```

- RSA, 3072 bits unless `--bits` says otherwise (2048 to 4096).
- The file holds the base64 of the PKCS#8 bytes. Its mode is 600. An existing file is never overwritten.
- Back it up once, encrypted. Never put it in git.
- RS256 is the only algorithm the specification names. It is the algorithm of the records and of the signature.
- Whether Cloudflare and GoDaddy accept 3072 or 4096 bits is not known. The first test on a real zone settles it. If a provider refuses, make a 2048-bit key and publish its records.

## The DNS records

```text
azworkspace-signer dns --key azlin-dc.key
```

prints the TXT records for `_dcpubkeyv1.azlin.io`. Each is `p=N,a=RS256,d=<base64>` with at most 150 characters of key in a part. Publish them at the name the templates give as `syncPubKeyDomain`. Publish them before the first template is merged. A provider checks the signature against these records.

## Where it runs

At `https://workspace.azlin.io` it runs as a Cloudflare Worker (`worker/`). The Worker gives the answers of the program: the same routes, the same allow-list, the same bytes of a signature. Its key is a secret of the Worker, and WebCrypto signs with it. One command deploys it, from the Mac that holds the key:

```text
scripts/workers/deploy.sh signer --dry-run
scripts/workers/deploy.sh signer
scripts/workers/deploy.sh signer --check
```

The first run makes the key (RSA, 3072 bits) in the keychain of the Mac and shows the TXT records to publish. The key is not shown. `--check` verifies a signature of the live service with the records, as a provider does.

The allow-list is written twice, in `src/policy.rs` and in `worker/policy.js`. Both read the same template files, and both must give the answers of `worker/test/policy_vectors.json`. A change of one is a change of the other and a new vector.

The program below is the same service for a server of your own and for the tests.

## Run it on a server

```text
azworkspace-signer serve --key azlin-dc.key --listen 127.0.0.1:8787 --client-header Fly-Client-IP --plain-http-behind-proxy
```

- The key file must not be readable by others. A throw-away test key (they are in this repository) is refused in this mode.
- The service speaks plain HTTP. A TLS terminator in front takes the outside. Without `--plain-http-behind-proxy` the service listens only on the loopback.
- `--per-minute` sets how often one client may sign in a minute. The default is 30.
- `--client-header` names the header in which the proxy puts the client address. It needs `--plain-http-behind-proxy`. The proxy has to replace a header that the client sent. A value that is not one address counts for the proxy itself.
- A second key is `--key FILE=_dcpubkeyv2`.

The static pages (`site/`, with its `_headers`) are also served by the program, with the same headers. A static host can serve the same files instead.

## For tests

```text
azworkspace-signer dev --listen 127.0.0.1:0
```

signs with a throw-away key and listens on the loopback only. It prints `LISTEN http://ADDR/domainconnect/sign`. The testbeds start it themselves and also publish its key records into their test DNS server. See `libs/workspace-testbeds/README.md`.

## Known limits

- The RSA crate has a known timing weakness in private key operations (RUSTSEC-2023-0071). The service signs with blinding (a fresh random value for each signature) and limits how often one client may sign. The advisory stays on the list until the crate has a fix.
- One request per connection, no keep-alive. The load is small.
- The rate limit is a fixed window of one minute per client. The table of clients is capped at 10 000.

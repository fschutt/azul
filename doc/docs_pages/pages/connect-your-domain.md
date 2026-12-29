# Connect your domain

## What it is

A site is reached under your own domain over HTTPS. Two things make that work: a DNS record that points the name at your server, and a certificate for the name. Page Proxy asks Let's Encrypt for the certificate and renews it by itself. A certificate that you already have goes on the server with one command.

## How it works

The certificate authority proves that you own the name by asking `http://HOST/.well-known/acme-challenge/TOKEN` on port 80. Every server of a network answers, whichever one the authority reaches. One server of the network orders the certificate. The pick is a hash of the server names and the host, so it is the same on every run. This computer reads the certificate from that server and puts it on the others.

A server renews when a third of the lifetime of its certificate is left, or in the window that the authority names. The old certificate serves until it ends. A new certificate is served from the next handshake on, without a restart.

A certificate is only served for a host that it names. A visitor of a site gets the certificate of that site only.

Port 80 answers every request with a redirect to the same address on HTTPS. Every HTTPS answer carries `Strict-Transport-Security: max-age=15552000`.

## Set up

1. Install the proxy with `--public`, so that ports 443 and 80 are open, as [Install the proxy](/pages/proxy/docs/install-proxy) shows.

2. Make the DNS record at your domain provider. The name points at the address of the server:

```text
www.example.org.   300   A      203.0.113.7
www.example.org.   300   AAAA   2001:db8::7
```

For a network of servers, make one `A` record for each server, with the same name. A browser that finds one address dead tries the next. `azproxy install --network NAME --dns NAME` prints the records the name has to have, or writes them at Cloudflare when you give it `--token - < FILE`.

3. Put the site on the server and ask for the certificate in one command:

```bash
azproxy deploy my-site.sdt --proxy pages --acme --accept-terms
```

`--acme` asks when the name of the site has an address of one of the servers and no certificate is in place. Otherwise the answer names the addresses of the servers and the `cert` command to type after the record is made.

4. Ask for the certificate on its own, for a site that is on the server already:

```bash
azproxy cert www.example.org --acme --proxy pages --accept-terms
azproxy cert www.example.org --acme --network main --accept-terms
```

The command asks every server first whether the name points at it, HTTPS is on, and port 80 is taken by azproxy. A server that cannot is named with the command that fixes it, and nothing changes anywhere. Then every server gets the key and the settings, and the command waits until each server has tried. The answer says `issued`, `waiting for the CA's weekly limit`, or the words of the authority.

5. Open `https://www.example.org` in a browser, and run `azproxy status` to see the days left.

<!-- scene: pages-connect-domain -->

## Use it

Try the steps with the staging service of Let's Encrypt. Its certificates are for trying, and its limits are much higher:

```bash
azproxy cert www.example.org --acme --proxy pages --accept-terms --staging
```

Ask for a new certificate now, whatever the one in place has left:

```bash
azproxy cert www.example.org --acme --proxy pages --accept-terms --renew
```

Put a certificate that you have on a server. The command checks the pair on your computer, sends it over ssh, and checks it again on the server:

```bash
azproxy cert --proxy pages --site www.example.org --cert fullchain.pem --key privkey.pem
```

Prove the name with a DNS record when port 80 is not available. The hook is a program of yours that puts a text record in the zone. The certificate is then a file on the servers. Run the command again before it ends:

```bash
azproxy cert www.example.org --acme --proxy pages --accept-terms --dns-hook ./hook.sh --dns-hook-env CF_TOKEN
```

A server that left with `network remove` or `remove --forget` still has the account key. Make a new one for the others:

```bash
azproxy cert www.example.org --acme --network main --accept-terms --new-account
```

## Reference

```text
azproxy cert HOST --acme (--network NAME | --proxy NAME | --root DIR) [--accept-terms] [--staging]
    [--email ADDRESS] [--renew] [--new-account] [--wait SECONDS]
azproxy cert (--proxy NAME | --root DIR) [--site HOST] --cert FILE [--key FILE]
```

- `--acme`: ask Let's Encrypt for the certificate of HOST.
- `--network NAME`: every server of this network. `--proxy NAME`: one server. `--root DIR`: a proxy that runs on this computer.
- `--accept-terms`: you have read the terms of service of the authority and agree. The command shows their address and stops without this flag.
- `--email ADDRESS`: an address for the authority to write to. Optional, and typed here only.
- `--staging`: the staging service of Let's Encrypt.
- `--renew`: ask now.
- `--new-account`: make a new account key.
- `--wait SECONDS`: the seconds to wait for the first try of each server (default 150, at most 900).
- `--acme-directory URL`: the directory of the authority: an https address, `letsencrypt` (the default) or `letsencrypt-staging`.
- `--dns-hook COMMAND`, `--dns-wait SECONDS`, `--dns-hook-env NAME`: the proof over DNS. The hook runs as `COMMAND present HOST VALUE` and afterwards as `COMMAND cleanup HOST VALUE`. It gets exactly the environment variables named with `--dns-hook-env` and `PATH=/usr/local/bin:/usr/bin:/bin`. A hook that runs longer than 120 seconds is stopped.
- `--cert FILE`, `--key FILE`: a certificate that you have, as PEM text, with the certificate of the site first. The key file is unencrypted and not readable by others.

A certificate you bring is checked on your computer and on the server, with the server's clock:

- The key belongs to the certificate.
- The certificate has begun and has not run out.
- The certificate names a host, and the host of its site.
- The sizes are inside the caps `chain-bytes`, `chain-certs` and `key-bytes`.

A pair that does not load is not written.

The certificate and the key of a site are files of mode 0600 in `sites/HOST/tls/bundle.pem` of the state folder.

`azproxy status` shows the days left, the next try and the words of the authority on the line `cert note`. A row of `status --network` says `renews by itself`, `WARNING: renewal failed N times` or `URGENT: ...` when a sixth of the lifetime or less is left.

## Limits

- Let's Encrypt gives five certificates for one set of names in seven days. One server of a network orders, so the size of the network stays under the limit. A server that has to wait says `waiting for the CA's weekly limit` and asks again by itself.
- The proof over HTTP needs port 80 to be open and taken by azproxy. A site needs a certificate for each exact host; a certificate for several names or a wildcard is not made.
- A certificate from the DNS hook is a file. Run the command again before it ends.
- Let's Encrypt gives certificates of 90 days now, 64 days from 10 February 2027 and 45 days from 16 February 2028. The server renews at a third of the lifetime that the certificate has.
- The key of the ACME account is on every server of a network. `azproxy remove NAME` deletes it from a server that leaves.
- A certificate you bring is not checked for a chain that leads to a root that browsers trust.
- The connection to the directory of the authority may use a classical key exchange, because the authority takes no hybrid group. Each use is a line in the log.

## Works with

- [Install the proxy](/pages/proxy/docs/install-proxy): `--public`, networks and DNS names.
- [Update and roll back](/pages/proxy/docs/update-and-rollback): `deploy --acme`.
- [AzWorkspace](/pages/proxy/docs/workspace): the DNS records of a website and the days left of its certificate.

## More

Back to the [Page Proxy documentation](/pages/proxy/docs).

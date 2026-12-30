# Install the proxy

## What it is

The program `azproxy` on your computer installs a second build of itself, the proxy, on a Linux server over ssh. The proxy serves your pages over HTTPS. One server serves many sites. Several servers can form a network that gets the same pages.

## How it works

`azproxy install` has four steps:

- Connect: the host key of the server is confirmed first and checked on every later run.
- Copy: the program goes to a private folder.
- Install: the user `azproxy`, its folders, the program, the key of the proxy, the public control key of this computer and a systemd service.
- Check: the service is active and answers.

You can run the command again and again. What is as wanted is left alone. A program that changed is replaced, and the service restarts. The settings are kept unless `--port`, `--bind` or an HTTPS flag is given. The login needs root, or sudo without a password. The command changes no firewall. When ufw or firewalld is on and lacks port 80 or 443, the last lines name the command that opens them.

The program for the server is a static Linux binary. `install` takes the file `azproxy-<triple>` beside the program on your computer, or else fetches the one of the signed release. `--binary FILE` names another one.

One proxy serves many sites, each by its host. A site has its own folder, `/var/lib/azproxy/sites/HOST/`, with its versions and its certificate. The key of the proxy stays in `/var/lib/azproxy/` and is shared by all sites. A new host makes a new site, up to the setting `sites` (16 by default). A host that is no site gets the answer 421.

## Set up

1. Rent a Linux server and point a name at its address. The next step needs ssh access as root. "Add server" in AzWorkspace compares providers and leads you to one, see [AzWorkspace](/pages/proxy/docs/workspace).

2. Install the proxy. `--public` turns HTTPS on for every address, on port 443, with port 80 for the redirect:

```bash
azproxy install root@pages.example.org --key ~/.ssh/id_ed25519 --name pages --public
```

The terminal shows the fingerprint of the host key and asks you to confirm it. `--host-key SHA256:...` takes the fingerprint as your provider shows it and asks nothing.

3. Check the proxy:

```bash
azproxy status pages
```

4. Put a [certificate](/pages/proxy/docs/connect-your-domain) in place. Until then the HTTPS port refuses handshakes and the redirect answers 503.

<!-- scene: pages-install-proxy -->

## Use it

List the proxies installed from this computer, with their state and the live version of each site:

```bash
azproxy list
azproxy status
```

Bring your servers to the newest signed release. `--check` says what each one runs and changes nothing. `azproxy update` updates one server first, asks each of its sites again 20 seconds later, and then goes on with the others. When a site stops answering, the program of before runs again:

```bash
azproxy update --check
azproxy update
```

Take azproxy away from a server. The command lists what is deleted and what is kept, and asks. The websites, their uploads, databases in a file, the apps' own keys and the visitors go into `/var/backups/azproxy` on the server first. Then it deletes the services, the settings, the user, the folder with the keys and the certificates of the server, and the program when no other proxy there uses it. `PUT-BACK.txt` in the kept folder says how to put a website back:

```bash
azproxy remove pages
```

`--forget` takes a machine that is gone out of your list without asking it:

```bash
azproxy remove old-box --forget
```

Make a group of servers. A network is a name for servers that get the same pages. A server that you install without `--network` joins the network `default`, and `azproxy deploy` puts a new site there. `azproxy network` shows your networks, their servers and whether each one answers. `--location` and `--label` give the server a place, and `status --network` shows the places and the nearest servers:

```bash
azproxy install root@203.0.113.7 --key ~/.ssh/id_ed25519 --name us-east --public --network main --location 37.77,-122.42 --label "San Francisco"
azproxy install root@203.0.113.8 --key ~/.ssh/id_ed25519 --name eu-west --public --network main --location 52.52,13.40 --label "Berlin"
azproxy status --network main
azproxy deploy ./site --network main
```

`install --network` makes the network when there is none and brings the sites of the network to the new server. A server that fails after the install says so, and the same command finishes the work.

Run a second proxy on one server. It gets the service `azproxy-NAME`, the user `azproxy-NAME`, the folder `/var/lib/azproxy-NAME` and the settings file `/etc/azproxy/azproxy-NAME.conf`:

```bash
azproxy install root@pages.example.org --key ~/.ssh/id_ed25519 --instance two --port 8081
```

Make DNS records for a network. `--dns NAME` gives the network a name with an address record for each server, so a browser that finds one address dead tries the next. With `--token - < FILE` the records are written at Cloudflare. The token needs the permission Zone DNS Edit:

```bash
azproxy install root@203.0.113.8 --name eu-west --public --network main --dns main.pages.example.org --token - < cloudflare-token.txt
```

Find a machine on your local network, for debugging:

```bash
azproxy discover
azproxy install USER@NAME --lan
```

## Reference

```text
azproxy install (--ssh USER@HOST[:PORT] | --server NAME) [--key FILE] [--name NAME] [--instance NAME]
    [--binary FILE] [--port N] [--bind ADDRESS] [--https-bind ADDRESS | --public] [--https-port N]
    [--redirect-port N] [--tls-require-post-quantum] [--proxy-from LIST] [--runner] [--runner-files DIR]
    [--host-key SHA256:...] [--lan] [--network NAME [--dns NAME] [--token -]] [--location LAT,LON [--label TEXT]]
```

- `--ssh USER@HOST[:PORT]`: the server to install on.
- `--server NAME`: a server of the list that AzWorkspace keeps in `servers/NAME` of the folder of azproxy. The login, the ssh port, the host key and the key come from it. A flag you give wins.
- `--key FILE`: the private key that signs in to the server. The default is the first of `id_ed25519`, `id_ecdsa` and `id_rsa` in your `.ssh` folder. Your own `~/.ssh/config` applies.
- `--name NAME`: what to call this proxy on this computer. The default is the host.
- `--instance NAME`: a second proxy on the server. 1 to 24 lower case letters, digits and dashes; the first is a letter, no dash is last, no two dashes in a row. Needs `--port`.
- `--port N`: the port of the plain listener (default 8080).
- `--bind ADDRESS`: the address of the plain listener: `127.0.0.1` (the default) or `::1`.
- `--https-bind ADDRESS`: turn HTTPS on, on this address. `--public` is the same as `--https-bind 0.0.0.0`.
- `--https-port N`: the HTTPS port (default 443).
- `--redirect-port N`: the port of plain HTTP that sends visitors to HTTPS (default 80; 0 for none).
- `--tls-require-post-quantum`: refuse a visitor whose browser lists no post-quantum key exchange.
- `--proxy-from LIST`: the addresses of balancers in front of the proxy, as `ADDRESS` or `ADDRESS/PREFIX` separated by commas. A connection from one of them starts with a PROXY protocol v2 header that names the visitor.
- `--runner`, `--runner-files DIR`: put the app runner on the server, see [Sites that run an app](/pages/proxy/docs/app-sites).
- `--network NAME`, `--location LAT,LON`, `--label TEXT`, `--dns NAME`, `--token -`: as above. The latitude is from -90 to 90, the longitude from -180 to 180, with at most 6 digits after the point. A label has at most 64 characters. The flags are checked before the server is touched.
- `--host-key SHA256:...`: the fingerprint of the host key.
- `--lan`: the server is a machine on your local network.

Other verbs:

- `azproxy network [--json]`: every network with its servers, and whether each one answers. The exit status is 75 when one does not.
- `azproxy network create NAME`: make a network without a server. The network `default` needs no such line.
- `azproxy network move SERVER NAME`: put a server into a network. It leaves the one where it was, and gets the sites of the new one.
- `azproxy network remove SERVER`: take a server out of its network. It keeps its sites and still answers with them, and gets no further deploy.
- `azproxy network delete NAME`: delete a network that has no server.
- `azproxy list [--json]`: the proxies installed from this computer.
- `azproxy update [NAME... | --network NAME] [--check | --rollback] [--json]`: bring all your servers, the named ones or those of a network to the newest signed release. `--rollback` starts the programs again that ran before the last update. For a program that you built yourself, run `azproxy install USER@HOST --binary FILE` again.
- `azproxy remove NAME [--forget] [--yes] [--token -]`: take azproxy away from a server, and keep the files of its websites there. `--yes` deletes without the question. `--forget` only takes the proxy out of your list. A proxy that leaves a network is taken out of the network, and the other servers get the list without it.
- `azproxy discover [--seconds N]` and `azproxy announce [--name NAME] [--ssh-port N] [--port N] [--seconds N]`: find machines on the local network (UDP port 47317).

The servers of a network share one list of its servers, signed with a key on your computer. They hand it on among themselves, so a server that was off while the list changed gets the new one when it is back.

TLS 1.3 is the only version. A browser that lists a post-quantum key exchange gets one, and any other browser gets a classical key exchange. `azproxy status` counts both.

## Limits

- The servers run Linux with systemd.
- A network holds at most 15 servers. A server is in one network at most, so the 16th goes into a second network.
- One proxy serves 16 sites by default. `azproxy set sites=64 --proxy pages` raises it, up to 256.
- The plain listener is on `127.0.0.1` or `::1`. A public address is the HTTPS listener and the redirect listener.

## Works with

- [Connect your domain](/pages/proxy/docs/connect-your-domain): the certificate.
- [Update and roll back](/pages/proxy/docs/update-and-rollback): put pages on the servers.
- [Limits](/pages/proxy/docs/limits): the settings of a proxy.
- [AzWorkspace](/pages/proxy/docs/workspace): web servers and networks.

## More

Back to the [Page Proxy documentation](/pages/proxy/docs).

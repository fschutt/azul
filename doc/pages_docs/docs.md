# ShareDot Pages documentation

## What it is

ShareDot Pages publishes a website from a folder. The folder becomes one signed file that ends in `.sdt`. The program Page Proxy (`azproxy`) puts the file on your own servers and serves it over HTTPS under your domain. A visitor sees static pages. A site made by a framework such as Astro, SvelteKit or Next.js (static export) is a folder of files like any other.

The program runs on your computer. It installs the proxy on a Linux server over ssh, signs each build with your key, sends a build to one server or to a group of servers, and tells you which version each server serves.

![Deployment flow: a directory is packaged into a signed .sdt file, deployed via SSH or published link, verified by proxies, and served over HTTPS](/docs-flow/pages/publish.svg)

![Rollout lifecycle: staged upload at 0% with preview link, 5% canary traffic split, promotion to 100% live, or instant rollback](/docs-flow/pages/rollout.svg)

## Start in 5 minutes

Install the program on your computer:

```
curl -fsSL https://proxy.azlin.io/install.sh | bash
```

In PowerShell, the same address gives the script for PowerShell:

```
irm https://proxy.azlin.io/install.ps1 | iex
```

To read the script first, download it, look at it, and run it:

```
curl -fsSLo install.sh https://proxy.azlin.io/install.sh
less install.sh
bash install.sh
```

The script picks the build for the CPU of this computer and checks its signature, its size and its SHA-256. A mismatch stops the script with exit code 4. The script runs without sudo.

Then publish a first page. The domain `pages.example.org` has an address record that points to the server:

```
azproxy install --ssh root@pages.example.org --key ~/.ssh/id_ed25519 --name pages --public
azproxy template init static my-site
azproxy package my-site my-site.sdt
azproxy deploy my-site.sdt --proxy pages --acme --accept-terms
azproxy status
```

- `install`: puts the program on the server over ssh and starts it, with HTTPS on every address.
- `template init`: writes the folder to start from. Open `my-site/azproxy.json` and write your host into `hosts`.
- `package`: makes the signed `.sdt` file of the folder.
- `deploy`: puts the file on the server so that visitors see it, and asks Let's Encrypt for the certificate. The server renews the certificate by itself.
- `status`: shows for each server whether it answers and which version of each site it serves.

## Guides

- [Start a site from a template](/pages/proxy/docs/templates): the 12 templates of `azproxy template`, and the 9 that AzDrive offers.
- [Package a page](/pages/proxy/docs/package): the `.sdt` file, `azproxy.json`, the checks and the owner key.
- [Install the proxy](/pages/proxy/docs/install-proxy): the server, groups of servers (networks), a second proxy on one server, removing a proxy.
- [Connect your domain](/pages/proxy/docs/connect-your-domain): DNS records and the HTTPS certificate.
- [Update and roll back](/pages/proxy/docs/update-and-rollback): two versions online, a share of the visitors, a preview link, going back.
- [Follow a link](/pages/proxy/docs/follow-a-link): a proxy that takes each new file from a public link or a drive, and the signed records that change a proxy.
- [Sites that run an app](/pages/proxy/docs/app-sites): WordPress, PHP and Laravel on the app runner of a proxy.
- [Who may visit](/pages/proxy/docs/access): sign-in modes (anonymous, identity provider, passkeys, team only, key as account), preview links, denied paths, rate limits.
- [A database for a page](/pages/proxy/docs/database): backends and approved statements.
- [Send a page for approval](/pages/proxy/docs/approval): what the admin reads before a page goes live.
- [Deploy keys](/pages/proxy/docs/deploy-keys): a CI job puts versions of one site on the servers without a login.
- [A log that can be checked](/pages/proxy/docs/audit-log): every write and refusal, with a chain check.
- [Limits](/pages/proxy/docs/limits): every cap of the proxy and of the `.sdt` file, and how to change it.
- [AzWorkspace](/pages/proxy/docs/workspace): what AzWorkspace shows and does for pages.

## How it works

A page is a folder with a file `azproxy.json` that names the site and its hosts. `azproxy package` turns the folder into one file and signs it with your owner key. The key makes one publisher. Every proxy keeps the id of the publisher and takes only files that this publisher signed.

A proxy serves many sites, each by its host. A request is answered by the site that its `Host` names. A host that is no site gets the answer 421. A proxy with no site answers 503.

Every build of a site has a version number. A proxy refuses a file with a lower number than the live version. The version that is live keeps answering until the next one is checked and switched in.

## Commands

`azproxy help` prints the first run and seven verbs. `azproxy help all` prints every verb. `azproxy help VERB` prints the text of one verb. `azproxy help limits` prints every cap.

The verbs on your computer:

- `install`: put the program on a server over ssh and start it, or bring it to this version.
- `template`: list the templates, or write the folder of one.
- `package`: make the `.sdt` file of a folder.
- `deploy`: put a folder, a `.sdt` file or a public link on the servers, and say who sees it.
- `preview`: give one browser a link to a version that is not live.
- `rollback`: put every visitor back on the version before.
- `status`: one line for each server, with the live version of each site.
- `site`: what the servers hold for each site; set the mode of a site; take a site away.
- `network`: name the proxies that get the same pages.
- `cert`: get a certificate for HTTPS.
- `set`: change the settings of a proxy.
- `follow` and `connect` and `control-link`: tie a proxy to a link or a place.
- `list`, `update`, `remove`: the proxies installed from this computer.
- `discover` and `announce`: find machines on the local network.
- `control-key`: print the public control key of this computer.
- `version`: print the version.

The verbs that run on a server, as the service or as part of a command: `serve`, `sync`, `accept`, `trust`, `apply`, `keygen`, `print-unit`, `acme-check`, `cert-check`, `probe`.

## Exit status

- `0`: done.
- `2`: a file or a record was refused, with the reason on the screen.
- `75`: a server did not answer (`status`, `sync`), or the folder of azproxy is held by another program (try again).

A command that works on several servers prints a line for each, goes on after a server that fails, and ends with the exit status of the first failure.

## Folders and files

The folder of azproxy on your computer is `$AZPROXY_HOME`, else `$XDG_CONFIG_HOME/azproxy`, else `~/.config/azproxy`. AzWorkspace and AzDrive use the same folder. It holds:

- `proxies/NAME`: one record for each proxy that `install` set up.
- `networks/NAME`: the proxies of a network.
- `builds/HOST.sdt` and `builds/HOST.txt`: the newest file of a site and the list of its build numbers.
- `folders/HOST.txt`: the folder that was deployed for a site.
- `known_hosts`: the host keys that you confirmed.
- `owner.key` and `control.key`: the keys, when the system has no keyring.

On a server, `/var/lib/azproxy/` holds the key of the proxy and one folder for each site in `sites/HOST/`. The settings are in `/etc/azproxy/azproxy.conf`. The service is `azproxy.service`, run by the user `azproxy`.

## Works with

- [AzDrive](/apps): New from template makes a folder with an `azproxy.json`, and Package as website makes the same file as `azproxy package`.
- [AzWorkspace](/apps/workspace): the Pages section lists the pages, the servers, the versions and the rollouts.
- [Storage Server](/storage/docs): a proxy takes its files from a public link of a drive.
- [Azlin CI](/ci/docs): a build in CI ends in a `.sdt` file that `azproxy deploy` puts on the servers.

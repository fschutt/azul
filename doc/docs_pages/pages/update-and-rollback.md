# Update and roll back

## What it is

A change to a site is a new build with a higher version number. `azproxy deploy` puts the build on your servers and says who sees it. Page Proxy can keep two versions of a site online, give a share of the visitors the new one, show a version to one browser before it is live, and put everybody back on the version before.

## How it works

Every build has a version number. A proxy refuses a file with a lower number than the live version, and a file with the live number and other content. The version that is live keeps answering until the next one is checked and switched in.

A site is in one of two modes:

- `auto`: a verified file goes live at once.
- `staged`: a verified file is kept on every server. The version that is live keeps answering, and `deploy --percent` says who sees the new one.

The first version of a site goes live for everybody at once. After it the site is in the mode `staged`. With `"first": "staged"` under `deploy` in `azproxy.json`, the first version is also kept back: visitors get a 503 with the words that no version is released, until you run `azproxy deploy --percent 100`. The WordPress template sets this.

A share of N percent gives N of every 100 visitors the new version, and the rest keep the live one. A visitor stays on one version. The first request picks a bucket from 0 to 9999 and sets it in a cookie for a day. A client without a cookie gets its bucket from a hash of the site, the version, its address and its User-Agent. When the share rises, nobody goes back to the old version. While a share is on, answers are private to one visitor in a cache (`Vary: Cookie`, `Cache-Control: private`).

While a share is on, each server compares the two versions every five seconds. A failure is an answer with a status of 500 or more. An app that is still starting and a request that the visitor broke off do not count. The server counts visitors, by their address, and not requests, so one visitor cannot end a rollout; somebody with a dozen addresses can (`"go_back": false` turns it off). An address that is on both versions, such as an office or a cache in front of the server, counts for neither. When the new version failed for clearly more visitors in the last ten minutes, the server gives everybody the old version again, keeps the new one on the disk, and says why in `azproxy status --long`. The next `azproxy deploy --percent N` starts a new count. Three keys of `deploy` in `azproxy.json` change this:

- `go_back`: `false` turns it off. The default is `true`. A page with one of these keys needs azproxy 0.3.0 on the servers; `azproxy package` writes that into the file.
- `go_back_requests`: the requests the new version must have answered before it is judged. 50; 10 to 1,000,000. A version that fails for each of its first visitors is judged at once.
- `go_back_percent`: for how many of 100 visitors more than on the old version it may fail. 2; 0 to 100.

The servers keep the last 3 versions (the setting `versions-kept`).

## Set up

The first deploy needs the folder or the file. The site and the network are remembered for the folder, so the next time `azproxy deploy ./site` is enough.

```bash
azproxy deploy ./site --proxy pages
```

`deploy` packages the folder first, with the checks of [Package a page](/pages/proxy/docs/package). The file goes over ssh to the server. The host key is checked first. The file is kept in the folder of azproxy as `builds/HOST.sdt`.

## Use it

Put a new version on every server of a network and give it to 10 percent of the visitors:

```bash
azproxy deploy ./site --network main --percent 10
```

Raise the share. With no folder and no file, `deploy` gives the share to the version that is on the servers already:

```bash
azproxy deploy --percent 50
azproxy deploy --percent 100
```

Show the staged version to one browser before anybody else sees it. The link works from 1 minute to 7 days; the default is 60 minutes:

```bash
azproxy deploy ./site --network main --percent 0
azproxy site preview --minutes 120
```

The link is `https://HOST/?azp-preview=TOKEN`. The proxy answers it with a redirect to the same address without the token, and a cookie that holds the token. Two `--version` flags make two links: one browser on the new version and one on the old.

End all preview links of the site:

```bash
azproxy site preview --revoke
```

Go back. Everybody gets the old version, and the new version stays on the servers:

```bash
azproxy rollback
```

To go forward again, run `azproxy deploy --percent 5`.

See what the servers hold. `status` prints one line for each server, then one sentence about how they stand. `site list` says for each proxy and site the live version, the versions kept, the mode, the rollout and the preview links in force:

```bash
azproxy status
azproxy site list --network main
azproxy site show www.example.org
```

Switch the mode of a site:

```bash
azproxy site mode www.example.org staged --network main
azproxy site mode www.example.org auto --network main
```

Take a site off a server. The proxy moves the folder of the site to `sites/.removed/HOST-TIME` and stops serving the host within a second:

```bash
azproxy site remove old.example.org --proxy pages
```

<!-- scene: pages-staged-rollout -->

## Reference

```text
azproxy deploy [FOLDER | FILE.sdt | LINK] [--percent N] [--site HOST] [--network NAME | --proxy NAME | --root DIR]
    [--version N] [--old N] [--allow PATH] [--allow-found]
    [--valid-days N]
    [--acme --accept-terms [--email ADDRESS] [--staging] [--new-account]] [--limit NAME=VALUE]
azproxy site preview [HOST] ([--version N]... [--minutes M] | --revoke) [--proxy NAME | --network NAME | --root DIR]
azproxy rollback [--site HOST] [--proxy NAME | --network NAME | --root DIR]
azproxy status [NAME] [--network NAME] [--site HOST] [--long] [--json]
azproxy site (list | show HOST | remove HOST | mode HOST (staged | auto)) [--proxy NAME | --network NAME | --root DIR] [--yes] [--json]
```

- `--percent N`: the share of the visitors that get the new version, a whole number from 0 to 100. The default is `deploy.percent` of `azproxy.json`, else 100. At 0 the version is on the servers and nobody sees it.
- `--site HOST`: one of the hosts of the file, or with no file the site to give a share to.
- `--network NAME`, `--proxy NAME`, `--root DIR`: every server of a network, one server, or a proxy that runs on this computer. The default is the network the site was deployed to, else the only network there is.
- `--version N`: with a folder, the number of this build. With no folder, the version that gets the share.
- `--old N`: with no folder, the version that the rest of the visitors keep.
- `--valid-days N`: the signed records end after N days, from 1 to 366.
- `--acme`, `--accept-terms`, `--email`, `--staging`, `--new-account`: ask for the certificate after the file is on the servers, see [Connect your domain](/pages/proxy/docs/connect-your-domain).
- `preview --version N`: a version one browser may see. Give it twice for two links. `--minutes M`: from 1 to 10080. `--revoke`: take back every link. A site has at most 8 preview links at once.
- `status --long`: the whole status of the proxy on each server. `--json`: one JSON object.
- `site remove` asks once before it acts. `--yes` skips the question; a command without a terminal needs it.

Exit status of a command that goes to servers (`deploy`, `rollback`, `preview`, `site`, `set`, `cert`, `access`, `deploy-key`, `install --network`):

- 0: every server did it. After `deploy` and `rollback`, its visitors get the version that you asked for.
- 1: a server refused it, or it failed there.
- 75: a server did not answer, or it is not known how it ended there. Run the command again when the server answers; one that did it already takes it as it is.
- Another number: the command ended before anything was sent.

The command names each server that did not do it, with the reason and what its visitors get now.

`deploy` takes a public link in place of a folder, see [Follow a link](/pages/proxy/docs/follow-a-link).

`azproxy status` says where the proxy listens, how many sites it has and the memory they may take, and for each site what it follows, whether a version is live, its certificate and the note of the last look. A file that is refused is a line there, with the reason. A refusal is one of: not for this key, not signed by the publisher, an older version, another site, or damaged.

`azproxy sync` makes one look at the place of a site, on the server. Exit status 0 when a version is live or the place has no file yet, 2 when the file was refused, 75 when the place could not be reached.

## Limits

- A proxy keeps the last 3 versions. A rollback to a version that is gone needs a deploy of that version from its folder.
- `rollback` and a share below 100 need the site in the mode `staged`. A site in the mode `auto` refuses a share below 100 and names the command that switches the mode.
- A site has at most 8 preview links at once.
- A signed record is valid for 30 days (the setting `record-days`). A record that is older is refused as `record-expired`; run the command again to sign it again.
- Servers switch one after the other. Two servers may show two versions for up to the setting `poll-seconds` (60 by default).

## Works with

- [Package a page](/pages/proxy/docs/package): the file that `deploy` sends.
- [Follow a link](/pages/proxy/docs/follow-a-link): a proxy that takes each new file from a public link.
- [AzWorkspace](/pages/proxy/docs/workspace): the buttons Deploy, Preview, Roll out and Roll back.

## More

Back to the [Page Proxy documentation](/pages/proxy/docs).

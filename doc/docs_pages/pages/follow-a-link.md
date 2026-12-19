# Follow a link

## What it is

A proxy can take its pages from a public link instead of from a deploy. The link points at a `.sdt` file in a drive. The proxy asks the link every 60 seconds, checks each new file, and switches it in. You publish a new build at the link, and the proxy serves it.

## How it works

A public link is the whole link, with the part after the `#`: `https://drive.azlin.io/l/abcdefghijkl#pk=<64 hexadecimal digits>`. The part after the `#` is the id of the publisher, the hash of the public keys that sign the page. `azproxy package` prints it. The proxy keeps it and takes only files that this publisher signed. The part after the `#` is not sent to the server.

The proxy asks `GET /l/<id>` every `poll-seconds` (60 by default) with the `ETag` it saw last. The answer 304 means nothing changed: one small request, no body. A new file is read in pieces of 4 MiB and checked with every rule. It has to be signed by the key of the link, be for the same site and not be older than the live version. Then it is switched in. The old version answers until then.

What the proxy does with the answer:

- 404 or 410: the page is gone or the link is paused. The live version keeps answering.
- 429, 503, or no answer: the proxy waits longer. The wait doubles up to `backoff-seconds` (900 by default).
- 401 or 403: the link may not be for this reader, or a plan limit applies. `azproxy status` shows the first 200 characters of the answer, so you can read the reason.
- A redirect is not followed. Only https links are followed.

A deploy by hand and the look at the link may meet. The file with the higher version wins.

## Set up

1. Package the page and publish the file at a public link of your drive. The link ends in `#pk=` and your publisher key.

2. Tie the proxy to the link. Quote the link, because the `#` starts a comment in a shell:

```bash
azproxy deploy 'https://drive.azlin.io/l/abcdefghijkl#pk=9f2c...' --proxy pages --site www.example.org
```

`azproxy follow LINK --proxy pages` does the same.

3. Check that a version is live:

```bash
azproxy status pages
```

## Use it

Publish each next build at the same link. Package the folder again and upload the file. The proxy takes it at its next look.

Follow the link on every proxy of a network. Each proxy asks the link on its own, so a new file reaches them within `poll-seconds` of each other:

```bash
azproxy follow 'https://drive.azlin.io/l/abcdefghijkl#pk=9f2c...' --network main --site www.example.org
```

Put a file on the proxy by hand while the link is down. The same checks apply:

```bash
azproxy deploy site.sdt --proxy pages --site www.example.org
```

Follow a place on a drive instead of a link. `connect` ties a proxy to a place file:

```text
azproxy-place 1
link /home/me/.config/azdrive/drive.json
object pages/site.sdt
follow latest
```

```bash
azproxy connect place.txt --proxy pages
```

- `link`: the drive link file of AzDrive. A line `folder /path` stands in for a drive that is a folder on the server.
- `object`: the file the proxy watches.
- `follow latest`: the proxy takes the newest file at `object` that it can verify.
- `publisher HEX`: the proxy refuses a file signed by any other key. `connect` pins the key of the owner of this computer by default. `--publisher HEX` pins another key, and `--no-pin` pins none.

AzDrive `/deploy` puts the packaged file into the drive that a connected proxy follows. It uses the drive of AzDrive that has the same identity as the record of the proxy: a folder of this computer, or a bucket without encryption.

## Reference

```text
azproxy follow LINK (--proxy NAME | --network NAME | --root DIR) [--site HOST]
azproxy connect PLACE-FILE (--proxy NAME | --root DIR) [--site HOST] [--publisher HEX | --no-pin]
azproxy control-link (LINK | --remove) (--proxy NAME | --root DIR)
```

Settings that apply to a link: `poll-seconds`, `backoff-seconds`, `refuse-older`, `container-bytes`, `link-private`. See [Limits](/pages/proxy/docs/limits).

A signed record changes a running proxy without ssh. The owner makes the records on the computer that installed the proxy with the control key and publishes a bundle at a public link. The proxy follows it:

- `azproxy control-key`: print the public half of the control key. The key is made at the first run. `install` gives it to the proxy.
- `azproxy control-link LINK --proxy NAME`: tie the proxy to the link of the bundle. The link has no `#pk`: records are taken from the owner key the proxy was given. `--remove` unties it.
- `azproxy set NAME=VALUE... --proxy NAME --out records.txt`: sign the settings and write the bundle to a file. Upload the file at the link.
- `azproxy site remove HOST --proxy NAME --out records.txt`: sign the removal of a site.
- `azproxy apply FILE` and `azproxy trust KEYFILE` run on the server: apply a bundle, or give the proxy another owner key (`--replace`).

A record is checked for its signature, its proxy, its counter and its age. A record that was applied before is not an error. A bundle is at most 256 KiB. New settings are read when the proxy starts; a bundle that changes them restarts the service.

## Limits

- Only https links are followed. A link on this computer or on a private network needs the setting `link-private=1`.
- A drive link works until its credentials end. Run `connect` again to renew it.
- A proxy takes the newest file at its place (`follow latest`).
- The records at a public link are not sealed. Anyone who has the link can read the settings in them.
- A file is read only up to `container-bytes` (512 MiB by default).

## Works with

- [Package a page](/pages/proxy/docs/package): the publisher key that the link carries.
- [Update and roll back](/pages/proxy/docs/update-and-rollback): versions and shares.
- [Storage Server](/storage/docs): the drive that holds the public link.
- [AzDrive](/apps): `/deploy` and the share link of a drive.

## More

Back to the [Page Proxy documentation](/pages/proxy/docs).

# Limits

## What it is

The proxy and the `.sdt` file have caps. A cap keeps one site or one visitor from using all of a server. A number over its cap is refused with a sentence that names the setting. `azproxy help limits` prints each cap, its range and how to change it.

## How it works

A cap has a default and a highest value. You change it in one of three ways, from the lowest to the highest priority:

- The settings file on the server, `/etc/azproxy/azproxy.conf`.
- A signed record from your computer: `azproxy set NAME=VALUE --proxy NAME`. The proxy reads it when it starts, and the service restarts after the record is applied.
- A flag for one run: `--limit NAME=VALUE`.

## Set up

Raise the number of sites that one proxy serves, and restart the service:

```bash
azproxy set sites=64 memory-mb=4096 --proxy pages
```

The record holds the settings whole: a setting that is not named is at its built-in value. Name every setting you want to keep changed. `--no-restart` writes the settings and leaves the running proxy as it is.

Raise a cap for one packaging run. A value is digits, or digits and `k`, `m` or `g`:

```bash
azproxy package my-site my-site.sdt --limit container-bytes=2g
```

## Use it

A refusal names the setting to raise. The 503 for one request more than `connections` allows names `connections`. A visitor count that grows needs `connections` and `memory-mb`. A large site needs the caps of the file, `container-bytes`, `entries` and `unpacked-bytes`.

## Reference

Settings of the proxy (default, then range):

- `header-bytes`: the size of a request head. 8 KiB; 1,024 to 65,536.
- `connections`: requests answered at the same moment. One more gets a 503 that names this setting. 1,024; 1 to 4,096.
- `per-address`: requests answered at the same moment for one address. An IPv6 address counts by its /64. 4,096; 1 to 4,096. The default lets one address use every connection, because offices and mobile carriers share one address.
- `read-seconds`: the time a client has to send its request. 10; 1 to 300.
- `write-seconds`: the time a client has to take the next piece of a response. A response has this time plus one second for each 64 KiB of its body. 30; 1 to 3,600.
- `poll-seconds`: the time between two looks at the place or link. 60; 5 to 86,400.
- `backoff-seconds`: the longest wait between two looks while the place is out of reach. 900; 5 to 86,400.
- `refuse-older`: 1 refuses a file older than the live version, 0 serves what the place gives. 1; 0 to 1.
- `versions-kept`: decoded versions kept on disk. 3; 1 to 100.
- `chain-bytes`: the size of a certificate chain file. 64 KiB; 1,024 to 1,048,576.
- `chain-certs`: certificates in a chain. 8; 1 to 32.
- `key-bytes`: the size of a private key file. 8 KiB; 256 to 65,536.
- `renew-days`: days before expiry at which a new certificate is looked for. 0 is the time the authority suggests, or a third of the lifetime; 0 to 90.
- `sites`: hosts one proxy serves. 16; 1 to 256.
- `memory-mb`: MiB held in memory for the pages of all sites together. Each site has the same share, `memory-mb / sites`. 2,048; 16 to 65,536.
- `surge-headroom-mb`: MiB kept free for a page that suddenly becomes popular. The pages that are kept in memory share the rest. 256; 0 to 65,536.
- `link-private`: 1 follows a link whose host is on this computer or on a private network. 0; 0 to 1.
- `record-days`: days a signed record is valid after it was issued. 30; 1 to 366.
- `free-disk-mb`: MiB of the disk that uploads with a deploy key leave free. Your own uploads may use them. 4,096; 0 to 1,048,576, and 0 turns the look off.

Caps of the `.sdt` file:

- `container-bytes`: the size of one `.sdt` file. 512 MiB; at most 1 TiB.
- `entries`: the number of files in one `.sdt` file. 100,000; at most 1,048,576.
- `path-bytes`: the length of one path. 2,048.
- `entry-bytes`: the size of one file unpacked. 128 MiB.
- `unpacked-bytes`: the size of all files unpacked together. 2 GiB; at most 1 TiB.
- `ratio`: unpacked to packed, for one file and for all; a file under 1 MiB is exempt. 100; at most 10,000.
- `meta-bytes`: the size of the text that is signed, with one line for each file. 16 MiB; at most 64 MiB.

Caps of the visitors on a page:

- A request is answered by a thread. A client that takes a few bytes at a time is cut off at its `write-seconds` and its place is free again.
- `azproxy status` shows the connections that are open and the address with the most, counted every five seconds.

How the memory is used. A file of at most 1 MiB is kept in memory. A file of more than 16 KiB that has a br or gzip copy is kept as its copies. Every other body is read from the folder of the version at each request. A site whose index would not fit its share is refused with the two settings in the sentence.

## Limits

- A new `sites` value needs more `memory-mb` when the share of a site falls below 1 MiB.
- A network holds at most 15 proxies.
- A site has at most 8 preview links at once.
- A signed record or bundle is at most 256 KiB.
- The sdt reader checks every cap before it unpacks a file.

## Works with

- [Package a page](/pages/proxy/docs/package): the caps of the file.
- [Install the proxy](/pages/proxy/docs/install-proxy): the settings that `install` writes.
- [Follow a link](/pages/proxy/docs/follow-a-link): signed records.

## More

Back to the [Page Proxy documentation](/pages/proxy/docs).

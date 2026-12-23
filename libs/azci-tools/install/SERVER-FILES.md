# The files of a release of azproxy that are not built from this repository alone

The manifest of azproxy can list two files that AzWorkspace puts on a server with "Run apps on this server": the engine and the PHP package. We publish them, so this page says where they come from. A file with another SHA-256 needs its own row before it goes into a manifest: `libs/azproxy/release-servers.sh` takes the two files as its last arguments and refuses one that does not stand here. The download Worker (`../worker/install-names.mjs`) must be deployed with these names before a manifest lists them.

| In the manifest | `engine-x86_64-linux` | `package-php` |
| --- | --- | --- |
| Program | Wasmer | PHP, as a package for Wasmer |
| Version | 7.6.0 with our first 10 patches | 8.3.21 (package `php/php-64` 8.3.2102) with one repair |
| SHA-256 | `8acc8cfe67229d4f1049c435737114ec1f6d8b72373fd5ebafa3f46324b79132` | `57e4456fecc2bd3bdc6805e45127cb4e580933d5d87dbc99d65769c179b03da0` |
| Size | 133,336,240 bytes | 66,627,849 bytes |
| Made from | <https://github.com/wasmerio/wasmer>, tag v7.6.0, commit `5684dea91d0d2d70d13ba667b77dcb2ff5ea123c` | <https://cdn.wasmer.io/webcimages/f201cfa808fb34f2aa284861ab11ea7c7186dde303024f945f13f0b137f9c407.webc>, published by `php` on wasmer.io on 2025-06-16 |
| Made by | the row `wasmer` of `../tools.json` at commit 956776c0f3 of this repository, GitHub run 49397929632, SHA-384 `b0ebb7529ddacb2aa77bd8dde18ac3f62b16d9515bffaecf6243a6284f93400e4a455906211a3038463629066b3dd5f0` | the row `wasix-php` of `../tools.json`: `../php/build.sh`, which gives SQLite the function that was missing (`../php/patch_fchmod.py`) |
| What is changed | `../wasmer-bugs/`: spawn-open-fd, host-hard-link, arm64-far-call, napi-thread-env-ids, napi-busy-thread, readdir-cache, features-remembered, exit-wakes-waiters, exec-cache, host-fs-direct-io | 4 bytes of data in the module `php` |
| Licence | MIT, with V8 (BSD-3-Clause) and Rust crates | PHP-3.01, with libmbfl and libbcmath (LGPL-2.1, parts of PHP) and about 25 libraries |

The full texts are in the file `licences` of the same manifest (`https://tools.azlin.io/install/azproxy/azproxy-licences`), which `../../azproxy/build-servers.sh` makes: `licences/parts.tsv` names the parts that are no Rust crates, `licences/engine-commit` the commit of the engine, and cargo names the crates.

There is no `engine-aarch64-linux` yet.

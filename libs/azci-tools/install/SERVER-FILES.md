# The files of a release of azproxy that are not built from this repository alone

The manifest of azproxy can list two files that AzWorkspace puts on a server with "Run apps on this server": the engine and the PHP package. We publish them, so this page says where they come from. A file with another SHA-256 needs its own row before it goes into a manifest: `libs/azproxy/release-servers.sh` takes the two files as its last arguments and refuses one that does not stand here. The download Worker (`../worker/install-names.mjs`) must be deployed with these names before a manifest lists them.

| In the manifest | `engine-x86_64-linux` | `package-php` |
| --- | --- | --- |
| Program | Wasmer | PHP, as a package for Wasmer |
| Version | 7.6.0 with our 100 patches (`7.6.0-p100` in the tool store) | 8.3.21 (package `php/php-64` 8.3.2102) with one repair |
| SHA-256 | `147ae1f2682d4d85630f47d74677d429bac3cf0c51acaa60c5a0e75de40cd588` | `57e4456fecc2bd3bdc6805e45127cb4e580933d5d87dbc99d65769c179b03da0` |
| Size | 135,431,608 bytes | 66,627,849 bytes |
| Made from | <https://github.com/wasmerio/wasmer>, tag v7.6.0, commit `5684dea91d0d2d70d13ba667b77dcb2ff5ea123c` | <https://cdn.wasmer.io/webcimages/f201cfa808fb34f2aa284861ab11ea7c7186dde303024f945f13f0b137f9c407.webc>, published by `php` on wasmer.io on 2025-06-16 |
| Made by | the row `wasmer` of `../tools.json`, the same file as in the tool store, SHA-384 `bdc9033ae6846630f8bd187863c7ee6fab93cdb56c71efde2a21980d3784900d775acecdb8fbf0c2c884a80cc485ef55`. The source with the patches is commit `b376e8aad00b633abe7c89683b87ea1a4acfb65d` of <https://github.com/fschutt/wasmer>; the three patches named `napi-*` go into its submodule `lib/napi` | the row `wasix-php` of `../tools.json`: `../php/build.sh`, which gives SQLite the function that was missing (`../php/patch_fchmod.py`) |
| What is changed | the 100 patches that the row `wasmer` names, in `../wasmer-bugs/`, each with its reason | 4 bytes of data in the module `php` |
| Licence | MIT, with V8 (BSD-3-Clause) and Rust crates | PHP-3.01, with libmbfl and libbcmath (LGPL-2.1, parts of PHP) and about 25 libraries |

The full texts are in the file `licences` of the same manifest (`https://tools.azlin.io/install/azproxy/azproxy-licences`), which `../../azproxy/build-servers.sh` makes: `licences/parts.tsv` names the parts that are no Rust crates, `licences/engine-commit` the commit of the engine, and cargo names the crates.

There is no `engine-aarch64-linux` yet.

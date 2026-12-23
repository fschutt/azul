# The files of a release of azproxy that are not built from this repository alone

The manifest of azproxy can list two files that AzWorkspace puts on a server with "Run apps on this server": the engine and the PHP package. We publish them, so this page says where they come from. A file with another SHA-256 needs its own row before it goes into a manifest: `libs/azproxy/release-servers.sh` takes the two files as its last arguments and refuses one that does not stand here. The download Worker (`../worker/install-names.mjs`) must be deployed with these names before a manifest lists them.

| In the manifest | `engine-x86_64-linux` | `package-php` |
| --- | --- | --- |
| Program | Wasmer | PHP, as a package for Wasmer |
| Version | 7.6.0 with 101 of our patches | 8.3.21 (package `php/php-64` 8.3.2102) with one repair |
| SHA-256 | `1ff174d20d427316118076b788ebaf3f0a910029a0d4781161fe31f06ade9777` | `57e4456fecc2bd3bdc6805e45127cb4e580933d5d87dbc99d65769c179b03da0` |
| Size | 135,439,016 bytes | 66,627,849 bytes |
| Made from | <https://github.com/wasmerio/wasmer>, tag v7.6.0, commit `5684dea91d0d2d70d13ba667b77dcb2ff5ea123c` | <https://cdn.wasmer.io/webcimages/f201cfa808fb34f2aa284861ab11ea7c7186dde303024f945f13f0b137f9c407.webc>, published by `php` on wasmer.io on 2025-06-16 |
| Made by | `../ingest.sh wasmer`, SHA-384 `511456a926d2ff2df8c1d9eb7c0459e8496336c6771b8cdda031f9042c32f0b3cfedf5c0fe9f3b05983163b936877e50`. The source with the patches is commit `9d531bd7d54f88517454069e5815b1ea6a72d3a6` of <https://github.com/fschutt/wasmer>; three patches (napi-thread-env-ids, napi-busy-thread, napi-globals-at-exit) go into its submodule `lib/napi` | the row `wasix-php` of `../tools.json`: `../php/build.sh`, which gives SQLite the function that was missing (`../php/patch_fchmod.py`) |
| What is changed | the patches that the row `wasmer` of `../tools.json` names, in `../wasmer-bugs/`, each with its reason, without `fork-where-asked`, `killed-child-with-threads` and `end-leaves-started-programs` | 4 bytes of data in the module `php` |
| Licence | MIT, with V8 (BSD-3-Clause) and Rust crates | PHP-3.01, with libmbfl and libbcmath (LGPL-2.1, parts of PHP) and about 25 libraries |

The full texts are in the file `licences` of the same manifest (`https://tools.azlin.io/install/azproxy/azproxy-licences`), which `../../azproxy/build-servers.sh` makes: `licences/parts.tsv` names the parts that are no Rust crates, `licences/engine-commit` the commit of the engine, and cargo names the crates.

There is no `engine-aarch64-linux` yet.

# The files of a release of azproxy that are not built from this repository alone

The manifest of azproxy can list three files that AzWorkspace puts on a server with "Run apps on this server", the engine, one for each processor, and the PHP package, and one that `azproxy package` and `azproxy deploy` fetch for a site whose PHP runs in the browser. We publish them, so this page says where they come from. A file with another SHA-256 needs its own row before it goes into a manifest: `libs/azproxy/release-servers.sh` takes the four files as its last arguments and refuses one that does not stand here. The download Worker (`../worker/install-names.mjs`) must be deployed with these names before a manifest lists them.

The SHA-256 of the file for each name in the manifest. `release-servers.sh` takes no other file for that name:

```
engine-x86_64-linux 42dd613d73e4f93d4946bfc2f330e98f4089478e901198ff735b7c20d9b7b62f
engine-aarch64-linux 8dd0a2eb0a31a0a6c99ed251f668b3690d45f03ca8de46d40dd21d318dc74778
package-php c34e6e4a190fed982fdc202b6e7324b657e12f6a05414e01abb5f4d3cf3b878c
package-php-browser 80ac877407146f7d263ffc8b46844b8fad6d6b9a78ba6c6abd7fed044cf2f299
```

| In the manifest | `engine-x86_64-linux` | `engine-aarch64-linux` | `package-php` |
| --- | --- | --- | --- |
| Program | Wasmer | the same | PHP, as a package for Wasmer |
| Version | 7.6.0 with 114 of our patches | 7.6.0 with 114 of our patches | 8.3.38 |
| Size | 135,409,776 bytes | 135,413,896 bytes | 72,511,766 bytes |
| Made from | <https://github.com/wasmerio/wasmer>, tag v7.6.0, commit `5684dea91d0d2d70d13ba667b77dcb2ff5ea123c` | the same | the releases of PHP and of its libraries, with address and SHA-256 in `../php/sources.tsv` |
| Made by | `../ingest.sh wasmer`, SHA-384 `b4a4eef713bf396c2475b4aaf31937fa6ab84f012fe5fae1523a3568b6bff53bdac5511332b7ca8e0dde0c90fb235901`. The source with the patches is commit `09723a514ca0a1908283d5c160e6d0596942d8c2` of <https://github.com/fschutt/wasmer>; the patches napi-* go into its submodule `lib/napi` | the same, with `AZCI_TARGET=aarch64-unknown-linux-gnu`, SHA-384 `ed18b0e05295954714fa21bd57caeca5fcd2010d378f40d7b8fdbf0594bc9363a74d3ec44df6922945ceb23fe2cfe191` | the row `php` of `../tools.json`: `../php/build.sh ingest`, the same bytes on every computer |
| What is changed | the patches that the row `wasmer` of `../tools.json` names, in `../wasmer-bugs/`, each with its reason | the same | `../php/patches`: PHP for WASIX (from <https://github.com/wasix-org/php>, commit `f6ba99e6907d28158ac8f1681e2b81ceb24efc1f`), whole numbers of 64 bits, fibers, `chmod` with an empty name, offsets above 2 GiB, and the check of the stack that PHP has; `../php/magick`: the picture formats and limits of ImageMagick |
| Licence | MIT, with V8 (BSD-3-Clause), Rust crates, and Singlepass, a compiler of Wasmer under BUSL-1.1 (production use for sponsors of Wasmer). We do not use it: every line that starts this engine takes Cranelift. The next engine is built without it | the same | PHP-3.01, with libmbfl and libbcmath (LGPL-2.1, parts of PHP) and the libraries of `../php/sources.tsv` |

The full texts are in the file `licences` of the same manifest (`https://tools.azlin.io/install/azproxy/azproxy-licences`), which `../../azproxy/build-servers.sh` makes: `licences/parts.tsv` names the parts that are no Rust crates, `licences/engine-commit` the commit of the engine, and cargo names the crates.

## `package-php-browser`

PHP 8.3.38 for browsers, one file for every processor: `php.wasm` (as it is and as Brotli), `php.js` and `LICENSES.txt` with the text of every licence in it.

- 7,552,242 bytes. The `php.wasm` in it: `3c8396031c93ffd484ba79c7ec980dca1b6141d87518f88b93dcc6d895320b6d`.
- Made by `WORK=DIR bash libs/php-client/runtime/build.sh` on Linux, x86-64 or aarch64 (each with its own tools): `DIR/out/php-browser`. Two computers made the same `php.wasm`.
- Made from the sources of `../../php-client/runtime/sources.txt` (PHP, zlib, libxml2, Emscripten 7.0.5, with address and SHA-256) and the patch in `../../php-client/runtime/patches`.
- Licences: PHP-3.01 with libmbfl (LGPL-2.1, a part of PHP), Zlib, MIT.

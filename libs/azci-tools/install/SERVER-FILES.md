# The files of a release of azproxy that are not built from this repository alone

The manifest of azproxy can list two files that AzWorkspace puts on a server with "Run apps on this server", the engine and the PHP package, and one that `azproxy package` and `azproxy deploy` fetch for a site whose PHP runs in the browser. We publish them, so this page says where they come from. A file with another SHA-256 needs its own row before it goes into a manifest: `libs/azproxy/release-servers.sh` takes the three files as its last arguments and refuses one that does not stand here. The download Worker (`../worker/install-names.mjs`) must be deployed with these names before a manifest lists them.

The SHA-256 of the file for each name in the manifest. `release-servers.sh` takes no other file for that name:

```
engine-x86_64-linux 1ff174d20d427316118076b788ebaf3f0a910029a0d4781161fe31f06ade9777
package-php c34e6e4a190fed982fdc202b6e7324b657e12f6a05414e01abb5f4d3cf3b878c
package-php-browser 80ac877407146f7d263ffc8b46844b8fad6d6b9a78ba6c6abd7fed044cf2f299
```

| In the manifest | `engine-x86_64-linux` | `package-php` |
| --- | --- | --- |
| Program | Wasmer | PHP, as a package for Wasmer |
| Version | 7.6.0 with 101 of our patches | 8.3.38 |
| Size | 135,439,016 bytes | 72,511,766 bytes |
| Made from | <https://github.com/wasmerio/wasmer>, tag v7.6.0, commit `5684dea91d0d2d70d13ba667b77dcb2ff5ea123c` | the releases of PHP and of its libraries, with address and SHA-256 in `../php/sources.tsv` |
| Made by | `../ingest.sh wasmer`, SHA-384 `511456a926d2ff2df8c1d9eb7c0459e8496336c6771b8cdda031f9042c32f0b3cfedf5c0fe9f3b05983163b936877e50`. The source with the patches is commit `9d531bd7d54f88517454069e5815b1ea6a72d3a6` of <https://github.com/fschutt/wasmer>; three patches (napi-thread-env-ids, napi-busy-thread, napi-globals-at-exit) go into its submodule `lib/napi` | the row `php` of `../tools.json`: `../php/build.sh ingest`, the same bytes on every computer |
| What is changed | the patches that the row `wasmer` of `../tools.json` names, in `../wasmer-bugs/`, each with its reason, without `fork-where-asked`, `killed-child-with-threads` and `end-leaves-started-programs` | `../php/patches`: PHP for WASIX (from <https://github.com/wasix-org/php>, commit `f6ba99e6907d28158ac8f1681e2b81ceb24efc1f`), whole numbers of 64 bits, fibers, `chmod` with an empty name, offsets above 2 GiB, and the check of the stack that PHP has; `../php/magick`: the picture formats and limits of ImageMagick |
| Licence | MIT, with V8 (BSD-3-Clause) and Rust crates | PHP-3.01, with libmbfl and libbcmath (LGPL-2.1, parts of PHP) and the libraries of `../php/sources.tsv` |

The full texts are in the file `licences` of the same manifest (`https://tools.azlin.io/install/azproxy/azproxy-licences`), which `../../azproxy/build-servers.sh` makes: `licences/parts.tsv` names the parts that are no Rust crates, `licences/engine-commit` the commit of the engine, and cargo names the crates.

There is no `engine-aarch64-linux` yet.

## `package-php-browser`

PHP 8.3.38 for browsers, one file for every processor: `php.wasm` (as it is and as Brotli), `php.js` and `LICENSES.txt` with the text of every licence in it.

- 7,552,242 bytes. The `php.wasm` in it: `3c8396031c93ffd484ba79c7ec980dca1b6141d87518f88b93dcc6d895320b6d`.
- Made by `WORK=DIR bash libs/php-client/runtime/build.sh` on Linux, x86-64 or aarch64 (each with its own tools): `DIR/out/php-browser`. Two computers made the same `php.wasm`.
- Made from the sources of `../../php-client/runtime/sources.txt` (PHP, zlib, libxml2, Emscripten 7.0.5, with address and SHA-256) and the patch in `../../php-client/runtime/patches`.
- Licences: PHP-3.01 with libmbfl (LGPL-2.1, a part of PHP), Zlib, MIT.

## `machine-firecracker-x86_64-linux` and `machine-firecracker-aarch64-linux`

Firecracker 1.19.0, the program that makes a virtual machine of its own for a job (`azci run --native --secure`). We build it, because its publisher signs neither the tag nor the files. The rows with the SHA-256 come when two builds in two folders gave the same bytes; until then no manifest can list these names.

- Sources, unchanged: <https://github.com/firecracker-microvm/firecracker>, tag v1.19.0, commit `2877ca690fcb45557ec9322bd5cca36a5883d941`, tree `ae2908c27423ea7bbec307bd7a37b7d78e916842`, its `Cargo.lock` `93e8957320dc18a2322bcbf53cfa0cbe254146f5d3526be2c0fa8af7799f160a` (`--locked`), no features.
- Made by `../machine/firecracker.sh`, with Rust 1.100.1 for musl. The filter of system calls comes from `resources/seccomp` of the same tree, turned into its final form by libseccomp 2.6.2. The headers are those of musl 1.2.6. `made-with.txt` of the build names the compilers.
- `../machine/firecracker-publisher.sh` fetches the publisher's own file, for a comparison only.
- Licence: Apache-2.0. `LICENSE`, `NOTICE` and `THIRD-PARTY` of the tree and `CRATES`, the licence texts of the crates in it, go beside the program.

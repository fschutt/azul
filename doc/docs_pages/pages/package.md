# Package a page

## What it is

A page is a folder with a file `sdt.toml`. `azproxy package` turns the folder into one file that ends in `.sdt`. The file is a zip. Your owner key signs it, and every proxy checks the signature before it serves the file.

## How it works

`sdt.toml` names the site: its hosts, its kind, its routes, its headers and its cache rules. The command reads every file under the folder and checks it against `sdt.toml`. It writes one zip file with these entries: `sdt.toml` with a table of build facts, its signature `sdt.sig`, the files under `files/`, and a gzip copy and a br copy under `variants/` for each file that gets at least 5 percent smaller.

The file is written under a temporary name, read back with the reader that a proxy uses, and compared with its digests. Then it gets its name.

The first run makes your owner key and the id of the first host of the site. Both stay the same for every later build, so a proxy that pinned the publisher takes each next build. Every build has a version number: one more than the highest build of the host that this computer made, or 1 for a new site.

## Set up

1. Start from a [template](/pages/proxy/docs/templates), or write an `sdt.toml` by hand. The smallest one:

```toml
format = 2

[site]
name = "My site"
hosts = ["www.example.org"]
kind = "static"
```

2. Package the folder:

```bash
azproxy package my-site my-site.sdt
```

The answer says what was made and which key signed it. A link to the page ends in `#pk=` and that key.

3. Put the file on a server with `azproxy deploy my-site.sdt --proxy pages`, as [Update and roll back](/pages/proxy/docs/update-and-rollback) shows.

In AzDrive, open or select the folder of the page and choose Package as page (menu, or the ribbon group Pages). The file is written next to the folder. AzDrive packages the folder with the same packager, the same owner key and the same site id as the command line, and the answer says the number of files, the size, the version and the proxy it is for.

The command `/deploy` of AzDrive packages the folder and puts the file in the place that the proxy follows. `/deploy NAME` names the proxy when several are installed. A proxy that follows a [public link or a drive place](/pages/proxy/docs/follow-a-link) takes the file from there.

<!-- scene: pages-package-as-page -->

## Use it

Build a new version of a site. Run the same command again. The version number goes up by one:

```bash
azproxy package my-site my-site.sdt
```

Set a version number by hand. It has to be above every build of the site:

```bash
azproxy package my-site my-site.sdt --version 20
```

Let a file that looks like a secret go into the page on purpose. The path is written as `/PATH`:

```bash
azproxy package my-site my-site.sdt --allow /.env.example
```

Give a build an end. A proxy refuses the file after it, and `azproxy status` shows a live version whose end has passed as expired:

```bash
azproxy package my-site my-site.sdt --valid-days 90
```

Serve a folder or a file on this computer for a look, before it goes anywhere. The plain address listens on this computer only:

```bash
azproxy serve --file my-site --port 8080
```

## Reference

```text
azproxy package FOLDER FILE.sdt [--version N] [--allow PATH] [--valid-days N] [--limit NAME=VALUE]
azproxy package OLD.sdt NEW.sdt --site HOST [--version N] [--limit NAME=VALUE]
```

- `--version N`: the number of this build. It has to be above every build of the site.
- `--allow PATH`: a path that looks like a secret and goes into the page on purpose. Can be given more than once.
- `--valid-days N`: the file names an end N days from now, from 1 to 366.
- `--limit NAME=VALUE`: change a cap for this run. `azproxy help limits` lists them.
- `--site HOST`: with a file of an earlier version: the host the page serves.

The tables of `sdt.toml`:

- `format`, `min_azproxy`: the format number and the least version of the program.
- `[site]`: `name`, `hosts` (lower case), `kind` (`static`, `wasix` or `client-run`).
- `[package]`: `root` (the folder inside this one that holds the site, `.` by default), `exclude` (patterns left out), `allow` (paths that look like a secret and stay in).
- `[routes]`: `index` (default `["index.html"]`), `not_found`, `error_403`, `error_500`, `error_503`, `deny` (paths that answer 403), `preview_only`, `static`.
- `[[redirect]]`: `from`, `to`, `status` (301, 302, 303, 307 or 308; 301 by default).
- `[[rewrite]]`: `from`, `to`, `only_if_missing`.
- `[[header]]`: `match` and `set`, a table of header names and values.
- `[[cache]]`: `match`, `ttl` (a number with `s`, `m`, `h`, `d` or `y`), `immutable`, `revalidate`, `stale_while_revalidate`, `stale_if_error`. A file whose name carries its hash is `immutable`; the other files are `no-cache`.
- `[[limit]]`: rate limits for paths, see [Who may visit](/pages/proxy/docs/access).
- `[optimize]`: `variants` (`["br", "gzip"]`) and `hashed_names` (`"detect"`, `"off"` or a list of patterns).
- `[deploy]`: `percent`, `preview`, `first` (`"live"` or `"staged"`).
- `[client]`, `[client.app]`, `[[client.runtimes]]`: a page that runs in the browser (kind `client-run`).
- `[visitors]`: `sign_in`, the sign-in the page asks for: `anonymous`, `idp`, `passkeys`, `team`, `keys` or `users`. The admin reads it in [Send a page for approval](/pages/proxy/docs/approval); who may visit is set in AzWorkspace.
- `[run]`, `[health]`, `[app_cache]`: an app that the app runner starts (kind `wasix`), see [Sites that run an app](/pages/proxy/docs/app-sites).

A page that sets `requires = ["cross-origin-isolation"]` gets the headers `Cross-Origin-Opener-Policy: same-origin` and `Cross-Origin-Embedder-Policy: require-corp` on every answer.

Every refusal is one sentence that names the file and the way out. A warning is a line that starts with `azproxy: warning:`, and the file is made anyway.

Where the keys are kept:

- The owner key is an entry of the system keyring (service `io.azlin.azproxy`, item `owner-key`) in a build with the `keyring` feature, and the file `owner.key` (mode 0600) in the folder of azproxy otherwise, or when the system has no keyring.
- AzDrive reads the same keyring entry. It asks for the key when a page is packaged and at no other time.

An `.sdt` file from an earlier version of azproxy becomes the zip form with `azproxy package OLD.sdt NEW.sdt --site HOST`. The command opens it with your owner key, keeps its site id and publisher, and gives the next version number.

## Limits

- A file that looks like a secret (`.env`, `*.pem`, `id_*`, `.git/`) is refused. Take it out of the folder, or name it with `--allow` or `[package] allow`.
- Links in the folder are refused. `.DS_Store` is left out.
- A `.sdt` file holds at most 100,000 files and 512 MiB by default. Raise a cap with `--limit`, up to the hard limits in [Limits](/pages/proxy/docs/limits).

## Works with

- [Start a site from a template](/pages/proxy/docs/templates): the folder to package.
- [Update and roll back](/pages/proxy/docs/update-and-rollback): put the file on the servers.
- [AzDrive](/apps): Package as page and `/deploy`.

## More

Back to the [Page Proxy documentation](/pages/proxy/docs).

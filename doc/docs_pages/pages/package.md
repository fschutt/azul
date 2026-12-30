# Package a page

## What it is

A page is a folder with a file `azproxy.json`. `azproxy package` turns the folder into one file that ends in `.sdt`. The file is a zip. Your owner key signs it, and every proxy checks the signature before it serves the file.

## How it works

`azproxy.json` names the site: its hosts, its kind, its routes, its headers and its cache rules. The command reads every file under the folder and checks it against `azproxy.json`. It writes one zip file with these entries: `sdt.toml`, which says what `azproxy.json` says and lists the digest of every file, its signature `sdt.sig`, the files under `files/`, and a gzip copy and a br copy under `variants/` for each file that gets at least 5 percent smaller.

The file is written under a temporary name, read back with the reader that a proxy uses, and compared with its digests. Then it gets its name.

The first run makes your owner key and the id of the first host of the site. Both stay the same for every later build, so a proxy that pinned the publisher takes each next build. Every build has a version number: one more than the highest build of the host that this computer made, or 1 for a new site.

## Set up

1. Start from a [template](/pages/proxy/docs/templates), or write an `azproxy.json` by hand. The smallest one:

```json
{
  "format": 3,
  "site": { "name": "My site", "hosts": ["www.example.org"], "kind": "static" }
}
```

2. Package the folder:

```bash
azproxy package my-site my-site.sdt
```

The answer says what was made and which key signed it. A link to the page ends in `#pk=` and that key.

3. Put the file on a server with `azproxy deploy my-site.sdt --proxy pages`, as [Update and roll back](/pages/proxy/docs/update-and-rollback) shows.

In AzDrive, open or select the folder of the website and choose Package as website (menu, or the ribbon group Websites). The file is written next to the folder. AzDrive packages the folder with the same packager, the same owner key and the same site id as the command line, and the answer says the number of files, the size, the version and the proxy it is for.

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

See a folder or a `.sdt` file on this computer before you deploy it. The page reloads when a file changes. Only this computer can open it; with `--lan` every device in your network can. The preview runs no app and no server function:

```bash
azproxy preview my-site
```

Let your editor complete the keys and say what each one means. Save the schema beside the file and name it at the top of `azproxy.json`. `azproxy package` leaves the schema out of the page:

```bash
azproxy template schema > my-site/azproxy.schema.json
```

```json
{
  "$schema": "./azproxy.schema.json",
  "format": 3,
  "site": { "name": "My site", "hosts": ["www.example.org"], "kind": "static" }
}
```

A PHP site says how long a page is good and where its PHP runs:

```json
{
  "site": { "name": "Blog", "hosts": ["blog.example.org"], "kind": "php", "php": { "runs": "browser" } },
  "pages": [
    { "match": "/", "render": "5m" },
    { "match": "/blog/*", "render": "1h", "on_write": true, "from": "sitemap" },
    { "match": "/imprint", "render": "deploy" },
    { "match": "/account/*", "render": "never" },
    { "match": "/wp-admin/*", "runs": "server" }
  ]
}
```

## Reference

```text
azproxy package FOLDER FILE.sdt [--version N] [--allow PATH] [--allow-found] [--valid-days N] [--php-runtime DIR]
    [--secret-ok PLACE] [--public-code CODE] [--limit NAME=VALUE]
azproxy package OLD.sdt NEW.sdt --site HOST [--version N] [--limit NAME=VALUE]
```

- `--version N`: the number of this build. It has to be above every build of the site.
- `--allow PATH`: a path that looks like a secret and goes into the page on purpose. Can be given more than once.
- `--allow-found`: you have looked at the files that were listed as secrets, and they belong to the site. Each is written into `package.allow` of `azproxy.json`. A `.env`, an `id_*` and `.git/` still need `--allow`.
- `--valid-days N`: the file names an end N days from now, from 1 to 366.
- `--public-code CODE`, `--secret-ok PLACE`, `--php-runtime DIR`: for [PHP in the browser](#php-in-the-browser).
- `--limit NAME=VALUE`: change a cap for this run. `azproxy help limits` lists them.
- `--site HOST`: with a file of an earlier version: the host the page serves.

The keys of `azproxy.json`. A key that is not known is refused, with the line, the path of the key and the nearest name:

- `format`: 3.
- `min_azproxy`: the oldest azproxy that may serve the site. `azproxy package` raises it when the file uses a newer key.
- `site`: `name`, `hosts` (lower case), `kind` (`static`, `php`, `wasix` or `app`), `php` with `runs` (`browser` or `server`), `title`, `icon`, `languages`.
- `package`: `root` (the folder inside this one that holds the site, `.` by default), `exclude` (patterns left out), `allow` (paths that look like a secret and stay in).
- `pages`: `match`, `render` (a time from `1s`, `deploy` or `never`), `on_write`, `runs`, `query` (the names of the query that make a page of their own), and for a pattern the pages that a deploy renders: `paths` (a list) or `from` (`sitemap` or `links`).
- `prerender` (`auto`, `listed` or `off`) and `prerender_max` (200): which pages a deploy renders before it goes live.
- `server_functions`: functions that a page in the browser calls and that run on the server, in PHP or in a WebAssembly program of the site: `name`, `code`, `who`, `input`, `bind`, `output`, `reach`, `hook`, `env`, `limits`. See [Server functions](#server-functions) and [Functions in a program of your own](#functions-in-a-program-of-your-own) below.
- `line`: `tcp`, `udp` and `mail` that a page in the browser asks for. The keys are read, checked and shown for approval; the proxy opens none of them.
- `access`: `mode` and `require`, the paths that only a signed-in visitor reaches, see [Who may visit](/pages/proxy/docs/access).
- `routes`: `index` (default `["index.html"]`), `not_found`, `error_403`, `error_500`, `error_503`, `deny` (paths that answer 403), `preview_only`, `static`.
- `redirects`: `from`, `to`, `status` (301, 302, 303, 307 or 308; 301 by default).
- `rewrites`: `from`, `to`, `only_if_missing`.
- `headers`: `match` and `set`, header names and values.
- `cache`: `match`, `ttl` (a number with `s`, `m`, `h`, `d` or `y`), `immutable`, `revalidate`, `stale_while_revalidate`, `stale_if_error`. A file whose name carries its hash is `immutable`; the other files are `no-cache`.
- `limits`: rate limits for paths, see [Who may visit](/pages/proxy/docs/access).
- `optimize`: `variants` (`["br", "gzip"]`) and `hashed_names` (`"detect"`, `"off"` or a list of patterns).
- `types`: the media type of an extension.
- `deploy`: `percent`, `preview`, `first` (`"live"` or `"staged"`), and when the proxy takes a new version back by itself: `go_back`, `go_back_requests`, `go_back_percent`.
- `client`: `app`, `runtimes`, `requires`: a page that runs in the browser (kind `app`).
- `run`, `health`, `app_cache`, `relay`: a site with a program on the server (kind `php` or `wasix`), see [Sites that run an app](/pages/proxy/docs/app-sites).

How `pages` is read. `match` is a page (`/imprint`), a path with names (`/shop/:item`) or everything below a path (`/blog/*`). The entry with the most literal parts shows an address, and `runs` is taken from it. The first entry of the file that covers a page says how long the page is kept, so write the closer ones first; `azproxy package` warns about an entry that never counts. A page of a PHP site that no entry names is good for one hour and is made again when an approved statement writes to a table that it reads. An entry with `"runs": "server"` and no `render` is not kept.

## PHP in the browser

With `"php": { "runs": "browser" }` the first page comes from the server. The browser then loads PHP and the code of the pages, and makes the next pages itself.

- Every visitor can read the code that his browser runs. `azproxy package` and `azproxy deploy` stop with the names of all these files, and with the columns that the approved statements give. Read them, then repeat the command with `--public-code CODE`. The code is new when the list changes.
- These stay on the server: data files, a script that may hold a password or a key, one with `config` or `settings` in its name, one that opens a database. A page that needs one is made there. `--secret-ok PATH` lets a script go out.
- When a script of a page holds a password that the scan knows for sure, `azproxy package` stops and names the file and the line. Take the password out of the script, or put the code that needs it into a server function.
- WordPress, Drupal, Joomla and phpBB run on the server, and so does a site with server functions.
- No approved statement reads a table of settings or sessions, or names a column with a password. What everybody may see of such a table is read through a view with another name.
- `env` in `php` names the variables of `run.env` that every visitor can read.
- `azproxy package` and `azproxy deploy` fetch the PHP for browsers from the signed release and keep it. `--php-runtime DIR` takes it from a folder.
- A deploy with a deploy key puts nothing into the browser: nobody is there to agree to the list of public files. The PHP then runs on the server, and the job says so.
- `azproxy site client HOST off` ends it for every browser.
- `azproxy site client HOST clean` has every browser delete what it kept and load the site again. Use it when somebody could run a script on a page of the site, after the hole is closed.

## Server functions

A price, a payment, a mail with a password: this PHP stays on the server while the pages of the site run in the visitor's browser. The code of the site calls it as before.

```json
{
  "server_functions": [
    {
      "name": "checkout.begin",
      "code": "Shop\\Checkout::begin",
      "who": ["user"],
      "input": { "cart_id": "int" },
      "bind": { "user_id": "token.sub" },
      "output": { "redirect": "url(https://checkout.stripe.com/*)" },
      "reach": ["https://api.stripe.com"],
      "limits": { "rate": "10/min", "time": "5s", "memory": "128MB" }
    },
    { "name": "checkout.paid", "code": "Shop\\Checkout::paid", "hook": ["Stripe-Signature"] }
  ]
}
```

- `azproxy package` finds functions that have to stay on the server and writes them into the list with the reason under `proposed`. Read each entry, correct it, and remove `proposed`. Until then nothing is packaged.
- `input` names the parameters that a visitor may send, with their types. Every other field is dropped. Names such as `price`, `total` or `role` are refused: the function computes them, or `bind` takes them from the sign-in.
- `output` names the fields that go back. Every other field stays on the server.
- `reach` names the hosts the function may connect to. It has no other network. The database of the site is there without an entry.
- Each call runs in a sandbox of its own that has not seen another call, with the secrets of `run`. A function that runs over its time or its memory is ended.
- A function says no with `throw new \Azl\Refused('The cart is empty.')`: the visitor sees the sentence. Any other error is a line of the log.
- `hook` makes a webhook at `https://HOST/_azl/fn/NAME`. The function gets one `\Azl\Hook` with `body` (the raw bytes) and `header('Stripe-Signature')`, checks the signature, and returns a status, a text or nothing.
- A page without PHP calls a function with `POST /_azl/fn/NAME` and a JSON body.
- `azproxy package` stops when a file for the browser still asks for a secret of the site or uses the kit of a payment company, and names the file and the line.
- A function in a file that also prints a page cannot be loaded alone: move it into a file of its own.

## Functions in a program of your own

A server function can also be in a WebAssembly program that lies among the files of the site. Every kind of site may have one, and a site of files only needs no `run` for it.

```json
{
  "server_functions": [
    {
      "name": "checkout.begin",
      "code": "files/server/pay.wasm::checkout_begin",
      "who": ["user"],
      "input": { "cart": "str(40)" },
      "output": { "order": "str(80)" },
      "env": { "PAY_KEY": "${secret:PAY_KEY}" }
    }
  ]
}
```

In Rust the library `azlin-fn` takes the call and gives the answer back:

```rust
use azlin_fn::{serve, variable, Refused};
use serde_json::json;

fn main() {
    serve(|call| match call.function.as_str() {
        "checkout_begin" => {
            let Some(cart) = call.input["cart"].as_str().filter(|cart| !cart.is_empty()) else {
                return Err(Refused("The cart is empty.".to_string()));
            };
            let key = variable!(call, "PAY_KEY")?;
            Ok(json!({ "order": pay::order_number(cart, key) }))
        }
        _ => Err(call.no_such_function()),
    });
}
```

```bash
cargo add azlin-fn --git https://github.com/fschutt/azul
cargo build --release --target wasm32-wasip1
cp target/wasm32-wasip1/release/pay.wasm site/server/pay.wasm
```

With the feature `https` (`cargo add azlin-fn --features https --git https://github.com/fschutt/azul`) the program can ask an HTTPS service, here one with `"reach": ["https://api.pay.example"]`:

```rust
let (web, url) = (azlin_fn::Https::new(), "https://api.pay.example/v1/orders");
let mut answer = web.agent(url).post(url).header("Authorization", format!("Bearer {key}")).send_json(&call.input).map_err(|error| web.why(url, &error))?;
let order: serde_json::Value = answer.body_mut().read_json()?;
```

The program encrypts the connection itself, so azproxy sees the name of the host and not what is sent. The host needs a hybrid key exchange such as X25519MLKEM768. `Https::new().also_without_hybrid("old.example", "why it has to be")?` also talks to one that has none.

- `code` is the path of the program, starting with `files/` for the folder of the site, then `::` and the name that the program gets as `call.function`. All functions of a site are in one program of at most 16 MiB.
- `azproxy package` puts the program where no visitor can load it.
- `env` names the variables and the secrets of this one function, so the function of a webhook does not get the key that pays. Set a secret with `azproxy set --site shop.example.org --secret PAY_KEY --proxy pages < key.txt`. `azproxy status` names each one that is not set, and the functions of the version start when they all are.
- `azproxy package` names each variable that the program asks for and no function has. A call that needs one ends with an error that names it in the log.
- `connect("db.example.org", 5432)` opens a connection to a host of `reach`, here `tcp://db.example.org:5432`. A function whose `env` has `DB_HOST`, or another usual name such as `DATABASE_URL`, reaches the database of the site at `127.0.0.1:3306`.
- A webhook is `call.hook`, with `body` (the raw bytes) and `header("Stripe-Signature")`. It returns a status, a text, `{ "status", "type", "body" }` or `null`.
- `Refused("The cart is empty.")` is a sentence for the visitor. Any other error is a line of the log, and so is what the program prints.
- The program finds the files of its version under `/app` and has a `/tmp` of its own for the length of one call.
- The program of each site has a process, a folder for its compiled code and a memory limit that no other site shares. Compiling it may take 60 seconds. Until it is ready, a call waits as long as its `time` allows.

Coming from `sdt.toml`, the file of earlier versions: `azproxy package` writes an `azproxy.json` that says the same, once, and leaves `sdt.toml` where it is. Comments are not taken over. From then on only `azproxy.json` is read. These names changed; every other table is an object of the same name:

- `[[redirect]]`, `[[rewrite]]`, `[[header]]` and `[[limit]]` are the lists `redirects`, `rewrites`, `headers` and `limits`.
- `[[run.mount]]` and `[[run.job]]` are `run.mounts` and `run.jobs`.
- `kind = "client-run"` is `"kind": "app"`. A PHP site of the kind `wasix` may stay one; `"kind": "php"` adds `pages` and the keys for PHP.
- `format = 2` is `"format": 3`.

Files that are on a proxy already go on working.

A page whose `client.requires` holds `cross-origin-isolation` gets the headers `Cross-Origin-Opener-Policy: same-origin` and `Cross-Origin-Embedder-Policy: require-corp` on every answer.

Every refusal is one sentence that names the file and the way out. A warning is a line that starts with `azproxy: warning:`, and the file is made anyway.

Where the keys are kept:

- The owner key is an entry of the system keyring (service `io.azlin.azproxy`, item `owner-key`) in a build with the `keyring` feature, and the file `owner.key` (mode 0600) in the folder of azproxy otherwise, or when the system has no keyring.
- AzDrive reads the same keyring entry. It asks for the key when a page is packaged and at no other time.

An `.sdt` file from an earlier version of azproxy becomes the zip form with `azproxy package OLD.sdt NEW.sdt --site HOST`. The command opens it with your owner key, keeps its site id and publisher, and gives the next version number.

## Limits

- A file that looks like a secret (`.env`, `*.pem`, `.git/`, a private key under any name) is refused. Take it out of the folder, or name it with `--allow` or `package.allow`.
- `azproxy.json` is at most 1 MiB.
- Links in the folder are refused. `.DS_Store` is left out.
- A `.sdt` file holds at most 100,000 files and 512 MiB by default. Raise a cap with `--limit`, up to the hard limits in [Limits](/pages/proxy/docs/limits).

## Works with

- [Start a site from a template](/pages/proxy/docs/templates): the folder to package.
- [Update and roll back](/pages/proxy/docs/update-and-rollback): put the file on the servers.
- [AzDrive](/apps): Package as website and `/deploy`.

## More

Back to the [Page Proxy documentation](/pages/proxy/docs).

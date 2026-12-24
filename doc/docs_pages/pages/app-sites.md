# Sites that run an app

## What it is

Most sites are static files. A site of the kind `php` runs a PHP app, such as WordPress or Laravel, on the app runner of the proxy. A site of the kind `wasix` runs another program there. The app runs in a sandbox with no network: it takes the requests that the proxy sends it, connects to its database, and to no other app and no other program of the server. It does not connect to itself or to a second process of its own over the network either. Its mails go through your mail server, and it reaches the hosts that its `azproxy.json` names. Around the sandbox the kernel keeps walls of its own (Landlock and seccomp): the process of an app reads its version, its runtime and the system libraries, writes to its own folders and to the cache of compiled code that all apps share, and opens no unix socket. From Linux 6.7 on they also keep it to its own port and the ones of its database, its mails and its hosts. `azproxy status` says which walls a server has. The proxy answers the files of the site itself, sends every other request to the app, and keeps answers of the app for visitors who are not logged in.

## How it works

The proxy and the app runner are two services on the server. `azproxy install --runner` puts the runner on the server after the proxy. The runner is the service `azrun` with a user of its own. A proxy with a runner takes sites of the kinds `php` and `wasix`. A proxy without one refuses them and names the flag.

The `azproxy.json` of the site names the program (`run`), the folders that stay when a new version is served (`run.mounts`), the health check, the jobs that run on a timer (`run.jobs`), and the cache of answers (`app_cache`). A version of the site is the files of the app. The uploads, the backups and a database in a file stay on the proxy and are not part of a version.

A site whose app has a setup step (`run.setup`) is closed until the step has run: every request gets the status 503, and no installer page is reached. The step makes the tables and the admin from the values that you give with the deploy. It runs once for a site, on one server, also when the site has several. A database that holds a site already is left as it is.

## Set up

1. Install the proxy with the runner. `--runner-files` names the folder with `azrun-<triple>` and `wasmer-<triple>` for the server, and a folder `tools` with the packages that the site names. The default is the folder of this program:

```bash
azproxy install --server pages --public --runner --runner-files ~/azrun-files
```

2. Write the folder of the template:

```bash
azproxy template init wordpress my-blog --site blog.example.org --language en_US --database outside --download
```

`--download` gets WordPress and its language from wordpress.org and checks the checksum of the program. With `--database small` the database is a file on the server, for trying out: the version of a new site then stays a preview.

3. Write the title, the name and the e-mail address of the admin into `my-blog/setup.json`, and deploy the folder. The version is on the servers and no visitor sees it:

```bash
azproxy deploy my-blog --proxy pages --setup-later
```

4. Give the site its database, a MySQL server with an empty database for this site. The first command reads the password from a file, the third one signs in from the server:

```bash
azproxy set --site blog.example.org --secret DB_PASSWORD --proxy pages < password.txt
azproxy relay bind --site blog.example.org --proxy pages --engine mysql --url mysql://blog@db.example.org:3306/blog --access rw --secret DB_PASSWORD
azproxy relay check --site blog.example.org --proxy pages
```

5. Give the version to everybody and set the site up. The password of the admin is made and shown once:

```bash
azproxy deploy --percent 100 --site blog.example.org --proxy pages --setup-later
azproxy site setup blog.example.org my-blog/setup.json --proxy pages --generate-password
```

The answer names the admin, and the site is open. Between the two commands every visitor gets the status 503. In a CI job with a deploy key, `azproxy deploy FOLDER --setup setup.json` puts the version live and sets the site up. The password comes from the standard input or from `AZPROXY_SETUP_PASSWORD`.

6. Ask for the certificate, as [Connect your domain](/pages/proxy/docs/connect-your-domain) shows.

<!-- scene: pages-wordpress-first-install -->

## Use it

Update the site: package the folder again and deploy it. The database and the uploads stay. One version of a WordPress site runs at a time, because two versions would write to one database file. The proxy takes a snapshot of the database before it switches versions.

Give an admin a new password. It ends every session of the admin:

```bash
azproxy site password blog.example.org ada --proxy pages --generate-password
```

AzWorkspace does the same with "New WordPress website" and "New admin password" under Websites.

Send mail: name your mail server once, and the app sends through it from the next mail on. WordPress needs no plugin for it. The password comes on standard input:

```bash
azproxy mail set --site blog.example.org --host mail.example.org --user blog --from blog@example.org --proxy pages < password.txt
azproxy mail test --site blog.example.org --to me@example.org --proxy pages
```

AzWorkspace has the same form under Advanced on the Health page of the site.

A version that only a [preview](/pages/proxy/docs/update-and-rollback) shows sends no mails: somebody can try a shop in it, and azproxy sends the customers of the shop nothing. The app gets a good answer, and `azproxy mail status` shows how many mails there were and the last address. With `azproxy mail set --site blog.example.org --previews send --proxy pages` they go out like the ones of the site.

A link to the live version, or to one that a share of the visitors gets, opens the app of the site: its mails go out, and `azproxy preview` says so. A preview on a database outside the servers writes into the database of the live site, also what a plugin puts there to mail later. A mail service that the app reaches by its address, one of the hosts in `reach`, gets the calls of a preview like the ones of the site.

Reach a host, such as the one of a payment provider: add `"reach": ["https://api.stripe.com"]` to `run`, and confirm the host when you deploy. `azproxy hosts --site blog.example.org --proxy pages` shows the hosts of each version, and the ones that the app asked for and did not get to.

## Reference

The keys of `azproxy.json` for an app, as the WordPress template sets them:

- `site.kind`: `php`, or `wasix` for another program.
- `pages`: how long a page is kept, and the admin area with `"runs": "server"`, see [Package a page](/pages/proxy/docs/package).
- `package`: `root`, `exclude`: the folder of the app and the files that stay on the proxy.
- `routes`: `deny`: paths that answer 403. `preview_only`: paths that only a browser with an active preview link reaches; every other visitor gets 403. `static`: prefixes that the proxy answers itself, `"from": "tree"` (the files of the version) or `"from": "mount:NAME"` (a folder that stays).
- `limits`: rate limits per address and per site.
- `run`: `runtime` (tool, version, sha256), `command`, `port`, `workdir`, `network`, `reach` (hosts as `https://NAME`, at most 32), `overlap`, `secrets`.
- `run.cookies`: `person`, the cookies that say who is signed in (by default every cookie that is not known; name them when nobody signs in by a value in the address or by a header of his own), and `visitor`, the ones that change a page and do not say who somebody is, such as a cart or a language. Names, `name*` or `*name`. The template of WordPress has them.
- `run.processes`: `"several"` when nothing is lost while two processes of the app work at once: it locks no files and keeps everything in its database and in the folder of its uploads. It gets more processes when its database is behind the proxy (`azproxy relay bind`) and its PHP sessions are where all of them find them. Without the word an app has one process on a server. A job is a process of its own beside it. The template of WordPress has it.
- `run.limits`: `memory_mb`, `site_memory_mb`, `request_seconds`, `body_mb`, `concurrency`, `queue`, `queue_seconds`, `start_seconds`, `drain_seconds`.
- `run.env`: environment variables of the app. `${HOST}` is the host of the site and `${secret:NAME}` a secret.
- `run.mounts`: `guest`, `from` or `persist`, `quota_mb`, `exclusive`, `preview` (`copy`, `ro` or `empty`). The app finds the folders that stay in `AZL_KEPT_FOLDERS`, with a colon between two.
- `run.jobs`: `name`, `command`, `every` or `when`, `timeout_seconds`. `azproxy status` shows how the last run of each job ended. A job that failed is a problem of the site in `azproxy site list` and in AzWorkspace until it runs again and ends well.
- `run.setup`: `command`, `timeout_seconds`, `values`, `secrets`: the step that sets a new site up. It reads one JSON object on its standard input: `do` (`check`, `setup` or `password`), `id`, `holder`, `issued` (when you gave the order), `lease_seconds`, `site`, `values`, `secrets`. It ends with 0 when the site is set up, with 3 when it is empty, with 4 when another server is at it, with 5 when the database holds something else, and with 6 when it cannot say whether the order was carried out. A `setup` can also reach a site that is set up: the step changes nothing then, and ends with 0 when the same order (`id`) made the site, or with 5 when the site was there before. The last line that starts with `setup: ` is shown to you. WordPress and Laravel have theirs ready made: `azproxy template init` and `azproxy package` write it.
- `setup.json` of WordPress: `title`, `admin`, `email`, `language`, `timezone`, `theme`, `plugins`, `public`, `database` (`small` or `outside`). Of Laravel: `admin`, `email`, `columns`, `seed`, `database`. A password does not belong in this file.
- `health`: `path`, `expect`, `wait_seconds`, `interval_seconds`, `fail_after`.
- `app_cache`: `warm`, `ttl`, `stale_while_revalidate`, `stale_if_error`, `max_entry_kb`, `max_mb`, `max_variants_per_path`, `ignore_query`, `bypass`, `bypass_query`, `allow_cookies`.

What the cache of answers keeps: an answer 200 to a `GET` of a visitor who is not logged in (no `Authorization`, no cookies but the ones of counting scripts, of Stripe's script and of `allow_cookies`, where the WordPress template names the ones of WooCommerce's scripts, no path of `bypass`, no name of `bypass_query` in the address) that sets no cookie but the ones of `allow_cookies`, is not `private`, `no-store` or `no-cache`, and fits in `max_entry_kb`. A search, a preview and an address that does something (`action`, a token) are never kept, also when `bypass_query` does not name them; the WordPress template names there what a shop does by a link (`add-to-cart`, `remove_item`). An address with a query is kept when `warm` names it, or when a page of the site links to the same path with the same names; a link with `rel="nofollow"` does not count. It is kept as well once several different visitors have asked for it within the hour, unless its names stand in links with `rel="nofollow"`. Every other address with a query goes to the app for each visitor, with his cookies. A name that changes nothing on the page, as the ones of a campaign, belongs into `ignore_query`. The next visitors get it from memory with an `Age` header for `ttl`. A `POST`, `PUT` or `DELETE` that the app answers under 400 drops every kept page of the site, and so does a new version. After a version is live for everybody, the proxy fetches each path of `warm` (at most 32) once.

What many visitors ask for is ready before they come: after a change the proxy makes the most asked pages again first, and when the app has nothing else to do, it makes the pages that they link to. When the memory is full, the pages go first that hardly anybody asks for. For this the proxy counts how many different visitors asked for an address in the last hour, and it stores no address of a visitor.

`azproxy status` lists the most asked pages, and for each one that the app still answers itself, why: it sets a cookie, for example, and which one. If you know that this cookie changes no page, as the one of a plugin that counts views, put its name into `allow_cookies` (`"name*"` for all that begin so). The page is then kept without the cookie. Do not name a cookie of a sign-in, a cart or a language there: every visitor would get the same page.

A plugin that counts views in the app does not see the views that are answered from memory, as with every page cache. The numbers of the proxy count them all: `azproxy numbers`.

What the proxy keeps of the database: the answers to the questions that an app such as WordPress asks for its pages, from the second time on, up to 64 MB for a site and a tenth of the memory of the server for all sites. A write to a table makes the answers from it old, on every server of the network, and the proxy asks for them again in the background. A change by another way, such as the console of your database provider, shows after ten minutes at most, or at once with [Show changes now](/pages/proxy/docs/database). A visitor with a cart gets a page of his own that is made from these answers, and his cart itself always comes from the database. Visitors who are signed in, forms and jobs always ask the database. When somebody who is signed in opens a page again, the proxy asks the questions of the last time all at once, so the page does not wait for one after the other. `"ask_ahead": false` in `run` turns this off. Both work for WordPress and for every PHP app that takes the user of its database from `AZL_DB_USER`, `DB_USER`, `DB_USERNAME` or `DATABASE_URL`, opens its connection new for each request and sends its questions as text (`mysqli`, or PDO with emulated prepares). `azproxy status` shows how many answers are kept and how many questions they answered.

A PHP app sends its mails with `mail()`, and nothing has to be changed or installed for it. A mail goes to all of its receivers or to none. When `mail()` cannot be set up, as with a settings file of PHP outside of the version, the log of the app says so. For an app with its own mailer there are `SMTP_HOST`, `SMTP_PORT`, `SMTP_USER` and `SMTP_PASSWORD`, a login that is good for this app on this server and nowhere else. `MAIL_HOST`, `MAIL_PORT`, `MAIL_USERNAME`, `MAIL_ENCRYPTION`, `MAILER_DSN` and `MAILER_URL`, the names of Laravel and Symfony, get these values when `run.env` has them, and `MAIL_PASSWORD` comes with `MAIL_USERNAME`; the template of Laravel and `azproxy package` write them. With `MAIL_MAILER` set to `log`, Laravel writes its mails into the log and sends none. The login of your mail server stays with the proxy. Every mail has the sender that you set; another address that the app names becomes the address for answers. A mail has at most 25 MB and 50 recipients, and a site has a limit for one hour on each server (`--per-hour`, 200 recipients by default). `azproxy mail status` shows what became of the last mails. A mail whose end the mail server did not answer is named unknown, and the proxy sends it no second time. The server functions of a site do not send mails.

What the app finds for its hosts: `HTTPS_PROXY`, which curl and most libraries read by themselves, and `AZL_HOSTS` with the list. In PHP that is curl, and `file_get_contents()` and the other functions that open an address when `allow_url_fopen` is on. A call with a context of its own, and `fsockopen()`, need the proxy from the app. The proxy connects at port 443 to a host of the list and to no other, and only for HTTPS with that name. A name that leads to a private address or to the server itself is refused.

While a new version does not start, the one before goes on answering. When azproxy starts again in that time, the app of this older version sends no mails and reaches no hosts for a few seconds.

While the app starts, a request waits up to ten seconds for it, unless another server of the network can answer. The first answer of `health.path` may take as long as a request may (`request_seconds`). The proxy asks `health.path` every ten seconds, and an app that does not answer three times in a row is started again. An app waits until each password that it names in `run.secrets` is set: `azproxy deploy` and `azproxy status` say `DB_PASSWORD is not set`, and it starts by itself when you have set it. After a start of azproxy itself its ports open when the sites are loaded, after 20 seconds at the latest: until then a browser goes to the next address of the name. azproxy and azrun tell systemd that they answer, and one that hangs for 90 seconds is started again.

While the database does not answer, visitors see the pages that are kept, with a line on top that says so. A sign-in, a form or an order gets a page with the status 503, so nothing is lost without a word. A comment or another text stands on that page and is sent again with one press; a form with a password, a code, a card number or a file is not shown. When the database is back, the proxy makes every page again.

## Limits

- The runner and the servers run Linux.
- `memory_mb` is the limit of each process of an app. An app with `"processes": "several"`, such as a WordPress whose database lies outside, gets more processes when visitors wait, up to eight, and more than the server has processors only while these are idle. `site_memory_mb` is the limit of all its processes together; without it only the share of the server for all apps counts, 60 percent of its memory (`azproxy install --runner --runner-memory PERCENT`).
- A process that holds more than `memory_mb` for ten seconds starts anew between two requests. A process that takes more than one and a half times as much is ended by the system at once, and so is one of the processes when all of an app take more than one and a half times `site_memory_mb`. Until a process has answered for the first time, and for a job, the cap is at least 1.5 GB (more on a server with more than 4 processors), because the engine compiles the program then. Besides its cap, a process may have as much as `memory_mb` in the swap of the server. The other apps go on. The server functions of all sites together have a cap of their own, half of what the app runner may hold and at least 1.5 GB; when they meet it, the system ends one call. No cap is higher than nine tenths of what all apps may hold together, or than `memory_mb` where that is more, so on a server with less than 3 GB these caps are lower, and there the server functions may take nearly all of it. The state of the app and its log say which cap ended a process, and `azproxy status` says whether the caps are in force, and whether so little memory is left that one app could slow or end another.
- A WordPress site holds about 450 MiB of memory before the app runs a line. The template sets `"memory_mb": 1024` and `"concurrency": 1`.
- A template of the kind `php` is written with `azproxy template init`. AzDrive offers the templates of the kinds `static` and `app`.

## Works with

- [Start a site from a template](/pages/proxy/docs/templates): the `php`, `wordpress` and `laravel` templates.
- [Update and roll back](/pages/proxy/docs/update-and-rollback): preview links and shares.
- [Who may visit](/pages/proxy/docs/access): denied paths and rate limits.

## More

Back to the [Page Proxy documentation](/pages/proxy/docs).

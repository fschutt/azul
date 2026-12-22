# Docs written ahead of the code

The input of the pre-deploy truth check. One line each: page | section | what code is missing. Not shown on the site.

- /pages/proxy/docs | Send a page for approval | Built: "Send to admin" in AzDrive, Requests and "What this page asks for" in AzWorkspace, the signed approval in `azproxy`. Not run yet: the whole way with two people (`apps/workspace/scripts/page_approval_e2e.py`); the servers need this `azproxy`.
- /pages/proxy/docs | A database for a page | SQL relay core, libSQL/MySQL wire backends, set/check binds, secret columns, Disable deny list, Unix socket mount, and handle-only `statements.toml` separation exist in `azproxy`/`sdt`/`azrun`; unmodified WordPress `wpdb` still needs a MySQL wire frontend or `db.php` drop-in, and `.sdt` zip embedding of `statements.toml` needs `libs/sdt/src/pack.rs`.
- /pages/proxy/docs | A database for a page (Limits) | server-side relay limits (`stmts_per_10s`, `conns_per_token`, `handles_cap`, `session_life_s`, `who_may_write`, `row_cap`) are wired in `azproxy::relay`; per-site UI editing of all limits in AzWorkspace is not built yet.
- /pages/proxy/docs | A database for a page (Bursts, Cache) | `sqlgate` burst queue and result cache are wired into the server-side `azproxy` SQL relay; client-side PHP-wasm runtime caching awaits a PHP-wasm runtime.
- /pages/proxy/docs | A database for a page (audit log) | relay hash-chained audit log, Verify, and JSON/CSV export are built in `azproxy::relay`, `workspace-core`, and AzWorkspace.
- /pages/proxy/docs | Who may visit | the screen in AzWorkspace (open the page, Who may visit); the modes, `azl.signIn()`, the tokens and the site's own users are built in `azproxy::visitor` and set with `azproxy access`. The relay reads the token when its route `/_azl/sql` has landed (lane R).
- /sdk/docs | Spaces and devices | single sign-on, groups, quotas and retention of a space in AzWorkspace; a group or an application as the principal of `grant`.
- /sdk/docs | Quick start, Login and storage | `SyncClient.connect` and `join` with a host name answer Unsupported (the folder service is built): so spaces, roles, versions, links and logs exist on a folder only.
- /workspace/docs | Servers (Programs) | Automatic mesh join after `azci install --ssh` from AzWorkspace (buffered `SshTransport::run` cannot run interactive `azci join`, so install completes as an SSH node and returns `join_error`).
- /workspace/docs | Servers (networks) | signing and handing out the server list from AzWorkspace in a real run.
- /workspace/docs | Runners (machines) | Remote push-update of mesh-only members: updates are pull-only (`azci update --apply`), so `MeshBackend::update` returns `Refused` for mesh-only members (SSH node updates, listing, and SSH/mesh removal are real).
- /workspace/docs | Databases (Servers, Make primary, The primary is gone) | switched off for real servers (`SiteBackend::has_topologies`), so the screen shows one database and the SQL defaults: the running relay of a site does not read from a topology yet: its service has to open the backend with `relay::topology::open` and the app's door with `topology::app_database`. The router, the switch, the commands and the screen are built and tested.
- /workspace/docs | Databases | the Sign-in and Migration screens; Set binding and Edit limits of one statement; Mark as private.
- /workspace/docs | The sections | the Advanced entry under Pages.
- /pages/proxy/docs | Package a page (`pages`, `prerender`) | the keys are read, checked and signed; the proxy does not render pages on a deploy yet and does not keep them by these rules (lane V).
- /pages/proxy/docs | Package a page (`site.php.runs`: browser) | the PHP runtime for the browser and the service worker; until then every page runs on the server.
- /pages/proxy/docs | Package a page (`server_functions`) | functions run, and `POST /_azl/fn/NAME` and the kind `call` of the line answer; that the PHP of a page in the browser calls them (`\Azl\call` of the browser runtime).
- /pages/proxy/docs | Package a page (`line`) | the keys are read, checked and signed; nothing on the server acts on them yet. The WebSocket of the pages is there for the database (`azproxy line on`), and its code for TCP, UDP and mail waits to be joined with these keys (`impl Default for Outside`, libs/azproxy/src/line/mod.rs).
- /pages/proxy/docs | Package a page (`site.title`, `site.icon`, `site.languages`) | the keys are read, checked and signed; AzWorkspace and the packer of apps do not show or use them yet (lane SDT).

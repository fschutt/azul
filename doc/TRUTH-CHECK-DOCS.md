# Docs written ahead of the code

The input of the pre-deploy truth check. One line each: page | section | what code is missing. Not shown on the site.

- /pages/proxy/docs | Send a page for approval | AzDrive "Send to admin" share and the "What this page asks for" review screen; approve signing the page record.
- /pages/proxy/docs | A database for a page | SQL relay core, libSQL/MySQL wire backends, set/check binds, secret columns, Disable deny list, Unix socket mount, and handle-only `statements.toml` separation exist in `azproxy`/`sdt`/`azrun`; unmodified WordPress `wpdb` still needs a MySQL wire frontend or `db.php` drop-in, and `.sdt` zip embedding of `statements.toml` needs `libs/sdt/src/pack.rs`.
- /pages/proxy/docs | A database for a page (Limits) | server-side relay limits (`stmts_per_10s`, `conns_per_token`, `handles_cap`, `session_life_s`, `who_may_write`, `row_cap`) are wired in `azproxy::relay`; per-site UI editing of all limits in AzWorkspace is not built yet.
- /pages/proxy/docs | A database for a page (Bursts, Cache) | `sqlgate` burst queue and result cache are wired into the server-side `azproxy` SQL relay; client-side PHP-wasm runtime caching awaits a PHP-wasm runtime.
- /pages/proxy/docs | A database for a page (audit log) | relay hash-chained audit log, Verify, and JSON/CSV export are built in `azproxy::relay`, `workspace-core`, and AzWorkspace.
- /pages/proxy/docs | A database for a page (More than one database) | replicas, multi-primary, sharding and DBaaS connections in the relay; the Advanced screen in AzWorkspace.
- /pages/proxy/docs | In AzWorkspace | the Pages, Monitor, Versions and Health screens as drawn; per-site charts.
- /pages/proxy/docs | In AzWorkspace (Two versions online) | automatic rollback when the new version fails more often.
- /pages/proxy/docs | Who may visit | the six sign-in modes, `azl.signIn()`, tokens, and mode "the site's own users" (/_azl/auth/site, password_verify rewrite).
- /sdk/docs | Spaces and devices (roles) | `grant`, `revoke` and `open_log` (Unsupported in v1, not in api.txt); roles manager/editor/viewer/uploader; SSO and group sync; new keys on member removal.
- /sdk/docs | Versions | `versions`, `restore_version`, `restore_as_of` answer Unsupported in v1.
- /sdk/docs | Sharing | `create_link`, `links`, `revoke_link` answer Unsupported in v1; the link options (audience, password, expiry and limits, rights, watermark, notify, open log) in AzDrive/AzWorkspace; libs/linkkit and libs/linkpass are placeholders.
- /sdk/docs | Spaces and devices | `invite`, `lockdown`, `lockdown_cancel` answer Unsupported on the folder backend; `SyncClient.connect` to a host name answers Unsupported.
- /storage/docs | Git remote | `git remote add NAME azlin::drive://ID` and `git fetch` of an added remote are not tested; only `git clone azlin::` is.
- /workspace/docs | Servers (Programs) | Automatic mesh join after `azci install --ssh` from AzWorkspace (buffered `SshTransport::run` cannot run interactive `azci join`, so install completes as an SSH node and returns `join_error`).
- /workspace/docs | Servers (networks) | signing and handing out the server list from AzWorkspace in a real run.
- /workspace/docs | Runners (machines) | Remote push-update of mesh-only members: updates are pull-only (`azci update --apply`), so `MeshBackend::update` returns `Refused` for mesh-only members (SSH node updates, listing, and SSH/mesh removal are real).
- /workspace/docs | Databases | the whole Advanced section: Connections, Network mapping, Statements, Sign-in, Columns, Migration, Audit and Health screens; topology (single, primary and replicas, multi-primary, sharded) with Promote; managed database connections; SQL defaults. No UI or core code exists.
- /workspace/docs | The sections | the Advanced entry under Pages.
- /pages/proxy/docs | Package a page (`pages`, `prerender`) | the keys are read, checked and signed; the proxy does not render pages on a deploy yet and does not keep them by these rules (lane V).
- /pages/proxy/docs | Package a page (`site.php.runs`: browser) | the PHP runtime for the browser and the service worker; until then every page runs on the server.
- /pages/proxy/docs | Package a page (`server_functions`, `line`) | the keys are read, checked and signed; nothing on the server acts on them yet (lanes F2 and L).
- /pages/proxy/docs | Package a page (`site.title`, `site.icon`, `site.languages`) | the keys are read, checked and signed; AzWorkspace and the packer of apps do not show or use them yet (lane SDT).

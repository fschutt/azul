# Docs written ahead of the code

The input of the pre-deploy truth check. One line each: page | section | what code is missing. Not shown on the site.

- /pages/proxy/docs | Send a page for approval | AzDrive "Send to admin" share and the "What this page asks for" review screen; approve signing the page record.
- /pages/proxy/docs | A database for a page | the SQL relay in azproxy (statement handles in the .sdt, MySQL/MariaDB/libSQL backends, set/check binds, secret columns), `azproxy package` SQL rewrite, Disable deny list.
- /pages/proxy/docs | A database for a page (Limits) | per-site session life, who may write, rows per statement; relay caps (statements per 10 s, connections per token, handles per site).
- /pages/proxy/docs | A database for a page (Bursts, Cache) | sqlgate burst queue and result cache exist as modules; wiring into the relay and the PHP-wasm runtime is missing.
- /pages/proxy/docs | A database for a page (audit log) | the relay audit chain, Verify and export in AzWorkspace.
- /pages/proxy/docs | A database for a page (More than one database) | replicas, multi-primary, sharding and DBaaS connections in the relay; the Advanced screen in AzWorkspace.
- /pages/proxy/docs | In AzWorkspace | the Pages, Monitor, Versions and Health screens as drawn; per-site charts.
- /pages/proxy/docs | In AzWorkspace (Two versions online) | automatic rollback when the new version fails more often.
- /pages/proxy/docs | In AzWorkspace (Pages kept in memory) | the pinned-in-memory list and the room kept free for surges.
- /pages/proxy/docs | Who may visit | the six sign-in modes, `azl.signIn()`, tokens, and mode "the site's own users" (/_azl/auth/site, password_verify rewrite).
- /sdk/docs | Spaces and devices (roles) | `grant`, `revoke` and `open_log` (Unsupported in v1, not in api.txt); roles manager/editor/viewer/uploader; SSO and group sync; new keys on member removal.
- /sdk/docs | Versions | `versions`, `restore_version`, `restore_as_of` answer Unsupported in v1.
- /sdk/docs | Sharing | `create_link`, `links`, `revoke_link` answer Unsupported in v1; the link options (audience, password, expiry and limits, rights, watermark, notify, open log) in AzDrive/AzWorkspace; libs/linkkit and libs/linkpass are placeholders.
- /sdk/docs | Spaces and devices | `invite`, `lockdown`, `lockdown_cancel` answer Unsupported on the folder backend; `SyncClient.connect` to a host name answers Unsupported.
- /storage/docs | Git remote | `git remote add NAME azlin::drive://ID` and `git fetch` of an added remote are not tested; only `git clone azlin::` is.
- /workspace/docs | Servers (Programs) | the real InstallBackend: ws_backends.rs holds `Unbuilt` for users, so Install/Update answer NotBuilt.
- /workspace/docs | Servers (networks) | signing and handing out the server list from AzWorkspace in a real run.
- /workspace/docs | Pages (Deploy, Roll out, Roll back, Preview, Check now) | the real PagesBackend (`Unbuilt` in ws_backends.rs).
- /workspace/docs | Runners (accept a machine) | the real MeshBackend (`Unbuilt` in ws_backends.rs).
- /workspace/docs | Databases | the whole Advanced section: Connections, Network mapping, Statements, Sign-in, Columns, Migration, Audit and Health screens; topology (single, primary and replicas, multi-primary, sharded) with Promote; managed database connections; SQL defaults. No UI or core code exists.
- /workspace/docs | The sections | the Advanced entry under Pages.

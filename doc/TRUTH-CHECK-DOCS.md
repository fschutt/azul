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

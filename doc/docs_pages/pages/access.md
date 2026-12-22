# Who may visit

## What it is

You decide who may visit a page. Open it to anyone, or ask visitors to sign in with a passkey or with an account you already run. You can also keep it for your team only. The page calls one function, `azl.signIn()`, and handles no token. You pick the mode in AzWorkspace. Visitors reach the site over HTTPS only.

## How it works

One of five sign-in modes is picked in AzWorkspace:

- Anonymous: every visitor who has the address sees the page.
- An identity provider that the owner already runs.
- Passkeys at the site.
- Team members only.
- Key as account.

Besides sign-in, four things control access:

- The files of the version. A path is public when the file is in the `.sdt` file. Paths in `deny` answer 403 even when the file is there.
- Preview links. A browser with a preview link sees a version that is not live.
- `preview_only` paths. Only a browser with an active preview link reaches them.
- Rate limits. A rule in `limits` caps how often one address, and the whole site, may reach a path.

Who may publish is a separate question: only the holder of the owner key. The proxy keeps the id of the publisher and takes only files that this publisher signed, and only commands signed with the control key change a proxy.

## Set up

Pick the sign-in mode in AzWorkspace: open the page and choose Who may visit. In the page, call `azl.signIn()` where a visitor has to sign in. The sign-in mode the page asks for is shown to the admin in [Send a page for approval](/pages/proxy/docs/approval).

<!-- scene: pages-sign-in-modes -->

Close paths in `azproxy.json`:

```json
{
  "routes": { "deny": ["/.git*", "/internal/*"], "error_403": "/403.html" }
}
```

Rate limits for a path. `per_address` caps one visitor, `per_site` the whole site:

```json
{
  "limits": [{ "match": "/contact", "method": "POST", "per_address": "5/min", "per_site": "60/min" }]
}
```

Rebuild, package and deploy the folder. The rules are part of the signed file.

## Use it

Show a staged version to a colleague for two hours:

```bash
azproxy preview --minutes 120
```

Send the link `https://www.example.org/?azp-preview=TOKEN` to the colleague. The token is made on your computer and printed once. The proxy keeps only a hash of it. A link that matches no grant gets the ordinary answer.

Take the links back:

```bash
azproxy preview --revoke
```

Pin who may publish. A proxy that follows a link keeps the publisher id after the `#pk=`. `connect` pins the owner key of this computer by default. `--publisher HEX` pins another key.

Refuse browsers without a post-quantum key exchange:

```bash
azproxy install --ssh root@pages.example.org --key ~/.ssh/id_ed25519 --name pages --public --tls-require-post-quantum
```

## Reference

- `[routes] deny`: a list of path patterns that answer 403.
- `[routes] preview_only`: a list of path patterns that only a browser with an active preview link reaches.
- `[routes] error_403`: the page for a 403.
- `[[limit]]`: `match`, `method`, `scope` (`"app"` for the requests that go to an app), `per_address`, `per_site`, as a number and a unit such as `5/min`.
- Settings of the proxy: `connections` (requests at the same moment, 1024 by default), `per-address` (requests at the same moment for one address, an IPv6 address counted by its /64), `read-seconds`, `write-seconds`, `header-bytes`. See [Limits](/pages/proxy/docs/limits).
- `--proxy-from LIST` on `install`: the balancers in front of the proxy. The caps and the share of a version use the address of the visitor that the balancer names.

HTTPS: TLS 1.3 only, HTTP/1.1 only. Every HTTPS answer carries `Strict-Transport-Security: max-age=15552000`. Plain HTTP answers with a 308 redirect to HTTPS for a host that the certificate names, and 421 for any other host.

## Limits

- A page is public in the mode Anonymous. The other modes need `azl.signIn()` in the page.
- A site has at most 8 preview links at once, each from 1 minute to 7 days.
- The TLS provider of the proxy is not audited, and neither is its ML-KEM code. A TLS front with an audited provider in front of the plain listener, with azproxy on the loopback, covers that need.

## Works with

- [Update and roll back](/pages/proxy/docs/update-and-rollback): preview links.
- [Sites that run an app](/pages/proxy/docs/app-sites): the paths of an app.
- [Limits](/pages/proxy/docs/limits): the caps of the proxy.
- [A database for a page](/pages/proxy/docs/database) and [A log that can be checked](/pages/proxy/docs/audit-log): what a signed-in visitor may do.

## More

Back to the [Page Proxy documentation](/pages/proxy/docs).

# Who may visit

## What it is

You decide who may visit a page. Open it to anyone, or ask visitors to sign in with a passkey or with an account you already run. You can also keep it for your team only. The page calls one function, `azl.signIn()`, and handles no token. You pick the mode in AzWorkspace. Visitors reach the site over HTTPS only.

## How it works

One of six sign-in modes is picked in AzWorkspace:

- Anonymous: every visitor who has the address sees the page.
- An identity provider that the owner already runs.
- Passkeys at the site.
- Team members only. The people of a list sign in with your identity provider, or with a passkey when there is none.
- Key as account. A native app holds a key and signs.
- The site's own users: the user table of the site's database.

A visitor who has signed in has a session on every server of the site. The page gets a token that lives at most 15 minutes and carries the claims you choose, such as `user.id`, `user.email` and `user.group`. The database relay reads them, see [A database for a page](/pages/proxy/docs/database).

With the site's own users you name the table, the id column, the login column, the hash column and the kind of hash (bcrypt, argon2id or phpass). The proxy reads the row and checks the password on the server. The hash never reaches a browser.

Besides sign-in, four things control access:

- The files of the version. A path is public when the file is in the `.sdt` file. Paths in `deny` answer 403 even when the file is there.
- Preview links. A browser with a preview link sees a version that is not live.
- `preview_only` paths. Only a browser with an active preview link reaches them.
- Rate limits. A rule in `limits` caps how often one address, and the whole site, may reach a path.

Who may publish is a separate question: only the holder of the owner key. The proxy keeps the id of the publisher and takes only files that this publisher signed, and only commands signed with the control key change a proxy.

## Set up

Pick the sign-in mode in AzWorkspace: open the page and choose Who may visit. In the page, call `azl.signIn()` where a visitor has to sign in:

```html
<script src="/_azl/azl.js"></script>
<script>
  azl.signIn().then((visitor) => {
    document.title = visitor.name;
  });
</script>
```

A visitor who has not signed in goes to the sign-in page of the site and comes back. The sign-in mode the page asks for is shown to the admin in [Send a page for approval](/pages/proxy/docs/approval).

<!-- scene: pages-sign-in-modes -->

The same settings on the command line, for a site with its own users:

```json
{
  "mode": "users",
  "require": ["/members/*"],
  "users": {
    "table": "wp_users", "id": "ID", "login": "user_login", "login2": "user_email", "hash": "user_pass",
    "kinds": ["bcrypt", "phpass"], "claims": {"user.email": "user_email"}
  }
}
```

```bash
azproxy access set --site www.example.org --network main < access.json
```

The command asks each server at once what a visitor without a sign-in gets, and says it for each path, such as `/members/: the sign-in page`.

Close paths in `azproxy.json`. `access` lets in only who has signed in, `deny` lets nobody in:

```json
{
  "access": { "mode": "passkeys", "require": ["/members/*"] },
  "routes": { "deny": ["/.git*", "/internal/*"], "error_403": "/403.html" }
}
```

A version with `access` is closed from its first moment on every server. `azproxy deploy` makes the sign-in with passkeys itself when the site has none; make every other one with `azproxy access set` before the deploy. When the sign-in of the site has another mode than the version asks for, the paths stay closed for everybody.

`azproxy package` writes `access` for each folder that asked for a password on the old server (`AuthType` and `Require` in an `.htaccess`). The accounts of the old server do not come along: invite the people with `azproxy access invite`.

Rate limits for a path. `per_address` caps one visitor, `per_site` the whole site:

```json
{
  "limits": [{ "match": "/contact", "method": "POST", "per_address": "5/min", "per_site": "60/min" }]
}
```

A request over a limit gets a 429 with a page that says how many seconds to wait. `azproxy status` shows how many requests were refused in the last hour. The log of the server names up to 20 such addresses a minute. A limit with `"method": "POST"` on the address of a sign-in counts the tries to sign in, not the visits of the page. With `"scope": "app"` only requests that the app answers count: a page from memory and an uploaded file are free. Each server counts for itself: on three servers a visitor may ask up to three times as often.

Rebuild, package and deploy the folder. The rules are part of the signed file.

## Use it

Show a staged version to a colleague for two hours:

```bash
azproxy site preview --minutes 120
```

Send the link `https://www.example.org/?azp-preview=TOKEN` to the colleague. The token is made on your computer and printed once. The proxy keeps only a hash of it. A link that is over, taken back or not ready yet shows a page that says so, and never the live site. The preview of an app works on copies of its folders; a database outside the servers is the same one for the preview and the live site. With `"preview": "ro"` for the uploads, as in the WordPress template, a preview shows the pictures of the live site and cannot take them away: one that you delete in the preview is gone from its media library, and its address still shows the live picture.

Take the links back:

```bash
azproxy site preview --revoke
```

Pin who may publish. A proxy that follows a link keeps the publisher id after the `#pk=`. `connect` pins the owner key of this computer by default. `--publisher HEX` pins another key.

Refuse browsers without a post-quantum key exchange:

```bash
azproxy install root@pages.example.org --key ~/.ssh/id_ed25519 --name pages --public --tls-require-post-quantum
```

Invite a person to a site for your team, or sign everybody out:

```bash
azproxy access invite --site intern.example.org --member anna@example.org --network main
azproxy access sign-out --site intern.example.org --network main
```

## Reference

- `azl.signIn()`: resolves with `signedIn`, `user` (the claims) and `name`. With `{ login, password }` a page with its own form signs in one of the site's own users.
- `azl.user()`: the same without a sign-in page. `azl.signOut({ everywhere: true })` ends the sessions on all devices; the other servers of a network hear of it in about a minute. `azl.account()` opens the page with the devices.
- `azl.fetch(path)`: `fetch` to the site with the token of the visitor.
- `azproxy access show | set | invite | rotate | sign-out | check`: the settings of a site. `rotate` makes a new key for the tokens and signs nobody out. A change goes to every server that has the site, whichever network you name. `check` lets each server look at the user table, the provider and the mail server.
- `mode`: `anonymous`, `idp`, `passkeys`, `team`, `keys` or `users`.
- `require`: the addresses that only a signed-in visitor reaches. `/members/*` closes a folder with everything in it, `/account` closes one page, `/*` closes the site. On a site that runs an app, `/account` closes everything below it too. It is the whole site when it is left out. `"nothing"` closes no page, for a site where the sign-in is optional. Below `/_azl/` only `/_azl/sql` and `/_azl/line`, the addresses of the statements, can stand here: a server function says itself who may call it.
- `access` in `azproxy.json`: `mode` and `require` with the same words as in the settings of the site. Both count: a path is closed when one of them names it.
- `session_hours`: how long a visitor stays signed in, 168 by default, at most 2160.
- `idp`: `issuer`, `client_id`, `client_secret` and `claims` of an OpenID Connect provider. A mail address counts when the provider calls it verified (`email_verified`), or always with `"trust_email": true`. Its redirect address is `https://HOST/_azl/auth/callback`.
- `routes.deny`: a list of path patterns that answer 403.
- `routes.preview_only`: a list of path patterns that only a browser with an active preview link reaches.
- `routes.error_403`: the page for a 403.
- `limits`: `match`, `method`, `scope` (`"app"` for the requests that go to an app), `per_address`, `per_site`, as a number and a unit such as `5/min` (`s`, `min` or `h`). Every rule that matches counts, not only the first. An IPv6 address counts by its /64, and a /48 gets what four addresses get. Behind a balancer of `--proxy-from` the address of the visitor counts.
- Settings of the proxy: `connections` (requests at the same moment, 1024 by default), `per-address` (requests at the same moment for one address, an IPv6 address counted by its /64), `read-seconds`, `write-seconds`, `header-bytes`. See [Limits](/pages/proxy/docs/limits).
- `--proxy-from LIST` on `install`: the balancers in front of the proxy. The caps and the share of a version use the address of the visitor that the balancer names.

HTTPS: TLS 1.3 only, HTTP/1.1 only. Every HTTPS answer carries `Strict-Transport-Security: max-age=15552000`. Plain HTTP answers with a 308 redirect to HTTPS for a host that the certificate names, and 421 for any other host.

## Limits

- A page is public in the mode Anonymous. In the other modes a path is closed when `require` names it or is left out, and a page asks for the sign-in with `azl.signIn()`.
- An app can answer with the same content at more than one address, such as `/index.php?page=members`. For a site that runs an app, close `/*`, or let the app check too.
- A wrong password can be tried 5 times in 15 minutes from one address on one account, on each server of a network.
- A new password or a deleted user ends the sessions of that person within 5 minutes. Who is switched off at the identity provider stays signed in until the session ends: sign everybody out, or take the person off the list.
- Visitors sign in at the name of the site, on port 443 or on the HTTPS port of the proxy.
- A site with several hosts, such as `example.org` and `www.example.org`, needs settings at one of them. What they close is closed at all of its hosts on that server, and a visitor is led to the host with the settings to sign in.
- The settings, the passkeys and the accounts belong to the host of the site. A new host starts with new ones.
- The servers of a network hand settings and sign-outs to each other on port 80. A server that has left the network knows the keys until you run `azproxy access sign-out` and change the client secret and the mail password. Passkeys that were added while it was one of them stay.
- A site that had settings is closed while they cannot be read. A deploy sends the settings to a new server before the site. A computer that has not seen the settings asks its other servers for them. While one that may have settings gives no answer, the site does not go out: try again, or say who may see it with `azproxy access set --site HOST --network NAME --replace < access.json`. A server that was off while you closed a site shows it until it has asked the others, about a minute.
- A site has at most 8 preview links at once, each from 1 minute to 7 days.
- The TLS provider of the proxy is not audited, and neither is its ML-KEM code. A TLS front with an audited provider in front of the plain listener, with azproxy on the loopback, covers that need. Let the front send the PROXY protocol and name it with `--proxy-from`, so that the tries of a password are counted for each visitor.

## Works with

- [Update and roll back](/pages/proxy/docs/update-and-rollback): preview links.
- [Sites that run an app](/pages/proxy/docs/app-sites): the paths of an app.
- [Limits](/pages/proxy/docs/limits): the caps of the proxy.
- [A database for a page](/pages/proxy/docs/database) and [A log that can be checked](/pages/proxy/docs/audit-log): what a signed-in visitor may do.

## More

Back to the [Page Proxy documentation](/pages/proxy/docs).

# The token server Worker (D54)

The same `azlin-token` crate as `azctl token`, compiled to WebAssembly.

```sh
cd iso/azworker/token
cargo check                              # wasm32 target from .cargo/config.toml
npx wrangler secret put CONTROL_URL      # libsql://azlin-trial-<org>.turso.io
npx wrangler secret put CONTROL_TOKEN    # azctl jwt --env trial --rw --expires 90d
npx wrangler secret put TOKEN_MASTER     # azctl secrets show token-master --env trial
npx wrangler secret put ISSUER_KEYS      # azctl token keys --file <keys.json> --year <ISSUER_YEAR> (keep the file)
npx wrangler secret put WEBHOOK_SECRET   # the payment provider's endpoint secret (token-webhook-secret)
npx wrangler secret put CASH_KEY         # cash by post: the activation codes' MAC key (random, kept)
npx wrangler secret put CASH_MAIL_TO     # cash by post: {"name": "...", "lines": ["...", "..."]}
npx wrangler deploy --env trial
```

`azctl secrets push token-server --env <env>` installs all five from `<env>/token-server.yaml`
(`webhook_secret` is the provider's endpoint secret: `x-provider-signature` is the HMAC-SHA256 of the
raw body under it; without it the Worker answers every webhook 401; `cash_key` and `cash_mail_to`
are cash by post's, CONTRACT cash v1: without both, `method: "cash"` is refused, and a
`cash_mail_to` that is not an address turns cash off with a log line, not the Worker), and with
them, when set, the
upkeep's three (`azlin_token::upkeep`, run by the cron at most hourly): `TURSO_API_TOKEN` (a Turso
Platform API token scoped to the environment's group and `db:mint-token`), `TURSO_ORG` (the
organization slug) and `TURSO_DATABASE` (`azlin-trial`). With them the Worker mints every node's
next Turso token 10 days before the current one ends and seals it into `node_tokens`; without them
it only seals the next block-secret epoch ahead.

`iso-release.yml` deploys it with `CLOUDFLARE_API_TOKEN` from the `release` environment after the
release is published; `azctl test e2e --processes` tests the identical code natively. The Worker
build is checked on every push (`cargo check --target wasm32-unknown-unknown` in `iso.yml`).

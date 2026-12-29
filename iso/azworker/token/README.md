# The token server Worker (D54)

The same `azlin-token` crate as `azctl token`, compiled to WebAssembly.

```sh
cd iso/azworker/token
cargo check                              # wasm32 target from .cargo/config.toml
# CF_API_TOKEN_FILE is the path of a file with the Cloudflare token
CF="python3 -I ../../../scripts/workers/cloudflare.py"
$CF set-secret azlin-token-trial CONTROL_URL      # libsql://azlin-trial-<org>.turso.io
$CF set-secret azlin-token-trial CONTROL_TOKEN    # a Turso database token: turso db tokens create azlin-trial -e 90d
$CF set-secret azlin-token-trial TOKEN_MASTER     # azctl secrets get trial/token-server.token_master
$CF set-secret azlin-token-trial ISSUER_KEYS      # azctl token keys --file <keys.json> --year <ISSUER_YEAR> (keep the file)
$CF set-secret azlin-token-trial WEBHOOK_SECRET   # the payment provider's endpoint secret (token-webhook-secret)
$CF set-secret azlin-token-trial CASH_KEY         # cash by post: the activation codes' MAC key (random, kept)
$CF set-secret azlin-token-trial CASH_MAIL_TO     # cash by post: {"name": "...", "lines": ["...", "..."]}
$CF set-secret azlin-token-trial ACME_ACCOUNT_KEY # the nodes' certificates: the ACME account key (azctl cert setup)
$CF set-secret azlin-token-trial CHALLENGE_ZONE_TOKEN  # Cloudflare token, DNS edit on the challenge zone only
$CF set-secret azlin-token-trial PROVIDER_STRIPE_SECRET_KEY      # and _WEBHOOK_SECRET; likewise GOCARDLESS, DLOCAL, EBANX, KOMOJU
$CF set-secret azlin-token-trial PROVIDER_EBANX_JWS_KEY          # and _JWS_KID, once EBANX takes signed requests
$CF deploy . --env trial    # after the [build] command of wrangler.toml
```

Besides the secrets, the vars in `wrangler.toml` must be set per environment: `MAP_ROOT` (the name of the operator's
root key, `azctl map key show`; without it a production Worker sells nothing), `CLUSTER`, `PROVIDERS` and the
providers' public values ([PRICES.md](../../docs/PRICES.md) §13), `BASE_URL`, `ISSUER_YEAR`,
`DRIVE_MAC_REQUIRED` and `MONEY_SEAL_REQUIRED` (below: the Worker does not start without them), `CHALLENGE_ZONE`. Nothing has been deployed yet; the provider code compiles for wasm32, and locally the Worker
runs in workerd (`local/fullsim.sh --worker-token`) against the payment sandbox only.

The rate limits across isolates (M03, `azlin_token::limits`) are the `[[ratelimits]]` bindings
`RATE_STRICT` (10 a minute per client and route scope: signups, recovery, pick-ups, vouchers,
checkouts and their payment steps, lockdowns, archive proofs) and `RATE_GRANT` (60 a minute:
credentials, period tokens, diagnostics, the issuer-key list `GET /v1/tokens/keys`), declared in `wrangler.toml` for every environment with
namespaces of its own; Cloudflare counts them per location, an IPv6 client by its /64. Each isolate
also keeps its own 10-minute windows (20 and 120). `azctl` uploads the bindings with the Worker and
refuses a live deploy without them, so no Cloudflare dashboard rule is needed. Every answer of the
control database waits at most 10 s (`azlin_token::DB_TIMEOUT_SECS`, n13): a Turso that hangs
fails its requests with 503 instead of holding them.

`azctl secrets push token-server --env <env>` installs every secret above from `<env>/token-server.yaml`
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

`iso-release.yml` would deploy it with `CLOUDFLARE_API_TOKEN` from the `release` environment after a
release is published; azul-apps runs no CI, so deploy by hand with `cloudflare.py deploy` as above. `azctl test e2e
--processes` tests the identical code natively; check the Worker build with `cargo check --target
wasm32-unknown-unknown` here (`iso.yml` has the same step, run by hand).

A drive's tier, quota, status and paid-until day carry a MAC and a version (WO-1,
`azlin_token::drives::entitlement`). Deploy the Worker in one step, never as a gradual rollout, and do not roll it back
to a build from before the MACs once `azctl secrets anchor` has required them (`drive_mac_required`): such a build
changes those columns without the MAC, and the new build then refuses the drive and holds its bucket as unpaid. The
run that requires the MACs says how many rows from before are left; the server MACs each one it next writes.

The requirement must not live only in the database it guards: whoever can write the control database deletes the knob's
row, and a drive row with no MAC is believed again (X-DELTA-SCHEMA-MONEY2-1). `DRIVE_MAC_REQUIRED=1` (a var in
`wrangler.toml`, or a secret; a native server: `"drive_mac_required": true` in its `token.json`) makes the server refuse -
500, and the tick holds the drive's bucket as unpaid - every drive row without a valid MAC whatever the knob says, and no row
lowers it. It ships `1` in every environment of `wrangler.toml`: nothing is launched, so no row without a MAC exists
anywhere (D-MONEY11 point 3, X-DELTA-MONEY11-2). The Worker does not start without a clear answer for it - only `0`, `false`,
`1` and `true` are read (`azlin_token::Config::from_settings`); absent or anything else, every request is answered 500 and the log
names the setting: a money switch is never silently off. `azctl golive worker deploy` refuses a live deploy whose value is not
`1`. A deployment that really holds drive rows from before the MACs sets `0` for itself (`azctl config set
envs.<env>.worker_vars.token-server.DRIVE_MAC_REQUIRED 0`, then `azctl golive worker deploy`) until `azctl secrets anchor`
has reported no drive row left without its MAC; the tick's sweep says, once a tick, when the database's knob requires MACs and
the server's own flag does not - the one state in which the requirement protects nothing.

## The nodes' certificates

The cron renews every node's certificate (`azlin_token::renew`): each node publishes a CSR in
`tls_requests`, signed with its node key; the Worker checks it against the signed `nodes` row and
the node's names (`n<id>.<d>`, `b<id>.<d>` for every domain of the signed `node_config`
`tls_domains`), orders it from Let's Encrypt one ACME step per tick (`acme_orders`) and writes the
chain into `tls_node_certs`. The DNS-01 TXT records go into the challenge zone, which every
`_acme-challenge.<name>` points into with a CNAME; the token can edit nothing else. The account key
signs through WebCrypto. Settings: the secrets `ACME_ACCOUNT_KEY` (base64 PKCS#8, the keychain's
`<env>/acme-account`, which `azctl cert setup` stores in `<env>/token-server.acme_account_key`)
and `CHALLENGE_ZONE_TOKEN`, the vars `CHALLENGE_ZONE` and `CHALLENGE_ZONE_ID` (wrangler.toml), and
for tests `ACME_DIRECTORY` and `CHALLENGE_DNS_API` (the local stack's mock CA). `azctl cert setup`
prints the DNS records and checks them before it switches the renewal on.

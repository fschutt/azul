# The watcher Worker (§7.8)

```sh
cd iso/azworker/watcher
cargo check                              # wasm32 target from .cargo/config.toml
azctl schema apply --env trial           # the pages' alert columns and the alert tables first
azctl secrets push watcher --env trial   # CONTROL_URL, CONTROL_TOKEN, DISCORD_WEBHOOK, ALERT_WEBHOOK,
                                         # ALERT_SECOND, ALERT_MAIL_FROM, ALERT_MAIL_TO, HEALTHCHECKS_PING
# after the [build] command of wrangler.toml; CF_API_TOKEN_FILE is the path of a file with the Cloudflare token
python3 -I ../../../scripts/workers/cloudflare.py deploy . --env trial
azctl alerts test --env trial            # the next run sends a test notice through every channel
```

Every 5 minutes the cron reads the control tables, runs the alert rules of `azlin_proto::alerts`
(`azctl alerts rules`), keeps one page per alert in `pages`, and sends the due notices: to Discord,
and to the second channels (a plain JSON webhook, e-mail through the `send_email` binding
`ALERT_MAIL`) every time (`ALERT_SECOND=always`) or when Discord did not take one (the default).
Once a day the run also asks crt.sh for the unexpired certificates of every domain in
`tls_domains` and records them in `ct_certs`; one whose serial is not a certificate we hold
(`tls_certs`, `tls_node_certs`) and that was logged after the first check pages `cert-unknown`.
A notice names the node or block id and the problem in the text table's words, nothing else. A
notice no channel took is sent again on the next run; at most 10 go out per run and 30 per hour.
The run pings healthchecks.io when every due notice went out and every rule could look, and its
`/fail` when a notice did not go out or a table or column the rules read is missing (the log says
which; `azctl schema apply`). A run that does not happen pings nothing, and healthchecks.io
notifies after its grace time.

The secrets are Worker secrets only, never `[vars]` (azctl's tests check wrangler.toml).

The same logic runs natively as `azctl watch [--dry-run] [--interval 300]`, and the chaos suite checks
it: one node down sends no critical page, a second fault opens exactly one (I8).

# The watcher Worker (§7.8)

```sh
cd iso/azworker/watcher
cargo check                              # wasm32 target from .cargo/config.toml
npx wrangler secret put CONTROL_URL
npx wrangler secret put CONTROL_TOKEN    # azctl jwt --env trial --rw --expires 90d
npx wrangler secret put DISCORD_WEBHOOK  # D55: one URL, no bot
npx wrangler secret put HEALTHCHECKS_PING
npx wrangler deploy --env trial
```

The same logic runs natively as `azctl watch [--dry-run] [--interval 300]`, and the chaos suite checks
it: one node down opens no page, a second fault opens exactly one (I8).

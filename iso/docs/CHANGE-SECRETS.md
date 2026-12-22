# Changing every secret once

Until 22 December 2026 the secrets in the control database and in the secrets repo were sealed with X25519. Who
copied either of them then can open that copy with a large quantum computer later. New seals use P-384 with
ML-KEM-1024. The old copies stay as they are, so the values in them are changed once.

## Before

1. Deploy the token server of this release. An older one cannot seal to the new keys, and refuses the servers'
   new certificate requests.
2. Roll this release out to every server (`azctl rollout start`). The step for the servers' keys asks each one and
   stops with its name if it is older.
3. Install this release's `azctl` on every computer that has the secrets repo.

## The run

```sh
iso/scripts/change-secrets-once.sh trial          # shows the plans
iso/scripts/change-secrets-once.sh trial --run
```

Then the same for `live`. It runs these commands:

| Command | What changes |
|---|---|
| `azctl secrets rotate identity` | This computer's key to the secrets repo and the daily exports. Do it on every computer. The files are sealed to the new keys when the last one has done it. The new key is shown once: keep it on paper beside the old one, which still opens the repo's history. |
| `azctl secrets rotate box-keys` | The key of every server, every block, the inventory and the reports. Everything sealed to them is sealed again. |
| `azctl secrets rotate token-master` | What signs the rows and the credentials. The old one works for the overlap. |
| `azctl secrets rotate node-admin --all` | The admin token of every server. |
| `azctl secrets issuer-keys` | This year's RSA-4096 keys for period tokens, if they are missing. Earlier years stay. |
| `azctl secrets push token-server` | The token server gets the new values. |

After `box-keys` no server can go back to an older release. Give the next release this one as its floor
(`azctl release prepare --floor <version>`).

## At the providers

Make a new one there, store it with `azctl secrets set <env>/<file>.<key> -`, push it, and only then delete the old
one.

| Secret | Where |
|---|---|
| `cloudflare.token`, `token-server.challenge_zone_token` | Cloudflare, API tokens |
| `token-server.turso_api_token`, `token-server.control_token`, `watcher.control_token` | Turso |
| `token-server.provider_*_secret_key`, `provider_*_webhook_secret` | each payment provider |
| `token-server.webhook_secret`, `watcher.healthchecks_ping`, `discord.webhook`, `watcher.discord_webhook` | where each address was made |
| `release.r2_access_key`, `release.r2_secret_key` | Cloudflare R2 |
| `provider-*.yaml` | each server provider |
| `offsite.user`, `offsite.password` | the off-site target |

`token-server.cash_key` signs the codes for cash by post. Change it when no code is open (`azctl payments cash list`).
`offsite.key` seals the off-site copy itself: a new one makes the copy already there unreadable, so it is changed only
together with a new copy.

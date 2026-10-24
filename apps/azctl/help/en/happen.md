# What can happen

The outages, what happens by itself, and what you do.

| What | What happens | What you do |
|---|---|---|
| Turso is down | The nodes serve from their control cache; writes stop after 24 hours without a refresh. | Nothing the first day. Health / Check reads the servers directly. |
| Cloudflare is down | Names stop resolving once caches expire; the apps use their cached node IPs; the watcher stops (healthchecks.io pages); the token server is down, credentials last 6 to 12 hours. | Nothing immediate. If it lasts, the token server runs natively on a VM. |
| The server's provider suspends the account, or the server is lost | Nothing serves until a new server runs; the off-site copy at another provider holds the ciphertext and the metadata snapshots. | Runbooks / Losing the server. |
| A release is wrong | Nodes run it. | Releases: Halt, then Roll back; fix forward with a higher version. |
| An alert in Discord or the second channel | The notice names the node or server and the problem. | Alerts: what to do is next to each; then Health / Check and Repair & rebalance. |
| No alert for a while, healthchecks.io says the watcher is down | The cron, the Worker, its Turso token or Turso is gone, or no channel takes notices. | Alerts shows what the watcher would page; its Worker's own log is Cloudflare's (`npx wrangler tail --env live` in the watcher's folder). |
| A disk fails | The groups it held read from the other shards and heal into the free space of the other disks. | Runbooks / A disk dies. |
| A placement group is at 4 of 6 for over an hour | The alert "pg-at-risk" pages: one more lost shard would lose data. | Health / Repair & rebalance: Repair now; look at the disks of that group. |
| Chunks are lost | The alert "chunks-lost" pages: an object cannot be read. | Capacity / Buckets: the cold archive, and Repair from the off-site copy with the node, the bucket and the object's key the alert names. |
| The off-site copy falls behind | The alert "offsite-lag" pages. | Network / Checks for the target's reachability; the node's log on Logs / Node log. |
| A certificate, a block secret or a node token ends | The watcher pages 14, 30 and 5 days ahead; the token server's cron renews them by itself. | Keys & secrets: Certificates (Schedule the renewal), Keys (the block secrets), Node tokens. |
| The token server reports errors | The watcher pages "token-server-errors". | In a terminal: `wrangler tail --env live`. |
| A row a node refuses | The node's events say "row refused": a row was changed in Turso or not signed yet. | Keys & secrets / Keys: Anchor all signs the rows a held generation signed. Never sign a row you did not write. |

## What renews itself

| What | Ends | Renewed by | Watch |
|---|---|---|---|
| Each node's own certificate | 90 days | the token server's cron, at two thirds of its life | Keys & secrets / Certificates |
| Node Turso tokens | 30 days | the token server's cron, 10 days ahead | Keys & secrets / Node tokens |
| Block secrets (the credential epochs) | 30-day epochs | the token server's cron, the next epoch sealed ahead | Keys & secrets / Keys |
| The issuer keys of a year | 31 December | you, before the new year: Keys & secrets / Keys, Issue | Keys & secrets / Keys |

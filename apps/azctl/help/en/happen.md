# What can happen

The outages, what happens by itself, and what you do.

| What | What happens | What you do |
|---|---|---|
| The control database (Turso) is down | The servers serve from their cache; writes stop after 24 hours without a refresh. | Nothing the first day. Health / Check reads the servers directly. |
| The control database is lost or damaged, and Turso cannot bring it back | The servers serve from their cache for 24 hours, then writes stop. | Runbooks / The control database is lost or damaged: a new database under the old name, filled from the newest backup. What happened after that backup is lost. |
| Cloudflare is down | Names stop resolving once caches expire; the apps use the server addresses they remember; the alarm service stops (the dead man's switch raises an alarm); the token server is down, so access lasts 6 to 12 hours more. | Nothing at once. If it lasts, the token server runs on a server of your own. |
| The server's provider suspends the account, or the server is lost | Nothing serves until a new server runs; the off-site copy at another provider holds the encrypted data and the metadata snapshots. | Runbooks / Losing the server. |
| A release is wrong | The servers run it. | Releases: Halt, then Roll back; fix it with a higher version. |
| A cloud service update is wrong | The token server or the watcher misbehaves after a deploy. | Runbooks / A cloud service update is wrong: back to the build before, then fix forward. |
| An alarm in the chat or the second channel | The notice names the server or block and the problem. | Alerts: what to do is next to each; then Health / Check and Repairs and data moves. |
| No alarm for a while, and the dead man's switch says the alarm service is down | Its schedule, its worker, its database token or the control database is gone, or no channel takes notices. | Alerts shows what the alarm service would send; its worker's own log is in Cloudflare's dashboard (Workers & Pages > the worker > Logs). |
| A disk fails | The groups it held read from the other pieces and heal into the free space of the other disks. | Runbooks / A disk dies. |
| A group has had no spare piece left for over an hour | The alarm "No spare left" goes out: one more lost piece would lose data. | Health / Repairs and data moves: Repair now; look at the disks of that group. |
| Chunks are lost | The alarm "Data lost" goes out: an object cannot be read. | Capacity / Buckets: the cold archive, and Repair from the off-site copy with the server, the bucket and the object's key the alarm names. |
| The off-site copy falls behind | The alarm "Off-site copy behind" goes out. | Network / Checks for the copy's reachability; the server's log on Logs / Server log. |
| A certificate, a block secret or a server's database token ends | The alarm service warns 14, 30 and 5 days ahead; the token server renews them by itself. | Keys & secrets: Certificates (schedule the renewal), Keys (the block secrets), the servers' database tokens. |
| The token server reports errors | The alarm "Token server errors" goes out. | Its log is in Cloudflare's dashboard (Workers & Pages > the token server > Logs). |
| A server refuses a row | The server's events say "row refused": a row was changed in the control database or not signed yet. | Keys & secrets / Keys: Pin all signs the rows a held generation signed. Never sign a row you did not write. |

## What renews itself

| What | Ends | Renewed by | Watch |
|---|---|---|---|
| Each server's own certificate | 90 days | the token server, at two thirds of its life | Keys & secrets / Certificates |
| The servers' database tokens | 30 days | the token server, 10 days ahead | Keys & secrets / Database tokens |
| Block secrets (the credentials' periods) | 30-day periods | the token server, the next period sealed ahead | Keys & secrets / Keys |
| The keys for paid periods of a year | 31 December | you, before the new year: Keys & secrets / Keys, Issue | Keys & secrets / Keys |

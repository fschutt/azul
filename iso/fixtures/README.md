# Provider fixtures (§7.9, M6c)

Recorded answers of the Hetzner Robot, Hetzner Cloud, Hetzner DNS and Cloudflare APIs, one file per
`<METHOD> <path>` (slashes become underscores). `AZLIN_PROVIDER_FIXTURES=iso/fixtures` makes every
`ctl` provider command replay them instead of calling the API; `azctl test providers` runs the
commands against them and checks the call sequences. `--dry-run` prints the calls and also answers
from here. The live APIs are never called by any test.

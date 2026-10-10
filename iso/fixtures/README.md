# Provider fixtures (§7.9, M6c)

Recorded answers of the Hetzner Robot, Hetzner Cloud, Hetzner DNS (`hetzner-dns`: the DNS Console's
API; `hetzner-cloud-dns`: the Cloud API's zones, UNVERIFIED shapes, see its README) and Cloudflare
APIs, one file per
`<METHOD> <path>` (slashes become underscores). `AZLIN_PROVIDER_FIXTURES=iso/fixtures` makes every
`ctl` provider command replay them instead of calling the API; `azctl test providers` runs the
commands against them and checks the call sequences. `--dry-run` prints the calls and also answers
from here. The live APIs are never called by any test.

`AZLIN_PROVIDER_API=http://127.0.0.1:8099` sends every provider call to a stand-in server instead (a
local mock with state, e.g. one that "orders", rescues and resets QEMU nodes): `<base>/<folder><path>`
with the folder names above (`/hetzner-robot/order/server/product`, `/cloudflare/zones/...`), the
environment's credentials when it has them (`AZLIN_SECRET_<ENV>_HETZNER_ROBOT_USER`, ...), also for
`--env dev`. `AZLIN_PROVIDER_FIXTURES` and `--dry-run` win over it.

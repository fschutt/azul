# Provider fixtures (§7.9, M6c)

Recorded answers of the provider types' APIs (one folder per type id with an adapter, a type whose
API comes in two versions has a second folder `<type id>-<version>`; [PROVIDERS.md](../docs/PROVIDERS.md)
says which type answers from which) and of Cloudflare's, one file per
`<METHOD> <path>` (slashes become underscores). `AZLIN_PROVIDER_FIXTURES=iso/fixtures` makes every
`ctl` provider command replay them instead of calling the API; `azctl test providers` runs the
commands against them and checks the call sequences. `--dry-run` prints the calls and also answers
from here. The live APIs are never called by any test.

`AZLIN_PROVIDER_API=http://127.0.0.1:8099` sends every provider call to a stand-in server instead (a
local mock with state, e.g. one that "orders", rescues and resets QEMU nodes): `<base>/<folder><path>`
with the folder names above (`/<type id>/<path>`, `/cloudflare/zones/...`), the
environment's credentials when it has them (`AZLIN_SECRET_<ENV>_PROVIDER_<NAME>_<FIELD>`, ...), also for
`--env dev`. `AZLIN_PROVIDER_FIXTURES` and `--dry-run` win over it.

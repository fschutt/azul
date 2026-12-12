# DNS APIs of eight providers

The DNS APIs of Porkbun, Gandi, Hetzner, GoDaddy, Epik, Hostinger, OVHcloud and IONOS on the virtual network or on a port of `127.0.0.1`. The module is `src/provider_sims.rs`. One simulator per provider, each in the provider's own dialect, each with its own store of records. The clients that talk to them are the `provider_*` modules of `azlin-workspace-core`.

A record is kept the way the provider spells it. A client that forgets a quote, a final dot or a field name is refused the way the real service would refuse it.

## Sources

All pages were read on 2026-12-09.

| Provider | Source |
|---|---|
| Porkbun | `porkbun.com/api/json/v3/documentation`, its OpenAPI text at `porkbun.com/api/json/v3/spec` |
| Gandi | `api.gandi.net/docs/livedns` |
| Hetzner | `docs.hetzner.cloud`, zones and RRSets (the old DNS Console is shut down) |
| GoDaddy | `developer.godaddy.com/openapi/domains-v3.json` |
| Epik | `usersapiv2.epik.com/v2/openapi.json` (the reference is `usersapiv2.epik.com/v2`) |
| Hostinger | `developers.hostinger.com`, the DNS section (OpenAPI) |
| OVHcloud | `eu.api.ovh.com/1.0/domain.json`, the page "First steps with the OVHcloud APIs" |
| IONOS | the open clients `libdns/ionos`, `acme.sh` (`dns_ionos.sh`) and the Go SDK `ionos-developer/dns-sdk-go`. The text at `developer.hosting.ionos.com/docs/dns` is behind a login. |

## What it does

- The key check. Porkbun, GoDaddy, Epik, Hostinger and IONOS take the key in a header, Gandi and Hetzner as a bearer token. OVHcloud signs every call.
- The list of records, in the pages the provider uses.
- Add and remove, in the provider's model. Gandi, Hetzner and Hostinger change a set of values under one name and type. Porkbun, GoDaddy, Epik, IONOS and OVHcloud change one record with an id.
- The spelling of values: a TXT value in quotes (Gandi, Hetzner, IONOS), a host with the final dot, `priority` apart (Porkbun, GoDaddy) or inside the value (Gandi, Hetzner), a service record as GoDaddy wants it (`service`, `protocol`, `name`).
- The smallest TTL of each provider (Gandi 300, Hetzner 60, GoDaddy 600) and the longest text string (255 bytes).
- Hetzner changes are actions that finish after some polls. A client that does not wait does not see the change.
- Hostinger has a `validate` call. The simulator refuses what the change would refuse.
- OVHcloud checks the signature with the same function the client uses, against the simulator's own clock. A client that signs with its own clock is refused. A change is listed at once and served after `refresh`.
- Epik refuses a whole-zone `PUT` only by making it visible: the simulator replaces the zone, so a client that calls it loses records and a test sees it.
- Knobs for a test: a key that is refused, a rate limit with `Retry-After`, a failure after a number of writes, name servers that are not the provider's, slow or failing actions, a registry error inside a good answer, and errors that repeat the key (to see that the client blanks it).
- Every call is kept (method, path, query, body; never the headers), so a test can see that no key was ever in an address or a body.

## Known deviations from the real services

- Porkbun: the real answer to a bad key is a `403` with `INVALID_API_KEYS_001`. A domain with "API access" off answers `INVALID_DOMAIN`, as a domain that is not in the account does. The simulator makes no difference between the two.
- Gandi: the real service also checks the shape of an address and may cut or refuse long texts. The simulator checks the quotes, the dots and the length of each string.
- Hetzner: a real set has more fields (labels, protection). The simulator has the ones the client reads.
- GoDaddy: the zone starts with the two `NS` records, which cannot be changed. The real service answers some keys with `403` and a text that names the right the key lacks.
- Hostinger: the text names no spelling for a TXT, MX or service value. The simulator takes the zone-file spelling. Appending to a set sets the TTL of the whole set, as the text says.
- IONOS: the real text is behind a login. The simulator follows the open clients. A TXT value comes back in quotes whether it was sent with them or not. A zone id that is not the account's answers `401`.
- Epik: the text names no smallest TTL, no rate limit, no spelling for a TXT value and no format for a service value. The simulator has no smallest TTL and answers `429` only when told. MX and CNAME values gain a final dot. A failed delete answers the bare text `Error API`. The deprecated `SIGNATURE` parameter is not accepted.
- OVHcloud: the text names no spelling for a value. The simulator keeps the zone-file spelling and refuses a host without its final dot. A zone with more than 500 records is refused by the client, because every record is one call.
- No plan limits, no record count limits, no DNSSEC and no propagation delay. The records are served the moment they are written, except at OVHcloud (after `refresh`) and Hetzner (after the action).

## Failure cases the tests run

A bad key (every provider), a rate limit (every provider; the client waits for `Retry-After` and tries a read again, never a purchase), a server error after some writes (the report says what was done and what was not), a registry error inside a good answer (Epik), a failed delete (Epik), a key that appears in an error text (blanked), a name that is not a domain (no call at all), and a domain that is not in the account.

## Tests that use it

- `provider_sims_test.rs`: every simulator through the app's own client (`ProviderWriter`), the shared cases for all eight and the cases of each dialect.
- `awkward_dns_test.rs`: the awkward cases of the checklist path (see the interop matrix in the briefs).

## What it does not prove

It does not prove that a real key has the right the app needs, and it does not prove what the real service does with a value the text does not describe. The check that reads the zone back from its own name servers is the proof on a real zone.

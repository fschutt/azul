# Vultr: ordering a server

The ordering calls of the Vultr API v2 on the virtual network, at the host `api.vultr.com`. One dialect of `src/vm_sim.rs` (`Dialect::Vultr`). The client of the app is `azworkspace_core::vm::vultr`.

## Sources

All read on 2026-12-09. The pages of Vultr itself (`www.vultr.com/api`, `/pricing`, `/legal`) answered HTTP 403 to the reading tool. So the API facts come from:

- A mirror of Vultr's OpenAPI description: `artifacts.apis.io/vultr/openapi/vultr-instances-api-openapi.yml`.
- The source of the Go client `govultr`.
- `docs.vultr.com`: the rate limits (`support/platform/api/what-rate-limits-apply-to-the-vultr-api`), the port 25 block (`support/products/compute/why-is-smtp-blocked`), billing.

## What it does

- Token check on every call, also on the lists that are public at Vultr.
- `GET /account`, `GET /regions`, `GET /plans?type=vc2`. A plan lists only the places where it can be had: a place with no stock is missing from the list.
- `GET /os`, with a 64-bit and a 32-bit Debian 12 and an Ubuntu 24.04. The app finds the system by its name.
- `POST /ssh-keys` (201), a second copy answers 400. `DELETE /ssh-keys/{id}` (204).
- `POST /instances` (202, `status` `pending`, `main_ip` `0.0.0.0` until it is active). Neither a password nor a default password is created for a server with a key.
- `GET /instances` filtered by `label`, `GET /instances/{id}`, `DELETE /instances/{id}` (204).
- `POST /instances/{id}/ipv4/reverse` (204).
- Errors in the shape `{"error":"text","status":400}`, 429 with `Retry-After`, a 5xx after the work was done.

## Known deviations from the real service

- The error BODIES for no stock, the quota and a key that is there already are invented. The page of Vultr says only "All 4xx errors return a JSON object with an `error` attribute". The app reads the words and falls back to the status. UNVERIFIED.
- Whether a plan is really missing from the list when it is out of stock at a place is read from the description of the field, not seen.
- The ids of the systems (2136, 2284, 999) are made up. The real ones are looked up by name, which is the point of the test.
- A real key carries the rights of its user: there is no read-only key to tell apart. The simulator can make one, to show that the app says so on the first order.
- The rate limit is a number of calls to refuse, not 30 a second.
- No firewall groups, no VPC, no backups, no `user_data`.

## Tests that use it

- `vm_sim_test.rs`: the questions every provider gets.
- `vm_vultr_tests.rs`: the plans that are listed only where they can be had, the system found by name, the address that is `0.0.0.0` first, the reverse name.

## What it does not prove

It does not prove the error bodies or the way a new account is reviewed. A new account can be held for up to a day for a manual check. The first order on the owner's account is the proof.

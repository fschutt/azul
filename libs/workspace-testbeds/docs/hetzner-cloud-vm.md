# Hetzner Cloud: ordering a server

The ordering calls of the Hetzner Cloud API on the virtual network, at the host `api.hetzner.cloud`. One dialect of the module `src/vm_sim.rs` (`Dialect::Hetzner`). The client of the app is `azworkspace_core::vm::hetzner`.

## Sources

All read on 2026-12-09.

- The API description: `docs.hetzner.cloud/cloud.spec.json`. The calls, the fields, the status values, the error shape.
- `docs.hetzner.com/cloud/servers/faq/`: ports 25 and 465 are blocked on every cloud server and open after a month of service and a paid first invoice. A server made with an SSH key gets no root password.
- `docs.hetzner.com/cloud/servers/cloud-server-rdns/`: the reverse name must resolve in both directions.
- `docs.hetzner.com/cloud/billing/faq/`: billing is hourly with a monthly cap and stops when the server is deleted.
- `www.hetzner.com/cloud/regular-performance/`: the prices. The API returns `net` and `gross`; the app reads `net`.

## What it does

- Token check on every call: 401 for a wrong token. A second kind of token may only read: its writes answer 403.
- `GET /pricing` (the currency), `GET /locations`, `GET /server_types` with the net monthly price per place and the stock per place (`locations[].available`).
- `POST /ssh_keys` (201). A key with the same fingerprint, or the same name, answers 409 `uniqueness_error`. An empty key answers 422, which is how the app tells a token that may write.
- `POST /servers` (201, with the server, an action and `root_password` that is `null` when a key was named). The server starts as `initializing` and becomes `running` after a number of reads.
- `GET /servers`, filtered by `name`, and `GET /servers/{id}`.
- `POST /servers/{id}/actions/change_dns_ptr` (201 with an action).
- `DELETE /servers/{id}` (200 with an action); a second delete answers 404.
- Errors: 412 `resource_unavailable` (no stock), 403 `resource_limit_exceeded` (the quota), 409 `uniqueness_error`, 422 `invalid_input`, 429 with `Retry-After`, and a 5xx after the work was done.
- A ledger of the servers it billed, with the price and the currency, and whether the bill ended.

## Known deviations from the real service

- The error TEXTS are not Hetzner's. The codes are the documented ones.
- The server becomes ready after a number of reads, not after seconds. Hetzner says "usually ready within seconds".
- The address is the next one of the documentation range `203.0.113.0/24`, and the IPv6 network is in `2001:db8::/32`.
- The actions are not polled. The simulator answers `running` for an action and never changes it. The app reads the server, not the action.
- Rate limits are a number of calls to refuse, not the real window of 3600 calls an hour.
- Only one page of every list. The pagination fields are there and say there is no next page.
- No labels filter, no projects, no firewalls, no networks. The new-customer stop that Hetzner had from 2026-06-26 to 2026-11-27 is not imitated; a test can only make `resource_unavailable`.
- The prices are the ones read on 2026-12-09, as a test fixture. They are not kept up to date.

## Tests that use it

- `vm_sim_test.rs`: the questions every provider gets (catalog, token, a whole order, a lost answer, a crash, quota, stock, price change, rate limit, slow server, reverse name, delete).
- `vm_hetzner_tests.rs`: the net price and stock, the key that comes first, a key that is in the project already, the reverse name as an action, the 412.

## What it does not prove

It does not prove that a real Read & Write token can do all of this on a new account, that the account is not held for a check, or that the size is in stock today. The first order on the owner's own account is the proof. The checklist is in `briefs/azworkspace_vm_ordering_2026-12-09.md`.

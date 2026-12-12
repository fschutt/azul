# Linode (Akamai Cloud): ordering a Linode

The ordering calls of the Linode API v4 on the virtual network, at the host `api.linode.com`. One dialect of `src/vm_sim.rs` (`Dialect::Linode`). The client of the app is `azworkspace_core::vm::linode`.

## Sources

All read on 2026-12-09.

- `techdocs.akamai.com/linode-api/reference/post-linode-instance.md`: the create call. It "incurs a charge on your account". The key goes in `authorized_keys`. The answer is 200, not 201.
- `.../get-linode-instance.md`: the status values.
- `.../put-ip.md`: the reverse name. "Forward DNS must already be set up for reverse DNS to be applied."
- `.../rate-limits.md`: 200 calls a minute for lists, 1600 for the rest, and 20 creates in 15 seconds. `Retry-After` on 429.
- `.../errors.md`: `{"errors":[{"field":"...","reason":"..."}]}`.
- `techdocs.akamai.com/cloud-computing/docs/send-email`: the ports 25, 465 and 587 are restricted for some new accounts, and support lifts it after a short form.

## What it does

- Token check on every call; a token that may only read answers 403 on writes.
- `GET /regions` (capability `Linodes`, `status` `ok`), `GET /linode/types` (the disk in MB, the price per month and hour).
- `POST /linode/instances` (200). A Linode needs a key or a password: with neither the simulator answers 400. The key is in the call itself: there is no key list and nothing to take back. The Linode starts `provisioning` and becomes `running` after a number of reads.
- `GET /linode/instances` with the header `X-Filter: {"label": "..."}`, and `GET /linode/instances/{id}`.
- `PUT /networking/ips/{address}`. It answers 400 until the name has an address record (a test says when with `add_forward_record`).
- `DELETE /linode/instances/{id}` (200).
- Errors in the shape `{"errors":[{"reason":"..."}]}`, 429 with `Retry-After`, a 5xx after the work was done.

## Known deviations from the real service

- UNVERIFIED: the body for no capacity at a place, the body for a duplicate label, and the order `provisioning`, `booting`, `running`. The simulator goes from `provisioning` straight to `running`. The account-limit text is the one of Cloud Manager, not seen from the API.
- There is no stock list at Linode, so the app shows no stock. A place with no capacity is only found at the order, and the order is refused without a bill.
- Every type is sold in every place here. The real list has places with their own prices and a few that lack a type.
- Rate limits are a number of calls to refuse, not the real windows.
- Only one page of every list.

## Tests that use it

- `vm_sim_test.rs`: the questions every provider gets (the reverse name test uses the forward record).
- `vm_linode_tests.rs`: the disk in MB, the key inside the call, the search by the filter header.

## What it does not prove

It does not prove that a new account can order at once: Akamai may review an account by hand, and the port 25 form is a person's decision. The first order on the owner's account is the proof.

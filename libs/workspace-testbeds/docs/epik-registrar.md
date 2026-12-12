# Epik as a registrar

The buying side of the Epik simulator: the same module as the DNS side (`src/provider_sims.rs`), the client is `registrar_epik.rs` in `azlin-workspace-core`. The user's own Epik account and key pay. Azlin takes no payment. Only the simulator's ledger ever "spends": no test calls a real registrar.

## Sources

Read on 2026-12-09: the OpenAPI text of the v2 API at `usersapiv2.epik.com/v2/openapi.json` (reference at `usersapiv2.epik.com/v2`), and the PDF of the first API at `registrar.epik.com/docs/epik-API.pdf` (the deprecated `SIGNATURE` parameter, which stops working on 2027-04-27 and is never used).

## What it does

- `GET /domains/check?DOMAINS=a,b` answers, per name: supported, available, a reason, premium or not, the price and the renewal.
- `GET /users/balance` answers the balance of the account in the store.
- `POST /domains/{name}/create` takes `PERIOD`, charges the balance, and registers at once or after some polls (`epik_queue_polls`). A name that is taken, a premium name and a balance that is too low are refused the way the text describes.
- `GET /domains/{name}/info` answers while the registration is queued, and `400` with code 3 when the account is not the owner.
- A ledger of every charge, the balance, and the list of create calls, so a test can say "charged once" and "one call".
- Knobs: the offers, the balance, the queue length, a rate limit on the next create call.

## Known deviations from the real service

- The prices have no currency in the text. The client takes USD and refuses an order whose limit is in another currency.
- The text names no rate limit for the create call. The simulator answers `429` when told.
- The real service may charge in other ways for some endings (a discount for the first year, a price that differs for renewals). The simulator takes the price of the offer as it is.
- The text describes IP allowlisting for the API. The simulator does not check the address of the caller.
- What the real service does when a create call is lost after it was handled is not described. The client treats it as "we do not know", never sends it again, and looks at `info` first.

## Failure cases the tests run

A balance that is too low (nothing is sent, no intent is written), a price that changed since the order, a name taken since the order, a limit that the order exceeds, a premium name, a lost answer (never sent again, found by looking), a rate limit on the create call (not waited for, not repeated), a server error (one call, "we do not know"), a key that is refused.

## Tests that use it

`epik_registrar_test.rs`.

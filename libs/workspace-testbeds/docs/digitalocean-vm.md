# DigitalOcean: ordering a Droplet

The ordering calls of the DigitalOcean API v2 on the virtual network, at the host `api.digitalocean.com`. One dialect of `src/vm_sim.rs` (`Dialect::DigitalOcean`). The client of the app is `azworkspace_core::vm::digitalocean`.

## Sources

All read on 2026-12-09.

- `docs.digitalocean.com/reference/api/reference/droplets/`: create (202, `status` `new`, empty `networks`), the tag filter, delete.
- `.../sizes/` and `.../regions/`: the catalog. A size is out of stock where the region does not list it.
- `.../ssh-keys/`: `POST /v2/account/keys`.
- `docs.digitalocean.com/products/droplets/details/limits/` and `.../support/why-is-smtp-blocked/`: the SMTP ports 25, 465 and 587 are blocked on every Droplet, with no way to lift it on the official page.
- `docs.digitalocean.com/products/networking/dns/how-to/manage-records/`: the reverse name is made from the name of the Droplet when that is a full host name.

## What it does

- Token check on every call; a token that may only read answers 403 on writes.
- `GET /regions`, `GET /sizes` (price, memory in MB, regions), `GET /account/keys`, `POST /account/keys` (201), a copy of a key answers 422.
- `POST /droplets` (202). The Droplet starts `new` with no public address and becomes `active` after a number of reads. The private address `10.x` is in the list as well, and the app takes the public one.
- `GET /droplets?tag_name=...` and `GET /droplets/{id}`. A Droplet with no tag is never in the list the app reads.
- `POST /droplets/{id}/actions` with `{"type":"rename","name":...}`. The simulator sets the reverse name when the new name has a dot.
- `DELETE /droplets/{id}` (204).
- Errors in the shape `{"id":"unprocessable_entity","message":"..."}`, 429 with `Retry-After`, a 5xx after the work was done.

## Known deviations from the real service

- UNVERIFIED: the error text for a size that is not available, the text for a key that is there already, and the whole rename call as a way to set the reverse name. The documentation of DigitalOcean says the name sets the reverse name and gives no call. The call is from the reference of the actions. The app marks it and tells the user to look at the Droplet's name when it does not take.
- The image slug `debian-12-x64` is not in the table of the documentation, which lists `debian-13-x64` for Debian. The simulator accepts both slugs of the app. If the real service does not know `debian-12-x64`, the order is refused with an invalid-input message and nothing is billed. UNVERIFIED.
- The size `s-1vcpu-1gb` costs 6.00 USD here (the price read on 2026-12-09). The old 5.00 USD figure is in an example of the reference.
- Rate limits are a number of calls to refuse, not 250 a minute.
- Only one page of every list.

## Tests that use it

- `vm_sim_test.rs`: the questions every provider gets.
- `vm_digitalocean_tests.rs`: the stock from the region lists, the tag, the rename, a key in the account already, and the fact that this provider cannot send mail at all.

## What it does not prove

It does not prove that the rename sets the reverse name, and it cannot prove that DigitalOcean never opens port 25: the official page gives no way. The picker says so before the order.

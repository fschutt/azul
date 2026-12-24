# Deleting a server at Hetzner Cloud, Vultr, DigitalOcean and Linode

The app orders no server. An earlier version did, and the app can still delete such a server when the person asks for it. The simulator is `src/vm_sim.rs`, one dialect for each provider. The client of the app is `azworkspace_core::vm::remove`.

## Sources

All read on 2026-12-09.

- Hetzner Cloud: `docs.hetzner.cloud/cloud.spec.json`. The calls and the shape of an error.
- Vultr: a mirror of its OpenAPI description (`artifacts.apis.io/vultr/openapi/vultr-instances-api-openapi.yml`) and the source of the Go client `govultr`. The pages of Vultr itself answered 403, so its error bodies were not read.
- DigitalOcean: `docs.digitalocean.com/reference/api/reference/droplets/` and `.../ssh-keys/`.
- Linode: `techdocs.akamai.com/linode-api/reference`, the pages of the Linode instances and `errors.md`.

## What it does

- Checks the token on every call: 401 for a wrong one.
- Deletes a server: `DELETE /servers/{id}` at Hetzner, `/instances/{id}` at Vultr, `/droplets/{id}` at DigitalOcean, `/linode/instances/{id}` at Linode. A second delete answers 404.
- Deletes a key: `DELETE /ssh_keys/{id}` at Hetzner, `/ssh-keys/{id}` at Vultr, `/account/keys/{id}` at DigitalOcean. Linode has the key in the server itself.
- Answers with a refusal, or with a failure after the work was done, when a test asks for it.
- Answers every other call with 404 and lists it.

## Known deviations from the real service

- The texts of the errors are not those of the providers.
- Hetzner answers a delete with an action that is still running. The simulator deletes at once and sends no body.
- Rate limits are not simulated.

## Tests that use it

- `vm_sim_test.rs`: the delete of the app at each provider.
- The tests and scenes of "Get a server" in `apps/workspace`.

## What it does not prove

It does not prove that a token of a real account may delete a server, or that a provider ends the bill at that moment.

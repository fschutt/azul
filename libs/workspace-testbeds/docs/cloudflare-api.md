# Cloudflare API

The Cloudflare API on the virtual network or on a port of `127.0.0.1`. The module is `src/cloudflare_sim.rs`.

## Sources

- `developers.cloudflare.com/api`: token verify, list zones, DNS records (list, create, delete), batch DNS records.
- The envelope of every answer: `success`, `errors`, `messages`, `result`, `result_info`.

## What it does

- Token check. A token has a status (`active`, `disabled`, `expired`) and the rights to read and to edit.
- List zones, filtered by name, in pages.
- List records, in pages, filtered by type and name.
- Create one record and delete one record. An SRV record is created from a `data` object (`service`, `proto`, `name`, `priority`, `weight`, `port`, `target`), as the documents name it. The simulator answers it with `data` and with `content` as `weight port target`, and the app reads both.
- Batch: deletes first, then patches, then puts, then posts. The whole batch is checked first. When one operation is invalid, nothing is written. It behaves like a transaction.
- Mirrors every change into the zone of the DNS server, at once or after some questions. A test can then write through the API and read from the zone's own name servers.
- On request: answers 429 with `Retry-After`, answers 500, or writes TXT values quoted or unquoted.

## Known deviations from the real service

- The error codes are the ones the documents name for these cases, as far as they name them. The texts are not Cloudflare's.
- The documents do not say whether the API answers a TXT value with quotes. The simulator does both, and the tests run both.
- How the real API shows an SRV record in a list answer is not confirmed. The app accepts `data`, and `content` with three or four parts (the priority apart or in front).
- No plan limits, no record count limit, no DNSSEC, no zone activation checks.
- A proxied record (the orange cloud) is a flag. For A and AAAA records the mirrored zone then answers with an address of Cloudflare's edge, as the real name servers do. A proxied CNAME is not modelled.
- The most operations in one batch is 200 here. The documents name no number that small for every plan.
- A real rate limit is not imitated. A 429 happens only when a test asks for it.

## Tests that use it

- `cloudflare_sim_tests.rs`: the simulator through the app's own client (`Cloudflare` in `azlin-workspace-core`).
- `stack_tests.rs`: the same client over real sockets, next to the Domain Connect side of the same host.

## What it does not prove

It does not prove that a real token has the rights the app needs. The app asks the API for the token's status and the zones it can see. The first run on a real account is the proof.

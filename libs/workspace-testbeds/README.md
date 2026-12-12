# Testbeds of Azlin Workspace

Azlin Workspace writes DNS records, signs in to servers and installs a mail server. The tests must not wait for a provider's sandbox or approval. So each outside service has a simulator here. Each one is written from public documentation. Each one says what it does not know.

| Simulator | What it stands in for | Read |
|---|---|---|
| DNS server | the name servers of a zone | [docs/dns-server.md](docs/dns-server.md) |
| Cloudflare API | zones, records, batch, token check | [docs/cloudflare-api.md](docs/cloudflare-api.md) |
| DNS APIs of eight providers | Porkbun, Gandi, Hetzner, GoDaddy, Epik, Hostinger, OVHcloud, IONOS | [docs/provider-dns-apis.md](docs/provider-dns-apis.md) |
| Epik as a registrar | check, balance, create, info | [docs/epik-registrar.md](docs/epik-registrar.md) |
| Domain Connect providers | Cloudflare, GoDaddy, any other provider | [docs/domain-connect-provider.md](docs/domain-connect-provider.md) |
| Network, loopback, local stack | the HTTP calls of the app, with and without sockets | [docs/local-stack.md](docs/local-stack.md) |
| Real server | a computer with sshd, systemd and Stalwart | [docs/real-server.md](docs/real-server.md) |
| Hetzner Cloud API | catalog, stock, keys, servers, the billing ledger | [docs/hetzner-cloud-vm.md](docs/hetzner-cloud-vm.md) |
| Vultr API | plans per place, keys, instances, reverse name | [docs/vultr-vm.md](docs/vultr-vm.md) |
| DigitalOcean API | sizes per region, tagged Droplets, rename as reverse name | [docs/digitalocean-vm.md](docs/digitalocean-vm.md) |
| Linode API | types, regions, one create call with the key inside | [docs/linode-vm.md](docs/linode-vm.md) |
| BuyVM order pages | the public page of plans and their stock | [docs/buyvm-stock.md](docs/buyvm-stock.md) |

The signing service is a real program, not a simulator. It has its own [README](../../apps/workspace-signer/README.md). The testbeds start it with a throw-away key.

## Run it in five steps

1. `cargo build -p azlin-workspace-testbeds --bins`
2. `target/debug/azworkspace-sim stack --provider cloudflare --write local-stack.json`
3. Wait for the line `READY`. The file `local-stack.json` says where everything listens. Every address is on `127.0.0.1`.
4. In another terminal ask the signing service for a link that is not ours. It refuses and says why:
   `curl -s -H 'Content-Type: application/json' -d '{"format":1,"query":"domain=example.org&evil=1"}' "$(sed -n 's/.*"signer_url": "\(.*\)",/\1/p' local-stack.json)"`
5. Stop the stack with Ctrl-C. Nothing was written outside the folders of cargo and the file you named.

The tests of the whole flow start a stack of their own: `cargo test -p azlin-workspace-testbeds stack_tests`.

`--provider` takes `cloudflare`, `godaddy` or `other`. The flavours differ in the way the provider page is built and in which template rules the provider honours.

## What the tests prove

- The app's code does what the documents say, step by step: the discovery, the template probe, the signed link, the records that appear in the zone, the rows that turn green.
- Every failure the simulators can show ends in words the user can read, never in a crash.
- The signing service refuses everything that is not one of our three templates, and the simulated providers refuse a link that was changed after it was signed.

## What the local stack does not prove

- It does not prove that a real provider takes our template. A provider decides by itself whether it turns a template on. Until it does, the one-click way is not offered for that provider, and the app falls back to the calm way of the rows to copy.
- It does not prove which parameter name Cloudflare reads for the signature. The specification says `sig`. Cloudflare's own page says `signature`. The simulator reads `sig`.
- It does not prove that Cloudflare or GoDaddy accept an RSA key of 3072 or 4096 bits. The documents do not say. The simulators accept 2048 to 4096. The first test on the owner's own zone settles it. If a provider refuses, the key is made again with 2048 bits and only the DNS records change.
- It does not prove what a real provider does for `A`, `MX` and `CNAME` records that already exist at a name. The simulators replace them in every flavour.
- RS256 is the only algorithm the specification names, so it is the compatibility case. The signing service answers a list of signatures, so another algorithm is a change of the service and not of the app.
- It does not prove anything about mail delivery from a real network: reverse names, blocked port 25 and reputation are outside every test here.
- The simulated pages have no design and no sign-in. They show that a link is accepted or refused, not what the provider's page looks like.

## What the server-ordering simulators prove and do not prove

The four simulators of the provider APIs (`vm_sim`) and the BuyVM shop (`buyvm_sim`) are written from the public documentation of each provider. Every document has a section "Known deviations from the real service". The tests are in `vm_sim_test.rs` (the questions every provider gets, run once for each dialect) and in one file per provider.

They prove that the code of the app does what the documented calls say:

- One order makes one server, at the price that was shown, and one receipt. A second press while an order is open makes no second server.
- A call that bills is sent once and never again. A lost answer is found again by the name of the server, never ordered twice.
- A cap of the user, a price that changed and stock that ran out are refused before anything is sent.
- A delete has its own confirmation, ends the bill, takes back the key of the app, and never touches a server the app did not make.
- The token only travels in the header. No password is asked for.
- The watcher of BuyVM looks at most once in five minutes, only at the public page of plans, and never puts a plan into a cart.

They do not prove what a provider really does. A simulator proves our code against the documented behaviour, not against the provider:

- The error bodies of Vultr, the text for an unavailable size at DigitalOcean and the body for no capacity at Linode are not documented. The simulators invent them in the shape the documents suggest. The app reads the words and falls back to the status.
- Whether DigitalOcean takes the rename of a Droplet as the reverse name, and whether it knows the image `debian-12-x64`, is not settled by any page.
- Real provisioning times, stock, quotas, fraud checks and the checks of a new account are not simulated.
- The page of BuyVM is one page read on 2026-12-09. The shop can change it. The reader says "layout changed" and stops. It does not guess.

The first real order of each provider, with a real token of the owner, settles these points. The list is in the brief `azworkspace_vm_ordering_2026-12-09.md`.

## Test it on your own server

The program `azworkspace-vmtest` installs Stalwart on a computer you own, twice, and compares the two states. The page [docs/real-server.md](docs/real-server.md) has the steps. The short form:

```text
scripts/stalwart-on-host.sh USER@HOST
```

It works on any computer with SSH, a user that may use `sudo`, systemd and a connection to GitHub. A new virtual machine is the right choice. The script changes the computer for real.

## Where the tests live

Each module has its tests in a file beside it (`dc_sim.rs` and `dc_sim_tests.rs`). The tests of the whole flow are `dc_e2e_tests.rs` (virtual network) and `stack_tests.rs` (real sockets). The CI job `workspace_testbeds` runs all of them and uploads the binaries of the simulators and of the signing service.

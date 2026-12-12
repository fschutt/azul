# Domain Connect providers

One simulator with three flavours: Cloudflare, GoDaddy and a provider that follows the specification and nothing more. The module is `src/dc_sim.rs`.

## Sources

- The specification: `github.com/Domain-Connect/spec`, `Domain Connect Spec Draft.adoc` on the master branch, and the IETF draft `draft-kowalik-domainconnect-00`. The synchronous flow is the part that is simulated.
- `developers.cloudflare.com/dns/reference/domain-connect`: what Cloudflare says it does and does not do.
- The templates: `github.com/Domain-Connect/Templates` and its linter `dc-template-linter`. The simulator reads the same three templates as the app (`azlin.io.mail-stalwart`, `azlin.io.pages-proxy`, `azlin.io.pages-proxy-2`).
- Live calls of 2026-12-09 to the settings of Cloudflare, GoDaddy and IONOS. The notes of the day are in the brief of the app, section 1.3.

## What it does

In the order a real provider does it:

1. `GET <api>/v2/<domain>/settings` answers the provider's settings for a domain it hosts, and 404 for another.
2. `GET <api>/v2/domainTemplates/providers/<providerId>/services/<serviceId>` answers 200 when the provider has turned the template on, and 404 when it has not.
3. `GET <ux>/v2/domainTemplates/providers/<providerId>/services/<serviceId>/apply?...` is the page the browser opens. The provider checks the link: the domain is its own, the template is on, every variable is there, the redirect address is allowed, and the signature is valid for the public key in DNS. A link that fails shows an error page and writes nothing. A link that passes shows what will change and two buttons.
4. Approve writes the records of the template into the zone and sends the browser to the redirect address. Cancel sends the browser there with `error=access_denied` and writes nothing.

The signature check is RSA PKCS#1 v1.5 with SHA-256 over the query string without `sig` and `key`, as it was sent. The public key is read from the TXT records at `<key>.<syncPubKeyDomain>`. The code is the one of the signing service crate (`dnskey` and `rs256`).

RS256 is the compatibility case. It is the only algorithm the specification names. The records carry `a=RS256` always, because the tool of the project refuses a record without it.

## The flavours

| | Cloudflare | GoDaddy | Other |
|---|---|---|---|
| Signature must be the last parameter | yes | no | no |
| `txtConflictMatchingMode`, `essential`, `syncRedirectDomain` | ignored | honoured | honoured |

For Cloudflare this follows its own page. So two DMARC records can stand side by side after an apply. The signing service is the real protection against a link that points the browser somewhere else, because Cloudflare does not check the redirect address.

The simulator can also misbehave: the settings call answers a given status, the probe answers a given status, or the page of the link answers 500.

## Known deviations from the real providers

- The page is a plain HTML list with two forms. It is not the provider's design, and it has no sign-in.
- A record type that the templates of this project do not use (`NS`, `REDIR301`) is refused. `SRV` is written: the template of the mail service has the two service records of RFC 6186 (`_imaps._tcp`, `_submissions._tcp`) with `service`, `protocol`, `priority`, `weight`, `port` and `target`.
- Which parameter name Cloudflare reads for the signature is not known. The specification says `sig`. The Cloudflare page says `signature`. The simulator reads `sig` and `key`.
- Whether Cloudflare or GoDaddy accept an RSA key of 3072 or 4096 bits is not known. The simulator accepts 2048 to 4096.
- What Cloudflare does for `A`, `MX` and `CNAME` at a name that has a record is not on its page. The simulator replaces the old record in every flavour.
- The public key is read from the zone object directly. The DNS client against the DNS server is tested on its own.
- The asynchronous flow (OAuth) is not simulated. Cloudflare does not offer it, and the first cut does not use it.

## Tests that use it

- `dc_sim_tests.rs`: the settings, the probe, every reason for a refusal, approve and cancel, the groups, the SPF merge, the page template, the list of what happened.
- `dc_e2e_tests.rs`: the whole journey with the app's code on every step, over the virtual network, for every flavour and every way it can go wrong.
- `stack_tests.rs`: the same journey over real sockets.

## What it does not prove

It does not prove that a real provider has turned our template on. That is a decision of each provider after our template is merged into the public repository. The app asks the provider with the template probe and offers the one-click way only when the answer is 200.

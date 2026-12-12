# DNS server

An authoritative DNS server on `127.0.0.1`. It answers over UDP and TCP on one port. The port is not 53. The module is `src/dns_server.rs`.

## Sources

- RFC 1035: the message format.
- RFC 1034: CNAME handling.
- RFC 2181 and RFC 8020: the difference between NXDOMAIN and NODATA.
- RFC 6891: EDNS0.
- RFC 7766: DNS over TCP.
- The stand-in in the tests of the `microdns` crate (branch `release-0.2.0`, same owner, MIT or Apache-2.0). It is the model for what to cover. The packet code here is written for this server.

## What it does

- Holds one or more zones. The zone object is shared, so a provider simulator writes into it while the server runs.
- Answers A, AAAA, TXT, CNAME, MX, NS, PTR and SRV. A TXT value is cut into strings of 255 bytes. An SRV value is priority, weight, port and target.
- Answers NXDOMAIN for a name that does not exist and NODATA for a name that has no record of the asked type.
- Hides a record on purpose for a number of questions, or for some time. This is how propagation looks to a client.
- Changes how it behaves on request: silent, SERVFAIL, wrong transaction id, slow, or always truncating the UDP answer so that the client must ask again over TCP.

## Known deviations from a real server

- No DNSSEC.
- No wildcard records and no zone transfer.
- The DNS client of the app (`microdns` 0.2.1) decodes an SRV answer into `priority weight port target`, in the order to try them, and a root target as `.`. `dns_srv_tests.rs` asks for SRV records through it; `dns_server_tests.rs` reads the bytes of an answer one by one.
- Names inside answers are compressed only as a pointer to the question.
- One made-up SOA record per zone.
- It never sends a referral. A real resolver would follow one.

## Tests that use it

- `dns_server_tests.rs`: the server alone, with a small packet reader of its own.
- `dns_adapter_tests.rs`: the DNS client of the app (`MicroDns`) against the server, over UDP and TCP, for every behaviour.
- `dc_e2e_tests.rs` and `stack_tests.rs`: the rows of the DNS check read back after a provider wrote the records.

## What it does not prove

It does not prove that a real name server serves a new record at the same moment. The delay of a real provider is only imitated with the hidden-question and hidden-time settings.

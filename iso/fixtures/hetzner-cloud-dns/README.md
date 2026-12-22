# hetzner-cloud-dns: UNVERIFIED shapes

The Cloud API's DNS zones (`https://api.hetzner.cloud/v1/zones/...`, `hetzner.dns_api = cloud`,
`azctl/src/ctl/hetzner_dns.rs`). These answers are written from Hetzner's documentation as best
known on 2026-10-10 (NETOPS17); none was recorded from the live API. When the first semi-live
server's `azctl dns check` shows the zone in the Cloud API, record the real answers of
`GET /zones`, `GET /zones/{zone}/rrsets`, `POST /zones/{zone}/rrsets` and the `set_records`,
`add_records`, `remove_records` actions and `GET /zones/actions/{id}` (a running action asked for its end) here and fix `hetzner_dns::Cloud` where they differ.

`fz1` stands for the zone (the Cloud API takes the zone's numeric id or its name in the path).

# The native protocol `azlin/1` (contract 4)

This file is a VIEW of the contract, generated from `azlin-contract`'s `native` and `signed` tables by
`azlin_proto::contract4::native_doc` and checked by a test that regenerates it (`AZ_BLESS=1 cargo test -p
azlin-proto native_protocol` rewrites it): do not edit it by hand. The authority is
`planning/architecture.md` section 2.5; the doc-table tests of `azlin-proto` hold the tables below to that
section, row by row. Where the plan leaves a wire detail open the rule below is the proposal that the code
implements, with the id of its row in `notes/audits/closeout-2026-11/delta/W1S5.tsv`.

## One operation per stream

One operation per bidirectional QUIC stream: a small binary header, then the raw body. No HTTP, no HPACK, no
second flow-control layer. All integers are big-endian (X-DELTA-W1S5-3).

- request: `u16 verb | u16 flags | u32 header length | header (deterministic CBOR) | body` (8 fixed bytes before the header);
- response: `u16 status | u32 header length | header | body` (6 fixed bytes before the header);
- the body is everything after the header, up to the end of the stream.

Golden frames (hex; `fixtures/c4/native_protocol.json` of `azlin-contract` holds these and the refused ones,
each with the status a node answers):

| Frame | Bytes |
|---|---|
| request `hello`, no flags, the empty header `a0`, no body | `0001000000000001a0` |
| request `pack_put`, no flags, the header `{2: "x"}`, the body `ab` | `0101000000000004a10261786162` |
| request `shard_put`, 0-RTT, the empty header, the body `x` | `0102000200000001a078` |
| response `conflict`, the empty header, the body `z` | `000100000001a07a` |

**Flags** (a request's `u16 flags`):

| Bit | Mask | Meaning |
|---|---|---|
| 1 | `0x0002` | 0-RTT allowed |

Every other bit is reserved: a request that sets one is answered `bad_request`. The 0-RTT flag is allowed
only on `shard_put` (a shard is named by (pack id, position) and verified by its BLAKE3 hash, so a repeated write is
harmless). For now a node refuses it there too, because data in 0-RTT goes out before the node has proven who it is.

A frame that is not one is refused, and the status a node answers is part of the contract:

| Refusal | What | Answer |
|---|---|---|
| `unknown_verb` | verb 0x0000 is not in the verb table | `unsupported_verb` |
| `reserved_flags` | flag bits 0x0004 are reserved | `bad_request` |
| `zero_rtt_not_allowed` | `pack_put` may not be sent in 0-RTT | `bad_request` |
| `header_too_long` | a header of 16385 bytes is over the limit | `bad_request` |
| `truncated` | the frame ends before its prefix or its header | `bad_request` |
| `unknown_status` | status 16 is not in the status table | `bad_request` |

## The header

The header is deterministic CBOR (RFC 8949 section 4.2): a map with the numbers of its fields as keys, from 1.
**A header with a key that its verb does not have is refused** with `bad_request`, and so is one that is not
written in the one shortest way. A side sends a new field only after both sides named its feature in `hello`.
The fields of each verb and of each refusal (the map epoch that `map_stale` names, the other servers that
`overloaded` lists, the delay that `retry_after` gives) are the types of the crate `azlin-wire` (`libs/wire`).

## Verbs

The only verb table. A verb's number is its range (the high byte) and its position in the range's row of the
plan's table, counted from 1: 0 is never a verb, so an all-zero frame is no verb (X-DELTA-W1S5-1). A number
that is not in the table, the reserved range `0x06` included, is answered `unsupported_verb`.

The numbers `0x0007`, `0x0009` and `0x0404` had a verb once and get none again: an old program that still sends one is refused, and never
understood as something else.

| Number | Verb | Range |
|---|---|---|
| `0x0001` | `hello` | `0x00` session |
| `0x0002` | `ping` | `0x00` session |
| `0x0003` | `map_get` | `0x00` session |
| `0x0004` | `price_list` | `0x00` session |
| `0x0005` | `session_refresh` | `0x00` session |
| `0x0006` | `watch` | `0x00` session |
| `0x0008` | `device_enroll_begin` | `0x00` session |
| `0x000a` | `device_remove` | `0x00` session |
| `0x000b` | `member_assert` | `0x00` session |
| `0x000c` | `push_register` | `0x00` session |
| `0x0101` | `pack_put` | `0x01` data |
| `0x0102` | `shard_put` | `0x01` data |
| `0x0103` | `shard_forward` | `0x01` data |
| `0x0104` | `pack_commit` | `0x01` data |
| `0x0105` | `object_get` | `0x01` data |
| `0x0106` | `object_locate` | `0x01` data |
| `0x0107` | `object_delete` | `0x01` data |
| `0x0108` | `pack_cancel` | `0x01` data |
| `0x0109` | `object_list` | `0x01` data |
| `0x010a` | `object_restore` | `0x01` data |
| `0x0201` | `head_get` | `0x02` space |
| `0x0202` | `head_set` | `0x02` space |
| `0x0203` | `head_list` | `0x02` space |
| `0x0204` | `restore_as_of` | `0x02` space |
| `0x0205` | `space_key_get` | `0x02` space |
| `0x0206` | `space_create` | `0x02` space |
| `0x0207` | `space_key_rotate` | `0x02` space |
| `0x0208` | `log_append` | `0x02` space |
| `0x0209` | `log_get` | `0x02` space |
| `0x020a` | `retention_set` | `0x02` space |
| `0x020b` | `space_chain_get` | `0x02` space |
| `0x020c` | `space_history_set` | `0x02` space |
| `0x020d` | `keys_add` | `0x02` space |
| `0x0301` | `link_create` | `0x03` sharing |
| `0x0302` | `link_update` | `0x03` sharing |
| `0x0303` | `link_revoke` | `0x03` sharing |
| `0x0304` | `link_list` | `0x03` sharing |
| `0x0305` | `link_resolve` | `0x03` sharing |
| `0x0306` | `link_login` | `0x03` sharing |
| `0x0307` | `grant_set` | `0x03` sharing |
| `0x0308` | `grant_revoke` | `0x03` sharing |
| `0x0309` | `request_create` | `0x03` sharing |
| `0x030a` | `request_upload` | `0x03` sharing |
| `0x030b` | `request_revoke` | `0x03` sharing |
| `0x030c` | `inbox_list` | `0x03` sharing |
| `0x0401` | `team_log_append` | `0x04` team |
| `0x0402` | `team_log_get` | `0x04` team |
| `0x0403` | `entitlement_put` | `0x04` team |
| `0x0405` | `member_get` | `0x04` team |
| `0x0501` | `object_verify` | `0x05` durability |
| `0x0502` | `lock_set` | `0x05` durability |
| `0x0503` | `lock_get` | `0x05` durability |
| `0x0504` | `hold_set` | `0x05` durability |
| `0x0701` | `replicate_stream` | `0x07` region |
| `0x0702` | `replica_status` | `0x07` region |
| `0x0703` | `space_promote` | `0x07` region |

Ranges: `0x00` session, `0x01` data, `0x02` space, `0x03` sharing, `0x04` team, `0x05` durability, `0x07` region; `0x06` is reserved.

## Status codes

Each status has one class (planning/architecture.md 1.4 rule 10): **fatal** (show the problem, do not
repeat), **retry** (repeat at once, after the fix the code names), **elsewhere** (repeat on another node),
**after** (repeat after the delay the answer gives). A status's number is its position in the plan's table,
counted from 0 (X-DELTA-W1S5-2).

| Number | Status | Class |
|---|---|---|
| 0 | `ok` | - |
| 1 | `conflict` | retry |
| 2 | `map_stale` | retry |
| 3 | `overloaded` | elsewhere |
| 4 | `lagging` | elsewhere |
| 5 | `retry_after` | after |
| 6 | `not_ready` | after |
| 7 | `not_found` | fatal |
| 8 | `forbidden` | fatal |
| 9 | `unsupported_verb` | fatal |
| 10 | `bad_request` | fatal |
| 11 | `not_sealed` | fatal |
| 12 | `revoked` | fatal |
| 13 | `quota_exceeded` | fatal |
| 14 | `locked` | fatal |
| 15 | `client_too_old` | fatal |

Retries are bounded: 5 attempts (**est.**), with jittered backoff; then the error surfaces. A lost
connection or a timeout counts as **elsewhere**: every write can be sent twice. The second time the answer says that
it is there already, with the same values.

## Limits

`hello` returns them; the values come from the signed `node_config` and are read at start (1.4 rule 4).

| Limit | `hello` name | Default (**est.**) | At the limit |
|---|---|---|---|
| connections per node | `connections_per_node` | 100000 | `overloaded` |
| connections per device | `connections_per_device` | 8 | `overloaded` |
| open streams per connection | `open_streams_per_connection` | 256 | - |
| bytes in flight per connection | `bytes_in_flight_per_connection` | the path's bandwidth-delay product, at most 64.0 MiB | - |
| open upload sessions per device | `open_upload_sessions_per_device` | 64 | `retry_after` |
| request header | `request_header` | 16.0 KiB | `bad_request` |
| log_append record | `log_append_record` | 64.0 KiB | `bad_request` |
| uncompacted append-log bytes per account (they count against its quota) | `uncompacted_log_bytes_per_account` | 1.0 GiB | `quota_exceeded` |
| watch streams per node | `watch_streams_per_node` | 50000 | `overloaded` |
| spaces in one watch subscription | `spaces_per_watch` | 20000 | `bad_request` |
| queued events per watcher | `queued_events_per_space_kind` | one per (space, kind) | - |

## `hello` features

`hello` returns `features` (`delta`, `teams`, `links.v2`, `lock`, `sso`, `watch.stream`, `p2p`, ...: an open list, a client ignores a name it does not know) and `limits`.

## Signed structures

Each has its own domain string; a signature is made over the domain string, a zero byte and the structure's
deterministic bytes (the construction is `azlin-keys`'s). The rows of our other programs are here so that a name is
taken once. In some rows, such as `azlin-receipt-v1`, a line end or nothing stands in place of the zero byte.

| Domain | Structure | Source |
|---|---|---|
| `azlin-entitlement-v3` | entitlement v3 (5.11), signed by the payments key | planning/architecture.md 2.5 |
| `azlin-team-log-v1` | a team log entry (5.9) | planning/architecture.md 2.5 |
| `azlin-space-chain-v2` | an entry of the list of the members of a space (5.9), with the place in the team log that its author had read | planning/architecture.md 2.5 |
| `azlin-sso-attest-v1` | an SSO attestation (5.11), signed by the identity service | planning/architecture.md 2.5 |
| `azlin-member-assert-v2` | a member assertion (5.11), signed by the metadata group | planning/architecture.md 2.5 |
| `azlin-audit-seg-v1` | an audit segment (5.14) | planning/architecture.md 2.5 |
| `azlin-credential-v3` | a credential (5.11), signed by the metadata group's credential key | planning/architecture.md 2.5 |
| `azlin-credential-cert-v1` | the certificate of the key that signs credentials (2.4), signed by the identity key of the metadata group, which the map names | planning/architecture.md 2.5 |
| `azlin-key-probe-v1` | a new identity key or credential key of a metadata group shows that it signs, before it is used (2.4) | planning/architecture.md 2.5 |
| `azlin-envelope-v2` | an envelope's `sig` (5.5): `signer`, `sig` | proposed (X-DELTA-W1S5-9) |
| `azlin-strong-envelope-v1` | an envelope that is sealed with P-384 and ML-KEM-1024 (5.5), signed over the signer, the context and the sealed body | proposed (X-DELTA-W1S5-9) |
| `azlin-pointer-v2` | a pointer's `sig` (5.7): `author_device`, `sig` | proposed (X-DELTA-W1S5-9) |
| `azlin-log-record-v1` | an append-log record's signature (5.13): `author_device` | proposed (X-DELTA-W1S5-9) |
| `azlin-log-record-v2` | a record of a log (5.13): a message, the word that a pack has a part of the log, or an order such as `object_delete` | proposed (X-DELTA-W1S5-9) |
| `azlin-refresh-v2` | a device shows its key to renew its credential (2.4) | proposed (X-DELTA-W1S5-9) |
| `azlin-app-refresh-v2` | an app shows its key to renew its credential (5.3) | proposed (X-DELTA-W1S5-9) |
| `azlin-recovery-v1` | somebody without a working device shows a way back into his account, the code on the paper or two contacts, over the exporter of the connection (5.5) | proposed (X-DELTA-W1S5-9) |
| `azlin-hello-v1` | a device shows its key on a new connection, over the exporter of the connection (2.5) | proposed (X-DELTA-W1S5-9) |
| `azlin-app-hello-v1` | an app shows its key on a new connection, over the exporter of the connection (2.5) | proposed (X-DELTA-W1S5-9) |
| `azlin-shown-v1` | the holder of a member assertion shows it to one receiver: a connection, a room or a service (5.11) | proposed (X-DELTA-W1S5-9) |
| `azlin-peer-v1` | the address at which a device answers other devices of the same people directly, for at most an hour | proposed (X-DELTA-W1S5-9) |
| `azlin-drop-v1` | a file that somebody puts into a file request which takes files from him only, in `request_upload` | proposed (X-DELTA-W1S5-9) |
| `azlin-map-v1` | the map of a cluster, signed by a map key | proposed (X-DELTA-W1S5-9) |
| `azlin-seeds-v1` | the list of the first servers that a program asks, made from a map and signed by the same map key | proposed (X-DELTA-W1S5-9) |
| `azlin-root-vouch-v2` | the root key says which map key has a generation in which cluster, what it may sign, from when, and which older ones end | proposed (X-DELTA-W1S5-9) |
| `azlin-map-settle-v1` | the root key says which of two maps with one number counts, in a new map; signed by the root key | proposed (X-DELTA-W1S5-9) |
| `azlin-key-v1` | the certificate of a key below the map keys, such as the payments key, signed by a map key | proposed (X-DELTA-W1S5-9) |
| `azlin-key-revoke-v1` | takes such a certificate back, signed by a map key | proposed (X-DELTA-W1S5-9) |
| `azlin-account-order-v1` | an order of the operator about an account: it is locked, its links are off, or its files are archived (4.1), signed with the map key | proposed (X-DELTA-W1S5-9) |
| `azlin-group-identity-v1` | the public half of the first identity key of a metadata group, signed by the server that made it with the key of its links | proposed (X-DELTA-W1S5-9) |
| `azlin-space-entry-v1` | an entry of the log of a space (5.13): the files, and who changed them | proposed (X-DELTA-W1S5-9) |
| `azlin-space-chain-v1` | space-kit: an entry of the list of the members of a space | proposed (X-DELTA-W1S5-9) |
| `azlin-team-head-v1` | the newest entry of a team log and the root over everybody who belongs to the account now (5.9), signed by the metadata group | proposed (X-DELTA-W1S5-9) |
| `azlin-space-head-v1` | the newest entry of the list of the members of a space, and how far its files go (5.9), signed by the metadata group | proposed (X-DELTA-W1S5-9) |
| `azlin-time-v1` | the time for whoever asked with a random number, in the answer to `ping`, signed by the metadata group | proposed (X-DELTA-W1S5-9) |
| `azlin-log-ends-v1` | how far each log of a space goes, for a new key of the space (5.13), signed by the metadata group | proposed (X-DELTA-W1S5-9) |
| `azlin-pack-receipt-v1` | a server says which parts of an object are on its disks, in the answer to `pack_commit` | proposed (X-DELTA-W1S5-9) |
| `azlin-restore-record-v2` | the record of a restore: whether it is about one space or the whole storage, its number, the time and the root over its rows (2.17), signed by the operator with the map key | proposed (X-DELTA-W1S5-9) |
| `azlin-meta-skip-v1` | every voter passes over one entry of the metadata group that none of them can apply (2.4), signed by the operator with the map key | proposed (X-DELTA-W1S5-9) |
| `azlin-endpoints-v1` | where a server finds the databases of the operator, and with which token (4.1, 4.2), signed by the operator with the map key | proposed (X-DELTA-W1S5-9) |
| `azlin-promote-order-v2` | the order that makes another region the home of a space, `space_promote` (2.10) | proposed (X-DELTA-W1S5-9) |
| `azlin-space-kit-people-v1` | space-kit: a change of who may use a space | proposed (X-DELTA-W1S5-9) |
| `azlin-space-kit-log-v1` | space-kit: a line of a log | proposed (X-DELTA-W1S5-9) |
| `azlin-space-kit-upload-v1` | space-kit: an upload that waits for its approval | proposed (X-DELTA-W1S5-9) |
| `azlin-space-kit-link-v1` | space-kit: a link | proposed (X-DELTA-W1S5-9) |
| `azlin-space-kit-link-caller-v1` | space-kit: who asks through a link | proposed (X-DELTA-W1S5-9) |
| `azlin-space-kit-second-use-v1` | space-kit: a code that was used a second time | proposed (X-DELTA-W1S5-9) |
| `azlin-space-kit-document-line-v1` | space-kit: a change of a document that several people have open | proposed (X-DELTA-W1S5-9) |
| `azlin-space-kit-document-guests-v1` | space-kit: the guests of such a document | proposed (X-DELTA-W1S5-9) |
| `azlin-space-kit-document-here-v1` | space-kit: a device says that it has such a document open | proposed (X-DELTA-W1S5-9) |
| `azlin-space-kit-document-proof-v1` | space-kit: two devices that have such a document open and are connected directly show who they are | proposed (X-DELTA-W1S5-9) |
| `azlin-operator-document-v1` | a document of the storage operator that is no map, such as its price list, which is the answer to `price_list` | proposed (X-DELTA-W1S5-9) |
| `azlin-receipt-v1` | a server says that a shard is on its disk, in the answer to `shard_put` | proposed (X-DELTA-W1S5-9) |
| `azlin-operator-card-v1` | the card that a storage operator hands out: its name, its servers and its price keys | a program of ours, not azlin/1 |
| `azlin-tlog-note-log-v1` | the signature of a public log under the state of its tree | a program of ours, not azlin/1 |
| `azlin-tlog-note-cosignature-v1` | the signature of a witness under the same state, with the time | a program of ours, not azlin/1 |
| `azlin-image-v1` | the list of the files of a server image, signed by the release key | a program of ours, not azlin/1 |
| `azlin-downgrade-v1` | permits an older image, signed by the release key | a program of ours, not azlin/1 |
| `azlin-activate-v1` | a phone approves that an image goes live | a program of ours, not azlin/1 |
| `azlin-key-change-v1` | a phone approves another release key | a program of ours, not azlin/1 |
| `azlin-refuse-v1` | a phone says no to one of these requests | a program of ours, not azlin/1 |
| `azlin-approvers-sig-v1` | the list of the phones that may approve | a program of ours, not azlin/1 |
| `azlin-row-v1` | a row of the control database: a server, a bucket, a setting, a price ladder | a program of ours, not azlin/1 |
| `azlin-access-key-row-v1` | a row of an access key that reads, or reads and writes | a program of ours, not azlin/1 |
| `azlin-access-key-row-v2` | a row of an access key with another right, such as only to add | a program of ours, not azlin/1 |
| `azlin-block-secret-row-v1` | a row with the secret of a block of customers | a program of ours, not azlin/1 |
| `azlin-control-token-v1` | the operator hands a server its token for the control database | a program of ours, not azlin/1 |
| `azlin-master-vouch-v1` | a token master names the next one | a program of ours, not azlin/1 |
| `azlin-admin-token-renewal-v1` | a new admin token for a server whose old one has ended | a program of ours, not azlin/1 |
| `azlin-audit-v1` | a line of the operator's log of actions; the signature covers its hash | a program of ours, not azlin/1 |
| `azlin-filing-anchor-v1` | a tax return as it was filed; the signature covers its hash | a program of ours, not azlin/1 |
| `azlin-period-v1` | a paid month, signed blind: the token server does not see for whom | a program of ours, not azlin/1 |
| `azlin-archive-restore-v1` | a device asks for the files of a drive that was put into the archive | a program of ours, not azlin/1 |
| `azlin-device-key-v1` | a device shows the key that it registers for a drive | a program of ours, not azlin/1 |
| `azlin-credits-request-v1` | a machine asks for credits | a program of ours, not azlin/1 |
| `azlin-credits-hold-v1` | the ticket for credits that are set aside for a run | a program of ours, not azlin/1 |
| `azlin-groups-settings-v1` | the groups of a workspace | a program of ours, not azlin/1 |
| `azlin-workspace-login-v1` | a person shows the key of an account of a workspace | a program of ours, not azlin/1 |
| `azlin-workspace-recovery-v1` | the key of a recovery code belongs to this account | a program of ours, not azlin/1 |

## What is not here

The CBOR codec is `azlin-cbor`'s. The formats of section 5 (keys and envelopes, content, the team log, spaces,
links, sync, the registry) are the crates of their units; X-DELTA-W1S5-20 says where each lives. This file holds
only what section 2.5 tables: the frame, the verbs, the statuses, the limits and the signed domains.

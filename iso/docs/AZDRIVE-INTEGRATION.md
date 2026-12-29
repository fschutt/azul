# AzDrive integration: what the client needs, and S3 over iroh

## 1. What AzDrive needs from the server side now

Everything below exists and is exercised by `azctl test e2e` (the AzDrive and metadata-repo profiles)
and by the client crate `crates/azlin-client` (`azctl test client`). AzDrive links `azlin-client` (or
copies its 400 lines); it depends only on `azlin-proto`, so the request builder, SigV4 and the credential
types are the same code the server tests use.

| Need | Where | Client call |
|---|---|---|
| Signup: a drive of a tier, first credentials, the endpoint, the direct node URLs, the drive token | `POST /v1/checkout` on the token server (the paid flow, below); `POST /v1/drives` makes a drive without payment on a dev server only (production answers 404) | `TokenServer::signup(tier, name) -> DriveBundle` (dev servers) |
| Credential refresh (12 h credentials, 6 h early refresh, rotating refresh token, reuse detection; `map`: the cluster map's `cluster`, `epoch` and `hash` for the `x-azlin-map` header, `null` while the server trusts no map) | `POST /v1/drives/{id}/credentials` | `TokenServer::refresh(SharedKeyring::spend(drive_id), name)` |
| Object I/O with SigV4, path style | the block endpoint (`https://b1.s3.azlin.io`), `http://127.0.0.1:9000` locally | `Bucket::put/get/head/delete/list` |
| Failover (§7.11): block endpoint, then `x-azlin-alt-endpoints`, then the direct node URLs from the bundle | a transient error (`unavailable`, `maintenance`, `delete_paused`) carries `x-azlin-alt-endpoints`; the bundle carries `nodes[].public_url` | `Bucket::send` does it; `alternatives` is the learned list |
| Trusted endpoints: a hint (`x-azlin-alt-endpoints`) or a move (`wrong_block`) is followed only to an endpoint the token server's last answer listed (the block, `nodes[].url`, `failover`), never plain http for an https drive; another one makes the drive refresh its view | the client's rule | `failover::TrustedEndpoint` |
| Map epoch: every S3 request names `x-azlin-map: <epoch>` of the refresh's `map`; a node with a newer map answers 409 `map_stale` with `x-azlin-map: <epoch> <hash>`, the client re-sends once with that epoch and refreshes its view before its next request | s3d `Front::call` | `Failover` + `AzlinDrive` |
| Read-only reasons: a write to a read-only bucket is refused `read_only_unpaid`, `read_only_lockdown` (someone used the recovery code) or `read_only_operator`, and one in a bucket move's freeze `read_only_moving` (the owner's deletes go on, index commits wait for the move), and an unpaid or operator-frozen drive still takes its owner's deletes (DeleteObject, DeleteObjects, multipart abort; not during a lockdown's pause) and its owner's index commits, which an encrypted drive's delete is (PutObject or a multipart completion under `.azlin/meta/` from the owner's devices, read-only credentials too, never a share's, while the drive's stored bytes stay within 64 MiB of what it stored when it turned read-only, as its block's leader records them in `bucket_frozen`, each object at most 64 MiB; not during a bucket move's freeze or a lockdown; anything else is refused with the drive's reason); the refresh and the status name `read_only_reason`; a lockdown's delete pause is 503 `delete_paused` with the pause's remaining seconds in `Retry-After` | s3d auth, `buckets.read_only_reason` | `user_errors` rows, `DriveStatus::payment_due` |
| Requests sent twice: only safe or conditional ones are re-sent blind; a CompleteMultipartUpload whose outcome is unknown is checked by the key's ETag (`<md5 of the part md5s>-<n>`), also when the repeat answers `NoSuchUpload` or 412 | the client's rule | `azul_storage::s3::Idempotency` |
| Metadata repo CAS (§13): `If-None-Match: *` create, `If-Match: <etag>` update, 412 on loss | conditional PUT on the nodes (linearizable through Raft) | `Bucket::put_if(key, data, if_match) -> Option<etag>` |
| Big files (D16): parallel multipart upload, parallel ranged download | multipart API, `Range` | `Bucket::put` switches to multipart above `2 x part_size`; `get_parallel` |
| Errors a client can act on | `x-azlin-error` (the contract's codes: `unavailable`, `quota_exceeded`, `read_only_unpaid`, `read_only_lockdown`, `credentials_revoked`, ...), `Retry-After` with the transient ones, `x-amz-request-id` | surfaced in the `anyhow` messages; map them to the §13.9 codes |
| Lockdown and restore (§18.7) | `POST /v1/drives/{id}/lockdown`, `POST /v1/drives/{id}/restore` | not wrapped yet (two JSON POSTs with the drive token) |

Tests: `crates/azlin-client/tests/vm.rs` (signup → put/get/list/delete, CAS with one winner, a 23 MiB
object through multipart and parallel ranges, failover to a direct node URL, and the iroh round trip)
run against whatever `azctl dev up` started: processes, or `--vms` for the QEMU nodes. `azctl test
client [--iroh]` sets the environment and runs them; `cargo run -p azlin-client --example azdrive` is the
first-run flow in 20 lines.

## 2. "S3 over iroh"

AzDrive already carries iroh 1.2 (`azul/dll`, `iroh` feature) for AzMeet. The question was whether the
storage API should also be reachable over iroh, and whether that is faster.

### What it is

The same requests, a different pipe. A node (built with `azinit --features iroh`) binds an iroh endpoint
whose secret key is the node's Ed25519 identity, so its **endpoint id is the node's `sign_pubkey`** that
every client already has from the credential refresh's node list; `/admin/status` shows it as `iroh_id`.
ALPN `azlin/s3/1`. Every bi-directional stream carries one HTTP/1.1 request and its response, the exact
bytes (SigV4 headers, body) that go over TLS today, served by the same `s3s` service. The client
(`Transport::Iroh` in `azlin-client`) opens one stream per request with a hyper HTTP/1.1 client on the
stream. Nothing in the S3 layer, in auth, or in the data path changes; a bug in one transport cannot be
a different bug in the other.

What iroh adds for free: the client dials a *key*, not an address, so a node that moves (our own rack,
§7.14) or sits behind NAT (a developer's machine, a home rack) is reachable by hole punching with relay
fallback; the connection survives the client's address change (laptop from Wi-Fi to LTE); the transport
is encrypted and authenticated by the node's key without TLS certificates and DNS (D36: when Cloudflare
is down, a client that knows the node ids still reaches them).

### Is it faster? (head-of-line blocking and saturation)

Short answer: **about the same throughput on a good link, a little better on lossy links, not a reason
on its own.** The numbers to measure on the stage-0 server (a rented Dell T640) are in §9; the reasoning:

- **Head-of-line blocking.** HTTP/1.1 has one request in flight per connection; AzDrive already opens
  several connections (the client crate uses a pool and 4 parallel parts/ranges), so there is no
  request-level HOL blocking today. HTTP/2 on one TCP connection *would* have transport-level HOL
  blocking (one lost packet stalls every stream); that is what HTTP/3 and QUIC fix: streams are
  independent, a loss only stalls the stream it hit. Over iroh each request is its own QUIC stream, so
  the parallel parts of one upload do not wait for each other's retransmissions.
- **Saturation.** On a clean 1 Gbit/s path both TCP (with several connections) and QUIC fill the link;
  QUIC costs more CPU per byte (user-space packet handling, less offload: no TSO/GRO for UDP on many
  systems, though GSO/GRO for UDP exist on Linux and quinn uses them). On the server a saturated 10 Gbit/s
  uplink is cheaper to serve over TCP+TLS. On a lossy, high-latency path (mobile, a congested home
  uplink, 1-3 % loss) QUIC's per-stream recovery and BBR keep the pipe fuller than N TCP connections
  with CUBIC; expect 10-30 % better goodput there, not more.
- **Latency.** 0-RTT resumption and no separate TLS handshake save one round trip per new connection;
  AzDrive keeps connections open, so this matters only for the first request after idle.
- **Relays.** When hole punching fails, iroh relays the traffic through n0's relay (or our own); that is
  a bandwidth cap and a third party on the path. For bulk data a client should prefer the direct
  connection (`Connection::paths()` says which one is in use) and fall back to HTTPS otherwise.

So: the HTTPS path stays primary (CDN-friendly, cacheable public links, `aws`/`rclone` compatible, cheap
to serve at 10 Gbit/s). iroh is worth shipping as an *additional* path for the cases that are not about
speed: reachability without DNS and certificates, NAT'd nodes (own rack behind a consumer uplink, dev
machines), connection migration on mobile, and later the device-to-device sync and "reach the data
through a colleague" features (PLAN D16, D56), which need iroh on the client anyway.

### How to measure

`azctl test client --iroh` runs the round trip. A benchmark is `crates/azlin-client/tests/vm.rs
big_object_multipart_and_parallel_get` with `Transport::Iroh` versus `Transport::http()` on the same
23 MiB object; run it against the T640 from a laptop on a good and on a bad (tethered) connection and
record MB/s and CPU of `azinit s3d` in §9. Add `tc qdisc ... netem loss 2% delay 40ms` on the laptop for
the lossy case.

### Status

- Verified: `azctl test client` 4/4 over HTTP and `azctl test client --iroh` 5/5 against a node built
  with `cargo build -p azinit --features dev,iroh` (`AZLIN_AZINIT=` that binary for `dev up`). The round
  trip signs the request as usual (the Host header must carry the port, as SigV4 signed it), opens one
  iroh stream, and the node's S3 service answers.
- `azlin-client`: `Transport::Iroh` behind the `iroh` feature (iroh 1.3 with `presets::N0`; AzDrive is
  on 1.2, the API used here is the same: `Endpoint::builder(preset).bind()`, `connect(addr, alpn)`,
  `open_bi`). A 20 s connect timeout per endpoint attempt.
- `azinit`: `s3_serve_iroh` behind the `iroh` feature; `/admin/status` reports `iroh_id` (the Ed25519
  identity, hex) and `iroh_addrs` (the bound UDP sockets) so a client on the same network dials
  directly; `azctl test client --iroh` passes them as `AZLIN_IROH_NODE` / `AZLIN_IROH_ADDR`.
- Not yet: the binary size and idle CPU with the feature on real hardware (the image binaries build with it,
  below); relay or hole-punched reachability from another network (the default stays n0's public relays: no
  Azlin relay is hosted, owner); CPU and MB/s numbers for §9.

## 3. Integrating AzDrive: the `azcloud-api` crate

The integration code lives next to the GUI, in `azul/apps/drive-cli/` (with `azcloud-kit`; not in this
repo), so AzDrive, AzMeet and a CLI share one crate; it exists there, with the `azcloud` CLI
(`src/bin/azcloud.rs`), and its state is tracked in the azul repo. The plan it was built from: It links `azlin-client` (path or git dependency on
`fschutt/azul-apps`, `iso/crates/azlin-client`, features `iroh`) and adds what a GUI needs on top:

| Piece | What it does | Where it exists today |
|---|---|---|
| `Account` | signup, store the `DriveBundle` (drives.json + keyring), refresh credentials 6 h before expiry, re-read the node list on every refresh | `azlin_client::TokenServer`, `DriveBundle`; storage is AzDrive's |
| `Drive` | one `Bucket` with **transport preference**: try iroh to the first ready node (its `sign_pubkey` is the iroh id; `iroh_addrs` from the refresh when the token server passes them through, else discovery), fall back to HTTPS on connect error or timeout; remember the choice per session; re-try iroh every few minutes | `Transport::Iroh` / `Transport::http()`, `Bucket::send` failover; the preference loop is new |
| `Sync` | the §13 sync: metadata repo CAS (`put_if`), content-addressed blobs (BLAKE3 key = hash), parallel multipart/ranges, a local index; conflict = CAS loss → re-read, merge, retry | `put_if`, `put`, `get_parallel`; the index and merge are new |
| `Share` | public links (`presign_get`, the token server's link routes), lockdown and restore (two POSTs with the drive token) | `S3Client::presign_get`; the routes exist on the token server |
| `azcloud` CLI (`apps/drive-cli/src`) | `azcloud signup`, `azcloud up <file>`, `azcloud down <key> <file>`, `azcloud ls`, `azcloud sync <dir>`, `azcloud transport` (shows iroh or https and why) | new; it is the e2e test when run against `azctl dev up --processes` (or `--vms`) with `AZLIN_TOKEN_URL` |

The e2e test for the crate is the CLI itself, scripted: signup, upload a 1 MiB and a 50 MiB file, download
both and compare hashes, `sync` a directory twice (second run uploads nothing), kill one node
(`azctl dev` process mode) and repeat the download, run the same with `AZCLOUD_TRANSPORT=iroh` and
`=https`. Run it from this repo with `azctl test gui` once the crate exists (that command already drives
AzDrive's AZ_E2E flows against the cluster).

The server side of "prefer iroh" (DNS17): every node's iroh endpoint binds a fixed UDP port on IPv4
(node.toml `[iroh] port`, default 7001 = `azlin_proto::node_toml::DEFAULT_IROH_PORT`; 0 = random, as
`dev up` sets for several nodes on one host), `azctl firewall sync` opens it (at the server provider's firewall, where its type has one azctl sets; the current hardware has none, and the node's own firewall, on by default since 2026-10-21, opens the iroh UDP port itself), and the
credential refresh lists, for every node, `iroh_addrs` next to `iroh_id`: `["<public IPv4>:7001"]` for a
ready node with an IPv4, `[]` otherwise. A client dials those directly with the id (no relay, no
discovery) and falls back to HTTPS. The port is fleet-wide: a fleet that moves it sets node.toml, the
token server's constant and the firewall together.

The image binaries are built with the `iroh` feature from now on (`azctl build --image-binaries`,
`iso.yml`); the first boot on hardware should record the binary size and the idle CPU of the iroh endpoint.

## 4. Paying for a drive: the claim (CLAIM CONTRACT v1, 2026-10-08)

A paid drive is handed to the app that paid for it, and to nothing else. The token server never keeps
the drive token in plaintext, and nothing it stores names the drive next to the checkout (D37).

1. **The claim key.** For every checkout the app makes a fresh key pair and keeps the secret until the
   drive is saved (with the checkout id, in the keyring or the app's own state: the user may close the
   app and come back). `POST /v1/checkout` carries the public half, in exactly one of two fields:
   - `claim_kem`: a suite 3 key (P-384 and ML-KEM-1024). The standard padded base64 of the suite number
     (2 bytes, big endian) and the 1,665-byte public bundle. Every app built now sends it.
   - `claim_key`: an X25519 key (claim contract v1), the standard padded base64 of its 32 bytes. The
     AzDrive published on 9 December 2026 sends it; it goes once no published app does.

   The server checks the key in full before anybody pays: the suite, the length, both public keys.
   None, both, or one that is no key: `400 {"error": "claim_key_required", "message"}`. The names are
   `azlin_contract::{CLAIM_KEM_FIELD, CLAIM_KEY_FIELD}`, used by both sides.
2. **The seal.** On approval the server builds the signup response (exactly the old `signup` field:
   `drive`, `credentials`, `failover`, `nodes`, `quota_bytes`, `read_only`, `period_until`,
   `drive_token`, `tier`, `map`) and seals its JSON bytes to the claim key. To a suite 3 key:
   ```text
   sealed  = standard padded base64(azul_crypto::seal::seal_to(key, context, the signup JSON))
   context = "azlin-claim-v2", a zero byte, the checkout id (azlin_contract::claim_context)
   ```
   To an X25519 key, as claim contract v1 has it:
   ```text
   eph     = a fresh X25519 secret
   shared  = X25519(eph, claim_pk)
   key     = HKDF-SHA256(ikm = shared, salt = eph_pk || claim_pk, info = "azlin-claim-v1"), 32 bytes
   nonce   = 12 random bytes
   ct      = ChaCha20Poly1305(key, nonce, plaintext = the signup JSON, aad = the checkout id)
   sealed  = standard padded base64(eph_pk[32] || nonce[12] || ct)
   ```
   It stores only `signup_handoff(checkout_id, sealed, day)`; the day is retention only. The orders of
   the app and the server's answers are `libs/contract/fixtures/purchase.json` in azul; the tests of
   both sides read it, and `azlin-token`'s `app_purchase_tests` buys a drive with the app's client.
3. **The poll.** `GET /v1/checkout/{id}` answers `pending`, `declined`, `reversed`, or `approved`
   with `"sealed_signup": "<sealed>"`. The plaintext `signup` field is gone. The row is not deleted
   on read: polling again (after a crash, or days later with the app closed meanwhile) returns the
   same sealed text until it is purged 30 days after its day. The app's `azcloud_kit::ClaimKey::open`
   opens both forms.

4. **The period tokens (AZLINSEC17 F24, 2026-10-10).** The sealed signup of a paid checkout also
   carries
   ```json
   "period_tokens": {"checkout_id": "ck_...", "months": 3, "issue_key": "<base64url, 32 bytes>"}
   ```
   and `POST /v1/tokens/issue` requires the key, and (2026-10-11) the `key_id` of
   `GET /v1/tokens/keys` the messages were blinded for:
   ```json
   {"checkout_id": "ck_...", "issue_key": "<period_tokens.issue_key>", "key_id": "100GB/2026",
    "blinded": ["<base64>", ...]}
   ```
   Without `issue_key`: `400 {"error": "issue_key_required"}`; with another checkout's or a made-up
   one: `403 {"error": "issue_key_wrong"}`; without `key_id`: `400 {"error": "key_id_required"}`.
   The server signs with the named key when it is this year's, or last year's while it still holds
   it (the year turned between the two requests); any other key gets
   `409 {"error": "key_changed", "key_id": "<the current one>", "public_key_pem": "<its key, when the
   server holds it>"}` and nothing is signed or counted: blind again for that key and ask again.
   **Monthly instalments (decision 6, 2026-10-22).** A prepay's months are issued one a month: the
   k-th (from 0) from `approved_at + k * 30 days` on (`azlin_contract::INSTALMENT_SECS`), so a
   refund or a chargeback (the checkout becomes `reversed`: `409 not_paid` from then on, until a
   restore approves it again) stops the months not issued yet. Every answer names where the
   checkout stands:
   ```json
   {"tier": "100GB", "key_id": "100GB/2026", "public_key_pem": "...", "blind_signatures": ["..."],
    "schedule": {"months": 12, "issued": 2, "next_issue_at": "2026-12-05T08:00:00Z"}}
   ```
   (no `next_issue_at` once every month is issued). Asking for a month before it is due is
   `409 {"error": "not_due", "schedule": {...}}`, nothing signed or counted; the count only passes
   while the instalments due allow it, so two requests at once never sign a month early (the
   loser gets `503 try_again` and is told where things stand when it asks again). The app asks for
   the next month when the drive needs it (no unredeemed token of the drive left and its period
   due), from whichever device looks first: the grant (checkout id, issue key, months) and the
   open issue requests are kept in the drive's vault (an object encrypted with the drive key that
   every device holding the key reads), not only on the computer that paid. The refusals are
   `azlin_contract::IssueRefusal`; `is_final()` tells the ones that end the grant - nothing is
   issued meanwhile (`not_paid`, `mandate_stopped`, `issue_key_wrong`, `already_issued`,
   `no_such_checkout`). `is_revivable()` names the two of those that the token server's restore
   takes back: `not_paid` (a payment taken back that was wrong: a refund that failed at the
   provider, a dispute the merchant won, an operator's `payments restore`) and `mandate_stopped`
   (the stop a repeat reversal puts on a payer's mandate: a stop that sits on a reversal a
   correction answered is no stop, so the same restore lifts it). **A client that gets either one
   asks again**: it ends the grant in its vault with that kind and keeps the issue key, asks once a
   week for 90 days, and clears the end the day the checkout answers as a paid one does (a signed
   month, `not_due`, `key_changed`) - after a restore an app of a build with this revival asks again at its
   next look when its period is due, whichever of the two it was told, and a build from before it ended that
   grant for good. After the 90 days, and for the other three words at once, the end is final: the
   key is wrong, the checkout is gone, or every month is issued. A client written from this text
   must not end a grant for good on `not_paid` or `mandate_stopped`.
   **The same request again gets the same answer**: the server keeps each answer (the blind
   signatures, which name no token) for as long as its tokens can be redeemed (3 years) by checkout
   and a hash of `key_id` and the blinded list in order; a client whose answer was lost sends the
   identical request (same `key_id`, same blinded messages, same order) - whenever it next runs -
   and gets the same signatures, counted once. A different request past the paid months:
   `409 already_issued`; also `409 mandate_stopped`, `409 not_paid`. `GET /v1/tokens/keys` lists
   every tier a ladder sells or sold and every tier a paid checkout still owes months of. The server keeps
   only a hash of the key on the checkout. Why: the checkout id alone is not a secret from the
   payment provider (it sees it), so before this anyone who learned it took the paid months' tokens
   before the app did. A checkout approved before this change has no issue key and gets `403`
   (support: a voucher). What changes in the azul kit, the mock token server and the conformance
   suite: the mock seals `period_tokens` into the signup the same way and checks `issue_key` the
   same way (400 / 403 as above); the kit keeps `issue_key` with the claim secret until the tokens
   are issued and finalized, and sends it with every `/v1/tokens/issue`; the conformance suite opens
   the signup, checks `period_tokens.months` equals the checkout's months, and checks the 400, the
   403 and the issue with the key.

5. **Each pick-up its own device (CASHBAN17, 2026-10-10).** The sealed signup also carries
   ```json
   "claim": {"ticket": "<base64url, 32 bytes>", "max": 3, "window_days": 30}
   ```
   Every computer that opens it (the one that paid, or another one the claim code was taken to)
   calls `POST /v1/drives/{id}/claim {"ticket"}` without a drive token and gets `201 {"member":
   "pickup-<n>", "drive_token", "claims_left"}`: a token family and a member of its own, so two
   pick-ups never share (and revoke) one family, and one computer can be removed from another
   (`DELETE .../members/pickup-<n>`) without the others. Use that token, not the sealed `drive_token`. At most 3
   pick-ups, within 30 days of the first: then `409 claims_used` / `410 claim_expired`; `401` for a
   ticket the drive does not know (a drive provisioned before tickets: fall back to the sealed
   `drive_token`, the old way); `403 drive_banned`; `429` past 20 tries in 10 minutes. Each
   pick-up is in the drive's log.

What the app must know besides the format:

- **Save before the first refresh.** The sealed signup holds the family's FIRST drive token. Once the
  app has used it (`POST /v1/drives/{id}/credentials` rotates it), a later poll still returns the
  first one, and using that again is a reuse: the whole family is revoked (`token_reuse`). So: open,
  claim (point 5), save `drive` + the claimed `drive_token` + `credentials`, then refresh; on a
  restart after the refresh, use the saved token, never the polled one or a second claim.
- **The first credentials are issued for a coarse window** (D37, see REVIEW-2026-10.md F3): they may
  expire sooner than 12 h after the poll. Refresh when `expires_at` is past or near, as at any time.
- **Approved without `sealed_signup`** means the handoff is gone (purged after 30 days, after 120 for
  a cash checkout - the post and the operator's activation come before the buyer's app does, MONEY2-2 -
  or a checkout from before this contract): the app cannot get that drive, and nothing on the server
  can seal it again (the claim key was dropped at the approval). Say so plainly and say what can
  really be done, since "support can help" names no tool: the operator can refund the payment
  (`azctl payments refund`, or `azctl payments cash refund` for cash) or hand the buyer a voucher for a
  new drive (`azctl voucher`).
- **A refresh without an answer is retried with the same token.** The rotation is the refresh's
  last write: until the token it answered is presented, the token it rotated from refreshes again
  (the answer was lost: no network, a timeout, a 5xx after the rotation) - any number of times.
  Once the new token was used once, the old one is a reuse. So after no answer keep the old token
  and send it again; never carry on with another one.
- **A 503 that says `"spent": false` is retried at once, never a reason to drop the token.**
  `not_verified`: the token family is from before the token server MAC'd its rows (AZLINSEC17
  F25) and the operator has not adopted it yet (minutes, during an upgrade); `try_again`: the
  family changed between the check and the rotation (another refresh of the same token won);
  `unavailable` with `"spent": false`: a failure before the rotation. Retry with the SAME token
  after a pause. A 503 without `"spent": false` may have rotated: retry later with the same token,
  as after no answer. Only a 401 says the token is gone.
- **One device out: `DELETE /v1/drives/{id}/members/{member}`** (a grant, by another device's
  token): the member's token families are revoked, a signed revocation cuts off the credentials
  made for it, `removed_at` is set. `409 own_member` for the asking device's own member (use a
  lockdown), `404 no_such_member` for one the drive does not have (or that is gone already).
  `GET /v1/drives/{id}` lists only members with a live family (`state`: `active` | `idle`,
  `devices`: its live families), and the device limit counts the same families.
- **Long-lived keys: `POST`, `GET` and `DELETE /v1/drives/{id}/keys`.** For programs that do not refresh
  credentials (rclone, a server that makes backups). `POST` with `{"perms", "prefix", "expires_days"}`
  answers the id, the secret (once), the right, the folder and the end; at most 20 at once and 366
  days. `perms` is `rw`, `ro` or `wo`. `prefix` holds the key to one folder; without it a key has the
  whole drive, and a `wo` key the folder `backups/`. `GET` lists the keys that work, without secrets;
  `DELETE .../keys/{key}` ends one, at the nodes' next poll.
  A `wo` key only adds: PutObject, the calls of its own multipart uploads (start, part, list parts,
  finish, give up), and nothing else. It does not read, list, copy or delete, and a write over an object
  that is there is `412`, decided by the node in the write itself. The same object sent again (its
  answer was lost) gets the first answer. It never writes under `.azlin/` or `data/`, nor a name with
  `..`, a backslash or a control character.
  A node from before folders and `wo` refuses such a key (`InvalidAccessKeyId`): the row is signed
  under a domain it does not know. Update the nodes first, then azctl, then the token server: an azctl from
  before them that signs the keys again (`block rekey`, `node replace`) signs under the old domain.
- **A grant whose answer was lost is asked again with the same key.** The lockdown (by a token or
  by the recovery key), `POST .../claim`, `POST .../members`, `DELETE .../members/{member}`, `POST .../restore` and the recovery
  key changes (`POST .../recovery`, `POST` and `DELETE .../recovery_keys`) take
  `x-azlin-idempotency: <22 characters of base64url, 16 random bytes>` (azlin-contract
  `IdempotencyKey`; another value is `400 bad_request`). Make the key before the first try, keep
  it on disk until a final answer came (an answer, or a 4xx other than 408 and 429) and send it
  with every retry. The server writes the grant and its answer in one transaction and answers
  the same key from the same caller with that grant again for 30 days: the same member, the same
  pick-up (counted once, also the last one), the same restore, the same recovery key - a token
  family rotated once more, so no usable token rests in the database. A device lockdown revokes
  the token that asked: within 10 minutes that token with the same key gets the lockdown's grant
  again (later: `401 credentials_revoked`). A recovery-key lockdown asked again is signed anew
  over a fresh nonce. A repeat whose grant was used meanwhile (its token presented or
  refreshed: the first answer did arrive) is `409 already_answered`. An app's grant without
  the header (one with `x-azlin-client`) is `400 idempotency_required`, and nothing is written;
  only an operator's tool, which sends no hello, may leave it out.
- **A paid drive's devices do not run out idle.** A family unused for 90 days opens nothing, but
  not while its drive is paid or within the 14 days of read-only grace after `period_until`. The
  refresh answers `family_expires_at: {"at", "kind": "family_idle"}`: refresh before it. A device added with
  `POST /v1/drives/{id}/members` whose code is never presented runs out after 7 days all the same, paid or not
  (X-DELTA-KEYS5-5): its token answers `401 credentials_revoked`, the tick deletes the family, and the place it took among
  the 64 devices is free again - add the device again. The owner's family, a pick-up's and a recovery lockdown's pending
  one are not on that clock: their first use waits for the signup, the buyer's app or the 48 h notice.
- **The token just replaced still reads.** Every refresh rotates the drive token. A call that
  only reads or adds - `GET /v1/drives/{id}`, `GET /v1/drives/{id}/restore/{req}`,
  `POST /v1/drives/{id}/redeem`, `POST /v1/vouchers/redeem` with a `drive_id` - also takes the
  token the family rotated from last, so a refresh running at the same moment does not turn it
  into a "reuse" that revokes the family (2026-10-11). The refresh and every call that grants
  (members, keys, the recovery key, lockdown and its cancel, restores) take only the current
  token, and any older token is a reuse everywhere: keep those calls behind the refresh, one at a
  time, with the token the last refresh returned.
- **A recovery-key lockdown** (`POST /v1/drives/{id}/lockdown {"nonce", "signature", "key_id"?}`,
  the signature over `lockdown:<drive>:<nonce>`): the nonce is 16 to 128 characters and new for every
  request (random, e.g. 32 hex characters); the server keeps its hash and answers a second use with
  409 `nonce_used` (AZLINSEC17 F14). Any of the drive's recovery keys signs it; `key_id` (from the
  lookup) narrows it to one.
- **Until the 48 h notice ends, the pending device gets nothing but the status** (D42). Keep the
  `drive_token` of the 202; `POST /v1/drives/{id}/credentials` with it answers 403
  `lockdown_pending` with `pending_until` (the token is not rotated: retry with the same one after
  that time), and so does every other drive-token route; `GET /v1/drives/{id}` answers `{"id",
  "status": "lockdown_pending", "lockdown_pending_until", "you"}`. The first refresh after the
  notice returns the drive with credentials, as for the owner. A 401 there means the lockdown was
  cancelled with the recovery code.
- **The recovery code always wins (F12).** Every refresh names `lockdown_pending_until`: the owner's
  devices show "a recovery lockdown is pending" at once. Only the code calls it off: `POST
  /v1/drives/{id}/lockdown/cancel {"nonce", "signature", "key_id"?}`, the signature over
  `lockdown-cancel:<drive>:<nonce>`, no drive token (a device's token alone gets 403
  `recovery_key_required`). A device lockdown leaves a pending recovery lockdown alone. Once the
  drive has a recovery key, replacing it (`POST .../recovery`, signed over
  `recovery:<drive>:<new recovery_pubkey>:<nonce>`), adding one (`POST .../recovery_keys`,
  `recovery-add:<drive>:<new recovery_pubkey>:<nonce>`) and removing one (`DELETE
  .../recovery_keys/{key_id}`, `recovery-remove:<drive>:<key_id>:<nonce>`) take the drive token AND
  a current key's signature, the `recovery_pubkey` exactly as sent; nonces as for the lockdown,
  once per drive across all of them. A signature that is none of the drive's current keys answers
  403 `bad_recovery_signature` there (the drive token was accepted, so a 401 - "the token is gone" -
  would be wrong); the lockdown, its cancel, the lookup and a locked drive's proof, which no drive
  token vouches for, answer 401 `unauthorized` as before. Only a drive that never had a key takes
  its first one on the token alone: one whose keys are gone from the database answers 500 `internal`.
- **A banned drive** (CONTRACT ban v1): a refresh answering `"status": "banned"` names
  `ban_reason` and `ban_until`: show "due to <ban_reason>, your account has been banned, but you
  have <hours until ban_until> hours to migrate your stuff". Its credentials read only and last an
  hour at most (never past `ban_until`): refresh when `expires_at` nears, as always. Writes and
  presigned links fail at the nodes at once (403 AccessDenied, `x-azlin-error: drive_banned`):
  stop uploads and shares, keep downloading; members, keys and restores answer 403
  `drive_banned`. After `ban_until` the refresh answers 403 `drive_banned` (no credentials): show
  the reason; the drive is gone 30 days later unless the operator lifts the ban.
- **The account policy's notices** (V7, `azlin-token` policy.rs): every refresh and `GET
  /v1/drives/{id}` carry `"notices"`, the steps the drive has reached, oldest first: `[{"n", "kind",
  "since", "next": {"kind", "at"} | null}]`. Unpaid: 1 `period_ends_soon` (7 days before the
  period ends), 2 `period_ended` (next: `read_only` at the end of the 14-day grace), 3 `read_only`
  (next: none; reads and deletes go on, writes wait for a payment). Banned: 1 `banned`, 2
  `ban_locked` (next: `purged` 30 days later unless the operator lifts the ban). Show the newest
  as "notice <n>" with its next step and date. No policy deletes a drive's files: over quota or on
  a smaller plan only the writes that do not fit are refused, an idle device signs in again.
- **Shared folders** (S14, `azlin-token` shares.rs): `POST /v1/drives/{owner}/shares {"prefix":
  "<folder>/", "grantee": "<drive id>", "perms": "ro" | "rw", "cap_bytes"}` (201 `{"share"}`; a
  read-write share needs a cap), `GET /v1/drives/{id}/shares` (`{"given", "received"}`), `POST
  .../shares/{sid}/accept` by the grantee (409 `quota_too_small` when the cap does not fit what is
  left of its quota), `DELETE .../shares/{sid}` (the owner revokes, the grantee leaves), `POST
  /v1/drives/{grantee}/shares/{sid}/credentials` (`{"location": {"endpoint", "bucket", "prefix"},
  "credentials"}`, read-only unless the share is read-write and the grantee's drive writes). An
  accepted read-write share's cap comes off the grantee's quota (its `HeadBucket` shows the smaller
  quota); with the share's credentials `HeadBucket` on the owner's bucket answers the share's own
  `x-azlin-used-bytes` and its cap as `x-azlin-quota-bytes`, and a write past the cap is refused
  `quota_exceeded` ("the share is full"). The owner's quota never counts what the grantee writes;
  once the share ends, those files are the owner's and count for it. A revoked share's credentials
  stop at once (`credentials_revoked`). Downloads of other people's files keep the disk reserve on
  the device (the sync's E3).
- **A restore is announced** (V3, `azlin_proto::announce`): every refresh and `GET /v1/drives/{id}`
  carry `"restore"`: null, or the newest restore of the drive's bucket a token master signed,
  `{"epoch", "kind": "offsite" | "point_in_time", "as_of", "prefix", "announced_at", "generation",
  "sig"}` (times RFC 3339; `sig` is the generation's Ed25519 over the fields as the module's doc
  gives them). The sync keeps the newest epoch it has acted on in its base. An index older than the
  one it saw before is a rollback and is refused (nothing changes, the problem `remote-rollback`)
  unless the answer's `epoch` is above the base's: then it is that restore (the problem
  `server-restored`): files the restored index lacks are sent again from here, never deleted, and
  the base takes the epoch, so the same announcement never excuses a second rollback. On an older
  index, ask `GET /v1/drives/{id}` before deciding (a refresh may be an hour old). The operator
  announces after `azctl offsite restore --wait` (or `offsite announce`); a drive's own
  point-in-time restore is announced when it is queued, so the epoch may arrive before the older
  index does.
- **The quota counts stored bytes** (D28): `HeadBucket` on the drive's bucket answers
  `x-azlin-used-bytes` (what the node counts: each object's size as uploaded, after compression and
  encryption) and `x-azlin-quota-bytes`. Show these; a sum of plaintext sizes is not the quota.
  The parts of an unfinished multipart upload count against the quota too (they are not in
  `x-azlin-used-bytes`) until the upload completes, is aborted or expires after 7 days: abort an
  upload the app gives up, or the space stays taken.
- **Several recovery keys** (D51): the kit's code and a passkey's PRF output each give one.
  `POST /v1/drives/{id}/recovery_keys {"recovery_pubkey", "label"}` adds one (201 `{"key_id",
  "label", "recovery_pubkey", "created_at", "verified"}`), `GET` lists them, `DELETE
  .../recovery_keys/{key_id}` removes one but never the last (409 `last_recovery_key`). `POST
  /v1/drives/{id}/recovery` makes the key given the only one (a new recovery code: the old kit
  stops working). All of them take the current token, as every grant, and the changes a current
  key's signature (above).
- **Finding the drive from the kit** (a computer that never had it; the kit names no drive id):
  `POST /v1/recovery/challenge` -> `{"challenge", "expires_at"}` (opaque, 5 minutes), then `POST
  /v1/recovery/lookup {"recovery_pubkey", "challenge", "signature"}` with the Ed25519 signature
  over `recovery-lookup:<challenge>` -> `{"drives": [{"drive_id", "key_id"}]}`, empty when the key
  is nobody's (a typo in the code gives another key). 401 `bad_challenge`: get a new challenge;
  429: wait 10 minutes. Then the lockdown above with that drive id.
- **Keep the claim secret until the drive is saved and its period grant is in the drive's vault,
  then delete it.** Whoever holds the claim secret and the checkout id can open the signup (and
  with it the issue key) within the 30 days; the server cannot. The issue key lives on in the
  vault, encrypted with the drive key, until every month is issued.
- **Renewing a drive** (AD-02): every paid checkout of a drive is its price lock - keep its
  `checkout_id`, its issue key and the answer's `ladder_version` with the drive's period tokens
  (the vault). Renew with `POST /v1/checkout {..., "renews": {"checkout_id", "issue_key"}}`: the
  locked price, once per lock (409 `lock_used`, 403 `lock_key_wrong`, 409 `tier_ended`). A drive
  without a lock buys `"grant": "period_tokens"` at today's price. Either sign-up holds no drive:
  `{"renewal_of": <earlier checkout or null>, "grant": "period_tokens", "tier", "period_tokens"}` -
  its months are the drive's the app made the checkout for. The renewal is the drive's lock after.
- **A monthly plan** (`recurring`): its sign-up's `period_tokens.recurring` is true; each payment
  adds a month to the checkout. Paid up, an issue answers 409 `not_due` with the schedule of the
  next payment: keep the issue key until the plan ends (then `already_issued`). `POST
  /v1/checkout/{id}/cancel {"issue_key"}` is the cancel button (section 312k BGB).
  A renewal the card's issuer wants the payer to confirm (3-D Secure, `authentication_required`)
  is not paid until the payer does: `POST /v1/checkout/{id}/action {"issue_key"}` answers
  `{"status": "needs_confirmation", "kind", "since", "url"}` with the provider's own page, or
  `none` / `plan_ended`. Ask when the app comes back to the front; the address is read fresh each
  time and never stored. The unpaid clock does not stop while the confirmation waits.
- **Another tier** (decision 5): buy `"grant": "period_tokens"` of the new tier (`"upgrade": true`
  for a bigger one: only then is its capacity asked) and redeem its token with `"change_tier":
  true` (and `"usage_proof"`, the node-signed `x-azlin-usage-proof` of a fresh HeadBucket; the app's own byte count is not read). A bigger tier is taken at once:
  the answer `{"period_until", "tier", "credited_days"}` - the remaining days' worth at the new
  tier's price. A smaller one is refused 409 `change_not_due {"from"}` until a week before the
  period ends and 409 `does_not_fit {"stored", "quota"}` while the data does not fit; the token is
  not spent. A token of another tier without `change_tier` buys its month's worth in the drive's
  tier.
- **The expiry**: an unpaid drive keeps writing 14 days after `period_until`, is read-only for 90
  days after that (day 104), AzDrive copying every file to `~/Azlin rescue/<drive>` meanwhile, and
  is then locked (`archived`): nothing is read or written, a refresh is refused `403 drive_archived` with
  the drive's `ArchiveWire` (the device keeps its token, its family does not run out idle), the
  status names `archive`. The promise, in these words (`azlin_token::policy::unpaid_promise`, from
  the contract's constants): "14 days after the paid period ends, the drive becomes read-only. 90
  days after that (day 104), it is locked and its files are moved to one offline copy. Paying
  restores them." No time of keeping is promised. In
  practice the operator moves the files by hand, in extreme cases only (the cluster needs the space),
  to one offline disk (`azctl archive`); nothing deletes an archive on its own. The account policy
  deletes nothing (V7). AzDrive reminds 30, 7 and 1 days before each step, unless a
  month is kept for the drive, and shows a bar with the exact days while it is unpaid.
- **Getting a locked drive back**: the owner proves it - `POST /v1/drives/{id}/archive/challenge`
  answers a nonce and an expiry, and `POST /v1/drives/{id}/archive/proof` carries the
  signature of `azlin_contract::archive_statement` (`azlin-archive-restore-v1`, then `drive=`,
  `nonce=`, `expires=`, `checkout=` lines) by one of the drive's recovery keys (checked as a
  recovery lockdown's signature is) or by a device key, counted once. Device keys are a list of
  their own, for restores only (a recovery lockdown never takes one): a device registers its key
  with `POST /v1/drives/{id}/device_keys` (signed `azlin-device-key-v1` / `drive=` / `key=`)
  while the drive is open and it holds the drive - AzDrive does it after a join, its
  encryption's set-up and an unlock. The
  owner pays three months (`RESTORE_OWED_SECS`): a proof naming a paid checkout of the drive's
  tier credits that many of its months not issued yet at once (the log names no payment);
  period tokens on a locked drive count from its old period end and are refused
  `403 archive_proof_required` (not spent) before the proof. Proven and paid through
  `pay_through`, the drive opens at once if its files never left the servers, else it is
  `restore_pending` until the operator brings them back (`azctl archive import`); the days paid
  beyond `pay_through` start when it is back.
- **Every request says which app and contract it is: `x-azlin-client: azdrive/0.3.0; contract=3`**
  (azlin-contract `ClientHello`; the kit stamps it on every token-server, node and iroh call). The
  token server and every node hold it against the contract's `ClientMinimum` (`MIN_CONTRACT`, the
  first release's contract, and `MIN_VERSIONS` per app, none yet) before anything is read: a
  hello that does not read, an older contract or an app below its version is answered `426
  client_too_old` - the token server with `{"error", "message", "min_contract", "min_version"?}`,
  a node with `x-azlin-error: client_too_old`, `x-azlin-min-contract` and `x-azlin-min-version`.
  Show "update the app" (the kit's `Code::UpdateApp`, also for a bare 426) and stop syncing; the
  files on the drive are untouched. A request without a hello is no app (a webhook, a payment
  page, rclone with a long-lived key, a browser on a presigned link) and is answered as before.
  The minimum is raised only after a release whose apps all speak the newer contract; until then
  a contract change is additive (a new field optional for one release). A code the app does not
  know stays "Something went wrong" with its error ID: it is no proof that a newer app exists.
- **The pick-up and the first refresh are not spread out in time** (decision 7). After the claim
  the app refreshes and redeems its first month at once: the buyer wants the drive now. The token
  server stores nothing that links them (day-granular rows, the first credentials' 6-hour
  window), but whoever sees requests with their address and second sees a poll of the checkout
  and a refresh of the new drive from one address a few seconds apart. So the token Worker keeps
  no request logs: Workers Logs (`[observability]`) and Logpush are off in its wrangler.toml, and
  its own log lines never name an address. Cloudflare still handles the connection itself, as
  any host in front of a server does. A native token server (`azctl token`) writes no access log
  either; a reverse proxy in front of one must be set up the same way.

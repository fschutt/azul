# Escrow after the post-quantum audit (CRYPTO-36)

Status: built. The owner answered question Q4 of `crypto_audit_2026-12-09.md` with yes on
2026-12-10: the escrow seed exists in one attested key agent, for the length of one recovery. The
crate in this directory is the build. Everything cryptographic goes through `azlin-crypto`. The
manifest names no primitive crate.

The owner's decisions of 2026-12-10 that this crate carries:

* The owner's own root custody is an offline root bundle, 2 of 3. It stays 2 of 3. No parameter
  changes it (`owner_root_custody()`).
* The escrow of managed members keeps a k of n for each customer: n at most 255, k at least 2 and at
  most n.
* A share is sealed at the strongest suite of the officer's bundle. A bundle weaker than suite 3 is
  refused for a new share. Officers of the owner's root hold suite 4 bundles.

## 1. What the old design could not do

Envelope algorithm 7 was threshold decryption on Ristretto255: Feldman shares, a DKG, resharing,
partial decryptions, hashed ElGamal, XChaCha20-Poly1305. Its security rests on the discrete
logarithm. A quantum computer breaks it. The wraps are the worst class A case of the audit:

* They hold the member key of every managed member, so all company data.
* They stay in `reg_wrap`. Anyone with registry read access can record them today and open them
  later.
* The data behind them lives for years.

No standard post-quantum threshold decryption exists that I know of. So the threshold property
cannot be carried over as it is. This design keeps the part that is cheap and safe, Shamir sharing,
and moves the part that is not into one attested place.

## 2. The design in one page

```
enrol   member key  --seal_to(suite 4)-->  escrow KEM public         (kept in reg_wrap)
split   escrow seed --Shamir k of n-->     share i  --seal_to(strongest suite of the bundle, 3 at least)--> officer i
recover k officers open their share locally, check the agent's attestation, release it
        agent: join shares -> seed -> escrow KEM secret -> open the wrap
               -> seal_to(member's NEW key) -> signed audit record -> log -> result -> wipe
```

Steps:

1. The escrow key is a suite 4 KEM key pair. Suite 4 is P-384 + ML-KEM-1024 + FrodoKEM-1344.
   The secret is derived from one 64-byte master seed: the KDF of `azlin-crypto` turns the seed
   into 32 bytes under the context `azlin-escrow/v1 kem seed`, and `kem_keygen_from_seed` makes
   the pair from that. The seed is the only secret to split.
2. The seed is split with `azul_crypto::shamir`, the GF(256) code. The share count n is at most 255
   and the threshold k is at least 2. A share is the index byte and 64 bytes of y, 65 bytes.
3. Each share is sealed with `seal_to` to one officer's key bundle, at the strongest suite the
   bundle has. The sealed share is stored. Nobody holds two shares in the clear.
4. A managed member's key is wrapped to the escrow KEM public key with `seal_to`, suite 4. The
   context names the member and the escrow key id. The wrap goes to `reg_wrap`.
5. Recovery. k officers each open their share on their own device. Each checks the attestation
   report of the key agent. Each releases the share to the agent over a channel that is bound to
   that attestation. The agent joins the shares, rebuilds the KEM secret, opens the wrap, seals the
   member key to the member's new key, writes the audit record to the log and wipes.

## 3. The key agent

The agent is the one place where the seed exists. The real agent runs in one of:

* an SEV-SNP or TDX confidential VM, or
* the TPM-sealed agent of `planning/architecture.md` 4456-4478.

The crate has the interface (`KeyAgent`) and a software double (`SoftAgent`). The double does the
same checks in the same order. Its platform signature is made by `SoftPlatform`, a suite 3 key.
Its wipe is observable.

Rules:

* It holds no seed between recoveries. It starts empty and ends empty (`is_empty`).
* It has one job at a time: join, open, re-wrap, log, wipe. It has no shell and no network except
  the officers' channel and the log (`LogSink`).
* Its image is measured. The measurement is in the attestation report. The agent checks its own
  image against the signed list of measurements before it starts. An officer's client refuses to
  release a share to an agent whose measurement is not on the list.
* It signs the audit record with a signature set. The record goes to the log. The log entry exists
  before the member key leaves the agent. A log that refuses the record gets no key.
* Wiping is zeroising every buffer that held the seed, a share or a KEM secret, in place. The double
  reports each buffer, its length and whether every byte is zero (`WipeReport`). The VM of the real
  agent is destroyed after a recovery. It is not reused.

The steps of a recovery on the trait:

1. `begin(request)`: check the own image, check that the request names this escrow key and this
   generation of shares, make a session key pair (suite 4) that lives for this recovery only. Gives
   the request id.
2. `attest(nonce)`: one report for each officer's client, each with the client's nonce.
3. `accept_share(release)`: the checks run in this order. The request id. The roster (officer and
   share index). A repeated index. The report the release names. The officer's signature, in the
   suite of the custody. Last, the opening of the sealed share with the session key. A release that
   fails a check changes nothing.
4. `finish(now, sink, rng)`: at least k shares, join, check that the shares rebuild the escrow key,
   run the task, sign the audit record, hand it to the log, return the result. On every path the
   agent wipes.
5. `abort()`: end without a result and wipe.

A request names the escrow key, the generation of the shares, a ticket (printable ASCII, 1 to 200
bytes) and one task. The id of the request is a SHA-384 over all of them. An officer signs a
release for one request id only.

Tasks: recover (open one wrap, seal the member key to the member's new key), reshare, rotate. See
section 6.

## 4. The honest trade

True threshold decryption never assembles the secret. This design does. For the length of one
recovery the seed exists in one attested place. The risks are:

* A flaw in the confidential-computing hardware or in the agent image lets one party read the seed.
* A compromised agent image that officers approve by mistake.

What carries the risk: the attestation check, the measured image, the destroyed VM, the
log and the audit record. The risk is smaller than a recorded wrap that a quantum computer opens
years later without anyone noticing. It is not zero.

The owner accepted that trade on 2026-12-10 (Q4: yes).

The software double has a limit of its own. It zeroes the buffers it owns and checks the bytes. It
cannot see a copy the compiler made on the stack or the allocator left behind. The real agent's
answer is its VM: the memory is encrypted and goes away with the VM.

## 5. Formats

All blobs carry the 24-byte AZX header of `azlin-crypto`, except the plain log entry form of the
audit record. The suite id in the header is the algorithm id. Nothing here names a primitive.

| Blob | Kind | Suite | Context or domain |
|---|---|---|---|
| member key wrap to the escrow | envelope (1) | 4 | `azlin-escrow/v1/wrap`, member id, escrow key id |
| officer's sealed share | envelope (1) | the suite of the officer's bundle: the strongest it has, at least 3, suite 4 for the owner's root | `azlin-escrow/v1/share`, escrow key id, generation, share index |
| share released to the agent | envelope (1) | 4 (the session key) | `azlin-escrow/v1/release`, request id, report digest, officer id, share index |
| member key sealed to the member's new key | envelope (1) | the suite of the new key, at least 3 | `azlin-escrow/v1/recovered`, member id, escrow key id |
| escrow public record | key record (7), layout 1 | 4 | the KEM public bundle (about 23 KB), the header names its id |
| officer's release signature | signature set (2) | the custody's signature suite: 3, suite 4 for the owner's root | domain `azlin-escrow/v1/release-sig` over the release message |
| audit record | text and a signature set (2) | 3, suite 4 for the owner's root | domain `azlin-escrow/v1/audit` over the text |
| attestation report | signature set (2) of the platform | 3 (the double) | domain `azlin-escrow/v1/attestation` over the report body |
| list of agent images | signature set (2) of the release lane | 3 | domain `azlin-escrow/v1/measurements` |

How the parts are built:

* The member id in a context has a 2-byte length. The generation is 4 bytes, big endian. Every
  other variable part has a 4-byte length, so one part cannot slide into the next.
* The release message holds the request id, the report digest, the officer id, the share index and
  the SHA-384 of the sealed share. The officer signs it, so a changed share fails the signature.
* The report body holds the measurement, the id of the session key and the nonce. The release names
  the report by its digest.
* The log entry form of the audit record is the length of the text (4 bytes), the text and the
  binary signature set. The text is a header line `azlin-escrow audit v1` and one `name: value`
  line for each fact: ticket, request id, task, escrow key id, generation, custody, agent image,
  session key id, time, the officers that released, and the task's own lines.
* The share contexts name the generation. A reshare makes the next one, so a sealed share of one
  generation does not open under the label of another.

The escrow public bundle is large because of FrodoKEM (21,520 bytes). It is stored once, not per
member. The wraps carry the ciphertexts (about 23 KB each). A company with 1,000 managed members
holds about 23 MB of wraps. That is below any limit that matters. The input caps of `azlin-crypto`
(`max_key_bundle` 64 KiB) already allow the bundle.

A new escrow key id is a new suite 4 bundle id. A wrap names the key id it was made for. Nothing
guesses which key opens it.

## 6. Reshare, rotation and loss

* Officer change: reshare. The agent draws a fresh polynomial for the same seed and seals the new
  shares to the new officers (a `Handover`: the custody and the officers' bundles), under the next
  generation. The key does not change, so every wrap stays valid. The old shares are retired: the
  agent accepts the current generation only, and an officer's client releases only the generation a
  request names. The honest limit: k copies of OLD shares still give the seed. If k old shares may
  have leaked, rotate. A reshare may change k and n.
* Escrow key rotation: the agent makes a new seed and a new KEM pair, opens every wrap with the old
  key, seals each member key to the new public key, splits the new seed and seals the new shares.
  All or nothing: one wrap that does not open stops it. The new key starts at generation 1. The old
  key is retired once every wrap is replaced. A rotation takes at most 10,000 wraps.
* Both tasks wipe the new seed, the new KEM secret, the fresh shares and every opened member key,
  and the report says so.
* Lost officer: with k of n still available, nothing is lost. Fewer than k is a lost escrow.
  The design says so up front. The settings screen shows how many officers can still act.
* A compromised officer: the share is not enough alone. Rotate the key when it is known.

## 7. Limits (cap, never crash)

Every limit is a named error. Nothing panics. `Display` of an error prints a code and the numbers,
never a sentence.

| Input | Limit | Error |
|---|---|---|
| n | 2 to 255 | `Custody` naming n |
| k | 2 to n | `Custody` naming k |
| the owner's root | k 2, n 3, suite 4, no parameter | `owner_root_custody()` |
| a share | exactly 65 bytes for a 64-byte seed, index 1 to 255 | `Malformed` naming the field |
| the master seed | exactly 64 bytes | `Malformed` |
| a suite below 3 for a share seal, a signature or a new key | refused for new writes | `SuiteTooWeak` |
| an unknown suite | named, never skipped or defaulted | `Crypto(UnknownSuite)` |
| a wrap of another suite than 4 | refused | `SuiteTooWeak` |
| key bundles, envelopes, contexts, signatures | the caps of `azlin-crypto` | `Crypto(TooLarge)` |
| a wrap | 16 KiB of key plus 24 KiB | `Crypto(TooLarge)` |
| the member id | 1 to 128 bytes | `Malformed`, `TooLarge` |
| the ticket | 1 to 200 bytes, printable ASCII | `Malformed`, `TooLarge` |
| the nonce of a report | 16 to 64 bytes | `Attestation(Nonce)` |
| the list of agent images | 1 to 64 entries | `Malformed`, `TooLarge` |
| the reports of one recovery | 255 | `TooLarge` |
| the wraps of one rotation | 10,000 | `Crypto(TooLarge)` |
| the audit text | 64 KiB | `Crypto(TooLarge)` |
| the generation counter | `u32` | `Malformed("escrow-generation")` |

No fixed-size key fields. Sizes come from the suite table.

## 8. Tests

They sit in flat `_test.rs` files next to the code. The six of the first design:

1. Split and join: every k-subset of n joins; every (k-1)-subset gives another seed that fails the
   check (`shares_test.rs`, `azlin-crypto` `shamir_test.rs`).
2. A wrap sealed under suite 4 opens only with the rebuilt secret. Damage at header and body
   offsets fails (`wrap_test.rs`).
3. The agent loop on the double: attestation accepted and refused, a share from a wrong key, a
   repeated share index, shares of two different escrow keys mixed (`agent_test.rs`,
   `attest_test.rs`, `release_test.rs`).
4. Wiping: after a recovery the double reports every buffer zeroed, also after a failure and an
   abort (`agent_test.rs`, `wipe_test.rs`).
5. The audit record verifies with the signature set and is in the log before the key is released.
   A failing log releases nothing (`agent_test.rs`, `audit_test.rs`).
6. Reshare keeps the wraps valid and invalidates the old shares (`rotate_test.rs`, `tasks_test.rs`).

And: the owner's root, 2 of 3 with suite 4 bundles (`owner_root_test.rs`, `agent_test.rs`), the
refusal of a bundle weaker than suite 3 (`shares_test.rs`), the limits (`limits_test.rs`,
`custody_test.rs`), rotation (`rotate_test.rs`, `tasks_test.rs`).

## 9. Ledger

| Item | Owner | Trigger |
|---|---|---|
| Owner answers Q4 (accept the trade) | the owner | done: yes, 2026-12-10 |
| FrodoKEM-1344 in suite 4 of `azlin-crypto` | crypto-core | done: suite 4 seals and signs |
| Remove `curve25519-dalek =4.1.3`, `chacha20poly1305` and `blake3` from this crate's manifest | crypto lane | done (CRYPTO-36, the manifest names `azlin-crypto` only) |
| The build of the crate: key, shares, wrap, agent double, audit, reshare, rotation | crypto-core | done (CRYPTO-36) |
| `azul_crypto::shamir` | crypto-core | done |
| Move the two older Shamir copies (`azlin-keys` `recovery/shamir.rs`, `azlin-storage` `crypto/shamir.rs`) onto `azul_crypto::shamir` | the crypto coordinator | next free slot after the release run |
| Agent image and attestation policy (the real image, the vendor chain of SEV-SNP or TDX) | release lane | after the agent exists |
| Officer client (share release UI) | AzWorkspace | after the agent exists |
| Review of the design and the code by an outside cryptographer | the owner | before the business launch (plan section 12) |
| CRYPTO-36 row in the audit moves from FINDING to done | crypto-core | done when the tests pass on master |

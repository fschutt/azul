# Escrow after the post-quantum audit (CRYPTO-36)

Status: design. Nothing here is built. The crate in this directory is still the W1-SCAF
placeholder. Its manifest names no primitive crate. It depends on `azlin-crypto` only. The owner answers question Q4 of `crypto_audit_2026-12-09.md` before the build starts.

## 1. What the old design cannot do

Envelope algorithm 7 was threshold decryption on Ristretto255: Feldman shares, a DKG, resharing,
partial decryptions, hashed ElGamal, XChaCha20-Poly1305. Its security rests on the discrete
logarithm. A quantum computer breaks it. The wraps are the worst class A case of the audit:

* They hold the member key of every managed member, so all company data.
* They stay in `reg_wrap`. Anyone with registry read access can record them today and open them
  later.
* The data behind them lives for years.

No standard post-quantum threshold decryption exists that I know of. So the threshold property
cannot be carried over as it is. This note keeps the part that is cheap and safe, Shamir sharing,
and moves the part that is not into one attested place.

## 2. The design in one page

```
enrol   member key  --seal_to(suite 4)-->  escrow KEM public         (kept in reg_wrap)
split   escrow seed --Shamir k of n-->     share i  --seal_to(suite 3)--> officer i's bundle
recover k officers decrypt their share locally, check the agent's attestation, release it
        agent: join shares -> seed -> escrow KEM secret -> open the wrap
               -> seal_to(member's NEW key) -> audit record -> wipe
```

Steps:

1. The escrow key is a suite 4 KEM key pair. Suite 4 is P-384 + ML-KEM-1024 + FrodoKEM-1344.
   The secret is derived from one 64-byte master seed. The seed is the only secret to split.
2. The seed is split with the GF(256) Shamir code that already exists (`azlin-keys`
   `recovery/shamir.rs`, `azlin-storage` `crypto/shamir.rs`). The share count n is at most 255 and
   the threshold k is at least 2. A share is the x byte and 64 bytes of y.
3. Each share is sealed with `seal_to`, suite 3, to one officer's key bundle. The sealed share is
   stored. Nobody holds two shares in the clear.
4. A managed member's key is wrapped to the escrow KEM public key with `seal_to`, suite 4. The
   context names the member, the escrow key id and the purpose. The wrap goes to `reg_wrap`.
5. Recovery. k officers each open their share on their own device. Each checks the attestation
   report of the key agent. Each releases the share to the agent over a channel that is bound to
   that attestation. The agent joins the shares, rebuilds the KEM secret, opens the wrap, seals the
   member key to the member's new key, writes the audit record and wipes.

## 3. The key agent

The agent is the one place where the seed exists. It runs in one of:

* an SEV-SNP or TDX confidential VM, or
* the TPM-sealed agent of `planning/architecture.md` 4456-4478.

Rules:

* It holds no seed between recoveries. It starts empty and ends empty.
* It has one job: join, open, re-wrap, log, wipe. It has no shell and no network except the
  officers' channel and the log.
* Its image is measured. The measurement is in the attestation report. An officer's client refuses
  to release a share to an agent whose measurement is not on the signed list.
* It signs the audit record with a signature set (suite 3). The record goes to the transparency log
  (`azlin-tlog`). The log entry exists before the member key leaves the agent.
* Wiping is zeroising every buffer that held the seed, the shares or the KEM secret. The VM is
  destroyed after a recovery. It is not reused.

## 4. The honest trade

True threshold decryption never assembles the secret. This design does. For the length of one
recovery the seed exists in one attested place. The risks are:

* A flaw in the confidential-computing hardware or in the agent image lets one party read the seed.
* A compromised agent image that officers approve by mistake.

What carries the risk: the attestation check, the measured image, the destroyed VM, the
transparency log and the audit record. The risk is smaller than a recorded wrap that a quantum
computer opens years later without anyone noticing. It is not zero.

This is the question for the owner (Q4): accept that trade, or hold the escrow until a vetted
post-quantum threshold scheme exists.

## 5. Formats

All blobs carry the 24-byte AZX header of `azlin-crypto`. The suite id in the header is the
algorithm id. Nothing here names a primitive.

| Blob | Kind | Suite | Context |
|---|---|---|---|
| member key wrap to the escrow | envelope (1) | 4 | `azlin-escrow/v1/wrap`, member id, escrow key id |
| officer's sealed share | envelope (1) | 3 | `azlin-escrow/v1/share`, escrow key id, share index |
| escrow public record | key record (7) | 4 | the KEM public bundle (about 23 KB) and its id |
| audit record | signature set (2) over the record text | 3 | `azlin-escrow/v1/audit` |

The escrow public bundle is large because of FrodoKEM (21,520 bytes). It is stored once, not per
member. The wraps carry the ciphertexts (about 23 KB each). A company with 1,000 managed members
holds about 23 MB of wraps. That is below any limit that matters. The input caps of `azlin-crypto`
(`max_key_bundle` 64 KiB) already allow the bundle.

A new escrow key id is a new suite 4 bundle id. A wrap names the key id it was made for. Nothing
guesses which key opens it.

## 6. Rotation and loss

* Officer change: reshare. Draw a fresh polynomial for the same seed, so old shares are useless and
  the wraps stay valid. Seal the new shares to the new officers. Needs k officers present once.
* Escrow key rotation: make a new seed and a new KEM pair, re-wrap every member key to the new
  public key, then retire the old shares. Needs one recovery-style session in the agent.
* Lost officer: with k of n still available, nothing is lost. Fewer than k is a lost escrow.
  The design says so up front. The settings screen shows how many officers can still act.
* A compromised officer: the share is not enough alone. Rotate the key when it is known.

## 7. Limits (cap, never crash)

* n at most 255, k at least 2 and at most n. A wrong value is an error that names the field.
* A share is exactly 65 bytes. Any other length is `Malformed`.
* An unknown suite in a wrap is `UnknownSuite`. A wrap of suite 1 or 2 is refused for new writes.
* No fixed-size key fields. Sizes come from the suite table.

## 8. Tests to write with the build

1. Split and join: every k-subset of n joins; every (k-1)-subset gives garbage that fails the AEAD.
2. A wrap sealed under suite 4 opens only with the rebuilt secret. Damage at every header and
   body offset fails.
3. The agent loop on a software double: attestation accepted and refused, a share from a wrong
   key, a repeated share index, shares of two different escrow keys mixed.
4. Wiping: after a recovery the double reports every buffer zeroed.
5. The audit record verifies with the signature set and is in the log before the key is released.
6. Reshare keeps the wraps valid and invalidates the old shares.

## 9. Ledger

| Item | Owner | Trigger |
|---|---|---|
| Owner answers Q4 (accept the trade) | the owner | before any build |
| FrodoKEM-1344 in suite 4 of `azlin-crypto` | crypto-core | done: suite 4 seals and signs |
| Remove `curve25519-dalek =4.1.3`, `chacha20poly1305` and `blake3` from this crate's manifest | crypto lane | done (CRYPTO-36, the manifest names `azlin-crypto` only) |
| Agent image and attestation policy | release lane | after Q4 |
| Officer client (share release UI) | AzWorkspace | after the agent exists |
| CRYPTO-36 row in the audit moves from FINDING to done | crypto-core | when tests 1 to 6 pass |

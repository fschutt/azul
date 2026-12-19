# azlin-crypto

The one crypto crate of the Azul and Azlin code base.

A caller names a role and passes a policy. It never names a primitive and never imports a
primitive crate. The source gate `libs/srcgate/tests/crypto_gate.rs` fails the build if
it does. Its allow-list (`tests/crypto_gate/allow.rs`) holds the old sites, each with the ledger
row of the crypto audit (2026-12-09) that moves it here.

Plain Rust. No libazul, no I/O, no clock, no threads, no global state. Randomness comes through
the `Rng` trait, time through `Policy::now`. `#![forbid(unsafe_code)]`. Every input is capped and
checked; a bad input is an error with a machine code, never a panic.

## Roles

| Role | Call |
|---|---|
| seal to a recipient | `seal::seal_to`, `seal::seal_to_peer`, `seal::open`, `seal::rewrap` |
| sign and verify | `sig::sign`, `sig::verify`, `sig::verify_any`, `sig::countersign` |
| symmetric | `aead::aead_seal`, `aead::aead_open` |
| derive and MAC | `kdf::kdf`, `kdf::mac` |
| hash | `hash::hash_role`, `hash::hash` |
| password | `pwhash::password_hash`, `pwhash::password_cost_for` |
| keys | `kem::kem_keygen`, `kem::kem_keygen_from_seed`, `sig::sig_keygen` |
| TLS groups of a peer | `tls::tls_groups` (hybrid groups only; a classical group only through an active rule of that peer), `tls::is_post_quantum` |
| compare | `ct::ct_eq` |
| split a secret into shares | `shamir::split`, `shamir::combine` |

Every stored or sent blob starts with the 24-byte AZX header: magic `AZX`, kind, layout
version, suite id (u16, big endian), key id (16 bytes), flags (must be zero). The JSON form
has `magic` (`AZX1` for an envelope), `fmt_ver`, `suite` and `key_id`. The check order is
magic, kind, suite, layout version, key id. An unknown suite is the error `UnknownSuite(n)`.
It is never guessed and never skipped.

## Suites

The default is always the strongest suite. A weaker suite is used only for a named peer that
cannot do better, through a `PeerRule`: per peer, visible, logged on every use and expiring
(90 days). Cost, size or battery is never a reason.

| Id | Name | Key exchange | Signatures | Status |
|---|---|---|---|---|
| 1 | classic-v2 | X25519 | Ed25519 | deprecated from day 0: opens and verifies, never written |
| 2 | hybrid-768 | X25519 + ML-KEM-768 | Ed25519 + ML-DSA-65 | accepted, per-peer rule only |
| 3 | strong-1024 | P-384 + ML-KEM-1024 | Ed25519 + ML-DSA-87 | recommended, the default |
| 4 | root-1024 | suite 3 + FrodoKEM-1344 | suite 3 + SLH-DSA-SHAKE-256s | for roots; seals and signs (FrodoKEM-1344 is the third KEM) |
| 5 | drop-x25519-1024 | X25519 + ML-KEM-1024 | none | recommended, the sealed mail drop |
| 0x8001 to 0x8008 | compat-* | named for rules and logs | | no suite runs; `compat` holds the helpers a fixed protocol needs |

The `compat` module holds what a protocol outside our control fixes. The Ed25519 key pair for an
OpenSSH key file, the PKCE S256 challenge, RS256 for Domain Connect (`Rs256Key`, 2048 to 4096
bits, blinded signatures, checked against an OpenSSL vector) and ES256 for an ACME client (`Es256Key`,
`compat-acme-es256`, "protocol-forced classical (RFC 8555)": the certificate authority fixes it; RFC 6979
deterministic signatures, checked against the known answers of A.2.5) are there, visible by name. None of
them is a default for our own ends.

Reserved ids, not run: KEM 21 (Classic McEliece), 22 (HQC). The BSI advice of 2026-10 is
against new Classic McEliece deployments. FrodoKEM-1344-SHAKE (id 20) is the third KEM of
suite 4. It runs.

`kem::kem_keygen_from_seed` makes the key pair a 32-byte seed names (a join code carries the seed).
A key that stays in a keyring is made with `kem_keygen` and the random source. The sizes of a key
come from `kem::kem_public_len` and `kem::kem_secret_len`, never from a number at a call site.

`compat` holds the one reader of the Azlin member wrap, file version 1 (X25519 and XChaCha20-Poly1305).
The format is fixed by files that exist. It is read, and it is never written again by a program.

`compat` holds the readers of two more X25519 formats of azlin-storage, by name. The AZD1 drop is
what a customer's Email Worker seals (`open_azlin_drop_v1`, `azlin_drop_v1_key_id`). The Worker is
the one writer until WebCrypto has a post-quantum KEM. The AZC1 contact box is a share of a
recovery code sealed to a contact (`open_azlin_contact_box_v1`). Each has a sealer
(`legacy_seal_azlin_drop_v1`, `legacy_seal_azlin_contact_box_v1`). No shipped code calls the drop
sealer. The drive calls the box sealer until its contact flow moves to a suite 3 key.

`compat` also holds the reader of the claim seal of a paid checkout, version 1 (`open_azlin_claim_v1`):
X25519, HKDF-SHA-256 and ChaCha20-Poly1305 with a 12-byte nonce, which the token server of today
writes. A new claim is a suite 3 envelope. Its sealer for tests is `legacy_seal_azlin_claim_v1`.

`aead::stream_nonce` is the nonce of segment `index` of a segmented object: a prefix of 19 bytes,
the index in 4 bytes (big endian) and one byte that is 1 for the last segment. `hash::blake3_256`
and `hash::Blake3Hasher` are for the stored formats that carry a BLAKE3 hash of today (AZL1's
plaintext hash). A new format uses `hash::Hasher`.

`compat` also holds a few small pieces for the AzMeet version 1 reader and for the meeting
service. `Ed25519Pair::sign` and `ed25519_verify_strict` make and check a bare Ed25519 signature,
which the meeting service checks as access control (Cloudflare WebCrypto has no ML-DSA).
`sha256` is for a body hash that the service recomputes. `hkdf_sha256` is the key derivation of
the AzMeet identity and invite keys of version 1. The `X25519*` types open a version 1 room key.
New formats use `kdf`, `sig` and `seal_to`.

`compat` also holds the pieces of the Azlin envelope of version 2, algorithm 1 and 2, which the
reader of old files needs: `x25519_dh` (refuses a result of all zero bytes), and the ML-KEM-768
functions `mlkem768_public_of_seed`, `mlkem768_check_public`, `mlkem768_encapsulate` (the caller
draws the 32-byte message, as the format fixes it) and `mlkem768_decapsulate`.

`kdf::Blake3Derive` is the incremental form of `blake3_derive_key` (the key of several parts, or
more than 32 bytes of output). `kdf::Blake3Stream` is a keyed stream of bytes, the same whichever
way the reads are cut. Both wipe their state on drop.

`pwhash::KdfMemory` is the working memory of one Argon2id run, taken fallibly (a device that cannot
give it gets an error and not an abort) and wiped by the caller. `pwhash::password_hash_in` uses
it. The bytes are those of `password_hash`.

`shamir::split` and `shamir::combine` share a secret of up to 4,096 bytes over GF(256), 2 to 255
shares. A share is the index byte and the `y` bytes. The coefficients are one draw from the `Rng`.
The bytes are those of `azlin-storage` and `azlin-keys`, and the tests pin the same vectors. The two
older copies move onto this module later. `combine` does not know the threshold: the caller checks
the result against something it knows.

Suite 5 is byte-compatible with what `azlin-drop` 0.1 wrote first. Its labels and its layout are
the specification of the mail-to-drive lane. A second implementation of that specification
(written out step by step with the crates directly) is a test in `src/seal_test.rs`.

A signature set carries one record per component of the suite. Every component must verify.
The signed bytes name the suite, the domain, and the algorithm, version and key id of every
component, so a component cannot be stripped and replayed under a weaker suite. The bytes are
the ones `azlin-forge` wrote first.

## Backends

| Role | Crate | Version | Maturity |
|---|---|---|---|
| X25519, Ed25519 | `x25519-dalek`, `ed25519-dalek` | 2.0.1, 2.2 | widely used; the curve25519 core had audits in 2019 |
| P-384 ECDH | `p384` (RustCrypto) | 0.14 | not audited |
| ML-KEM (FIPS 203) | `ml-kem` (RustCrypto) | 0.3.4 | not audited, young; on the stable `kem` 0.3.0 |
| ML-DSA (FIPS 204) | `ml-dsa` (RustCrypto) | 0.1 | not audited, young |
| SLH-DSA (FIPS 205) | `slh-dsa` (RustCrypto) | 0.2 | not audited, young |
| FrodoKEM-1344-SHAKE | `frodo-kem` (RustCrypto/KEMs) | 0.1 | not audited, young; the salted form of ISO/IEC 18033-2 Amd 2; tested against the team's reference vector |
| AEAD | `chacha20poly1305`, `aes-gcm` (RustCrypto) | 0.10 | the AEAD crates had an NCC Group audit in 2020 |
| hash, KDF, MAC | `sha2`, `sha3`, `hkdf`, `hmac`, `blake3` | 0.10, 0.12, 1.8 | widely used |
| password hash | `argon2` (RustCrypto) | 0.5.3 | widely used |
| zeroize, compare | `zeroize`, `subtle` | | widely used |

The classical crates stay on the generation that `azlin-keys` and `azlin-storage` already build.
The post-quantum crates and P-384 use the new generation. None of the post-quantum crates is
audited. The crate buys assurance with known-answer tests (below), not with an audit. cargo-vet
shows every one of them as an exemption.

`ml-kem` is 0.3.4, the newest release past the 14-day publish-age floor (`scripts/supply-chain`).
It sits on the stable `kem` 0.3.0. The ML-KEM calls are one macro in `src/kem.rs`. The TLS fork
`rustls-rustcrypto-azul` (0.1.3 and later) is on the same line, so a workspace holds one `kem`.

Licences: Apache-2.0 OR MIT for the RustCrypto crates; BSD-3-Clause for the dalek crates and
`subtle`; CC0-1.0 OR Apache-2.0 for `blake3`. Checked by `cargo deny`, not here.

## Random bytes on wasm32

The crate takes its random bytes from a caller (`rng::Rng`). `OsRng` is the operating system's
source (feature `os-rng`). On `wasm32-unknown-unknown` the operating system is the host, and the
feature `wasm-js` (on by default) reads `crypto.getRandomValues` through wasm-bindgen glue.

The glue puts imports and exports into a module, and a Cloudflare Worker cannot instantiate a
module that has imports it does not supply. A module that is given its random bytes by its caller
leaves the feature off and builds with `RUSTFLAGS='--cfg getrandom_backend="unsupported"'`, which
is what the getrandom under `crypto-common` needs without the glue. `azlin-drop-wasm` is such a
module (`apps/mail-worker/build-wasm.sh`).

## Known-answer vectors

`vectors/kat.txt` holds 37 blocks. Each block names its source. `src/vectors.rs` documents them.

* X25519: RFC 7748 section 6.1. Ed25519: RFC 8032 section 7.1, tests 1 to 3.
* SHA-256, SHA-384, SHA-512, SHA3-512: the "abc" and empty digests (FIPS 180-4, FIPS 202).
* HKDF-SHA-512, HMAC-SHA-256, HMAC-SHA-512: inputs of RFC 5869 and RFC 4231. The SHA-512 outputs come from an independent
  implementation (Python `hmac`).
* XChaCha20-Poly1305: draft-irtf-cfrg-xchacha-03, appendix A.3.1. AES-256-GCM: test case 16 of
  the GCM specification.
* P-384 ECDH: Wycheproof, one valid case and two invalid points.
* ML-KEM-1024 and ML-KEM-768: NIST ACVP-Server FIPS 203, key generation and encapsulation.
* ML-DSA-87 and ML-DSA-65: NIST ACVP-Server FIPS 204, key generation. ML-DSA-87 verification
  with a context, one valid and one invalid.
* SLH-DSA-SHAKE-256s: NIST ACVP-Server FIPS 205, key generation and verification.
* FrodoKEM-1344-SHAKE: the FrodoKEM team's reference vector, count 0 of
  `KAT/PQCkemKAT_43088_shake.rsp` (microsoft/PQCrypto-LWEKE, commit 7a4e7219), the salted form.
  Decapsulation of the vector's ciphertext, and the public key inside the vector's secret key.
* PKCE: RFC 7636 appendix B. Argon2id: RFC 9106 section 5.3 (inline in `src/pwhash_test.rs`).
* The Azlin member wrap, file version 1: two files made by the program that wrote the format, kept
  as constants in `src/compat_member_wrap_test.rs`. They are test keys, thrown away. The reader
  `compat::open_azlin_member_wrap_v1` has to open them for as long as a bucket holds such a file.
* The AZD1 drop: the vector of the Email Worker (`azlin-mail-worker/test/azd1-vector.json`, the one
  `scripts/azlin_drop.py` checks too), as constants in `src/compat_azlin_boxes_test.rs`. The
  reader opens the Worker's bytes and the test sealer makes them again. The AZC1 contact box has no
  outside vector: its test makes the key by hand from the roles of this crate.
* The segment nonce of `aead::stream_nonce` is checked against the STREAM construction of the
  `aead` crate (`src/aead_stream_test.rs`, a dev-dependency). BLAKE3 of the empty input:
  `src/hash_blake3_test.rs`.
* Ed25519: RFC 8032 section 7.1, test 1 (the signature of the empty message), in
  `src/compat_ed25519_hkdf_test.rs`. HKDF-SHA-256: RFC 5869, test case 1. X25519: RFC 7748
  section 6.1. The same file checks that the strict verifier refuses a key of small order and a
  malleable signature.
* X25519 as the Azlin envelope uses it: RFC 7748 section 6.1 in both directions, and the refusal of
  a point of small order (`src/compat_azlin_keys_test.rs`). ML-KEM-768: NIST ACVP-Server FIPS 203
  (key generation and encapsulation with a given message), same file.
* BLAKE3 streams: against the `blake3` crate as the independent check (`src/kdf_blake3_test.rs`).

Signing with ML-DSA and SLH-DSA is hedged (32 fresh random bytes), so the signing output has no
fixed answer. Those are tested by verification, by size and by round trip.

## Tests

SLH-DSA signing is slow without optimisation. Run the tests with `--release`:

```
cargo test --release -p azlin-crypto
```

Tests live in `src/*_test.rs`, next to the file they test.

## Not yet

* An interop test against OpenSSL 3.5 for ML-KEM, ML-DSA and SLH-DSA, and the bench binary of
  the audit (test 23).

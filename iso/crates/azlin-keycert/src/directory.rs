//! The keys one verifier trusts, and the one answer to "is this key one the map key vouches for, in this role,
//! at this time, and not revoked?" (planning/architecture.md 1.2 rule 7, 2.19, 4.1, 5.3; build unit S45, lane
//! W1-S45a).
//!
//! Three lanes of wave 1 need exactly this answer: S13a (the payments key that signs entitlements), S13c (the
//! operator key that signs the payments service's admin requests) and S45d (the operator key that signs link
//! blocks, bans, holds and revocations). Written three times a key check drifts; it is written here once.
//!
//! The [`Directory`] is PURE and BOUNDED: no clock (every method that judges takes the verifier's trusted time
//! `at`; `add_cert` and `add_revocation` take `now`, the time a map key generation must be valid at), no I/O
//! (the integration unit loads the rows of `ctl.key_certs` and calls `add_cert` and `add_revocation`), no
//! randomness, at most [`MAX_CERTS_PER_ROLE`] certificates per role and [`MAX_REVOCATIONS`] revocations, a
//! refusal at the limit and nothing evicted.
//!
//! The rules, each with the test that holds it (the crate's `src/tests`):
//!
//! - AUTHORITY IS A SIGNATURE: a certificate or revocation enters only with a map key's signature that
//!   [`MapKeys::verify`] accepts (K2, K6, K8); a role key can never vouch (the voucher is a [`MapKeyId`]).
//! - THE ROLE IS SIGNED AND LOOKED UP: an Operator certificate never verifies a Payments signature (K3).
//! - THE WINDOW is `not_before <= at < not_after`; `None` never ends (K4); a rotation's overlap verifies both
//!   generations and, after the old one's end, only the new one (K7).
//! - A REVOCATION is retroactive by design ("believed compromised since T"): `from <= at` ends the key at `at`,
//!   a time before `from` still verifies (K5).
//! - `at` IS THE VERIFIER'S time (the leader's stamp, the node's checked clock), never a time the signed item
//!   claims: nothing here reads an `issued_at` of the item.
//! - TWO DIFFERENT STATEMENTS FOR ONE (role, generation) ARE A FORK: neither wins (architecture E9). The second
//!   is refused with [`CertRefusal::Conflict`] and the first stays stored but distrusted, so the verdict does not
//!   depend on the order the rows were loaded in (K10).
//! - THE VERDICT DEPENDS ON THE SET OF FACTS, NOT THEIR ORDER: a revocation may arrive before its certificate.
//!
//! Not here, on purpose: whether the loader has been given EVERY revocation (a withheld one reads as "never
//! revoked": drift row X-DELTA-W1S45A-12), where the rows live (S45-INT), and which map key generations are
//! trusted ([`MapKeys`], implemented by S42-INT over `azlin_proto::placement::sign`).

use std::collections::BTreeMap;

use azlin_proto::units::{AnyClock, UnixSecs};
use ed25519_dalek::VerifyingKey;

use crate::ids::{KeyId, MapKeyId, PublicKey, Signature};
use crate::signer::signing_input;
use crate::statement::{Cert, Revocation, Role, Statement, TextError, CERT_DOMAIN, REVOKE_DOMAIN};

/// The most certificates of one role a [`Directory`] holds (a quarantined one counts): a role has a handful
/// of generations, 64 is every rotation for years. The 65th is refused with [`CertRefusal::Full`]; nothing is
/// evicted.
///
/// Caller: [`Directory::add_cert`] in this crate.
pub const MAX_CERTS_PER_ROLE: usize = 64;

/// The most revocations a [`Directory`] holds. The 257th is refused with [`CertRefusal::Full`]; nothing is
/// evicted (a revocation is a fact the map key made; dropping one would un-revoke a key).
///
/// Caller: [`Directory::add_revocation`] in this crate.
pub const MAX_REVOCATIONS: usize = 256;

/// Why a [`MapKeys`] implementation does not vouch for a signature.
///
/// Seam: returned by the [`MapKeys`] implementations; first caller is S42-INT.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum MapKeyRefusal {
    /// The voucher names no map key generation this verifier trusts (an unknown generation, or a role key's id).
    #[error("the voucher names no map key this verifier trusts")]
    UnknownKey,
    /// The signature does not verify under the named map key.
    #[error("the signature does not verify under the map key")]
    BadSignature,
    /// The named map key is not valid at this time (not yet active, or retired past its overlap).
    #[error("the map key is not valid at this time")]
    NotValid,
}

/// What this crate needs of the map key chain: "did map key generation `voucher` sign
/// `domain || 0x00 || message`, and is that generation one this verifier trusts at `at`?".
///
/// The implementation frames the input with [`signing_input`] (the one signing rule, COMMON-W1R R4), looks up
/// the generation's public key in the chain the verifier anchors (the offline root vouches for each
/// generation, architecture 2.11) and checks the Ed25519 signature; an unknown generation is
/// [`MapKeyRefusal::UnknownKey`], a retired one [`MapKeyRefusal::NotValid`].
///
/// Seam: first caller is S42-INT, which implements it over `azlin_proto::placement::sign` (the map key chain,
/// `KEY_OVERLAP_SECS`) once S42 gives that chain the root's vouching for each generation. The tests of this
/// crate use a double that knows a few keys.
pub trait MapKeys {
    /// Whether map key generation `voucher` signed `domain || 0x00 || message` with `sig`, valid at `at`.
    ///
    /// # Errors
    ///
    /// [`MapKeyRefusal`]: the generation is unknown, not valid at `at`, or the signature is wrong.
    fn verify(
        &self,
        voucher: &MapKeyId,
        domain: &str,
        message: &[u8],
        sig: &Signature,
        at: UnixSecs<AnyClock>,
    ) -> Result<(), MapKeyRefusal>;
}

/// Why a [`Directory`] did not take a certificate or a revocation. A refusal changes nothing in the
/// directory, except [`CertRefusal::Conflict`], which marks the generation forked (neither statement wins).
///
/// Seam: first caller is S45-INT's `ctl.key_certs` loaders, which page a refused row by its variant (a `Conflict` is
/// an alarm).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CertRefusal {
    /// The statement has no valid text (an empty window, a negative time).
    #[error("the statement has no valid text: {0}")]
    BadStatement(#[from] TextError),
    /// The voucher names no map key this verifier trusts.
    #[error("the voucher names no map key this verifier trusts")]
    UnknownMapKey,
    /// The voucher's signature does not verify (a changed field, another domain, another key).
    #[error("the voucher's signature does not verify")]
    BadVoucherSignature,
    /// The map key generation that vouches is not valid at this time.
    #[error("the map key generation that vouches is not valid at this time")]
    MapKeyNotValid,
    /// The key is not a canonical Ed25519 public key, or it is one of small order.
    #[error("the key is not a canonical, non-weak Ed25519 public key")]
    BadKey,
    /// Two different statements for one (role, generation): a forked statement, an alarm; neither wins.
    #[error("two different statements for {role} generation {generation}: neither wins")]
    Conflict {
        /// The role of the forked generation.
        role: Role,
        /// The forked generation.
        generation: u32,
    },
    /// The directory holds its limit ([`MAX_CERTS_PER_ROLE`] certificates of the role, or
    /// [`MAX_REVOCATIONS`] revocations); nothing is evicted.
    #[error("the directory is full ({limit})")]
    Full {
        /// The limit that was reached.
        limit: usize,
    },
}

impl From<MapKeyRefusal> for CertRefusal {
    fn from(refusal: MapKeyRefusal) -> CertRefusal {
        match refusal {
            MapKeyRefusal::UnknownKey => CertRefusal::UnknownMapKey,
            MapKeyRefusal::BadSignature => CertRefusal::BadVoucherSignature,
            MapKeyRefusal::NotValid => CertRefusal::MapKeyNotValid,
        }
    }
}

/// Why a [`Directory`] did not vouch for a signature.
///
/// Seam: first caller is S13c, S13a and S45d, which map each variant to their own refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum KeyRefusal {
    /// The domain is not one a signature may carry ([`BadDomain`](crate::BadDomain)).
    #[error("a signature domain is 1 to 64 visible ASCII characters (no space, no NUL)")]
    BadDomain,
    /// No certificate of this key in this role: an unknown key, or a key certified for another role.
    #[error("no key with this id is certified for this role")]
    NoSuchKey,
    /// The key's only certificates are of a generation whose statements conflict: neither is trusted.
    #[error(
        "the statements for generation {generation} of this role conflict: neither is trusted"
    )]
    Forked {
        /// The forked generation.
        generation: u32,
    },
    /// The time is before every window of the key.
    #[error("the key is not valid yet")]
    NotYetValid,
    /// The time is past every window of the key that has begun.
    #[error("the key has expired")]
    Expired,
    /// A revocation ends the key at or before the time.
    #[error("the key is revoked")]
    Revoked,
    /// The Ed25519 signature does not verify under the key's certified public key.
    #[error("the signature does not verify")]
    BadSignature,
}

/// One certified key and the span it is valid in, as a verifier that keeps its own list of keys wants it
/// (what S9a's `AnchorSet.payments` and `.operator` are filled from, drift row X-DELTA-W1S45A-5).
///
/// Seam: first caller is S9a/S9e (azlin-registry's `AnchorSet`) through S42-INT.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    /// The public key.
    pub key: PublicKey,
    /// Its id.
    pub id: KeyId,
    /// The generation of the certificate.
    pub generation: u32,
    /// The first second the key is valid (inclusive).
    pub not_before: UnixSecs<AnyClock>,
    /// The first second it is no longer valid (exclusive): the earlier of the statement's end and the
    /// `from` of a revocation of the key; `None`: no end yet.
    pub not_after: Option<UnixSecs<AnyClock>>,
}

/// A certificate the directory holds, with its key decoded once.
#[derive(Clone, Debug)]
struct Entry {
    statement: Statement,
    id: KeyId,
    key: VerifyingKey,
    /// Another statement for the same (role, generation) was offered: neither is trusted.
    forked: bool,
}

/// The keys one verifier trusts: the certificates of the operator and the payments keys, and the revocations,
/// each verified against the map key chain when it was added. See the module for the rules.
///
/// Seam: first caller is S13c's `Checker`, S13a's signing tests and S45d's `Checker`, which hold a `&Directory`;
/// the loaders that fill it are S45-INT's (AzCtl, the payments service, the registry).
#[derive(Clone, Debug, Default)]
pub struct Directory {
    certs: BTreeMap<Role, Vec<Entry>>,
    revocations: Vec<Revocation>,
}

impl Directory {
    /// An empty directory: no key is trusted.
    ///
    /// Seam: first caller is the loaders of S45-INT and the tests of S13a, S13c and S45d.
    #[must_use]
    pub fn new() -> Directory {
        Directory::default()
    }

    /// How many certificates of `role` the directory holds (a quarantined one counts).
    ///
    /// Seam: first caller is AzCtl's `keys` pages (S45-INT) and the alerts that watch the bound.
    #[must_use]
    pub fn cert_count(&self, role: Role) -> usize {
        self.entries(role).len()
    }

    /// How many revocations the directory holds.
    ///
    /// Seam: first caller is AzCtl's `keys` pages (S45-INT) and the alerts that watch the bound.
    #[must_use]
    pub fn revocation_count(&self) -> usize {
        self.revocations.len()
    }

    fn entries(&self, role: Role) -> &[Entry] {
        match self.certs.get(&role) {
            Some(list) => list.as_slice(),
            None => &[],
        }
    }

    /// Takes a certificate: its statement has a valid text, a map key generation that `maps` trusts at `now`
    /// signed it, its key is a canonical Ed25519 key, and it forks no generation. Adding the same statement
    /// again is a no-op. Nothing is changed by a refusal, except that a fork marks the generation.
    ///
    /// The order of the checks is the order of the errors: the text, then the voucher's signature (so no
    /// unsigned certificate can mark a fork or fill a slot), then the key, then conflict and the limit.
    ///
    /// # Errors
    ///
    /// [`CertRefusal`], see its variants.
    ///
    /// Seam: first caller is the `ctl.key_certs` loader of S45-INT (AzCtl, the payments service, the
    /// registry); S13c, S13a and S45d code against the result.
    pub fn add_cert(
        &mut self,
        maps: &dyn MapKeys,
        now: UnixSecs<AnyClock>,
        cert: Cert,
    ) -> Result<(), CertRefusal> {
        let text = cert.signed_text()?;
        maps.verify(&cert.voucher, CERT_DOMAIN, text.as_bytes(), &cert.sig, now)?;
        let statement = cert.statement;
        let key = decode_key(&statement.key)?;
        let id = statement.key.id();
        let (role, generation) = (statement.role, statement.generation);
        let same_generation = self
            .entries(role)
            .iter()
            .position(|e| e.statement.generation == generation);
        if let Some(at) = same_generation {
            let identical = self
                .entries(role)
                .get(at)
                .is_some_and(|e| !e.forked && e.statement == statement);
            if identical {
                return Ok(());
            }
            // a fork: the stored statement stops being trusted too (architecture E9: neither wins)
            if let Some(entry) = self.certs.get_mut(&role).and_then(|list| list.get_mut(at)) {
                entry.forked = true;
            }
            return Err(CertRefusal::Conflict { role, generation });
        }
        if self.entries(role).len() >= MAX_CERTS_PER_ROLE {
            return Err(CertRefusal::Full {
                limit: MAX_CERTS_PER_ROLE,
            });
        }
        self.certs.entry(role).or_default().push(Entry {
            statement,
            id,
            key,
            forked: false,
        });
        Ok(())
    }

    /// Takes a revocation: it has a valid text and a map key generation that `maps` trusts at `now` signed
    /// it. A revocation of a key the directory does not hold (yet) is kept: the verdict does not depend on the
    /// order the rows arrive in. Adding the same revocation again is a no-op; there is no way back: a
    /// revocation is never removed or shortened.
    ///
    /// # Errors
    ///
    /// [`CertRefusal`]: a bad text, a voucher that is unknown, not valid at `now` or has a bad signature, or
    /// [`CertRefusal::Full`] at [`MAX_REVOCATIONS`].
    ///
    /// Seam: first caller is the `ctl.key_certs` loader of S45-INT.
    pub fn add_revocation(
        &mut self,
        maps: &dyn MapKeys,
        now: UnixSecs<AnyClock>,
        rev: Revocation,
    ) -> Result<(), CertRefusal> {
        let text = rev.signed_text()?;
        maps.verify(&rev.voucher, REVOKE_DOMAIN, text.as_bytes(), &rev.sig, now)?;
        if self
            .revocations
            .iter()
            .any(|r| r.role == rev.role && r.key == rev.key && r.from == rev.from)
        {
            return Ok(());
        }
        if self.revocations.len() >= MAX_REVOCATIONS {
            return Err(CertRefusal::Full {
                limit: MAX_REVOCATIONS,
            });
        }
        self.revocations.push(rev);
        Ok(())
    }

    /// The earliest second the `role` key `key` is revoked from, if any revocation names it.
    fn revoked_from(&self, role: Role, key: &KeyId) -> Option<UnixSecs<AnyClock>> {
        self.revocations
            .iter()
            .filter(|r| r.role == role && r.key == *key)
            .map(|r| r.from)
            .min()
    }

    /// The certificate entry that vouches for the `role` key `key` at `at`: some certificate of the key has a
    /// window that holds `at`, the generation is not forked, and no revocation ends the key at or before `at`.
    fn lookup(
        &self,
        role: Role,
        key: &KeyId,
        at: UnixSecs<AnyClock>,
    ) -> Result<&Entry, KeyRefusal> {
        let mine = || self.entries(role).iter().filter(|e| e.id == *key);
        let Some(first) = mine().next() else {
            return Err(KeyRefusal::NoSuchKey);
        };
        if mine().all(|e| e.forked) {
            return Err(KeyRefusal::Forked {
                generation: first.statement.generation,
            });
        }
        if let Some(from) = self.revoked_from(role, key) {
            if from <= at {
                return Err(KeyRefusal::Revoked);
            }
        }
        let covering = mine()
            .filter(|e| !e.forked && e.statement.covers(at))
            .max_by_key(|e| e.statement.generation);
        match covering {
            Some(entry) => Ok(entry),
            None if mine().any(|e| !e.forked && e.statement.not_before <= at) => {
                Err(KeyRefusal::Expired)
            }
            None => Err(KeyRefusal::NotYetValid),
        }
    }

    /// The statement of the `role` key `key` that is valid at `at`: some window of the key holds `at` and no
    /// revocation ends the key at or before `at`. A key certified for another role is not found.
    ///
    /// # Errors
    ///
    /// [`KeyRefusal`]: `NoSuchKey`, `Forked`, `Revoked`, `Expired` or `NotYetValid`.
    ///
    /// Seam: first caller is S13c, S13a and S45d through [`Directory::verify`]; AzCtl's `keys` pages (S45-INT)
    /// show a key's statement.
    pub fn check(
        &self,
        role: Role,
        key: &KeyId,
        at: UnixSecs<AnyClock>,
    ) -> Result<&Statement, KeyRefusal> {
        self.lookup(role, key, at).map(|entry| &entry.statement)
    }

    /// The windows of the keys of one role that are valid at some time and not revoked from their start,
    /// oldest `not_before` first (then by generation): what a verifier that keeps its own list of keys (S9a's
    /// `AnchorSet.payments` and `.operator`) is filled from. A forked generation has no window; a revoked
    /// key's window ends at the revocation's `from`.
    ///
    /// Seam: first caller is S9a/S9e (azlin-registry's `AnchorSet`) through S42-INT.
    #[must_use]
    pub fn windows(&self, role: Role) -> Vec<Window> {
        let mut out: Vec<Window> = self
            .entries(role)
            .iter()
            .filter(|e| !e.forked)
            .filter_map(|e| {
                let not_after = earlier(e.statement.not_after, self.revoked_from(role, &e.id));
                let empty = not_after.is_some_and(|end| end <= e.statement.not_before);
                (!empty).then_some(Window {
                    key: e.statement.key,
                    id: e.id,
                    generation: e.statement.generation,
                    not_before: e.statement.not_before,
                    not_after,
                })
            })
            .collect();
        out.sort_by_key(|w| (w.not_before, w.generation, w.id));
        out
    }

    /// [`Directory::check`] and the Ed25519 signature of `domain || 0x00 || message` under the certified key:
    /// the only way to a [`Vouched`].
    ///
    /// `at` is the verifier's trusted time (the leader's stamp, the node's checked clock), never a time the
    /// signed item claims. The signature is checked with the public key the directory holds, never with a key
    /// the signer names.
    ///
    /// # Errors
    ///
    /// [`KeyRefusal`]: a bad domain, any refusal of [`Directory::check`], or `BadSignature`.
    ///
    /// Seam: first caller is S13c (`Checker::check`, role Operator), S13a (the payments key's signing tests)
    /// and S45d (`Checker::check`, role Operator).
    pub fn verify(
        &self,
        role: Role,
        key: &KeyId,
        at: UnixSecs<AnyClock>,
        domain: &str,
        message: &[u8],
        sig: &Signature,
    ) -> Result<Vouched, KeyRefusal> {
        let input = signing_input(domain, message).map_err(|_| KeyRefusal::BadDomain)?;
        let entry = self.lookup(role, key, at)?;
        let signature = ed25519_dalek::Signature::from_bytes(sig.as_bytes());
        entry
            .key
            .verify_strict(&input, &signature)
            .map_err(|_| KeyRefusal::BadSignature)?;
        Ok(Vouched::new(role, entry.id, entry.statement.generation))
    }
}

/// The earlier of two optional ends; none is "no end".
fn earlier(
    a: Option<UnixSecs<AnyClock>>,
    b: Option<UnixSecs<AnyClock>>,
) -> Option<UnixSecs<AnyClock>> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (Some(x), None) | (None, Some(x)) => Some(x),
        (None, None) => None,
    }
}

/// The Ed25519 key of `key`, if it is a canonical, non-weak public key: a small-order key verifies almost any
/// message, and a non-canonical encoding names a point a second way (a second key id for one key).
fn decode_key(key: &PublicKey) -> Result<VerifyingKey, CertRefusal> {
    let decoded = VerifyingKey::from_bytes(key.as_bytes()).map_err(|_| CertRefusal::BadKey)?;
    if decoded.is_weak() || decoded.to_edwards().compress().to_bytes() != *key.as_bytes() {
        return Err(CertRefusal::BadKey);
    }
    Ok(decoded)
}

/// A witness: "a signature of this role and this key id was checked against a directory, at a time the
/// verifier trusts". Only [`Directory::verify`] makes one; it has no `Clone`, no `Default` and no `From<&str>`
/// (`azlin_proto::witness!`), so code that takes a `Vouched` can only have been handed one by a check.
///
/// The three forms the registration refuses, each with the control that compiles (rustc 1.99, E0283):
///
/// ```compile_fail,E0283
/// #[derive(Clone)]
/// pub struct Licence(());
/// azlin_proto::witness!(Licence);
/// ```
///
/// ```compile_fail,E0283
/// #[derive(Default)]
/// pub struct Licence(());
/// azlin_proto::witness!(Licence);
/// ```
///
/// ```compile_fail,E0283
/// pub struct Licence(String);
/// impl From<&str> for Licence {
///     fn from(word: &str) -> Licence {
///         Licence(word.to_string())
///     }
/// }
/// azlin_proto::witness!(Licence);
/// ```
///
/// The control: the same type with none of the three compiles, and so does a `From<String>` (another question:
/// the owner checks the string):
///
/// ```
/// pub struct Licence(());
/// azlin_proto::witness!(Licence);
/// pub struct Named(String);
/// impl From<String> for Named {
///     fn from(word: String) -> Named {
///         Named(word)
///     }
/// }
/// azlin_proto::witness!(Named);
/// ```
///
/// And `Vouched` itself cannot be copied or made out of nothing:
///
/// ```compile_fail,E0599
/// fn copy(v: azlin_keycert::Vouched) -> (azlin_keycert::Vouched, azlin_keycert::Vouched) {
///     (v.clone(), v)
/// }
/// ```
///
/// ```compile_fail,E0599
/// fn make() -> azlin_keycert::Vouched {
///     azlin_keycert::Vouched::default()
/// }
/// ```
///
/// The control reads one:
///
/// ```
/// fn who(v: &azlin_keycert::Vouched) -> (azlin_keycert::Role, u32) {
///     (v.role(), v.generation())
/// }
/// ```
///
/// Seam: first caller is S13c (`Verified<Request>` is made from one), S13a and S45d (`Verified<Row>`).
#[derive(Debug)]
pub struct Vouched {
    role: Role,
    key: KeyId,
    generation: u32,
}

azlin_proto::witness!(Vouched);

/// Seam: first caller of these functions is S13c, S13a and S45d: they read who was vouched for.
impl Vouched {
    fn new(role: Role, key: KeyId, generation: u32) -> Vouched {
        Vouched {
            role,
            key,
            generation,
        }
    }

    /// The role the key was checked in.
    #[must_use]
    pub fn role(&self) -> Role {
        self.role
    }

    /// The id of the key whose signature was checked.
    #[must_use]
    pub fn key_id(&self) -> &KeyId {
        &self.key
    }

    /// The generation of the certificate that vouched for the key.
    #[must_use]
    pub fn generation(&self) -> u32 {
        self.generation
    }
}

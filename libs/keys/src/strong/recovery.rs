//! The ways back into an account: the paper code and the contacts (planning/architecture.md section
//! 5.5 "Recovery").
//!
//! *Example.* Anna's only laptop burns. She buys a new one and types the code from the paper. From the
//! code come two key pairs, before the laptop has asked any server for anything:
//!
//! * a pair for **signing**. Its public half stands in the team log, in the newest set of her ways. So
//!   the code signs in like a device, and it signs the entry that brings the new laptop in;
//! * a pair for **sealing**. The newest key of the person lies on the server, sealed to it.
//!
//! Each way ([`Way`]) has a secret of its own. The secret of the contacts is not the code: two contacts
//! together have what is the contacts', and not what is on the paper. The salt of the derivation
//! is made from the numbers of the account and of the member, and the cost belongs to the form of the
//! code ([`WayForm`]), so a new laptop knows both before it has said a word to a server.
//!
//! * [`StrongCode`] is the paper code: 32 bytes from the entropy seam, shown once as text.
//! * [`ContactsSecret`] is the secret of the contacts. It has no text. [`split`] makes the shares
//!   ([`ContactShare`]), [`ContactShare::to_card`] the card that the person hands over, [`combine`]
//!   puts the secret together again.
//! * [`WayKeys`] are the two pairs of a way, [`WayPublic`] their public halves, [`WaySet`] what one
//!   entry of the team log names, [`StandingWays`] all sets that open something at this moment.
//! * [`seal_to_way`] and [`open_with_way`] carry the key of the person.
//!
//! What is sealed when the key of the person or a set changes, and what may be deleted afterwards, is
//! in [`person`](super::person). The text of a code has 52 Crockford symbols, in 13 groups of four. An
//! old code of 128 bits is still read by `recovery::RecoveryCode`; it is never written again.
//!
//! Caller: ENROLL-WIRE (the set-up, the recovery screen), KEYS-IN (AzDrive).

use core::fmt;

use azul_crypto::kdf::{blake3_derive_key, kdf, Context};
use azul_crypto::kem::{kem_keygen_from_seed, KemPublic, KemSecret};
use azul_crypto::policy::Policy;
use azul_crypto::pwhash::{check_cost, password_hash_in, KdfCost, KdfMemory, COST_PHONE};
use azul_crypto::recovery_code::{code_from_text, code_to_text};
use azul_crypto::sig::{SigningKeys, VerifyKeys};
use zeroize::{Zeroize, Zeroizing};

use super::{open, open_with, wrap, Reader, Signer, StrongDirectory, StrongEnvelope, StrongError, StrongKeys, StrongPublic, Target, STRONG_SUITE};
use crate::envelope::{Ctx, CtxKind, RecoveryMethod};
use crate::ids::{AccountId, MemberId};
use crate::member::{KeyBundle, KeyError};
use crate::recovery::shamir::{gf_inv, gf_mul};
use crate::recovery::RecoveryError;
use crate::seam::Entropy;
use crate::secret::Secret;
use crate::sign::VerifyAt;

/// The size of a code, the symbols and the groups of its text: the constants of the codec in
/// `azul_crypto::recovery_code`, which the drive key of azlin-storage reads too.
///
/// Caller: `StrongCode`, `split`, the tests.
pub use azul_crypto::recovery_code::{CODE_BYTES, CODE_SYMBOLS, GROUP_SYMBOLS};

/// The bytes of a check value, which every share of a split carries as its split id.
///
/// Caller: `split`, `combine`, `ContactShare::split_id`.
pub const CHECK_BYTES: usize = 4;

/// The bytes of a share: index, threshold, count, split id and the 32 bytes of the value.
const SHARE_BYTES: usize = 3 + CHECK_BYTES + CODE_BYTES;

/// The bytes of the salt of a way.
pub(super) const SALT_BYTES: usize = 32;

/// The check value of the contacts' secret. The word "code" is from the time when both ways had one
/// secret; the text of a context is never changed.
const CHECK_CONTEXT: &str = "azlin 2026-12 strong recovery code check v1";
const SALT_CONTEXT: Context = Context("azlin 2026-12 way back salt v1");
const SIGN_CONTEXT: Context = Context("azlin 2026-12 way back signing seeds v1");
const SEAL_CONTEXT: Context = Context("azlin 2026-12 way back sealing seed v1");

/// The seeds of a signing key of suite 3: Ed25519 and ML-DSA-87, 32 bytes each.
const SIGN_SEED_BYTES: usize = 64;

/// A recovery code of 256 bits: wiped when dropped, never printed, never copied by accident (no
/// `Clone`, no `Copy`, no `PartialEq`: compare with [`StrongCode::ct_eq`]).
///
/// Caller: ENROLL-WIRE (the set-up, the paper, the recovery screen), [`WayKeys::of_code`].
pub struct StrongCode(Secret<CODE_BYTES>);

impl StrongCode {
    /// A new code: 32 bytes from the entropy seam. On an entropy failure there is no code.
    ///
    /// Caller: ENROLL-WIRE (account setup, and whenever the recovery code changes).
    pub fn generate(ent: &mut dyn Entropy) -> Result<StrongCode, StrongError> {
        Secret::<CODE_BYTES>::generate(ent).map(StrongCode).map_err(StrongError::Entropy)
    }

    /// The code of these 32 bytes.
    ///
    /// Caller: the tests of the text.
    #[cfg(any(test, feature = "test-support"))]
    pub fn from_secret(secret: Secret<CODE_BYTES>) -> StrongCode {
        StrongCode(secret)
    }

    /// Whether the two codes are equal, in constant time.
    ///
    /// Caller: the tests, ENROLL-WIRE.
    pub fn ct_eq(&self, other: &StrongCode) -> bool {
        self.0.ct_eq(&other.0)
    }

    /// The text: 52 Crockford base32 symbols in 13 groups of four, joined by hyphens, in a buffer
    /// that is wiped when dropped. The codec is `azul_crypto::recovery_code`.
    ///
    /// Caller: ENROLL-WIRE (the paper key, the setup screen).
    pub fn to_text(&self) -> Zeroizing<String> {
        code_to_text(self.0.expose())
    }

    /// The code of a text as a person types it back: any case, spaces and hyphens anywhere between
    /// the symbols, `O` for `0`, `I` and `L` for `1`. Exactly 52 symbols whose last four bits are
    /// zero. Anything else is a `Crypto` error with the word of the codec (`code-length`,
    /// `code-character`, `code-padding`), and so is a text of more than 256 bytes.
    ///
    /// Caller: ENROLL-WIRE (the recovery screen).
    pub fn parse(text: &str) -> Result<StrongCode, StrongError> {
        let code = code_from_text(text)?;
        Ok(StrongCode(Secret::from_bytes(*code.expose())))
    }
}

/// Prints `StrongCode(***)`: never a symbol of the code.
impl fmt::Debug for StrongCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StrongCode(***)")
    }
}

/// The secret of the contacts, 32 bytes of its own from the entropy seam. It is not the code on the
/// paper, and neither can be made from the other: two contacts who put their cards together have the
/// way of the contacts, which waits 14 days, and not the paper, which waits 48 hours.
///
/// It has no text, because nobody ever sees it whole: it is split ([`split`]) and put together
/// ([`combine`]). Wiped when dropped, never printed, not `Clone`.
///
/// Caller: ENROLL-WIRE (the set-up, the recovery screen), [`WayKeys::of_contacts`].
pub struct ContactsSecret(Secret<CODE_BYTES>);

impl ContactsSecret {
    /// A new secret: 32 bytes from the entropy seam. On an entropy failure there is none.
    ///
    /// Caller: ENROLL-WIRE (the set-up, and whenever the contacts change).
    pub fn generate(ent: &mut dyn Entropy) -> Result<ContactsSecret, StrongError> {
        Secret::<CODE_BYTES>::generate(ent).map(ContactsSecret).map_err(StrongError::Entropy)
    }

    /// Whether the two secrets are equal, in constant time.
    ///
    /// Caller: the tests.
    pub fn ct_eq(&self, other: &ContactsSecret) -> bool {
        self.0.ct_eq(&other.0)
    }

    /// The four bytes that every share of this secret carries as its split id. The secret that the
    /// shares give back is checked against them, so a mistyped card is found before the costly
    /// derivation.
    fn check_value(&self) -> [u8; CHECK_BYTES] {
        let derived = blake3_derive_key(CHECK_CONTEXT, self.0.expose());
        let mut out = [0u8; CHECK_BYTES];
        for (slot, byte) in out.iter_mut().zip(derived.iter()) {
            *slot = *byte;
        }
        out
    }
}

/// Prints `ContactsSecret(***)`.
impl fmt::Debug for ContactsSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ContactsSecret(***)")
    }
}

// ---------------------------------------------------------------------------------------------
// The keys of a way
// ---------------------------------------------------------------------------------------------

/// A way back into an account for somebody who has no working device. The order is the order in
/// which they count: the paper code stands above the contacts.
///
/// A passkey that a phone copies to other devices is no way back: whoever has the phone and its PIN
/// has it too, and would stand as high as the paper.
///
/// This is the one type for it, as with the ids: `azlin-regbase` takes it from here and gives it its
/// bytes.
///
/// Caller: `recovery_set` and the signer of an entry of the team log, ENROLL-WIRE, this module.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Way {
    /// The code on the paper.
    Code,
    /// The contacts together.
    Contacts,
}

impl Way {
    /// Every way, the one that counts most first.
    pub const ALL: [Way; 2] = [Way::Code, Way::Contacts];

    /// The word of the way, as the context of an envelope and the derivation have it.
    pub const fn word(self) -> &'static str {
        self.method().word()
    }

    const fn method(self) -> RecoveryMethod {
        match self {
            Way::Code => RecoveryMethod::Code,
            Way::Contacts => RecoveryMethod::Contacts,
        }
    }
}

/// Whose way back it is. Both numbers stand on the paper, and the salt is made from them, so the same
/// code in another account gives other keys.
///
/// Caller: every function of a way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WayOwner {
    /// The account.
    pub account: AccountId,
    /// The person in it.
    pub member: MemberId,
}

/// The form of a way: what the derivation costs. It is part of the form and lies nowhere else, so no
/// server can say a lower one. A stronger form is a new member here, and a person gets it with the
/// next set of ways.
///
/// Caller: [`WayKeys::of_code`], [`WayKeys::of_contacts`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WayForm {
    /// The form of today: 512 MiB of memory, 3 passes, 4 lanes.
    One,
    /// 64 KiB, for tests. A program that is not built for tests does not have it.
    #[cfg(any(test, feature = "test-support"))]
    ForTests,
}

impl WayForm {
    /// What the derivation costs.
    pub const fn cost(self) -> KdfCost {
        match self {
            WayForm::One => COST_PHONE,
            #[cfg(any(test, feature = "test-support"))]
            WayForm::ForTests => KdfCost { memory_kib: 64, passes: 1, lanes: 1 },
        }
    }

    /// The number of the form. It goes into the salt.
    const fn number(self) -> u8 {
        match self {
            WayForm::One => 1,
            #[cfg(any(test, feature = "test-support"))]
            WayForm::ForTests => 255,
        }
    }
}

/// The salt of a way: made from what is known, never asked for.
pub(super) fn salt_of(owner: &WayOwner, way: Way, form: WayForm) -> Result<[u8; SALT_BYTES], StrongError> {
    let mut salt = [0u8; SALT_BYTES];
    let parts: [&[u8]; 4] = [&[form.number()], owner.account.as_bytes(), owner.member.as_bytes(), way.word().as_bytes()];
    kdf(&SALT_CONTEXT, &parts, &mut salt)?;
    Ok(salt)
}

/// The two key pairs of a way: one signs, one opens. Wiped when dropped, never printed.
///
/// Making them costs half a gigabyte of memory and about a second ([`WayForm::One`]). They are made on
/// the device of the person and need no word from a server.
///
/// Caller: ENROLL-WIRE (`session_refresh` as `Recovering`, the entries that a way signs, the opening of
/// the person's key), the set-up (their public halves go into `recovery_set`).
pub struct WayKeys {
    owner: WayOwner,
    way: Way,
    sign: SigningKeys,
    seal: KemSecret,
}

impl WayKeys {
    /// The keys of the paper code.
    ///
    /// Caller: ENROLL-WIRE (the set-up, the recovery screen).
    pub fn of_code(policy: &Policy, code: &StrongCode, owner: &WayOwner, form: WayForm) -> Result<WayKeys, StrongError> {
        WayKeys::derive(policy, &code.0, owner, Way::Code, form)
    }

    /// The keys of the contacts.
    ///
    /// Caller: ENROLL-WIRE (the set-up, the recovery screen after [`combine`]).
    pub fn of_contacts(policy: &Policy, secret: &ContactsSecret, owner: &WayOwner, form: WayForm) -> Result<WayKeys, StrongError> {
        WayKeys::derive(policy, &secret.0, owner, Way::Contacts, form)
    }

    fn derive(policy: &Policy, secret: &Secret<CODE_BYTES>, owner: &WayOwner, way: Way, form: WayForm) -> Result<WayKeys, StrongError> {
        let cost = form.cost();
        check_cost(policy, &cost)?;
        let salt = salt_of(owner, way, form)?;
        let mut memory = KdfMemory::try_new(&cost)?;
        let hash = password_hash_in(policy, secret.expose(), &salt, &cost, &mut memory);
        memory.zeroize();
        let hash = hash?;
        let mut sign_seeds = Zeroizing::new([0u8; SIGN_SEED_BYTES]);
        kdf(&SIGN_CONTEXT, &[hash.expose()], sign_seeds.as_mut_slice())?;
        let mut seal_seed = Zeroizing::new([0u8; 32]);
        kdf(&SEAL_CONTEXT, &[hash.expose()], seal_seed.as_mut_slice())?;
        let sign = SigningKeys::from_bytes(STRONG_SUITE, sign_seeds.as_slice())?;
        let (_public, seal) = kem_keygen_from_seed(STRONG_SUITE, &seal_seed)?;
        Ok(WayKeys { owner: *owner, way, sign, seal })
    }

    /// Whose way it is.
    ///
    /// Caller: ENROLL-WIRE.
    pub fn owner(&self) -> &WayOwner {
        &self.owner
    }

    /// Which way it is.
    ///
    /// Caller: ENROLL-WIRE.
    pub fn way(&self) -> Way {
        self.way
    }

    /// The keys that sign: the proof of `session_refresh`, and an entry of the team log.
    ///
    /// Caller: ENROLL-WIRE.
    pub fn signing_keys(&self) -> &SigningKeys {
        &self.sign
    }

    /// The public halves, as `recovery_set` names them.
    ///
    /// Caller: ENROLL-WIRE (the set-up), the comparison of a typed code with the set in the log.
    pub fn public(&self) -> Result<WayPublic, StrongError> {
        Ok(WayPublic { way: self.way, sign: self.sign.verify_keys(), seal: self.seal.public()? })
    }
}

/// Prints whose way it is and no key.
impl fmt::Debug for WayKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "WayKeys({}, {}, ***)", self.owner.member, self.way.word())
    }
}

/// The public halves of a way: `{ way, sign, seal }` of `recovery_set`.
///
/// Caller: the glue between the team log and this crate, [`seal_to_way`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WayPublic {
    /// Which way.
    pub way: Way,
    /// What checks the signatures of the way.
    pub sign: VerifyKeys,
    /// What the key of the person is sealed to.
    pub seal: KemPublic,
}

/// The number of a set of ways. A person's sets are counted, and the highest one that counts holds.
///
/// Caller: [`WaySet`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SetNumber(pub u32);

/// Why some ways are no set, or why a change of a person's key is refused.
///
/// Caller: [`StrongError::Ways`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WaysError {
    /// A set without a way: whoever loses the devices then has lost the account.
    NoWay,
    /// The same way twice in one set.
    Twice(Way),
    /// Two ways of the sets have the same key for sealing or for signing. Each way has a secret of
    /// its own, and a new set has new secrets.
    SameKey(Way),
    /// A set that waits has a number that is not above the one that counts, or two that wait have the
    /// same one.
    Number(SetNumber),
    /// More sets wait than [`MOST_WAITING_SETS`].
    TooManyWaiting(usize),
    /// The new key was not sealed to this way.
    LeftOut {
        /// The set.
        set: SetNumber,
        /// The way in it.
        way: Way,
    },
}

impl fmt::Display for WaysError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WaysError::NoWay => f.write_str("a set of ways back has at least one way"),
            WaysError::Twice(way) => write!(f, "the way back `{}` stands twice in one set", way.word()),
            WaysError::SameKey(way) => write!(f, "the way back `{}` has a key that another way has too", way.word()),
            WaysError::Number(number) => write!(f, "a waiting set of ways back has the number {}, which is taken or too low", number.0),
            WaysError::TooManyWaiting(count) => write!(f, "{count} sets of ways back wait, at most {MOST_WAITING_SETS} may"),
            WaysError::LeftOut { set, way } => write!(f, "the key was not sealed to the way back `{}` of set {}", way.word(), set.0),
        }
    }
}

/// The most sets of one person that may wait at the same time.
///
/// Caller: [`StandingWays::new`].
pub const MOST_WAITING_SETS: usize = 4;

/// All ways that one entry `recovery_set` names: at least one, each at most once.
///
/// Caller: [`StandingWays`], `person`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaySet {
    number: SetNumber,
    ways: Vec<WayPublic>,
}

impl WaySet {
    /// The set of these ways.
    ///
    /// # Errors
    ///
    /// `Ways` with [`WaysError::NoWay`], [`WaysError::Twice`] or [`WaysError::SameKey`]; `Crypto` for a
    /// key for sealing that is none.
    ///
    /// Caller: the glue that reads `recovery_set`, ENROLL-WIRE (the set-up).
    pub fn new(number: SetNumber, ways: Vec<WayPublic>) -> Result<WaySet, StrongError> {
        if ways.is_empty() {
            return Err(StrongError::Ways(WaysError::NoWay));
        }
        for (index, way) in ways.iter().enumerate() {
            way.seal.validate()?;
            for before in ways.iter().take(index) {
                if before.way == way.way {
                    return Err(StrongError::Ways(WaysError::Twice(way.way)));
                }
                if shares_a_key(before, way) {
                    return Err(StrongError::Ways(WaysError::SameKey(way.way)));
                }
            }
        }
        Ok(WaySet { number, ways })
    }

    /// The number of the set.
    ///
    /// Caller: `person`, ENROLL-WIRE.
    pub fn number(&self) -> SetNumber {
        self.number
    }

    /// The ways.
    ///
    /// Caller: `person`, ENROLL-WIRE.
    pub fn ways(&self) -> &[WayPublic] {
        &self.ways
    }
}

fn shares_a_key(one: &WayPublic, other: &WayPublic) -> bool {
    one.seal == other.seal || one.sign == other.sign
}

/// The sets of ways of one person that open something now: the one that counts, and those that wait
/// for their time. A new key of the person is sealed to all of them. *Example:* Anna made a new set
/// ten days ago with her phone alone, so it counts in 20 days. Today her laptop makes a new key. If it
/// were sealed to the old set only, the new paper would open the account in 20 days and find an old key.
///
/// Caller: `person`, the glue between the team log and this crate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StandingWays {
    counts: WaySet,
    waiting: Vec<WaySet>,
}

impl StandingWays {
    /// The set that counts, and those that wait.
    ///
    /// # Errors
    ///
    /// `Ways` with [`WaysError::Number`], [`WaysError::TooManyWaiting`] or [`WaysError::SameKey`].
    ///
    /// Caller: the glue between the team log and this crate.
    pub fn new(counts: WaySet, waiting: Vec<WaySet>) -> Result<StandingWays, StrongError> {
        if waiting.len() > MOST_WAITING_SETS {
            return Err(StrongError::Ways(WaysError::TooManyWaiting(waiting.len())));
        }
        for (index, set) in waiting.iter().enumerate() {
            let earlier = waiting.iter().take(index);
            if set.number <= counts.number || earlier.clone().any(|other| other.number == set.number) {
                return Err(StrongError::Ways(WaysError::Number(set.number)));
            }
            for way in &set.ways {
                if earlier.clone().chain([&counts]).flat_map(|other| &other.ways).any(|other| shares_a_key(other, way)) {
                    return Err(StrongError::Ways(WaysError::SameKey(way.way)));
                }
            }
        }
        Ok(StandingWays { counts, waiting })
    }

    /// The set that counts.
    ///
    /// Caller: ENROLL-WIRE.
    pub fn counts(&self) -> &WaySet {
        &self.counts
    }

    /// Every way of every set, with the number of its set: the one that counts first.
    ///
    /// Caller: `person`.
    pub fn all(&self) -> impl Iterator<Item = (SetNumber, &WayPublic)> {
        core::iter::once(&self.counts).chain(&self.waiting).flat_map(|set| set.ways.iter().map(move |way| (set.number, way)))
    }
}

// ---------------------------------------------------------------------------------------------
// The key of the person, sealed to a way
// ---------------------------------------------------------------------------------------------

/// Seals the key of the person to one way, signed by a device of the person. Only the public half of
/// the way is needed, so nobody has to type the code when the key changes.
///
/// Caller: `person` (every change of the key or of the ways). A caller outside this crate takes the
/// functions there: they leave out no way.
pub fn seal_to_way(
    policy: &Policy,
    key: &KeyBundle,
    member: &MemberId,
    to: &WayPublic,
    signer: &Signer<'_>,
    ent: &mut dyn Entropy,
) -> Result<StrongEnvelope, StrongError> {
    let ctx = Ctx::recovery(member, to.way.method());
    wrap(policy, &Target { to: &to.seal, ctx: &ctx }, key.to_plaintext().expose(), signer, ent)
}

/// Opens the key of the person with a way. `expect` is the key that the team log names for the person:
/// another one, or an older one that a server hands out, is `Key(BundleMismatch)`.
///
/// The checks run in this order: the context, the device that signed (through `dir` at `at`), the
/// signature, and only then the cipher. `at` is the place of the entry that brought the envelope, not
/// `VerifyAt::Now`: the laptop that signed it may be the one that burned.
///
/// Caller: ENROLL-WIRE (the new device, when its wait is over).
pub fn open_with_way(
    policy: &Policy,
    envelope: &StrongEnvelope,
    keys: &WayKeys,
    expect: &StrongPublic,
    dir: &dyn StrongDirectory,
    at: VerifyAt,
) -> Result<KeyBundle, StrongError> {
    let ctx = Ctx::recovery(&keys.owner.member, keys.way.method());
    let plaintext = open_with(policy, envelope, &keys.seal, &ctx, dir, at)?;
    named_key(&plaintext, expect)
}

/// The key bundle of these bytes, if it is the one that the team log names.
pub(super) fn named_key(plaintext: &[u8], expect: &StrongPublic) -> Result<KeyBundle, StrongError> {
    let bundle = KeyBundle::from_plaintext(plaintext).map_err(StrongError::Key)?;
    if StrongKeys::from_bundle(&bundle)?.public()? != *expect {
        return Err(StrongError::Key(KeyError::BundleMismatch));
    }
    Ok(bundle)
}

/// The recovery context of a method, or the error that says it is another one.
fn require_method(ctx: &Ctx, method: RecoveryMethod) -> Result<(), StrongError> {
    match (ctx.kind(), ctx.method()) {
        (CtxKind::Recovery, Some(found)) if found == method => Ok(()),
        _ => Err(StrongError::Code(RecoveryError::WrongCtx)),
    }
}

// ---------------------------------------------------------------------------------------------
// The shares
// ---------------------------------------------------------------------------------------------

/// What the text of a card begins with: the word and the number of its form.
const CARD_PREFIX: &str = "azlin-card:1:";

/// The longest text of a card: the prefix, three numbers, the split id and the 64 characters of a value,
/// rounded up.
const CARD_MOST: usize = 128;

/// A number on a card: 0 to 255, in the one way in which [`ContactShare::to_card`] writes it.
fn card_number(text: &str) -> Result<u8, StrongError> {
    let number: u8 = text.parse().map_err(|_| StrongError::Code(RecoveryError::TextDigit))?;
    if number.to_string() != text {
        return Err(StrongError::Code(RecoveryError::TextDigit));
    }
    Ok(number)
}

/// One share of the contacts' secret: its index `x`, the threshold `k` and the count `n` of its split,
/// the value `y` there, and the split id (the check value of the secret). Wiped when dropped, never
/// printed, not `Clone`.
///
/// Caller: ENROLL-WIRE (the setup screen splits, the recovery screen combines), `seal_share`,
/// `open_share`.
pub struct ContactShare {
    x: u8,
    k: u8,
    n: u8,
    y: Secret<CODE_BYTES>,
    split_id: [u8; CHECK_BYTES],
}

impl ContactShare {
    /// The index of the share, 1 to 255.
    ///
    /// Caller: ENROLL-WIRE (which contact holds which share).
    pub fn x(&self) -> u8 {
        self.x
    }

    /// The threshold: how many shares give the secret back.
    ///
    /// Caller: ENROLL-WIRE.
    pub fn k(&self) -> u8 {
        self.k
    }

    /// The number of shares of the split.
    ///
    /// Caller: ENROLL-WIRE.
    pub fn n(&self) -> u8 {
        self.n
    }

    /// The split id: the check value of the secret this share belongs to.
    ///
    /// Caller: ENROLL-WIRE (which shares belong together).
    pub fn split_id(&self) -> &[u8; CHECK_BYTES] {
        &self.split_id
    }

    /// Whether the share can come from a split at all.
    fn check(&self) -> Result<(), StrongError> {
        if self.x == 0 {
            return Err(StrongError::Code(RecoveryError::ShareIndex));
        }
        if self.k < 2 || self.k > self.n {
            return Err(StrongError::Code(RecoveryError::BadShare));
        }
        Ok(())
    }

    /// The text of the card that the person hands to a contact, by herself, on paper or as a square to
    /// scan: `azlin-card:1:<x>:<k>:<n>:<split id in hex>:<52 symbols>`. The contact needs no account and
    /// no app; the person gets the card back the same way. The buffer is wiped when dropped.
    ///
    /// Caller: ENROLL-WIRE (the set-up).
    pub fn to_card(&self) -> Zeroizing<String> {
        let mut out = Zeroizing::new(String::with_capacity(CARD_MOST));
        out.push_str(CARD_PREFIX);
        for number in [self.x, self.k, self.n] {
            out.push_str(&number.to_string());
            out.push(':');
        }
        for byte in &self.split_id {
            for digit in [byte >> 4, byte & 15] {
                out.push(char::from_digit(u32::from(digit), 16).unwrap_or('0'));
            }
        }
        out.push(':');
        out.push_str(&code_to_text(self.y.expose()));
        out
    }

    /// Reads [`ContactShare::to_card`]. The symbols may be typed in any case, with spaces and hyphens
    /// between them. A mistyped symbol is found by [`combine`].
    ///
    /// Caller: ENROLL-WIRE (the recovery screen).
    pub fn from_card(text: &str) -> Result<ContactShare, StrongError> {
        if text.len() > CARD_MOST * 2 {
            return Err(StrongError::Code(RecoveryError::TextTooLong));
        }
        let body = text.trim().strip_prefix(CARD_PREFIX).ok_or(StrongError::Code(RecoveryError::TextPrefix))?;
        let mut fields = body.splitn(5, ':');
        let mut field = || fields.next().ok_or(StrongError::Code(RecoveryError::TextLength));
        let mut number = || card_number(field()?);
        let (x, k, n) = (number()?, number()?, number()?);
        let split_id = crate::ids::parse_hex::<CHECK_BYTES>(field()?).map_err(|_| StrongError::Code(RecoveryError::TextDigit))?;
        let y = Secret::from_bytes(*code_from_text(field()?)?.expose());
        let share = ContactShare { x, k, n, y, split_id };
        share.check()?;
        Ok(share)
    }

    /// The 39 bytes of the share: `x`, `k`, `n`, the split id and `y`, in a buffer that is wiped
    /// when dropped.
    ///
    /// Caller: `seal_share`, ENROLL-WIRE.
    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(Vec::with_capacity(SHARE_BYTES));
        out.extend_from_slice(&[self.x, self.k, self.n]);
        out.extend_from_slice(&self.split_id);
        out.extend_from_slice(self.y.expose());
        out
    }

    /// Reads [`ContactShare::to_bytes`]: exactly 39 bytes, a share that can come from a split.
    ///
    /// Caller: `open_share`, ENROLL-WIRE.
    pub fn from_bytes(bytes: &[u8]) -> Result<ContactShare, StrongError> {
        let mut reader = Reader::new(bytes);
        let x = reader.u8("share-index")?;
        let k = reader.u8("share-threshold")?;
        let n = reader.u8("share-count")?;
        let split_id = reader.array::<CHECK_BYTES>("share-split")?;
        let y = Secret::<CODE_BYTES>::from_bytes(reader.array::<CODE_BYTES>("share-value")?);
        reader.finish("share-trailing")?;
        let share = ContactShare { x, k, n, y, split_id };
        share.check()?;
        Ok(share)
    }
}

/// Prints the index and the split, never a byte of the share.
impl fmt::Debug for ContactShare {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ContactShare(x = {}, {} of {}, split ", self.x, self.k, self.n)?;
        for byte in &self.split_id {
            write!(f, "{byte:02x}")?;
        }
        f.write_str(", y ***)")
    }
}

/// Splits the contacts' secret into `n` shares of which any `k` give it back. `2 <= k <= n <= 255`, else
/// `BadSplit`. The coefficients are ONE draw of `32 (k - 1)` bytes from `ent`; on an entropy
/// failure no share exists. Shares are at `x = 1, 2, ... n`.
///
/// Caller: ENROLL-WIRE (account setup: `split(&secret, 2, 3, ent)`; a new split whenever the contacts
/// change).
pub fn split(secret: &ContactsSecret, k: u8, n: u8, ent: &mut dyn Entropy) -> Result<Vec<ContactShare>, StrongError> {
    if k < 2 || k > n {
        return Err(StrongError::Code(RecoveryError::BadSplit));
    }
    let degree = usize::from(k - 1);
    let mut coefficients = Zeroizing::new(vec![0u8; CODE_BYTES * degree]);
    ent.fill(coefficients.as_mut_slice()).map_err(StrongError::Entropy)?;
    let split_id = secret.check_value();
    let mut shares = Vec::with_capacity(usize::from(n));
    for x in 1..=n {
        let mut y = Secret::<CODE_BYTES>::from_bytes([0u8; CODE_BYTES]);
        for ((out, constant), own) in y.expose_mut().iter_mut().zip(secret.0.expose().iter()).zip(coefficients.chunks_exact(degree)) {
            // Horner's rule from the highest power down to the first, then one more factor x.
            let tail = own.iter().rev().fold(0u8, |acc, &c| gf_mul(acc, x) ^ c);
            *out = gf_mul(tail, x) ^ *constant;
        }
        shares.push(ContactShare { x, k, n, y, split_id });
    }
    Ok(shares)
}

/// The contacts' secret of `shares` (the shares of ONE split, at least its threshold of them): Lagrange's
/// interpolation at 0, checked against the split id.
///
/// The checks run in this order, each its own error: no share at all (`NotEnough`); a share that
/// cannot come from a split (`ShareIndex`, `BadShare`); shares of different splits (`MixedSplits`);
/// the same index twice (`DuplicateShare`); fewer shares than the threshold (`NotEnough`: never a
/// wrong secret); and last, that the recombination has the check value the shares carry
/// (`CheckMismatch`: a mistyped or changed share is found here, before Argon2id is paid for).
///
/// Caller: ENROLL-WIRE (the recovery screen: two contacts' cards give the secret).
pub fn combine(shares: &[ContactShare]) -> Result<ContactsSecret, StrongError> {
    let Some(first) = shares.first() else {
        return Err(StrongError::Code(RecoveryError::NotEnough));
    };
    for share in shares {
        share.check()?;
    }
    if shares.iter().any(|share| share.split_id != first.split_id || share.k != first.k || share.n != first.n) {
        return Err(StrongError::Code(RecoveryError::MixedSplits));
    }
    let mut seen = [false; 256];
    for share in shares {
        let slot = seen.get_mut(usize::from(share.x)).ok_or(StrongError::Code(RecoveryError::BadShare))?;
        if *slot {
            return Err(StrongError::Code(RecoveryError::DuplicateShare));
        }
        *slot = true;
    }
    if shares.len() < usize::from(first.k) {
        return Err(StrongError::Code(RecoveryError::NotEnough));
    }
    let mut secret = Secret::<CODE_BYTES>::from_bytes([0u8; CODE_BYTES]);
    for share in shares {
        // The Lagrange basis polynomial of this share at 0: the product of x_j / (x_i + x_j).
        let (numerator, denominator) = shares
            .iter()
            .filter(|other| other.x != share.x)
            .fold((1u8, 1u8), |(n, d), other| (gf_mul(n, other.x), gf_mul(d, share.x ^ other.x)));
        let weight = gf_mul(numerator, gf_inv(denominator));
        for (out, y) in secret.expose_mut().iter_mut().zip(share.y.expose().iter()) {
            *out ^= gf_mul(*y, weight);
        }
    }
    let secret = ContactsSecret(secret);
    if secret.check_value() != first.split_id {
        return Err(StrongError::Code(RecoveryError::CheckMismatch));
    }
    Ok(secret)
}

/// Seals a share to a contact's KEM key as a strong wrap, for the context `recovery/<member>/share`,
/// signed by the device `signer`.
///
/// Caller: ENROLL-WIRE (account setup: one call per trusted contact).
pub fn seal_share(
    policy: &Policy,
    share: &ContactShare,
    to: &KemPublic,
    ctx: &Ctx,
    signer: &Signer<'_>,
    ent: &mut dyn Entropy,
) -> Result<StrongEnvelope, StrongError> {
    require_method(ctx, RecoveryMethod::Share)?;
    let bytes = share.to_bytes();
    wrap(policy, &Target { to, ctx }, &bytes, signer, ent)
}

/// Opens a share with the contact's strong keys. The signer is verified through `dir` at `at`
/// before anything is decrypted.
///
/// Caller: ENROLL-WIRE (a contact answers a request for recovery).
pub fn open_share(
    policy: &Policy,
    envelope: &StrongEnvelope,
    keys: &StrongKeys,
    expect: &Ctx,
    dir: &dyn StrongDirectory,
    at: VerifyAt,
) -> Result<ContactShare, StrongError> {
    require_method(expect, RecoveryMethod::Share)?;
    let bytes = open(policy, envelope, keys, expect, dir, at)?;
    ContactShare::from_bytes(&bytes)
}

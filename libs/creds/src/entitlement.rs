//! Entitlement v3: "`azlin-entitlement-v3`, signed by the payments key, submitted with `entitlement_put`:
//! `account`, `kind`, `seats`, `quota_bytes`, `retention_days`, `features` (team, sso, lock, audit,
//! residency_choice, escrow, requests...), `period_until`, `state`, `regions_allowed`, `issued_at`"
//! (planning/architecture.md section 5.11; section 2.4: "Entitlements come in signed: the payments
//! service ... submits `azlin-entitlement-v3` to the account's metadata group through the protocol. The
//! group verifies the payments key and applies it to `reg_account`").
//!
//! [`EntitlementClaims`] is the ONE canonical signed entitlement (COMMON-W1R R10): S13a's
//! `EntitlementDraft` keeps exactly its fields, the state words are `Active` and `Lapsed`, `version`
//! is a number that grows per account (the higher wins; DRIFT D-9). There is ONE signer, the payments key:
//! the payments service has it, and AzCtl signs an invitation with it. A metadata group verifies the paper
//! with the payments key's windows of the anchors. A free storage has no paper: the metadata group writes
//! the row of the account itself, in the step in which it takes the first entry of its team log.
//!
//! WHO MAY USE IT: an entitlement is made out for an account ([`EntitlementFor::Account`]). An invitation is
//! made before the account exists, so it is made out for whoever shows a secret first
//! ([`EntitlementFor::FirstWhoShows`]); it has the hash of the secret, and the metadata group writes the
//! account beside it when it takes the first entry of the team log. It is good for one account, and it has a
//! last day: a letter that is found after years opens nothing.
//!
//! A good signature alone gives nobody a plan. [`verify_entitlement`] answers a [`GenuineEntitlement`], and the
//! plan is behind the question for whom: [`GenuineEntitlement::for_account`] and
//! [`GenuineEntitlement::for_secret`]. So nobody can forget to ask it.
//!
//! THE KEY WINDOW: "entitlements signed by the old key stay valid until they expire" (section 2.4, and
//! COMMANDS2 `keys rotate payments`): the key's window is checked at the day the entitlement was ISSUED,
//! not at the moment of verification, so a rotation does not kill the entitlements of the old key (and
//! the outbox's re-submission after a restore keeps working). Two guards keep that rule from being a hole:
//! the entitlement must not be issued on a day that has not begun (a key staged for a future window
//! cannot sign into it), and a key the registry has REVOKED is refused from the day of its revocation on:
//! `KeyWindow::revoked_from` (DRIFT X-DELTA-W1S9E-5, decision D-W1S9E3; X-D-11 asks to tell the
//! RETIREMENT of a key from its REVOCATION) makes `verify_entitlement` answer `Revoked`, an ALARM, when
//! the entitlement was issued on that day or later, whatever the window of the key says. THE LIMIT:
//! an entitlement a thief dates BEFORE the day of `revoked_from` cannot be told from the old, honest one, so the
//! registry fills `revoked_from` with the earliest second the key may have been in other hands (the
//! window's `not_before` when that is unknown: every date of the window is then refused).
//!
//! The wire form is a map: key 1 the payload (the canonical claims), key 2 the id of the payments key (48
//! bytes; the verifier has the key in its anchors), key 3 the signature set. "The bytes the registry stores are the claims' bytes and the signature": the
//! registry keeps `SignedEntitlement::encode` verbatim.

use core::fmt;

use azlin_cbor::{decode, IntMap, IntMapBuilder, ShapeError, Value};
use azlin_keys::{Entropy, Secret, Span};
use azlin_regbase::{
    document_verifier, written::hash_of_something, AccountId, AccountKind, AnchorSet, BoundError,
    DayStart, EntitlementState, Features, LeaderTime, RegionId, RegionSet, SignatureSet, SignerId,
    SignerPublic, SmallText, Written,
};
use azlin_seams::{hash48, ByteCount, Hash48, SignatureVerifier};

use crate::canon::{
    build, bytes_of, finish_closed, finish_known, preimage_of, read_set, read_signer_id, read_u32,
    text_of, uint_of, write, Canonical, Short, ENTITLEMENT_V3, OUTER_LIMITS, PAYLOAD_LIMITS,
};
use crate::error::{CanonicalError, EntitlementError, WireError};
use crate::order::{SignFor, SignOrder};
use crate::signer::{sign_checked, SignFailure, Signer};

/// The wire keys of an entitlement's claims.
const E_WHOM: u64 = 1;
const E_KIND: u64 = 2;
const E_SEATS: u64 = 3;
const E_QUOTA: u64 = 4;
const E_RETENTION: u64 = 5;
const E_FEATURES: u64 = 6;
const E_PERIOD: u64 = 7;
const E_STATE: u64 = 8;
const E_REGIONS: u64 = 9;
const E_ISSUED: u64 = 10;
const E_VERSION: u64 = 11;

/// The wire keys of the wrapper.
const W_PAYLOAD: u64 = 1;
const W_KEY: u64 = 2;
const W_SIG: u64 = 3;

/// How far ahead of the leader's stamp the day of an entitlement may lie: the payments machine's clock
/// may run ahead of the leader's by a few seconds at midnight. (DRIFT D-12: the same 30 s as the skew of
/// credentials.)
pub const ISSUE_SKEW: Span = Span::secs(30);

/// One day in seconds: a retention is a whole number of days on the wire.
const DAY_SPAN: Span = Span::days(1);

/// The numbers of the two cases of [`EntitlementFor`].
const FOR_ACCOUNT: u64 = 1;
const FOR_FIRST_WHO_SHOWS: u64 = 2;

/// The name under which the secret of an invitation is hashed.
const INVITATION: &str = "azlin-invitation-v1";

/// Who may use an entitlement.
///
/// Caller: `EntitlementClaims`; the registry (the first entry of a team log), the payments service, AzCtl
/// (an invitation).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntitlementFor {
    /// This account.
    Account(AccountId),
    /// The first account that shows the secret with this hash. Whoever checks it writes down which account
    /// it was, and gives it to no second one.
    FirstWhoShows(Hash48),
}

impl EntitlementFor {
    /// For whoever shows this secret first. The secret has 32 random bytes and stands in the invitation.
    pub fn who_shows(secret: &Secret<32>) -> EntitlementFor {
        EntitlementFor::FirstWhoShows(hash48(INVITATION, &[secret.expose().as_slice()]))
    }

    fn to_value(self) -> Value {
        match self {
            EntitlementFor::Account(account) => {
                Value::Array(vec![uint_of(FOR_ACCOUNT), account.to_value()])
            }
            EntitlementFor::FirstWhoShows(hash) => {
                Value::Array(vec![uint_of(FOR_FIRST_WHO_SHOWS), hash.to_value()])
            }
        }
    }

    fn from_value(value: &Value) -> Result<EntitlementFor, WireError> {
        match value.as_array() {
            Some([Value::Uint(FOR_ACCOUNT), account]) => AccountId::from_value(account)
                .map(EntitlementFor::Account)
                .map_err(|_| WireError::Malformed),
            Some([Value::Uint(FOR_FIRST_WHO_SHOWS), hash]) => hash_of_something(hash)
                .map(EntitlementFor::FirstWhoShows)
                .map_err(|_| WireError::Malformed),
            Some(_) | None => Err(WireError::Malformed),
        }
    }
}

/// The account or the hash as four bytes and `..`.
impl fmt::Debug for EntitlementFor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EntitlementFor::Account(account) => {
                write!(f, "Account({:?})", Short(account.as_bytes()))
            }
            EntitlementFor::FirstWhoShows(hash) => {
                write!(f, "FirstWhoShows({:?})", Short(hash.as_bytes()))
            }
        }
    }
}

/// The claims of an entitlement v3.
///
/// Implements planning/architecture.md section 5.11 (the field list), COMMON-W1R R10 and DRIFT D-9
/// (`version` and `state` are proposals).
///
/// Caller: S13a (`EntitlementDraft` is this, field for field; at N24 `sign` calls `sign_entitlement`),
/// S9d (the entitlement path reads the verified claims), S9i (`CredsEntitlementVerifier`).
#[derive(Clone, PartialEq, Eq)]
pub struct EntitlementClaims {
    /// Who may use it.
    pub whom: EntitlementFor,
    /// The kind of account the entitlement is for.
    pub kind: AccountKind,
    /// How many seats (members) the account has.
    pub seats: u32,
    /// The storage quota.
    pub quota: ByteCount,
    /// How long deleted data is kept: a whole number of days.
    pub retention: Span,
    /// The features: team, sso, lock, audit, residency_choice, escrow, requests, ... (words this build
    /// does not know are kept).
    pub features: Features,
    /// The end of the paid period; `None` for an entitlement without one.
    pub period_until: Option<DayStart>,
    /// Paid up, or lapsed.
    pub state: EntitlementState,
    /// The regions the account may choose.
    pub regions_allowed: RegionSet,
    /// The day the entitlement was issued (a day start: D37).
    pub issued_at: DayStart,
    /// A number that grows with every entitlement of the account: the higher wins.
    pub version: u64,
}

/// Prints who may use it as four bytes and `..`: never the whole id.
impl fmt::Debug for EntitlementClaims {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EntitlementClaims")
            .field("whom", &self.whom)
            .field("kind", &self.kind)
            .field("seats", &self.seats)
            .field("quota", &self.quota)
            .field("retention", &self.retention)
            .field("features", &self.features)
            .field("period_until", &self.period_until)
            .field("state", &self.state)
            .field("regions_allowed", &self.regions_allowed)
            .field("issued_at", &self.issued_at)
            .field("version", &self.version)
            .finish()
    }
}

/// The days of a retention, or why it is not a whole number of them.
fn retention_days(retention: Span) -> Result<u64, CanonicalError> {
    let whole = DAY_SPAN.as_secs();
    if !retention.as_secs().is_multiple_of(whole) {
        return Err(CanonicalError::NotWholeDays);
    }
    let days = retention.as_secs() / whole;
    if u32::try_from(days).is_err() {
        return Err(CanonicalError::TooLarge);
    }
    Ok(days)
}

/// What a bounded type refused, as a decode refusal.
fn bound_refusal(e: BoundError) -> WireError {
    match e {
        BoundError::TooMany { .. } => WireError::TooMany,
        BoundError::TooLong { .. }
        | BoundError::Empty { .. }
        | BoundError::BadChar { .. }
        | BoundError::BadKey { .. }
        | BoundError::WrongLength { .. }
        | BoundError::KeysWithoutMap
        | BoundError::UnknownSuite { .. } => WireError::Malformed,
    }
}

impl EntitlementClaims {
    /// Whether an invitation has what it needs: the hash of a secret, and a last day.
    fn invitation_is_whole(&self) -> bool {
        match self.whom {
            EntitlementFor::Account(_) => true,
            EntitlementFor::FirstWhoShows(hash) => !hash.is_zero() && self.period_until.is_some(),
        }
    }

    fn to_value(&self) -> Result<Value, CanonicalError> {
        if !self.invitation_is_whole() {
            return Err(CanonicalError::Invitation);
        }
        let days = retention_days(self.retention)?;
        let features = Value::Array(
            self.features
                .as_slice()
                .iter()
                .map(|word| text_of(word.as_str()))
                .collect(),
        );
        let regions = Value::Array(
            self.regions_allowed
                .as_slice()
                .iter()
                .map(|region| uint_of(u64::from(region.get())))
                .collect(),
        );
        let mut b = IntMapBuilder::new()
            .put(E_WHOM, self.whom.to_value())
            .put(E_KIND, text_of(self.kind.as_str()))
            .put(E_SEATS, uint_of(u64::from(self.seats)))
            .put(E_QUOTA, uint_of(self.quota.get()))
            .put(E_RETENTION, uint_of(days))
            .put(E_FEATURES, features)
            .put(E_STATE, text_of(self.state.as_str()))
            .put(E_REGIONS, regions)
            .put(E_ISSUED, uint_of(self.issued_at.start().as_secs()))
            .put(E_VERSION, uint_of(self.version));
        if let Some(until) = self.period_until {
            b = b.put(E_PERIOD, uint_of(until.start().as_secs()));
        }
        build(b)
    }

    /// The claims of the signed bytes (the payload of an entitlement), STRICTLY: a missing key, a wrong
    /// type, a word outside its vocabulary, a time that is not a day start, a set that is not in its one
    /// canonical form (sorted, without duplicates), a key that nobody asked for and an invitation without a
    /// last day are refused.
    ///
    /// Caller: `SignedEntitlement::decode`, `verify_entitlement`.
    pub fn decode_payload(bytes: &[u8]) -> Result<EntitlementClaims, WireError> {
        let value = decode(bytes, &PAYLOAD_LIMITS)?;
        let mut map = IntMap::new(&value)?;
        let whom = EntitlementFor::from_value(map.req_value(E_WHOM)?)?;
        let kind = map
            .req_text(E_KIND)?
            .parse::<AccountKind>()
            .map_err(|_| WireError::UnknownWord)?;
        let seats = read_u32(&mut map, E_SEATS)?;
        let quota = ByteCount::new(map.req_u64(E_QUOTA)?);
        let days = map.req_u64(E_RETENTION)?;
        let days = u32::try_from(days).map_err(|_| WireError::OutOfRange(E_RETENTION))?;
        let retention = Span::days(days);

        let mut names: Vec<SmallText> = Vec::new();
        for item in map.req_array(E_FEATURES)? {
            let Value::Text(text) = item else {
                return Err(WireError::Malformed);
            };
            names.push(SmallText::new(text).map_err(|_| WireError::Malformed)?);
        }
        let features = Features::new(names.clone()).map_err(bound_refusal)?;
        if features.as_slice() != names.as_slice() {
            return Err(WireError::NotCanonical);
        }

        let period_until = match map.opt_u64(E_PERIOD)? {
            Some(number) => Some(day_start(number, E_PERIOD)?),
            None => None,
        };
        let state = map
            .req_text(E_STATE)?
            .parse::<EntitlementState>()
            .map_err(|_| WireError::UnknownWord)?;

        let mut regions: Vec<RegionId> = Vec::new();
        for item in map.req_array(E_REGIONS)? {
            let Value::Uint(number) = item else {
                return Err(WireError::Malformed);
            };
            let number = u16::try_from(*number).map_err(|_| WireError::OutOfRange(E_REGIONS))?;
            regions.push(RegionId::new(number));
        }
        let regions_allowed = RegionSet::new(regions.clone()).map_err(bound_refusal)?;
        if regions_allowed.as_slice() != regions.as_slice() {
            return Err(WireError::NotCanonical);
        }

        let issued_at = day_start(map.req_u64(E_ISSUED)?, E_ISSUED)?;
        let version = map.req_u64(E_VERSION)?;
        finish_known(map)?;
        let claims = EntitlementClaims {
            whom,
            kind,
            seats,
            quota,
            retention,
            features,
            period_until,
            state,
            regions_allowed,
            issued_at,
            version,
        };
        if claims.invitation_is_whole() {
            Ok(claims)
        } else {
            Err(WireError::Shape(ShapeError::Missing(E_PERIOD)))
        }
    }
}

/// A day start read from a wire number: a time that is not a multiple of a day is refused, never
/// rounded.
fn day_start(number: u64, key: u64) -> Result<DayStart, WireError> {
    DayStart::from_start(LeaderTime::from_secs(number)).ok_or(WireError::OutOfRange(key))
}

impl Canonical for EntitlementClaims {
    const DOMAIN: azlin_regbase::Domain = ENTITLEMENT_V3;

    fn canonical_bytes(&self) -> Result<Vec<u8>, CanonicalError> {
        write(&self.to_value()?, &PAYLOAD_LIMITS)
    }

    fn signs(&self) -> SignFor {
        SignFor::Entitlement {
            whom: self.whom,
            version: self.version,
        }
    }
}

/// An entitlement as the registry keeps it: the claims' bytes, the id of the payments key that signed
/// them, the signature set.
///
/// The claims it shows are UNVERIFIED: only [`verify_entitlement`] and the question for whom it is turn it
/// into a [`VerifiedEntitlement`].
///
/// Implements planning/architecture.md section 5.11 and section 2.4.
///
/// Caller: `sign_entitlement` (S13a at N24), S9d and S9i (the bytes of `entitlement_put`, stored
/// verbatim in `reg_account.entitlement`), `verify_entitlement`.
#[derive(Clone, PartialEq, Eq)]
pub struct SignedEntitlement {
    claims: EntitlementClaims,
    key: SignerId,
    sig: SignatureSet,
    payload: Vec<u8>,
}

impl SignedEntitlement {
    /// The signed entitlement of these claims, this key and this signature; the payload is the canonical
    /// bytes of `claims`. Whether `sig` covers them is the verifier's question.
    ///
    /// Caller: the tests.
    pub fn from_parts(
        claims: EntitlementClaims,
        key: SignerId,
        sig: SignatureSet,
    ) -> Result<SignedEntitlement, CanonicalError> {
        let payload = claims.canonical_bytes()?;
        Ok(SignedEntitlement {
            claims,
            key,
            sig,
            payload,
        })
    }

    /// The claims, UNVERIFIED.
    pub fn claims(&self) -> &EntitlementClaims {
        &self.claims
    }

    /// The id of the payments key that signed.
    pub fn key(&self) -> &SignerId {
        &self.key
    }

    /// The signature set.
    pub fn signature(&self) -> &SignatureSet {
        &self.sig
    }

    /// The bytes the signature covers (the canonical claims).
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }

    /// The canonical bytes of the whole entitlement: what the registry stores in `reg_account`.
    ///
    /// Caller: S13a (the bytes the payments service submits), S9d and S9i (stored verbatim).
    pub fn encode(&self) -> Result<Vec<u8>, CanonicalError> {
        let value = build(
            IntMapBuilder::new()
                .put(W_PAYLOAD, bytes_of(&self.payload))
                .put(W_KEY, bytes_of(self.key.as_bytes()))
                .put(W_SIG, bytes_of(self.sig.as_bytes())),
        )?;
        write(&value, &OUTER_LIMITS)
    }

    /// The signed entitlement of canonical bytes, STRICTLY. A key of the wrapper or of the claims that
    /// nobody knows is refused, so one paper has one form.
    ///
    /// Caller: S9i's `CredsEntitlementVerifier` (the bytes of a `SignedBytes`), the tests.
    pub fn decode(bytes: &[u8]) -> Result<SignedEntitlement, WireError> {
        let value = decode(bytes, &OUTER_LIMITS)?;
        let mut map = IntMap::new(&value)?;
        let payload = map.req_bytes(W_PAYLOAD)?;
        let key = read_signer_id(&mut map, W_KEY)?;
        let sig = read_set(&mut map, W_SIG)?;
        finish_closed(map)?;
        let claims = EntitlementClaims::decode_payload(payload)?;
        Ok(SignedEntitlement {
            claims,
            key,
            sig,
            payload: payload.to_vec(),
        })
    }
}

/// Prints the account and the key's id as four bytes each and the payload's length: never a signature
/// byte.
impl fmt::Debug for SignedEntitlement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignedEntitlement")
            .field("whom", &self.claims.whom)
            .field("version", &self.claims.version)
            .field("key", &self.key)
            .field("payload_len", &self.payload.len())
            .finish()
    }
}

/// An entitlement with a good signature of a payments key. It gives nobody anything yet: whoever wants the
/// plan says for whom, with [`GenuineEntitlement::for_account`] or [`GenuineEntitlement::for_secret`].
///
/// *Example:* Carl sends Anna's entitlement to the metadata group for his own account. The signature is
/// good. `for_account(Carl)` refuses it.
///
/// Like [`VerifiedEntitlement`] it is a witness: only [`verify_entitlement`] makes one.
///
/// ```compile_fail,E0599
/// // the plan is not to be had without the question
/// fn plan(paper: &azlin_creds::GenuineEntitlement) -> u32 {
///     paper.seats()
/// }
/// ```
///
/// Implements planning/architecture.md section 2.4 and section 5.11.
///
/// Caller: the registry's glue (`entitlement_put`, the first entry of a team log).
pub struct GenuineEntitlement {
    claims: EntitlementClaims,
    key: SignerId,
}

impl GenuineEntitlement {
    /// The plan of this account.
    ///
    /// # Errors
    ///
    /// [`EntitlementError::ForSomebodyElse`]: the paper names another account, or it is an invitation.
    ///
    /// Caller: the registry's glue (`entitlement_put`).
    pub fn for_account(self, account: AccountId) -> Result<VerifiedEntitlement, EntitlementError> {
        self.when(EntitlementFor::Account(account))
    }

    /// The plan of whoever shows this secret at `now`. That nobody has shown it before is not seen here: the
    /// metadata group writes down for which account it took the paper, and gives it to no second one.
    ///
    /// # Errors
    ///
    /// [`EntitlementError::ForSomebodyElse`]: it is the secret of another invitation, or the paper names an
    /// account. [`EntitlementError::Over`]: the last day of the paper is over.
    ///
    /// Caller: the registry's glue (the first entry of a team log, which brings the secret).
    pub fn for_secret(
        self,
        secret: &Secret<32>,
        now: LeaderTime,
    ) -> Result<VerifiedEntitlement, EntitlementError> {
        let paper = self.when(EntitlementFor::who_shows(secret))?;
        // a paper without a last day is no invitation: neither signed nor read
        match paper.period_until() {
            Some(over_from) if now < over_from.start() => Ok(paper),
            Some(_) | None => Err(EntitlementError::Over),
        }
    }

    /// Under which hash, and until when, this paper waits for whoever shows its secret. `None`: it names an
    /// account.
    ///
    /// Caller: the registry's glue, when AzCtl brings an invitation in advance (`reg_invitation`).
    pub fn waits(&self) -> Option<Waits> {
        match (self.claims.whom, self.claims.period_until) {
            (EntitlementFor::FirstWhoShows(secret_hash), Some(over_from)) => Some(Waits {
                secret_hash,
                over_from,
            }),
            (EntitlementFor::FirstWhoShows(_), None) | (EntitlementFor::Account(_), _) => None,
        }
    }

    fn when(self, shown: EntitlementFor) -> Result<VerifiedEntitlement, EntitlementError> {
        if self.claims.whom != shown {
            return Err(EntitlementError::ForSomebodyElse);
        }
        Ok(VerifiedEntitlement {
            claims: self.claims,
            key: self.key,
        })
    }
}

impl fmt::Debug for GenuineEntitlement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GenuineEntitlement")
            .field("whom", &self.claims.whom)
            .field("version", &self.claims.version)
            .field("key", &self.key)
            .finish()
    }
}

/// What a metadata group writes down about an invitation that nobody has used yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Waits {
    /// The hash of the secret.
    pub secret_hash: Hash48,
    /// The first day on which the paper opens nothing any more.
    pub over_from: DayStart,
}

/// An entitlement that `verify_entitlement` accepted, for the one who may use it: its claims, read from the
/// signed bytes, and the payments key that signed them.
///
/// A witness. It has no public constructor, no `Clone`, no `Default`, no `Deserialize` and no
/// `From<&str>`:
///
/// ```compile_fail,E0599
/// // no `Clone`
/// fn copy(v: azlin_creds::VerifiedEntitlement) {
///     let _ = v.clone();
/// }
/// ```
///
/// ```compile_fail,E0599
/// // no `Default`
/// let _ = azlin_creds::VerifiedEntitlement::default();
/// ```
///
/// ```compile_fail,E0451
/// // no public constructor
/// let _ = azlin_creds::VerifiedEntitlement { claims: todo!(), key: todo!() };
/// ```
///
/// ```compile_fail,E0277
/// // no `From<&str>`
/// let _: azlin_creds::VerifiedEntitlement = "an entitlement".into();
/// ```
///
/// The control compiles:
///
/// ```
/// fn read(v: &azlin_creds::VerifiedEntitlement) -> u64 {
///     v.version()
/// }
/// ```
///
/// Implements planning/architecture.md section 2.4 ("The group verifies the payments key and applies it
/// to `reg_account`").
///
/// Caller: S9d (the entitlement path applies it), S9i's `CredsEntitlementVerifier`.
pub struct VerifiedEntitlement {
    claims: EntitlementClaims,
    key: SignerId,
}

impl VerifiedEntitlement {
    /// Who may use it.
    pub fn whom(&self) -> EntitlementFor {
        self.claims.whom
    }

    /// The kind of account.
    pub fn kind(&self) -> AccountKind {
        self.claims.kind
    }

    /// The seats.
    pub fn seats(&self) -> u32 {
        self.claims.seats
    }

    /// The storage quota.
    pub fn quota(&self) -> ByteCount {
        self.claims.quota
    }

    /// The retention, a whole number of days.
    pub fn retention(&self) -> Span {
        self.claims.retention
    }

    /// The features.
    pub fn features(&self) -> &Features {
        &self.claims.features
    }

    /// The end of the paid period.
    pub fn period_until(&self) -> Option<DayStart> {
        self.claims.period_until
    }

    /// Paid up, or lapsed.
    pub fn state(&self) -> EntitlementState {
        self.claims.state
    }

    /// The regions the account may choose.
    pub fn regions_allowed(&self) -> &RegionSet {
        &self.claims.regions_allowed
    }

    /// The day the entitlement was issued.
    pub fn issued_at(&self) -> DayStart {
        self.claims.issued_at
    }

    /// The version: the higher one wins.
    pub fn version(&self) -> u64 {
        self.claims.version
    }

    /// The id of the payments key that signed it: a key of the anchors whose window covers the day of issue and
    /// that is not revoked from that day on (`KeyWindow::revoked_from`, DRIFT X-DELTA-W1S9E-5).
    pub fn key(&self) -> &SignerId {
        &self.key
    }

    /// All the claims.
    pub fn claims(&self) -> &EntitlementClaims {
        &self.claims
    }
}

impl fmt::Debug for VerifiedEntitlement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerifiedEntitlement")
            .field("whom", &self.claims.whom)
            .field("version", &self.claims.version)
            .field("state", &self.claims.state)
            .field("key", &self.key)
            .finish()
    }
}

impl From<SignFailure> for EntitlementError {
    fn from(f: SignFailure) -> EntitlementError {
        match f {
            SignFailure::Sign(e) => EntitlementError::Sign(e),
            SignFailure::Fault => EntitlementError::SignerFault,
        }
    }
}

/// The entitlement of these claims, signed by the payments key behind `payments` under
/// `azlin-entitlement-v3`; the signature is checked against the signer's own public key before the
/// entitlement is returned. Refused: a retention that is not a whole number of days, claims that do not
/// fit the codec's limits (`Malformed`), a holder that did not sign (`Sign`) or whose signature does not
/// verify (`SignerFault`).
///
/// Implements planning/architecture.md section 5.11 and section 2.4 (COMMON-W1R R10: at N24 S13a's
/// `sign` calls this).
///
/// Caller: S13a (`EntitlementDraft::sign` at N24, through its `KeySigner`), AzCtl's `invite` (the same
/// call), the tests.
pub fn sign_entitlement(
    payments: &dyn Signer,
    claims: EntitlementClaims,
    ent: &mut dyn Entropy,
) -> Result<SignedEntitlement, EntitlementError> {
    let order = SignOrder::of(&claims)?;
    let sig = sign_checked(payments, &order, ent)?;
    Ok(SignedEntitlement {
        claims,
        key: payments.public().id(),
        sig,
        payload: order.into_payload(),
    })
}

/// Whether the entitlement is one the anchors' payments keys vouch for, at the leader's stamp `now`.
///
/// What it checks, in this order, and the first failure is the answer: the signing key is a payments key
/// of the anchors (`UnknownKey`; an empty anchor set knows none, and refuses); one of its windows covers
/// the DAY THE ENTITLEMENT WAS ISSUED (`KeyWindow::covers_day`: a key that was not active yet, or was retired
/// before that day: "entitlements signed by the old key stay valid until they expire", so the window is
/// NOT tested at `now`); the day has begun at `now`, within the skew (`NotYetIssued`: a staged
/// key cannot sign into its future window); the signature verifies (`BadSignature`); and last, once the
/// signature is authentic, the key is not REVOKED: no window of it has `revoked_from` on the day of
/// issue or before it (`Revoked`, an ALARM; one window that says so is enough, whatever the others say). The
/// RETIREMENT of a key (the end of its window) and its REVOCATION are two facts (`KeyWindow::not_after`
/// and `KeyWindow::revoked_from`): the registry fills the second from its revocation rows (S9d, S9i).
///
/// What it cannot see: an entitlement a thief dates BEFORE the day of `revoked_from` verifies like the old honest
/// one (the date is the thief's to write), so the registry sets `revoked_from` to the earliest second
/// the key may have been in other hands, and to the window's `not_before` when that is unknown.
///
/// Implements planning/architecture.md section 2.4 ("The group verifies the payments key") and section
/// 5.11; DRIFT X-DELTA-W1S9E-5 (decision D-W1S9E3): the brief's `verify_entitlement(e, anchors)` has no
/// time, and its check S9E-09 and its mutant (d) presuppose one.
///
/// Caller: S9i's `CredsEntitlementVerifier` (inside the apply of `entitlement_put`, at the leader's
/// stamp), S9d.
pub fn verify_entitlement(
    e: &SignedEntitlement,
    anchors: &AnchorSet,
    now: LeaderTime,
) -> Result<GenuineEntitlement, EntitlementError> {
    verify_entitlement_with(&document_verifier(), e, anchors, now)
}

/// `verify_entitlement` over a signature verifier of the caller's (see `verify_credential_with`).
///
/// Seam: tests; production uses [`verify_entitlement`].
pub fn verify_entitlement_with(
    verifier: &dyn SignatureVerifier,
    e: &SignedEntitlement,
    anchors: &AnchorSet,
    now: LeaderTime,
) -> Result<GenuineEntitlement, EntitlementError> {
    // The verified claims are the signed bytes' own, never the copy the value carries.
    let claims = EntitlementClaims::decode_payload(&e.payload)?;
    let issued = claims.issued_at.start();
    let mut key: Option<&SignerPublic> = None;
    let mut window_covers = false;
    let mut revoked = false;
    for window in &anchors.payments {
        if window.id() != e.key {
            continue;
        }
        key = Some(&window.public);
        // The window is tested at the day the entitlement was issued, never at the moment of
        // verification (the mutant moves it to `now`).
        let tested = if azlin_seams::mutant!("creds_entitlement_window_at_now") {
            DayStart::of(now)
        } else {
            claims.issued_at
        };
        if window.covers_day(tested) {
            window_covers = true;
        }
        // The revocation is tested at the same day, and a window that says the key is revoked from a
        // second at or before it is enough: any window of the key, fail closed (the mutants test at
        // `now`, and with `>`).
        if let Some(from) = window.revoked_from {
            // The paper has its day and no hour. What a thief signs in the evening has the same date as
            // what was signed that morning, so the whole day of the theft counts for nothing.
            let from = DayStart::of(from).start();
            let dated = if azlin_seams::mutant!("creds_revocation_at_now") {
                now
            } else {
                issued
            };
            let hit = if azlin_seams::mutant!("creds_revocation_boundary_open") {
                dated > from
            } else {
                dated >= from
            };
            if hit {
                revoked = true;
            }
        }
    }
    let Some(key) = key else {
        return Err(EntitlementError::UnknownKey);
    };
    if !window_covers {
        return Err(EntitlementError::KeyWindow);
    }
    let begins_later = match now.checked_add(ISSUE_SKEW) {
        Some(limit) => issued > limit,
        None => false,
    };
    if begins_later && !azlin_seams::mutant!("creds_entitlement_future_ok") {
        return Err(EntitlementError::NotYetIssued);
    }
    let preimage = preimage_of::<EntitlementClaims>(&e.payload);
    if key.check(verifier, &preimage, &e.sig).is_err() {
        return Err(EntitlementError::BadSignature);
    }
    // After the signature: an alarm is a fact about an authentic signature, never about a forgery that
    // merely names a revoked key.
    if revoked && !azlin_seams::mutant!("creds_revoked_from_ignored") {
        return Err(EntitlementError::Revoked);
    }
    Ok(GenuineEntitlement { claims, key: e.key })
}

#[cfg(test)]
#[path = "entitlement_test.rs"]
mod entitlement_test;

//! The entry as it arrives and the witness that its signatures hold (planning/architecture.md section
//! 5.9 "The team log and the space chains": the fields `v`, `account`, `seq`, `prev`, `at`, `signer`,
//! `op`/`args`, `sealed`, `cosigs`, `webauthn`, `sig`; build unit S17, lane W1-S17c2).
//!
//! [`RawEntry`] is the entry decoded by the glue (azlin-cbor, S5's contract types): the typed fields,
//! the `preimage` (the byte string every signature of the entry covers: `domain || 0x00 || canonical
//! bytes`, [`TEAM_LOG_DOMAIN`]) and its `hash` ([`crate::hash::entry_hash`] of the preimage). The typed
//! fields are what `admit` reads, the preimage is what the signatures cover, and nothing in a `RawEntry`
//! ties the two: `verify_signatures` does, through the [`EntryDecoder`](crate::decode::EntryDecoder)
//! seam (it decodes the preimage itself and refuses an entry any of whose typed fields differs from the
//! signed bytes: X-DELTA-W1S47A-1). A signature over the preimage is a signature over the entry hash,
//! because `verify_signatures` first checks that the hash is the hash of the preimage.
//!
//! [`Proposal`] is a witness: its fields are private, it has no `Clone`, `Default` or `From`, and the
//! only function that makes one is `verify_signatures`. `admit` takes a `Proposal`, never a `RawEntry`,
//! so an entry whose signatures were not checked, or whose typed fields are not the signed ones, cannot
//! be admitted.

use std::collections::BTreeSet;

use azlin_regbase::{CosignedBy, PasskeyProof, SignerId, SignerPublic, Way};
use azlin_seams::{
    AccountId, ByteCount, ChainSeq, DeviceId, Domain, Hash48, MemberId, RestoreEpoch, Stamp,
};

use crate::hash::entry_hash;
use crate::ops::{Names, Op, OpName};
use crate::passkeys::PasskeyParty;

/// The signature domain of a team-log entry (planning/architecture.md section 2.5: "azlin-team-log-v1").
/// The preimage of every signature of an entry is `signing_input(TEAM_LOG_DOMAIN, canonical bytes)`.
///
/// Implements planning/architecture.md section 2.5 (signed structures, each with its own domain
/// string) and COMMON-W1R R4 (one signing rule).
///
/// Caller: the glue that builds and checks the preimage (CHAIN-GLUE), the tests.
pub const TEAM_LOG_DOMAIN: Domain = Domain::new("azlin-team-log-v1");

/// The most cosignatures an entry may carry (est.): a quorum of at most `MAX_ADMIN_QUORUM` (8) people,
/// each possibly with a second device.
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit, stated up front).
///
/// Caller: `verify::verify_signatures`.
pub const COSIGS_MAX: usize = 16;

/// The most answers of passkeys an entry may carry (est.): one for each signer of a quorum.
///
/// Implements planning/architecture.md section 1.4 rule 4.
///
/// Caller: `verify::verify_signatures`.
pub const ASSERTIONS_MAX: usize = 16;

/// The largest preimage of an entry: "a few hundred bytes each in CBOR" (planning/architecture.md
/// section 5.9), and an app op carries up to `APP_BODY_MAX`; the bound is a few times that (est.).
///
/// Implements planning/architecture.md section 1.4 rule 4.
///
/// Caller: `verify::verify_signatures`.
pub const PREIMAGE_MAX: ByteCount = ByteCount::kib(64);

/// Who signed an entry (planning/architecture.md section 5.9 `signer`). Every one of these keys is a key of
/// suite 3: an entry with the classic signature alone is refused, whoever signs it.
///
/// Implements planning/architecture.md section 5.9 (`signer`, `delegate`, `entitlement`).
///
/// Caller: `RawEntry::signer`, `verify::verify_signatures`, `admit.rs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Signer {
    /// A device of a member (or, for a `genesis` and a `member_join`, the new device itself).
    Device(DeviceId),
    /// A key that a `delegate` entry named, for example the one of the identity service. The entry has
    /// the whole key, and this is its name.
    DelegateKey(SignerId),
    /// The payments service's key.
    PaymentsKey,
    /// The key that comes out of a way back in, for somebody who has lost all devices. The log has the
    /// public key of each way that a member has set up (`recovery_set`).
    Recovery {
        /// Whose way it is.
        member: MemberId,
        /// Which of his ways.
        way: Way,
    },
}

/// One entry of the team log as it arrives (planning/architecture.md section 5.9, the table of
/// fields). Every field is plain data: nothing in it has been checked. The account, the position, `at`,
/// the restore epoch, the signer and the op are SIGNED fields: `verify_signatures` checks each against
/// the decode of `preimage`. `sig`, `cosigs` and `passkeys` are not part of the signed bytes (they sign
/// or vouch for them). `sealed` is not part of them either: `names` is, and it says which sealed names belong
/// to the entry.
///
/// `at` decides nothing by itself: time is the leader's stamp (section 2.4), and `admit` refuses an entry
/// whose `at` lies ahead of it ([`MAX_AHEAD`](crate::MAX_AHEAD)); `epoch` is
/// the restore epoch the entry was written in (drift row X-DELTA-W1S17A-3).
///
/// Implements planning/architecture.md section 5.9.
///
/// Caller: the glue that decodes a wire entry (CHAIN-GLUE), `verify::verify_signatures`, `replay`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawEntry {
    /// The account the entry belongs to.
    pub account: AccountId,
    /// The position the entry claims.
    pub seq: ChainSeq,
    /// The hash of the entry before it; zero for a genesis.
    pub prev: Hash48,
    /// The hash of the entry: `entry_hash` of the preimage.
    pub hash: Hash48,
    /// The time the signer's device claims.
    pub at: Stamp,
    /// The restore epoch the entry was written in.
    pub epoch: RestoreEpoch,
    /// Who signed.
    pub signer: Signer,
    /// The op and its arguments.
    pub op: Op,
    /// The hash of the sealed names ([`crate::names_hash`]); `None`: the entry names nobody.
    pub names: Option<Hash48>,
    /// The signer's signature set over the preimage.
    pub sig: Vec<u8>,
    /// Further signature sets over the same preimage, by devices (a quorum, a confirmation) and by the
    /// ways back in of members.
    pub cosigs: Vec<(CosignedBy, Vec<u8>)>,
    /// What passkeys said to the hash of the entry. `verify_signatures` checks each one with the key
    /// that the log has for it.
    pub passkeys: Vec<PasskeyProof>,
    /// The bytes every signature covers.
    pub preimage: Vec<u8>,
    /// The names (of a person, a device, a group) encrypted with the key of the names. `None` beside a hash in
    /// `names`: whoever gave the entry did not give them.
    pub sealed: Option<Vec<u8>>,
}

impl RawEntry {
    /// The name of the entry's op.
    ///
    /// Implements planning/architecture.md section 5.9 (the table of ops).
    ///
    /// Caller: the glue (the wire op word), the tests.
    pub fn op_name(&self) -> OpName {
        self.op.name()
    }

    /// The names of the entry as this copy has them; `None`: the entry names nobody.
    pub(crate) fn names_here(&self) -> Option<Names> {
        self.names.map(|hash| Names {
            hash,
            sealed: self.sealed.clone(),
        })
    }

    /// Whether this copy is intact: its hash is the hash of its preimage. A copy that is not is
    /// fetched again from another voter (planning/architecture.md section 5.9).
    ///
    /// Implements planning/architecture.md section 5.9 ("an entry that fails its hash or signature
    /// check is fetched again from another voter").
    ///
    /// Caller: `verify::verify_signatures`, the glue's `azlin_chain::ChainEntry::is_intact`.
    pub fn is_intact(&self) -> bool {
        entry_hash(&self.preimage) == self.hash
    }
}

/// What the check trusts from outside the log: the payments service's public key or keys (an
/// `entitlement` is signed by it, planning/architecture.md section 5.9), and for whom the passkeys of our
/// accounts are made. The first payments key is the current one; the others are retired keys whose
/// entitlements stay valid (section 2.4: "entitlements signed by the old key stay valid until they
/// expire").
///
/// Implements planning/architecture.md section 5.9 (`entitlement`: "replayed from the payments
/// service's submission") and X-D-11 (the key window).
///
/// Caller: `verify::verify_signatures`; the registry glue holds the keys of the map anchors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustedKeys {
    payments: Vec<SignerPublic>,
    party: Option<PasskeyParty>,
}

impl TrustedKeys {
    /// Trusts these payments keys, and no passkey.
    pub fn new(payments: Vec<SignerPublic>) -> TrustedKeys {
        TrustedKeys {
            payments,
            party: None,
        }
    }

    /// The same keys, and the passkeys that were made for `party`.
    pub fn with_passkeys_of(self, party: PasskeyParty) -> TrustedKeys {
        TrustedKeys {
            party: Some(party),
            ..self
        }
    }

    /// Trusts no payments key and no passkey: no entitlement is admitted, and no entry with a passkey.
    pub fn none() -> TrustedKeys {
        TrustedKeys::new(Vec::new())
    }

    /// The payments keys, the current one first.
    pub fn payments(&self) -> &[SignerPublic] {
        &self.payments
    }

    /// For whom the passkeys are made that count here.
    pub fn party(&self) -> Option<&PasskeyParty> {
        self.party.as_ref()
    }
}

/// Who signed, as `verify_signatures` checked it.
#[derive(Debug)]
pub(crate) enum VerifiedSigner {
    /// A device whose key verified the signature.
    Device {
        /// The device.
        device: DeviceId,
        /// The key that verified.
        key: SignerId,
    },
    /// A delegate key.
    Delegate(SignerId),
    /// The payments key.
    Payments,
    /// A way back in.
    Recovery {
        /// Whose way it is.
        member: MemberId,
        /// Which of his ways.
        way: Way,
        /// The key that verified.
        key: SignerId,
    },
}

/// How an order comes into the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Comes {
    /// The entry is the order.
    ByItself,
    /// This device has signed the entry, and the order stands in it (`order_carry`).
    Carried {
        /// The device.
        by: DeviceId,
        /// The key that verified.
        key: SignerId,
    },
}

/// An entry whose signatures hold: the witness `admit` takes. Only `verify_signatures` makes one.
///
/// It records who signed and who signed along, and for which members a passkey of the signed list said yes, and
/// it keeps the entry. When the entry carries an order, all of them have signed that order, and [`Comes`] says whose
/// device brings it.
///
/// Implements planning/architecture.md section 5.9 ("every entry is signed by a device whose role
/// allows it") and the brief's `Proposal` witness.
///
/// Caller: `verify::verify_signatures` (makes it), `admit::admit` (consumes it by reference),
/// `replay::replay`.
#[derive(Debug)]
pub struct Proposal {
    entry: RawEntry,
    signer: VerifiedSigner,
    cosigners: Vec<CosignedBy>,
    persons: BTreeSet<MemberId>,
    comes: Comes,
}

impl Proposal {
    /// Makes the witness: only `verify_signatures` calls it.
    pub(crate) fn new(
        entry: RawEntry,
        signer: VerifiedSigner,
        cosigners: Vec<CosignedBy>,
        persons: BTreeSet<MemberId>,
        comes: Comes,
    ) -> Proposal {
        Proposal {
            entry,
            signer,
            cosigners,
            persons,
            comes,
        }
    }

    /// The entry.
    pub fn entry(&self) -> &RawEntry {
        &self.entry
    }

    /// How the order of the entry comes into the log.
    pub(crate) fn comes(&self) -> Comes {
        self.comes
    }

    /// Whoever signed the order first, as it was verified.
    pub(crate) fn signer(&self) -> &VerifiedSigner {
        &self.signer
    }

    /// Whose signatures the entry has beside the signer's, in the order of the entry, each once.
    pub(crate) fn cosigners(&self) -> &[CosignedBy] {
        &self.cosigners
    }

    /// The members who said yes to the entry with a passkey of the signed list. Each of them signed the entry
    /// too, as the signer or as a cosigner.
    pub(crate) fn persons(&self) -> &BTreeSet<MemberId> {
        &self.persons
    }
}

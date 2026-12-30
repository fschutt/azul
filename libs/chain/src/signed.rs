//! A document that the metadata group signed, and the one who checks it (planning/architecture.md section
//! 5.9 and section 2.5 "each signed structure has its own domain string").
//!
//! There are four of them: the head of a team log ([`crate::TeamHead`]), the head of a space
//! ([`crate::SpaceHead`]), the time ([`crate::SignedTime`]) and the ends of the logs of a space
//! ([`crate::SignedEnds`]). Each has a type of its own
//! and a name of its own in front of what is signed. So nobody takes one for another: a head of the space
//! that somebody hands over as the head of the team does not compile, and its signature does not fit.

use azlin_cbor::{Limits, Value};
use azlin_regbase::{MetaGroupId, NotRead, SignatureSet, SignerId, SignerPublic};
use azlin_seams::{
    mutant, signing_input, AccountId, Domain, SignatureVerifier, Stamp, VerifyError,
};

use crate::text;

/// What is signed in front of the text of a [`crate::TeamHead`].
///
/// Implements planning/architecture.md section 2.5 (each signed structure has its own domain string).
///
/// Caller: the metadata group, which signs, and [`DocumentVerifier`].
pub const TEAM_HEAD_V1: Domain = Domain::new("azlin-team-head-v1");

/// What is signed in front of the text of a [`crate::SpaceHead`].
///
/// Implements planning/architecture.md section 2.5 (each signed structure has its own domain string).
///
/// Caller: the metadata group, which signs, and [`DocumentVerifier`].
pub const SPACE_HEAD_V1: Domain = Domain::new("azlin-space-head-v1");

/// What is signed in front of the text of a [`crate::SignedTime`].
///
/// Implements planning/architecture.md section 2.5 (each signed structure has its own domain string).
///
/// Caller: the metadata group, which signs, and [`DocumentVerifier`].
pub const TIME_V1: Domain = Domain::new("azlin-time-v1");

/// What is signed in front of the text of [`crate::SignedEnds`].
///
/// Implements planning/architecture.md section 2.5 (each signed structure has its own domain string).
///
/// Caller: the metadata group, which signs, and [`DocumentVerifier`].
pub const LOG_ENDS_V1: Domain = Domain::new("azlin-log-ends-v1");

/// Why some bytes are no document, or why a document cannot be written.
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit) and section 5.1 (strict
/// formats).
///
/// Caller: `Document`, `Signed::new`, `Signed::read`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoDocument {
    /// The bytes are not the one form of such a document: a field too many or missing, a number in a longer form.
    #[error("the bytes are no document of this kind")]
    Unreadable,
    /// A value that nobody signs: a hash of zeros, a time for no question.
    #[error("a value in the document is not allowed")]
    NotAllowed,
    /// It is longer, or has more rows, than such a document may have.
    #[error("the document is longer than it may be")]
    TooLong,
    /// The rows are not in order, or one is there twice.
    #[error("the rows of the document are not in order")]
    NotInOrder,
}

impl From<NotRead> for NoDocument {
    fn from(why: NotRead) -> NoDocument {
        match why {
            NotRead::NotAllowed => NoDocument::NotAllowed,
            NotRead::OtherKind | NotRead::Fields | NotRead::OverLimit | NotRead::UnknownCase => {
                NoDocument::Unreadable
            }
        }
    }
}

/// Something that the metadata group signs: its name and its text.
///
/// The rules of a document stand in one function, [`Document::obeys`]. Whoever writes a text and whoever reads one
/// both go through it, so nobody can sign what no device takes.
///
/// Implements planning/architecture.md section 2.5 (each signed structure has its own domain string) and
/// section 5.1 (strict formats).
///
/// Caller: `Signed`; the metadata group signs the text, and the answers of the storage carry it.
pub trait Document: Sized {
    /// What stands in front of the text when it is signed.
    const DOMAIN: Domain;

    /// How long the text may be, and how many values it may have.
    const LIMITS: Limits;

    /// The leader's time when it was signed.
    fn signed_at(&self) -> Stamp;

    /// The rules for the values: no hash of zeros, not too many rows, and these in their order.
    ///
    /// # Errors
    ///
    /// The rule that it breaks.
    fn obeys(&self) -> Result<(), NoDocument>;

    /// The fields. The text is made from them by [`Document::text`].
    fn to_value(&self) -> Value;

    /// The document with these fields, before its rules were looked at.
    ///
    /// # Errors
    ///
    /// They are not the fields of such a document.
    fn from_value(value: &Value) -> Result<Self, NoDocument>;

    /// The text, in its one form.
    ///
    /// # Errors
    ///
    /// The document breaks a rule.
    fn text(&self) -> Result<Vec<u8>, NoDocument> {
        self.obeys()?;
        text::write(&self.to_value(), &Self::LIMITS)
    }

    /// Reads [`Document::text`].
    ///
    /// # Errors
    ///
    /// The bytes are not the text of such a document in its one form, or it breaks a rule.
    fn read(text: &[u8]) -> Result<Self, NoDocument> {
        let document = Self::from_value(&text::read(text, &Self::LIMITS)?)?;
        document.obeys()?;
        Ok(document)
    }
}

/// A document with its signature. Nothing in it is checked yet. The `check` of each kind does that, over the
/// [`DocumentVerifier`], and gives a [`Proven`].
///
/// Implements planning/architecture.md section 5.9 (what the metadata group signs).
///
/// Caller: `DocumentVerifier`; the answers of the storage in libs/wire, the metadata group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signed<T> {
    says: T,
    text: Vec<u8>,
    signer: SignerId,
    signatures: Vec<u8>,
}

impl<T: Document> Signed<T> {
    /// The document of these parts. `signer` is the name of the key that signed it, the credential key of the
    /// metadata group, and `signatures` the two of suite 3, `azlin_regbase::SignatureSet::as_bytes`. No signature
    /// is checked here.
    ///
    /// # Errors
    ///
    /// [`Document::text`].
    pub fn new(says: T, signer: SignerId, signatures: Vec<u8>) -> Result<Signed<T>, NoDocument> {
        Ok(Signed {
            text: says.text()?,
            says,
            signer,
            signatures,
        })
    }

    /// The document of these parts, as they came over the network. The signature is not checked.
    ///
    /// # Errors
    ///
    /// [`Document::read`].
    pub fn read(
        text: &[u8],
        signer: SignerId,
        signatures: Vec<u8>,
    ) -> Result<Signed<T>, NoDocument> {
        Ok(Signed {
            says: T::read(text)?,
            text: text.to_vec(),
            signer,
            signatures,
        })
    }

    /// The bytes under the signatures: the name of the document, a zero byte, and its text. A
    /// [`DocumentVerifier`] takes them from here.
    pub fn signed_bytes(&self) -> Vec<u8> {
        signing_input(&T::DOMAIN, &self.text)
    }
}

impl<T> Signed<T> {
    /// What somebody told, before anybody has checked it. It can be written into an answer, and it can say where to
    /// ask next. Whoever decides something by it takes the [`Proven`] of `check`.
    pub fn told(&self) -> &T {
        &self.says
    }

    /// The name of the key that is said to have signed it.
    pub fn signer(&self) -> SignerId {
        self.signer
    }

    /// The signatures.
    pub fn signatures(&self) -> &[u8] {
        &self.signatures
    }
}

/// Why a signed document does not count here.
///
/// Implements planning/architecture.md section 5.9 (what a device checks before it believes a head).
///
/// Caller: `Signed::<TeamHead>::check`, `Signed::<SpaceHead>::check`, `Signed::<SignedEnds>::check`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DocumentRefusal {
    /// It is about another account or another space than the one that was asked for. Whoever signed it did not
    /// lie: the server gave the answer to another question.
    #[error("it is about another account or space")]
    OtherList,
    /// The metadata group of the account did not sign it, or its key is not known here.
    #[error("{0}")]
    NotSigned(#[from] NotByTheGroup),
}

/// A key with which a metadata group signs its documents, and the time in which it does so.
///
/// Implements planning/architecture.md section 2.4 (the identity key of the group certifies a credential key).
///
/// Caller: `GroupsOfMap::keys_of`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredentialKey {
    /// The key.
    pub public: SignerPublic,
    /// It signs from this time on.
    pub from: Stamp,
    /// And before this one. Somebody who finds an old key signs nothing with it that counts.
    pub until: Stamp,
}

/// What the signed map says about the metadata groups. The answers are facts, and never "yes, this is right": which
/// keys count for a document is decided in one place, [`DocumentVerifier`].
///
/// Implements planning/architecture.md section 5.9 and section 2.4 (the identity key of the group certifies
/// a credential key).
///
/// Seam: the client and the node implement it over the signed map; the tests over two groups of their own.
pub trait GroupsOfMap {
    /// The metadata group that signs for this account; `None` when it is not known here.
    fn group_of(&self, account: &AccountId) -> Option<MetaGroupId>;

    /// The keys with which this group signs. An identity key of the group that stands in the map has certified each
    /// of them. Empty for a group that nobody knows.
    fn keys_of(&self, group: MetaGroupId) -> &[CredentialKey];
}

/// Checks what a metadata group signed.
///
/// There are several metadata groups, and each signs for its own accounts. So the group of the account that the
/// document names is looked up first, and only the keys of this group count. If the keys of all groups did, one group
/// that was broken into would speak for the accounts of all others.
///
/// Implements planning/architecture.md section 5.9 (what a device checks before it believes a head).
///
/// Caller: the `check` of each document, `HeadPin::offer_team`, `HeadPin::offer_space`, `TimeAnswer::check`; a
/// record of a log that the group wrote (libs/sync-node).
#[derive(Clone, Copy)]
pub struct DocumentVerifier<'a> {
    /// The groups and their keys.
    pub groups: &'a dyn GroupsOfMap,
    /// The algorithms.
    pub signatures: &'a dyn SignatureVerifier,
}

impl DocumentVerifier<'_> {
    /// Whether the group of `account` signed the document.
    pub(crate) fn of_account<T: Document>(
        &self,
        account: &AccountId,
        document: &Signed<T>,
    ) -> Result<(), NotByTheGroup> {
        let group = self
            .groups
            .group_of(account)
            .ok_or(NotByTheGroup::KeyNotKnown)?;
        self.of_group(group, document)
    }

    /// Whether this group signed the document.
    pub(crate) fn of_group<T: Document>(
        &self,
        group: MetaGroupId,
        document: &Signed<T>,
    ) -> Result<(), NotByTheGroup> {
        let key = self
            .groups
            .keys_of(group)
            .iter()
            .find(|key| key.public.id() == document.signer())
            .ok_or(NotByTheGroup::KeyNotKnown)?;
        self.with(
            key,
            document.says.signed_at(),
            &document.signed_bytes(),
            &document.signatures,
        )
        .map_err(NotByTheGroup::BadSignature)
    }

    /// Whether the group of `account` signed these bytes at the time `at`. They do not name the key, so every key of
    /// the group that signed at that time is tried. That is the record of a log that the group writes.
    ///
    /// # Errors
    ///
    /// [`NotByTheGroup`].
    pub fn some_key_of(
        &self,
        account: &AccountId,
        at: Stamp,
        signed: &[u8],
        signatures: &[u8],
    ) -> Result<(), NotByTheGroup> {
        let group = self.groups.group_of(account);
        let keys = group.map_or(&[][..], |group| self.groups.keys_of(group));
        // Without a key nothing was tried, and that is no bad signature.
        let mut refusal = NotByTheGroup::KeyNotKnown;
        for key in keys {
            match self.with(key, at, signed, signatures) {
                Ok(()) => return Ok(()),
                Err(why) => refusal = NotByTheGroup::BadSignature(why),
            }
        }
        Err(refusal)
    }

    fn with(
        &self,
        key: &CredentialKey,
        at: Stamp,
        signed: &[u8],
        signatures: &[u8],
    ) -> Result<(), VerifyError> {
        if (at < key.from || at >= key.until) && !mutant!("chain_document_outside_of_its_time") {
            return Err(VerifyError::BadKey);
        }
        let set = SignatureSet::from_bytes(signatures).map_err(|_| VerifyError::Malformed)?;
        key.public.check(self.signatures, signed, &set)
    }
}

/// Why something does not count as signed by a metadata group.
///
/// Implements planning/architecture.md section 5.9 (what a device checks before it believes a head).
///
/// Caller: `DocumentVerifier::some_key_of`, `DocumentRefusal`, `TimeRefusal`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotByTheGroup {
    /// It names a key that is not known here as one of this group, or nobody here knows which group has the account.
    /// The group can have a new key since yesterday. So the device gets the map and its credential anew, and says
    /// "cannot tell yet" until then, never "the server lies".
    #[error("the key of the metadata group that signs for this account is not known here")]
    KeyNotKnown,
    /// The signature is wrong, or it was made with this key outside of its time.
    #[error("the signature does not verify: {0}")]
    BadSignature(VerifyError),
}

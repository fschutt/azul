//! A document that the metadata group signed, and the one who checks it (planning/architecture.md section
//! 5.9 and section 2.5 "each signed structure has its own domain string").
//!
//! There are four of them: the head of a team log ([`TeamHead`]), the head of a space ([`SpaceHead`]), the
//! time ([`SignedTime`]) and the ends of the logs of a space ([`SignedEnds`]). Each has a type of its own
//! and a name of its own in front of what is signed. So nobody takes one for another: a head of the space
//! that somebody hands over as the head of the team does not compile, and its signature does not fit.

use azlin_cbor::{Limits, Value};
use azlin_regbase::{NotRead, SignerId};
use azlin_seams::{signing_input, Domain, Stamp, VerifyError};

use crate::ends::SignedEnds;
use crate::heads::{SpaceHead, TeamHead};
use crate::signed_time::SignedTime;
use crate::text;

/// What is signed in front of the text of a [`TeamHead`].
///
/// Implements planning/architecture.md section 2.5 (each signed structure has its own domain string).
///
/// Caller: the metadata group, which signs, and every [`DocumentVerifier`].
pub const TEAM_HEAD_V1: Domain = Domain::new("azlin-team-head-v1");

/// What is signed in front of the text of a [`SpaceHead`].
///
/// Implements planning/architecture.md section 2.5 (each signed structure has its own domain string).
///
/// Caller: the metadata group, which signs, and every [`DocumentVerifier`].
pub const SPACE_HEAD_V1: Domain = Domain::new("azlin-space-head-v1");

/// What is signed in front of the text of a [`SignedTime`].
///
/// Implements planning/architecture.md section 2.5 (each signed structure has its own domain string).
///
/// Caller: the metadata group, which signs, and every [`DocumentVerifier`].
pub const TIME_V1: Domain = Domain::new("azlin-time-v1");

/// What is signed in front of the text of [`SignedEnds`].
///
/// Implements planning/architecture.md section 2.5 (each signed structure has its own domain string).
///
/// Caller: the metadata group, which signs, and every [`DocumentVerifier`].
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
    /// [`DocumentVerifier`] takes them from here and builds none of its own.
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
    /// The metadata group did not sign it, or it cannot be checked.
    #[error("its signature does not verify: {0}")]
    BadSignature(VerifyError),
}

/// Checks what a metadata group signed. It knows the credential keys of each group, puts the domain of the
/// document in front of its text, and verifies the signatures. An algorithm that it does not know is an
/// error and never a yes.
///
/// **Which group.** There are several metadata groups, and each signs for its own accounts. The signed map says
/// which group has an account. So the one who implements this looks up the group of the account that the document
/// names, and takes the keys of that group only. A verifier that takes the keys of every group in the map would let
/// one group that was broken into speak for the accounts of all others.
///
/// There is one method for each document and none for "some document", so nobody checks one as another.
///
/// Implements planning/architecture.md section 5.9 and section 2.4 (the identity key of the group certifies
/// a credential key).
///
/// Seam: the client and the node implement it over the keys that the signed map names; the tests use one
/// over `FakeScheme`.
pub trait DocumentVerifier {
    /// `Ok(())` when the metadata group of `head.told().account` signed this head of a team log.
    fn verify_team_head(&self, head: &Signed<TeamHead>) -> Result<(), VerifyError>;

    /// `Ok(())` when the metadata group of `head.told().account` signed this head of a space.
    fn verify_space_head(&self, head: &Signed<SpaceHead>) -> Result<(), VerifyError>;

    /// `Ok(())` when the metadata group `time.told().group` signed this time.
    fn verify_time(&self, time: &Signed<SignedTime>) -> Result<(), VerifyError>;

    /// `Ok(())` when the metadata group of `ends.told().account` signed these ends.
    fn verify_ends(&self, ends: &Signed<SignedEnds>) -> Result<(), VerifyError>;
}

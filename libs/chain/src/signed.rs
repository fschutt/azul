//! A document that the metadata group signed, and the one who checks it (planning/architecture.md section
//! 5.9 and section 2.5 "each signed structure has its own domain string").
//!
//! There are four of them: the head of a team log ([`TeamHead`]), the head of a space ([`SpaceHead`]), the
//! time ([`SignedTime`]) and the ends of the logs of a space ([`SignedEnds`]). Each has a type of its own
//! and a name of its own in front of what is signed. So nobody takes one for another: a head of the space
//! that somebody hands over as the head of the team does not compile, and its signature does not fit.

use azlin_regbase::{NotRead, SignerId};
use azlin_seams::{signing_input, Domain, VerifyError};

use crate::ends::SignedEnds;
use crate::heads::{SpaceHead, TeamHead};
use crate::signed_time::SignedTime;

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
/// Caller: `Document`, `Signed::read`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoDocument {
    /// The bytes are not the one form of such a document: a field too many or missing, a number in a longer form,
    /// a hash of zeros.
    #[error("the bytes are no document of this kind")]
    Unreadable,
    /// It is longer, or has more rows, than such a document may have.
    #[error("the document is longer than it may be")]
    TooLong,
    /// The rows are not in order, or one is there twice.
    #[error("the rows of the document are not in order")]
    NotInOrder,
}

impl From<NotRead> for NoDocument {
    fn from(_: NotRead) -> NoDocument {
        NoDocument::Unreadable
    }
}

/// Something that the metadata group signs: its name and its text.
///
/// Implements planning/architecture.md section 2.5 (each signed structure has its own domain string) and
/// section 5.1 (strict formats).
///
/// Caller: `Signed`; the metadata group signs the text, and the answers of the storage carry it.
pub trait Document: Sized {
    /// What stands in front of the text when it is signed.
    const DOMAIN: Domain;

    /// The text, in its one form.
    ///
    /// # Errors
    ///
    /// The document has more rows than it may have, or they are not in order.
    fn text(&self) -> Result<Vec<u8>, NoDocument>;

    /// Reads [`Document::text`].
    ///
    /// # Errors
    ///
    /// The bytes are not the text of such a document in its one form.
    fn read(text: &[u8]) -> Result<Self, NoDocument>;
}

/// A document with its signature. Nothing in it is checked yet, that is the [`DocumentVerifier`].
///
/// Implements planning/architecture.md section 5.9 (what the metadata group signs).
///
/// Caller: `DocumentVerifier`; the answers of the storage in libs/wire, the metadata group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signed<T> {
    /// What the document says.
    pub says: T,
    /// The name of the key that signed it: the credential key of the metadata group.
    pub signer: SignerId,
    /// The two signatures of suite 3 as bytes, `azlin_regbase::SignatureSet::as_bytes`.
    pub signatures: Vec<u8>,
}

impl<T: Document> Signed<T> {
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
            signer,
            signatures,
        })
    }

    /// The bytes under the signatures: the name of the document, a zero byte, and its text. A
    /// [`DocumentVerifier`] takes them from here and builds none of its own.
    ///
    /// # Errors
    ///
    /// [`Document::text`].
    pub fn signed_bytes(&self) -> Result<Vec<u8>, NoDocument> {
        Ok(signing_input(&T::DOMAIN, &self.says.text()?))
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

/// Checks what the metadata group signed. It knows the credential keys of the group, puts the domain of the
/// document in front of its text, and verifies the signatures. An algorithm that it does not know is an
/// error and never a yes.
///
/// There is one method for each document and none for "some document", so nobody checks one as another.
///
/// Implements planning/architecture.md section 5.9 and section 2.4 (the identity key of the group certifies
/// a credential key).
///
/// Seam: the client and the node implement it over the keys that the signed map names; the tests use one
/// over `FakeScheme`.
pub trait DocumentVerifier {
    /// `Ok(())` when the metadata group signed this head of a team log.
    fn verify_team_head(&self, head: &Signed<TeamHead>) -> Result<(), VerifyError>;

    /// `Ok(())` when the metadata group signed this head of a space.
    fn verify_space_head(&self, head: &Signed<SpaceHead>) -> Result<(), VerifyError>;

    /// `Ok(())` when the metadata group that the text names signed this time.
    fn verify_time(&self, time: &Signed<SignedTime>) -> Result<(), VerifyError>;

    /// `Ok(())` when the metadata group signed these ends.
    fn verify_ends(&self, ends: &Signed<SignedEnds>) -> Result<(), VerifyError>;
}

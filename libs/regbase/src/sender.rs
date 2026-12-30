//! Who put a file into a file request, for a request that takes files from one sender only.
//!
//! Example: the mail server of a company is the only one that may drop files into "Inbox". Without a
//! signature a hacked storage server could take files from somebody else and list them as mail. The
//! server refuses a file without this signature, and the device that takes the file in checks it again.

use azlin_content::PackName;
use azlin_keys::Entropy;

use crate::{
    document::{document_verifier, DocumentKey, SignatureSet, SignerPublic},
    error::{KeyFault, ProofError},
    ids::{DropId, RequestId},
    sign::{signing_input, DROP_V1},
};

/// The file that is put into a request, as `request_upload` names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sent {
    /// The request.
    pub request: RequestId,
    /// The id that the sender drew for the file.
    pub drop: DropId,
    /// How many bytes the sealed file has.
    pub length: u64,
    /// The BLAKE3 hash of the sealed file.
    pub hash: PackName,
}

/// `request || drop || length || hash`: every part has a fixed length, the number big-endian.
fn body(sent: &Sent) -> Vec<u8> {
    [
        sent.request.as_bytes().as_slice(),
        sent.drop.as_bytes().as_slice(),
        sent.length.to_be_bytes().as_slice(),
        sent.hash.as_bytes().as_slice(),
    ]
    .concat()
}

/// The bytes that the sender signs.
///
/// Caller: [`verify_sender`], the tests that pin them.
pub fn sender_message(sent: &Sent) -> Vec<u8> {
    signing_input(&DROP_V1, &body(sent))
}

/// The signatures of the sender over his file.
///
/// # Errors
///
/// [`KeyFault`] when the key could not sign.
pub fn sign_sender(
    sent: &Sent,
    key: &DocumentKey,
    ent: &mut dyn Entropy,
) -> Result<SignatureSet, KeyFault> {
    key.sign(&DROP_V1, &body(sent), ent)
}

/// Whether the file comes from the sender whose key the signed request names.
///
/// # Errors
///
/// [`ProofError::Bad`] for another key, another request, another id, another length or other bytes.
///
/// Caller: the node (`request_upload`), and the device that takes the file in.
pub fn verify_sender(
    sent: &Sent,
    key: &SignerPublic,
    signatures: &SignatureSet,
) -> Result<(), ProofError> {
    key.check(&document_verifier(), &sender_message(sent), signatures)
        .map_err(|_| ProofError::Bad)
}

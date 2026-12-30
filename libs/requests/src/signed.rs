//! Whether a file comes from the one sender that its request names.

use azlin_regbase::{verify_sender, Sent, SignatureSet, SignerPublic};

/// What the check of the sender's signature said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signed {
    /// It is his.
    Right,
    /// The file has none.
    Missing,
    /// It has one, and it is not his, or it is for another file.
    Wrong,
}

/// Checks the signatures of `sent` with the key that the request names.
pub(crate) fn signed_by(
    writer: &SignerPublic,
    sent: &Sent,
    signatures: Option<&SignatureSet>,
) -> Signed {
    match signatures {
        None => Signed::Missing,
        Some(signatures) => match verify_sender(sent, writer, signatures) {
            Ok(()) => Signed::Right,
            Err(_) => Signed::Wrong,
        },
    }
}

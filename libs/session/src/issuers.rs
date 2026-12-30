//! Which keys may give out the credentials of a storage.

use azlin_creds::Credential;

/// What the signed list of the servers says about the keys of the storage. The program that has that list
/// answers for it.
pub trait Issuers {
    /// Whether the storage has given out this credential. Two things have to be true, and neither of them needs
    /// a clock:
    ///
    /// 1. An identity key in the list vouches for the certificate, and the key of the certificate has signed
    ///    the claims in its time: [`azlin_creds::verify_given_out`].
    /// 2. The list lets that key still sign. After a theft it names the first key that counts from then on, and
    ///    the stolen one has a lower number.
    ///
    /// # Errors
    ///
    /// [`NotGivenOut`], also when there is no list yet.
    fn gave_out(&self, credential: &Credential) -> Result<(), NotGivenOut>;
}

/// No key that the list of the servers names has given out this credential.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("no key of this storage has given out the credential")]
pub struct NotGivenOut;

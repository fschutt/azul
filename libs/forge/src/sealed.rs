//! Sealed packs: private metadata in a repository more people can read (brief section 4.2, privacy).
//!
//! The refs of a private repository travel only with the repository. When a repository is wider
//! than the people who may read an issue, a pack can be kept as an envelope for chosen readers
//! instead: the file `<entity id>/<pack id>.<recipient key id>.sealed` holds the pack's bytes sealed
//! to that recipient with `azul_crypto::seal` (a hybrid post-quantum envelope). The pack's own
//! `.cbor` file is then NOT in the tree.
//!
//! - The id of a sealed pack is the id of its plaintext. So it is the same pack on every device,
//!   and a reader that opens it checks the hash like any other pack ([`crate::ops::open`]).
//! - The envelope is bound to the pack id ([`context_of`]): a file moved under another id does not
//!   open.
//! - One file per recipient. A reader opens the files made for its key and counts the rest
//!   ([`Opening::for_others`]); it never guesses and never drops a file.
//! - The entity folder name and the shard are public (they are a hash). The title, the text and
//!   the author of a sealed pack are not.
//!
//! The suite is the recipient's; the policy of the writer decides whether it may write under it
//! (the strong suites by default).

use azul_crypto::error::CryptoError;
use azul_crypto::kem::{KemPublic, KemSecret};
use azul_crypto::policy::Policy;
use azul_crypto::rng::Rng;
use azul_crypto::seal;

use crate::algs::HashId;
use crate::fold::PackSet;
use crate::ops::{id_text, open, PackHasher, Sealed};
use crate::store::{entity_of, SealedFile, MAX_SEALED_BYTES};

/// The start of the context every envelope is bound to; the pack id follows.
pub const CONTEXT: &str = "azlin-forge-sealed-pack/";

/// The context of the envelope of one pack.
#[must_use]
pub fn context_of(pack: &HashId) -> Vec<u8> {
    format!("{CONTEXT}{}", id_text(pack)).into_bytes()
}

/// Why a pack could not be sealed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SealError {
    /// `azlin-crypto` refused (a suite the policy may not write under, a key that is no key, the
    /// random source).
    Crypto(CryptoError),
    /// The envelope is over [`MAX_SEALED_BYTES`].
    TooLarge(usize),
}

impl SealError {
    /// A stable code for the UI's words.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            SealError::Crypto(e) => e.code(),
            SealError::TooLarge(_) => "seal-too-large",
        }
    }
}

impl std::fmt::Display for SealError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SealError::Crypto(e) => write!(f, "{e}"),
            SealError::TooLarge(n) => {
                write!(f, "a sealed pack of {n} bytes (the most is {MAX_SEALED_BYTES})")
            }
        }
    }
}

impl std::error::Error for SealError {}

/// Seals a pack to one recipient. Call it once per reader.
///
/// # Errors
///
/// [`SealError::Crypto`] when the policy may not write under the recipient's suite or the key is
/// not valid, [`SealError::TooLarge`] for an envelope over the bound.
pub fn seal_pack(
    policy: &Policy,
    sealed: &Sealed,
    to: &KemPublic,
    rng: &mut dyn Rng,
) -> Result<SealedFile, SealError> {
    let bytes = seal::seal_to(policy, to, &context_of(&sealed.id), &sealed.bytes, rng)
        .map_err(SealError::Crypto)?;
    if bytes.len() > MAX_SEALED_BYTES {
        return Err(SealError::TooLarge(bytes.len()));
    }
    Ok(SealedFile {
        kind: sealed.pack.kind,
        entity: entity_of(sealed),
        pack: sealed.id.clone(),
        recipient: to.key_id(),
        bytes,
    })
}

/// What opening the sealed files of a load gave.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Opening {
    /// The packs that opened, checked against their ids.
    pub packs: Vec<Sealed>,
    /// Files made for another recipient: kept in the repository, not ours to read.
    pub for_others: usize,
    /// Files made for this key that did not open, with the code of the reason.
    pub failed: Vec<(HashId, &'static str)>,
    /// Packs that opened but whose hash this build cannot compute: read, not checked.
    pub unverified: usize,
}

impl Opening {
    /// Puts the opened packs into a set that [`crate::fold::fold`] reads.
    pub fn add_to(&self, set: &mut PackSet) {
        for sealed in &self.packs {
            set.insert(sealed.id.clone(), sealed.pack.clone());
        }
    }
}

/// Opens the files made for `secret`'s key. A file for someone else is counted; a file that does
/// not open (altered, a suite the policy does not read, a pack in the wrong folder) is listed with
/// its reason and the load goes on.
#[must_use]
pub fn open_sealed(
    policy: &Policy,
    secret: &KemSecret,
    files: &[SealedFile],
    hasher: &dyn PackHasher,
) -> Opening {
    let mut out = Opening::default();
    let mine = match secret.public() {
        Ok(public) => public.key_id(),
        Err(e) => {
            out.failed = files.iter().map(|f| (f.pack.clone(), e.code())).collect();
            return out;
        }
    };
    for file in files {
        if file.recipient != mine {
            out.for_others += 1;
            continue;
        }
        let plain = match seal::open(policy, secret, &context_of(&file.pack), &file.bytes) {
            Ok(plain) => plain,
            Err(e) => {
                out.failed.push((file.pack.clone(), e.code()));
                continue;
            }
        };
        match open(&plain, &file.pack, hasher) {
            Ok(opened) => {
                if entity_of(&opened.sealed) != file.entity {
                    out.failed.push((file.pack.clone(), "store-wrong-folder"));
                    continue;
                }
                if !opened.verified {
                    out.unverified += 1;
                }
                out.packs.push(opened.sealed);
            }
            Err(e) => out.failed.push((file.pack.clone(), e.code())),
        }
    }
    out
}

#[cfg(test)]
#[path = "sealed_test.rs"]
mod sealed_test;

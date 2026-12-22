//! "Send to admin": a page goes from the person who made it to the admin who lets it on the servers.
//!
//! Both open one drive. The admin's card lies there, signed with the admin's control key ([`admin`]). The person's AzDrive puts the
//! signed `.sdt` file into a folder of its own beside a request that is signed with the publisher key of the page ([`request`]). AzWorkspace
//! copies the file into a private folder, compares it with the digest in the request, opens it as a proxy does, and makes the review from
//! what the verified file says ([`review`]). The answer is a decision signed with the control key ([`admin::Decision`]); the person's
//! AzDrive reads it back ([`sent`]).
//!
//! What holds against whom:
//!
//! * Everything on the drive is untrusted: every file is read with a cap, every name is checked, a file that does not parse is skipped.
//! * A forged sender: the request and the page are signed by one publisher key, and AzWorkspace knows a person by that key
//!   ([`ledger::Ledger::sender`]). A key it has not seen is a new sender, whose code the admin compares with the person ([`code_of`]). A
//!   name that belongs to another key is said.
//! * A swapped package: the request holds the SHA-256 of the file. The admin's private copy is what is checked, shown, approved and put
//!   on the servers; its digest is taken again before it goes out.
//! * A replay: the request names the admin it is for, its own random number and its end. A number that was decided is not asked again, and
//!   an older request for a site gives way to the newer one of the same person.
//! * A hostile or oversized package: the caps of `azlin-sdt`, applied before anything is unpacked; no byte of the page is ever run.

pub mod admin;
pub mod deps;
pub mod ledger;
pub mod place;
pub mod request;
pub mod review;
pub mod sent;
mod signed;

use std::fmt;

pub use azlin_sdt::asks::{self, Ask, Asks, Group};

use azul_crypto::hash::sha256_parts;

/// Why something was not taken: a code that the windows have words for, and a sentence for the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub code: &'static str,
    pub detail: String,
}

impl Refused {
    /// A refusal with this code and sentence.
    pub fn new(code: &'static str, detail: impl Into<String>) -> Refused {
        Refused { code, detail: detail.into() }
    }
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.detail, self.code)
    }
}

impl std::error::Error for Refused {}

/// The code of a key as two people compare it: 20 digits in four groups, from the hash of the key. Twenty digits are more than anyone can
/// search for a second key with the same code.
#[must_use]
pub fn code_of(id: &[u8]) -> String {
    let digest = sha256_parts(&[b"azlin-page-code-1\0", id]);
    let groups: Vec<String> = digest
        .chunks_exact(8)
        .map(|eight| {
            let number = eight.iter().fold(0u64, |sum, byte| (sum << 8) | u64::from(*byte));
            format!("{:05}", number % 100_000)
        })
        .collect();
    groups.join(" ")
}

/// A name or a note of a person as it is kept and shown: one line of words, without control characters and marks that hide or turn text.
#[must_use]
pub fn plain(text: &str, max: usize) -> String {
    azlin_sdt::text::plain_words(text, max)
}

/// What the tests of the two apps need to stand in for the other person.
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    /// A new control key of an admin.
    ///
    /// # Panics
    ///
    /// When the random source fails: a test cannot go on then.
    #[must_use]
    #[allow(clippy::expect_used)]
    pub fn control_keys() -> azul_crypto::sig::SigningKeys {
        azul_crypto::sig::sig_keygen(azul_crypto::registry::SUITE_STRONG_1024, &mut azul_crypto::rng::OsRng).expect("a control key").1
    }
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod lib_test;

#[cfg(test)]
#[path = "fixtures_test.rs"]
pub(crate) mod fixtures;

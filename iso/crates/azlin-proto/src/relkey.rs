//! The release keys: what signs an image, a downgrade permission and an approver list, and what a
//! node and azctl check those signatures with.
//!
//! * A key is suite 3 of azul-crypto (Ed25519 and ML-DSA-87, and both must verify), made from one
//!   32-byte seed, so its backup is one short secret: the 2-of-3 shares, the offline export and
//!   the Keychain item all hold the seed.
//! * A key has a [`Purpose`], and the purpose is part of everything: the seed gives other keys for
//!   another purpose, the public half says it in its text (`azlin-release-key-1:` or
//!   `azlin-test-key-1:`), and it is in the domain of every signature. So a test key never becomes a
//!   production key: a release build reads no test key ([`release_only`]), and a release image
//!   signed with one is refused in every build ([`crate::image::check_manifest`]).

use azul_crypto::registry::SUITE_STRONG_1024;
use azul_crypto::sig::{self, SigSet, SigningKeys, VerifyKeys};
use azul_crypto::Policy;
use zeroize::Zeroizing;

use crate::keys::KeyError;

/// The most bytes of a file or a field that holds one signature line of a release key (an image's
/// signature, a downgrade permission): a line of suite 3 is about 6,400. What reads one takes its cap
/// from here.
pub const LINE_MAX: u64 = 16 * 1024;

/// What a key signs for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// Production: its public half is compiled into the images.
    Release,
    /// The local environment, the suites and the drills. Only a dev build takes it.
    Test,
}

impl Purpose {
    const ALL: [Purpose; 2] = [Purpose::Release, Purpose::Test];

    /// How the text of a public key begins.
    const fn prefix(self) -> &'static str {
        match self {
            Purpose::Release => "azlin-release-key-1:",
            Purpose::Test => "azlin-test-key-1:",
        }
    }

    /// What the seed is expanded for.
    fn context(self) -> azul_crypto::kdf::Context {
        azul_crypto::kdf::Context(match self {
            Purpose::Release => "azlin release key 1 production",
            Purpose::Test => "azlin release key 1 test",
        })
    }

    fn domain(self) -> &'static str {
        match self {
            Purpose::Release => "azlin-release-signature v1",
            Purpose::Test => "azlin-test-signature v1",
        }
    }
}

/// A release key's secret half. Wiped on drop, never printed.
pub struct ReleaseKey {
    purpose: Purpose,
    keys: SigningKeys,
}

impl std::fmt::Debug for ReleaseKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ReleaseKey({:?}, {})", self.purpose, self.key_id())
    }
}

impl ReleaseKey {
    /// The key of `seed` for `purpose`: the seed expanded to the secrets of both algorithms.
    ///
    /// # Errors
    /// The crypto library does not take the setup (a test of every build would show it).
    pub fn from_seed(purpose: Purpose, seed: &[u8; 32]) -> Result<ReleaseKey, String> {
        let mut secret = Zeroizing::new([0u8; 64]);
        azul_crypto::kdf::kdf(&purpose.context(), &[seed.as_slice()], &mut *secret)
            .map_err(|e| format!("the release key: {e}"))?;
        let keys = SigningKeys::from_bytes(SUITE_STRONG_1024, &*secret)
            .map_err(|e| format!("the release key: {e}"))?;
        Ok(ReleaseKey { purpose, keys })
    }

    #[must_use]
    pub fn purpose(&self) -> Purpose {
        self.purpose
    }

    /// The public half as text: what `AZLIN_RELEASE_PUBKEY` lists.
    #[must_use]
    pub fn public(&self) -> String {
        format!(
            "{}{}",
            self.purpose.prefix(),
            crate::b64(&self.keys.verify_keys().to_bytes())
        )
    }

    /// The id signatures name the key by ([`key_id`]).
    #[must_use]
    pub fn key_id(&self) -> String {
        id_of(self.purpose, &self.keys.verify_keys())
    }

    /// The signature of both algorithms over `message`, in base64.
    ///
    /// # Panics
    /// Without the OS random source ([`crate::random_bytes`]).
    #[must_use]
    pub fn sign(&self, message: &[u8]) -> String {
        let set = sig::sign(
            &Policy::strongest(),
            &self.keys,
            self.purpose.domain(),
            message,
            &mut ProtoRng,
        )
        .expect("a suite 3 key signs any message under 256 MiB");
        crate::b64(&set.to_bytes())
    }
}

/// The random source of this crate behind azul-crypto's seam.
struct ProtoRng;

impl azul_crypto::Rng for ProtoRng {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), azul_crypto::RngError> {
        crate::random_bytes(out);
        Ok(())
    }
}

fn id_of(purpose: Purpose, keys: &VerifyKeys) -> String {
    let id = crate::hex(&keys.bundle_id().0);
    match purpose {
        Purpose::Release => id,
        Purpose::Test => format!("test-{id}"),
    }
}

/// A public key as [`ReleaseKey::public`] writes it.
///
/// # Errors
/// What is wrong with it.
pub fn parse_public(text: &str) -> Result<(Purpose, VerifyKeys), String> {
    let (purpose, rest) = Purpose::ALL
        .into_iter()
        .find_map(|p| text.strip_prefix(p.prefix()).map(|rest| (p, rest)))
        .ok_or("not a release key (azlin-release-key-1:...)")?;
    let bytes = crate::b64_decode(rest).ok_or("a release key that is not base64")?;
    let keys = VerifyKeys::from_bytes(SUITE_STRONG_1024, &bytes)
        .map_err(|e| format!("a release key that does not read: {e}"))?;
    Ok((purpose, keys))
}

/// The id of a public key: 32 hex digits, with `test-` before a test key's. A text that is no key
/// has the id `unreadable`, which no signature names.
#[must_use]
pub fn key_id(public: &str) -> String {
    parse_public(public).map_or_else(|_| "unreadable".into(), |(p, keys)| id_of(p, &keys))
}

/// Whether an id ([`key_id`]) is a test key's.
#[must_use]
pub fn is_test_id(id: &str) -> bool {
    id.starts_with("test-")
}

/// Whether `public` is a production key.
#[must_use]
pub fn is_release_key(public: &str) -> bool {
    matches!(parse_public(public), Ok((Purpose::Release, _)))
}

/// The production keys of `keys`: what a release build trusts of a list, whoever wrote the list.
#[must_use]
pub fn release_only(keys: Vec<String>) -> Vec<String> {
    keys.into_iter().filter(|k| is_release_key(k)).collect()
}

/// Whether a list as `AZLIN_RELEASE_PUBKEY` has it (commas and no spaces) names at least one key and only
/// test keys. It looks at how each key begins and at nothing else, so the compiler can run it: a
/// build that trusts test keys stops there when it got a production key or no key at all.
#[must_use]
pub const fn names_only_test_keys(list: &str) -> bool {
    let (list, start) = (list.as_bytes(), Purpose::Test.prefix().as_bytes());
    let mut at = 0;
    loop {
        // a key begins at `at`
        let mut same = 0;
        while same < start.len() {
            if at + same >= list.len() || list[at + same] != start[same] {
                return false;
            }
            same += 1;
        }
        at += same;
        while at < list.len() && list[at] != b',' {
            at += 1;
        }
        if at == list.len() {
            return true;
        }
        at += 1;
    }
}

/// Checks a signature of [`ReleaseKey::sign`] over `message` by the key `public`. Both algorithms
/// must hold; a set of another suite is refused, whatever it proves.
///
/// # Errors
/// `Encoding` for what does not read, `Signature` for what does not verify.
pub fn verify(public: &str, message: &[u8], sig_b64: &str) -> Result<(), KeyError> {
    let (purpose, keys) = parse_public(public).map_err(|_| KeyError::Encoding)?;
    let bytes = crate::b64_decode(sig_b64).ok_or(KeyError::Encoding)?;
    let policy = Policy::strongest();
    let set = SigSet::from_bytes(&bytes, &policy.limits).map_err(|_| KeyError::Encoding)?;
    if set.suite != SUITE_STRONG_1024 {
        return Err(KeyError::Signature);
    }
    if sig::verify(&policy, &keys, purpose.domain(), message, &set).is_verified() {
        Ok(())
    } else {
        Err(KeyError::Signature)
    }
}

/// The key of `trusted` with the id `kid`, and its check of `sig_b64` over `message`.
///
/// # Errors
/// As [`verify`]; `Signature` when no trusted key has the id.
pub fn verify_by_id(
    trusted: &[String],
    kid: &str,
    message: &[u8],
    sig_b64: &str,
) -> Result<(), KeyError> {
    let key = trusted
        .iter()
        .find(|k| key_id(k) == kid)
        .ok_or(KeyError::Signature)?;
    verify(key, message, sig_b64)
}

/// A key of the tests, of `purpose`, from one byte.
#[cfg(any(test, feature = "pins"))]
#[must_use]
#[expect(clippy::expect_used, reason = "a fixture of the tests")]
pub fn fixture(purpose: Purpose, n: u8) -> (ReleaseKey, String) {
    let key = ReleaseKey::from_seed(purpose, &[n; 32]).expect("a key");
    let public = key.public();
    (key, public)
}

#[cfg(test)]
#[path = "relkey_tests.rs"]
mod tests;

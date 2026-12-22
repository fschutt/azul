//! The statements of the root: which release key counts, and which root comes next.
//!
//! ```text
//! azlin-release-key 1            azlin-root-key 1
//! number 1                       number 2
//! issued 1781234567              issued 1781234567
//! until 1844306567               before 3 <public key of root 1>
//! root 3 <public key>            root 3 <public key of root 2>
//! key 3 <public key>
//! ```
//!
//! A public key is written as its suite and the hex of its bundle. The first text is signed by the root that it names. The second is
//! signed twice, by the root before and by the new one: the old root alone cannot name a key that nobody holds.
//!
//! The signatures are those of `azlin_sign` (libs/crypto/examples): the domain is the one of the install manifests, and the first
//! line tells the texts apart. So the key that signs azci and azproxy is the release key here too, and its three parts are the copy.

use azul_crypto::{
    ids::SuiteId,
    registry,
    sig::{verify, SigSet, Verdict, VerifyKeys},
    Policy,
};

use crate::{
    refusal::{refuse, Refusal, Why},
    text::{self, Lines},
};

/// The domain that every signature binds its text to (`azlin_sign`, `azlin_verify`).
pub const DOMAIN: &str = "azlin-install-manifest v1";

/// The first word of the two texts.
pub const KEY_KIND: &str = "azlin-release-key";
pub const ROOT_KIND: &str = "azlin-root-key";

/// How far ahead of this computer's clock a text may be dated, in seconds (two days, as for the install manifests).
pub const AHEAD_SECONDS: u64 = 2 * 86_400;

/// A public key as a text has it: `<suite> <hex>`.
#[must_use]
pub fn key_text(keys: &VerifyKeys) -> String {
    format!("{} {}", keys.suite, text::hex(&keys.to_bytes()))
}

/// Reads [`key_text`]. Only a suite with a post-quantum half that this build recommends is taken, so a text cannot name a weak key.
///
/// # Errors
///
/// [`Why::Unreadable`], or [`Why::Newer`] for a suite this build does not know.
pub fn key_from_text(value: &str) -> Result<VerifyKeys, Refusal> {
    let bad = |why: String| Refusal::new(Why::Unreadable, why);
    let (suite, digits) = value
        .split_once(' ')
        .ok_or_else(|| bad("a public key has no suite".into()))?;
    let suite = text::number(suite)
        .and_then(|n| u16::try_from(n).ok())
        .ok_or_else(|| bad("the suite of a public key is no number".into()))?;
    let Ok(known) = registry::suite(SuiteId(suite)) else {
        return refuse(
            Why::Newer,
            format!("a public key is under suite {suite}, which this build does not know"),
        );
    };
    if Policy::strongest().admit_consume(known, None).is_err() || !known.sig_post_quantum() {
        return Err(bad(format!(
            "a public key is under suite {suite}, which is too weak for an update"
        )));
    }
    let bytes =
        text::from_hex(digits).ok_or_else(|| bad("a public key is not lower-case hex".into()))?;
    VerifyKeys::from_bytes(SuiteId(suite), &bytes)
        .map_err(|e| bad(format!("a public key is no key of suite {suite}: {e:?}")))
}

/// Whether `signature` (the hex of a signature set) is one of `keys` over `text`. Every part of the suite has to verify, and the set
/// has to be under the suite of the key.
///
/// # Errors
///
/// [`Why::Unsigned`] with what did not verify.
pub fn check_signature(
    keys: &VerifyKeys,
    what: &str,
    text: &str,
    signature: &str,
) -> Result<(), Refusal> {
    let policy = Policy::strongest();
    let bytes = text::from_hex(signature).ok_or_else(|| {
        Refusal::new(
            Why::Unsigned,
            format!("the signature of the {what} is not lower-case hex"),
        )
    })?;
    let set = SigSet::from_bytes(&bytes, &policy.limits).map_err(|e| {
        Refusal::new(
            Why::Unsigned,
            format!("the signature of the {what} is no signature set: {e:?}"),
        )
    })?;
    if set.suite != keys.suite {
        return refuse(
            Why::Unsigned,
            format!(
                "the {what} is signed under suite {}, the key is of suite {}",
                set.suite, keys.suite
            ),
        );
    }
    match verify(&policy, keys, DOMAIN, text.as_bytes(), &set) {
        Verdict::Verified(v) if v.suite == keys.suite && v.post_quantum => Ok(()),
        Verdict::Verified(_) => refuse(
            Why::Unsigned,
            format!("the {what} verified, but not under the suite of its key"),
        ),
        Verdict::Unverified(failure) => refuse(
            Why::Unsigned,
            format!("the {what} is not signed by its key: {:?}", failure.reason),
        ),
    }
}

/// `issued` may not lie in the future.
pub(crate) fn check_issued(what: &str, issued: u64, now: u64) -> Result<(), Refusal> {
    if issued > now.saturating_add(AHEAD_SECONDS) {
        return refuse(
            Why::Clock,
            format!("the {what} is dated {issued}, this computer says it is {now}"),
        );
    }
    Ok(())
}

/// What the root says about the release key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyStatement {
    /// Which release key it is. A client never goes back to a lower number.
    pub number: u64,
    /// When the statement was made and when it ends, in seconds since 1970.
    pub issued: u64,
    pub until: u64,
    /// The root that says it.
    pub root: VerifyKeys,
    /// The release key.
    pub key: VerifyKeys,
}

impl KeyStatement {
    /// The text that the root signs.
    #[must_use]
    pub fn text(&self) -> String {
        format!(
            "{KEY_KIND} 1\nnumber {}\nissued {}\nuntil {}\nroot {}\nkey {}\n",
            self.number,
            self.issued,
            self.until,
            key_text(&self.root),
            key_text(&self.key)
        )
    }

    /// Reads the text.
    ///
    /// # Errors
    ///
    /// [`Why::Unreadable`], [`Why::Newer`].
    pub fn parse(text: &str) -> Result<KeyStatement, Refusal> {
        let mut lines = Lines::open(text, KEY_KIND)?;
        let read = KeyStatement {
            number: lines.take_number("number")?,
            issued: lines.take_number("issued")?,
            until: lines.take_number("until")?,
            root: key_from_text(lines.take("root")?)?,
            key: key_from_text(lines.take("key")?)?,
        };
        lines.end()?;
        if read.number == 0 || read.until <= read.issued {
            return refuse(
                Why::Unreadable,
                "the statement about the release key has no number or ends before it begins",
            );
        }
        if read.root == read.key {
            return refuse(Why::Unreadable, "the root names itself as the release key");
        }
        Ok(read)
    }
}

/// What a root says about the one after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RootStatement {
    /// The number of the new root, one above the one before.
    pub number: u64,
    pub issued: u64,
    pub before: VerifyKeys,
    pub root: VerifyKeys,
}

impl RootStatement {
    /// The text that both roots sign.
    #[must_use]
    pub fn text(&self) -> String {
        format!(
            "{ROOT_KIND} 1\nnumber {}\nissued {}\nbefore {}\nroot {}\n",
            self.number,
            self.issued,
            key_text(&self.before),
            key_text(&self.root)
        )
    }

    /// Reads the text.
    ///
    /// # Errors
    ///
    /// [`Why::Unreadable`], [`Why::Newer`].
    pub fn parse(text: &str) -> Result<RootStatement, Refusal> {
        let mut lines = Lines::open(text, ROOT_KIND)?;
        let read = RootStatement {
            number: lines.take_number("number")?,
            issued: lines.take_number("issued")?,
            before: key_from_text(lines.take("before")?)?,
            root: key_from_text(lines.take("root")?)?,
        };
        lines.end()?;
        if read.number < 2 || read.before == read.root {
            return refuse(
                Why::Unreadable,
                "the statement about the next root names no next one",
            );
        }
        Ok(read)
    }
}

#[cfg(test)]
#[path = "keys_test.rs"]
mod tests;

//! Who may see which paths: the object `access` of `azproxy.json`, and the words for the ways to sign in, which `azproxy access set` takes too.
//!
//! The version says which paths are closed and how a visitor gets in. Who that is, the settings of the site on the servers say (`azproxy access
//! set`): a build is no place for people and secrets. A server gives a path of `require` to nobody while the site has no sign-in of this mode.

use crate::{error::Result, pattern::Pattern, rd::Rd};

/// How a visitor of a site signs in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Every visitor who has the address sees the page.
    #[default]
    Anonymous,
    /// The identity provider that the owner runs (OpenID Connect).
    Idp,
    /// Passkeys at the site.
    Passkeys,
    /// The people of the list, by the identity provider when there is one and by a passkey else.
    Team,
    /// A native app holds a key and signs.
    Keys,
    /// The user table of the site's own database.
    Users,
}

/// Every mode with its word, in the order of the documentation.
pub static MODES: [(Mode, &str); 6] = [(Mode::Anonymous, "anonymous"), (Mode::Idp, "idp"), (Mode::Passkeys, "passkeys"), (Mode::Team, "team"), (Mode::Keys, "keys"), (Mode::Users, "users")];

/// The words that `access` of `azproxy.json` takes: every mode with a sign-in.
pub static SIGN_IN_WORDS: [&str; 5] = ["idp", "passkeys", "team", "keys", "users"];

/// The pattern of the whole site.
pub const WHOLE_SITE: &str = "/*";
/// The most path patterns that need a sign-in.
pub const MAX_REQUIRE: usize = 64;
/// The longest of them.
pub const MAX_PATTERN: usize = 200;

pub(crate) static ACCESS_KEYS: [(&str, &str); 2] = [("mode", "mode = \"passkeys\""), ("require", "require = [\"/members/*\"]")];

impl Mode {
    #[must_use]
    pub fn word(self) -> &'static str {
        MODES.iter().find(|(mode, _)| *mode == self).map_or("anonymous", |(_, word)| word)
    }

    #[must_use]
    pub fn from_word(word: &str) -> Option<Mode> {
        MODES.iter().find(|(_, known)| *known == word).map(|(mode, _)| *mode)
    }
}

/// The paths of a version that only a visitor who has signed in gets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Access {
    /// Never [`Mode::Anonymous`]: a version without `access` is the one that everybody sees.
    pub mode: Mode,
    /// At least one pattern; [`WHOLE_SITE`] when the file names none.
    pub require: Vec<String>,
}

/// The addresses of the statements, which ask for a sign-in as the pages do. Everything else below [`OF_THE_PROXY`] answers for itself.
static STATEMENTS: [&str; 2] = ["/_azl/sql", "/_azl/line"];
const OF_THE_PROXY: &str = "/_azl/";

/// Whether `pattern` can ask for a sign-in.
///
/// # Errors
///
/// A sentence for a pattern that cannot be read, and for one that would close nothing: `/_azl/fn/*` stands for server functions, and each of them says
/// itself who may call it.
pub fn check(pattern: &str) -> std::result::Result<(), String> {
    Pattern::parse(pattern).map(|_| ())?;
    let small = pattern.to_lowercase();
    let read = Pattern::parse(&small)?;
    if !small.starts_with(OF_THE_PROXY) || STATEMENTS.iter().any(|address| read.matches(address).is_some()) {
        Ok(())
    } else {
        Err(format!("{pattern:?} would close nothing: below {OF_THE_PROXY} only {} ask for a sign-in, and a server function says itself who may call it", STATEMENTS.join(" and ")))
    }
}

/// Reads `[access]`.
///
/// # Errors
///
/// A mode without a sign-in, and a pattern that cannot be read.
pub(crate) fn parse(rd: &Rd<'_>) -> Result<Access> {
    let word = rd.str_req("mode", "mode = \"passkeys\"")?;
    let mode = match Mode::from_word(word) {
        Some(Mode::Anonymous) => return Err(rd.fail("sdt-toml-value", "mode", "mode = \"anonymous\" closes nothing: leave access out when everybody may see the site")),
        Some(mode @ (Mode::Idp | Mode::Passkeys | Mode::Team | Mode::Keys | Mode::Users)) => mode,
        None => return Err(rd.fail("sdt-toml-value", "mode", format!("mode = {word:?} is none of {}", SIGN_IN_WORDS.join(", ")))),
    };
    let mut require = rd.strs_opt("require", MAX_REQUIRE, MAX_PATTERN)?.unwrap_or_default();
    for pattern in &require {
        check(pattern).map_err(|why| rd.fail("sdt-toml-value", "require", why))?;
    }
    if require.is_empty() {
        require.push(WHOLE_SITE.to_string());
    }
    Ok(Access { mode, require })
}

#[cfg(test)]
#[path = "access_test.rs"]
mod tests;

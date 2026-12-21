//! `[visitors]` of `sdt.toml`: which sign-in the page asks for. It is a wish for the admin to read in the review of the page
//! ([`crate::asks`]). Nothing on a server acts on it: who may visit is what the owner of the site set there.

use crate::{error::Result, rd::Rd};

/// The words of the modes, the same as the ones of the access settings of azproxy.
pub static SIGN_IN: [&str; 6] = ["anonymous", "idp", "passkeys", "team", "keys", "users"];

pub(crate) static VISITORS_KEYS: [(&str, &str); 1] = [("sign_in", "sign_in = \"passkeys\"")];

/// Reads `[visitors]`: one of [`SIGN_IN`].
///
/// # Errors
///
/// `sdt-toml-missing` without `sign_in`, `sdt-toml-value` for a word that is no mode.
pub(crate) fn parse(rd: &Rd<'_>) -> Result<String> {
    let mode = rd.str_req("sign_in", "sign_in = \"passkeys\"")?;
    if !SIGN_IN.contains(&mode) {
        return Err(rd.fail("sdt-toml-value", "sign_in", format!("sign_in = {mode:?} is none of {}", SIGN_IN.join(", "))));
    }
    Ok(mode.to_string())
}

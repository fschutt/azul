//! Two word lists of a few hundred words, written for the tests of this crate (MIT): what an app shows in a `--sample` run, for pictures and
//! scenario files, without a download. They are no part of a published dictionary, and nothing but such a run uses them.

use crate::{build::Source, dict::Dictionary, error::SpellError};

/// The sample for the language `id` (`de_DE`, `en_US`); `None` for the others.
#[must_use]
pub fn dictionary(id: &str) -> Option<Result<Dictionary, SpellError>> {
    let (lang, aff, dic): (_, &[u8], &[u8]) = match id {
        "de_DE" => ("de_DE", include_bytes!("../tests/fixtures/de.aff"), include_bytes!("../tests/fixtures/de.dic")),
        "en_US" => ("en_US", include_bytes!("../tests/fixtures/en.aff"), include_bytes!("../tests/fixtures/en.dic")),
        _ => return None,
    };
    Some(Dictionary::build(&Source { lang, version: "sample", aff, dic }).map(|(d, _)| d))
}

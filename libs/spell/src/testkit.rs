//! What the tests share: the two small dictionaries of `tests/fixtures` and dictionaries of a few lines.

use std::time::Duration;

use crate::{build::Source, dict::Dictionary, error::SpellError, Verdict};

pub(crate) static EN_AFF: &[u8] = include_bytes!("../tests/fixtures/en.aff");
pub(crate) static EN_DIC: &[u8] = include_bytes!("../tests/fixtures/en.dic");
pub(crate) static DE_AFF: &[u8] = include_bytes!("../tests/fixtures/de.aff");
pub(crate) static DE_DIC: &[u8] = include_bytes!("../tests/fixtures/de.dic");

pub(crate) fn english() -> Dictionary {
    Dictionary::build(&Source { lang: "en_US", version: "test", aff: EN_AFF, dic: EN_DIC }).expect("the English fixture").0
}

pub(crate) fn german() -> Dictionary {
    Dictionary::build(&Source { lang: "de_DE", version: "test", aff: DE_AFF, dic: DE_DIC }).expect("the German fixture").0
}

pub(crate) fn try_tiny(aff: &str, dic: &str) -> Result<Dictionary, SpellError> {
    let aff = format!("SET UTF-8\n{aff}");
    Ok(Dictionary::build(&Source { lang: "xx", version: "1", aff: aff.as_bytes(), dic: dic.as_bytes() })?.0)
}

/// A dictionary of a few lines, in UTF-8.
pub(crate) fn tiny(aff: &str, dic: &str) -> Dictionary {
    try_tiny(aff, dic).expect("a dictionary of a few lines")
}

/// Every word of `right` is right and every word of `wrong` is wrong; the failure names all that are not.
pub(crate) fn expect(d: &Dictionary, right: &[&str], wrong: &[&str]) {
    let bad: Vec<String> = right
        .iter()
        .map(|w| (w, Verdict::Right))
        .chain(wrong.iter().map(|w| (w, Verdict::Wrong)))
        .filter(|(w, want)| d.check(w) != *want)
        .map(|(w, want)| format!("{w}: {:?}, not {want:?}", d.check(w)))
        .collect();
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Runs `f` and fails when it took longer than `most` (tests are not optimised and the build host is busy, so the caps are wide).
pub(crate) fn within<T>(most: Duration, f: impl FnOnce() -> T) -> T {
    let start = azul_storage::testing::Worked::new();
    let out = f();
    assert!(start.elapsed() < most, "{:?}, the cap is {most:?}", start.elapsed());
    out
}

/// Numbers that look random and are the same in every run.
pub(crate) struct Dice(pub u64);

impl Dice {
    pub(crate) fn roll(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % below.max(1) as u64) as usize
    }
}

//! What an app says when an Office file comes in: why a file is refused, and what it has that the app does not keep.
//!
//! `azlin-office-core` finds the facts (a [`Refusal`], a [`Report`]) without any words. The sentences are here, in the kit's two
//! languages (`kit-office-*`), so the three document apps say the same thing the same way.

use azoffice::{
    open::Origin,
    package::Refusal,
    report::{Dropped, Report},
};

use crate::{
    l10n::{self, Arg},
    phrase::Phrase,
};

/// The sentence for a file the app does not open, as a phrase a worker thread hands to the window (the window says it in its language).
#[must_use]
pub fn refusal_phrase(refusal: &Refusal) -> Phrase {
    refusal.args().into_iter().fold(Phrase::new(refusal.key()), |phrase, (name, value)| phrase.arg(name, value))
}

/// The sentence for a file the app does not open.
#[must_use]
pub fn refusal(refusal: &Refusal) -> String {
    let args = refusal.args();
    let args: Vec<(&str, Arg)> = args.iter().map(|(name, value)| (*name, Arg::from(value.as_str()))).collect();
    l10n::t_args(refusal.key(), &args)
}

/// One lost feature as words: "3 comments".
fn feature(d: &Dropped) -> String {
    l10n::t_args(d.feature.key(), &[("count", Arg::from(d.count))])
}

/// The sentence that lists what the file has and the app does not keep; `None` when nothing is lost.
#[must_use]
pub fn lost(report: &Report) -> Option<String> {
    if report.is_empty() {
        return None;
    }
    let list = report.dropped.iter().map(feature).collect::<Vec<_>>().join(", ");
    Some(l10n::t_args("kit-office-lost-intro", &[("list", Arg::from(list.as_str()))]))
}

/// The sentence for a file that has more paragraphs than the app opens: the first `max` were opened and `count` were left out.
#[must_use]
pub fn cut(count: usize, max: usize) -> String {
    l10n::t_args("kit-office-cut", &[("count", Arg::from(count)), ("max", Arg::from(max))])
}

/// The sentence for a file in an old binary format (`.doc`, `.xls`, `.ppt`), which was read through a conversion.
#[must_use]
pub fn legacy_note() -> String {
    l10n::t("kit-office-legacy-note")
}

/// The sentence for a file whose end is missing (a download or a copy stopped early), opened as far as it could be read.
#[must_use]
pub fn recovered_note() -> String {
    l10n::t("kit-office-recovered-note")
}

/// The sentence for how a file was read when it was not opened as it is: through a conversion (an old binary file) or from the parts that
/// are in it (its end is missing). `None` for a file that is a package as it came.
#[must_use]
pub fn origin_note(origin: Origin) -> Option<String> {
    match origin {
        Origin::Legacy => Some(legacy_note()),
        Origin::Recovered => Some(recovered_note()),
        Origin::Package | Origin::Decrypted | Origin::Renamed => None,
    }
}

/// The sentence for what a file has that the app does not show, when a save keeps it in the file: `None` when the file has nothing of that.
#[must_use]
pub fn lost_kept(report: &Report) -> Option<String> {
    if report.is_empty() {
        return None;
    }
    let list = report.dropped.iter().map(feature).collect::<Vec<_>>().join(", ");
    Some(l10n::t_args("kit-office-kept-intro", &[("list", Arg::from(list.as_str()))]))
}

#[cfg(test)]
#[path = "office_test.rs"]
mod office_test;

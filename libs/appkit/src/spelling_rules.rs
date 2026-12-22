//! What the spelling of the apps decides, as plain data: which languages are used, when a typed word is looked at, how a size is said.

use std::time::Duration;

/// The setting that turns the check on (`true` without a value).
pub const KEY_ON: &str = "spell_check";
/// The setting with the language: an id of the catalog (`de_DE`), or nothing for every installed one.
pub const KEY_LANGUAGE: &str = "spell_language";

/// The first look after a change: the DOM may have been built again, and the marks go where the text went.
pub const SOON: Duration = Duration::from_millis(60);
/// Looks after that, while something is left to do.
pub const LOOK: Duration = Duration::from_millis(200);
/// The word at the caret is judged when nothing was typed for this long.
pub const PAUSE: Duration = Duration::from_millis(900);

/// The installed dictionaries in the order they are asked: the chosen one alone, or all of them, the one of the window's language first.
#[must_use]
pub fn order(installed: &[&'static str], chosen: Option<&str>, locale: &str) -> Vec<&'static str> {
    if let Some(one) = chosen.and_then(|c| installed.iter().find(|id| **id == c)) {
        return vec![*one];
    }
    let locale = locale.replace('-', "_").to_lowercase();
    let near = |id: &str| {
        let id = id.to_lowercase();
        if id == locale {
            0
        } else if id.split('_').next() == locale.split('_').next() {
            1
        } else {
            2
        }
    };
    let mut out = installed.to_vec();
    // stable: the catalog's order between equals
    out.sort_by_key(|id| near(id));
    // one English at a time: a word of the other one would be right in a text of this one
    let mut seen: Vec<&str> = Vec::new();
    out.retain(|id| {
        let language = id.split('_').next().unwrap_or(id);
        let new = !seen.contains(&language);
        if new {
            seen.push(language);
        }
        new
    });
    out
}

/// What the timer does now: it looks with the word at the caret left out, looks at everything, waits, or ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Due {
    Typing,
    All,
    Wait,
    End,
}

/// `moved`: a change was not followed yet. `open`: the word at the caret was left out. `rest`: a text is not judged to its end. `quiet`: since the last key.
#[must_use]
pub fn due(moved: bool, open: bool, rest: bool, quiet: Duration) -> Due {
    if moved {
        Due::Typing
    } else if open && quiet >= PAUSE {
        Due::All
    } else if rest {
        if open {
            Due::Typing
        } else {
            Due::All
        }
    } else if open {
        Due::Wait
    } else {
        Due::End
    }
}

/// A size with one decimal in megabytes below ten, else whole: the number and the key of its unit.
#[must_use]
pub fn size(bytes: u64) -> (String, &'static str) {
    const KB: u64 = 1_000;
    const MB: u64 = 1_000_000;
    if bytes >= 10 * MB {
        (((bytes + MB / 2) / MB).to_string(), "ai-unit-mb")
    } else if bytes >= MB {
        let tenths = (bytes + MB / 20) / (MB / 10);
        (format!("{}.{}", tenths / 10, tenths % 10), "ai-unit-mb")
    } else {
        ((bytes.div_ceil(KB)).to_string(), "ai-unit-kb")
    }
}

#[cfg(test)]
#[path = "spelling_rules_test.rs"]
mod spelling_rules_test;

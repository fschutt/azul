//! The name of a file, made of a text that a person typed or that somebody sent.
//!
//! An app writes files under names that it did not choose: the title of a note, the attachment of a mail. [`FileName`] is the one way
//! from such a text to a name that every system takes and that shows what the file is:
//!
//! - one name and no path: `../../.ssh/authorized_keys` is `authorized_keys`;
//! - no letters that hide or turn others: `invoice\u{202e}fdp.exe` reads as `invoiceexe.pdf` in a list, and is `invoicefdp.exe` here;
//! - no dot at the start, which hides a file, and no dot or blank at the end, which Windows drops;
//! - no device of Windows: `CON.txt` is `_CON.txt`;
//! - at most [`FileName::LONGEST`] characters, with the ending kept, because the ending says what opens the file.
//!
//! A folder that has the name already makes ` (2)` of it, so a name leaves room for that.

use std::{fmt, path::Path};

/// A name for one file, without a folder.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileName(String);

impl FileName {
    /// The most characters of a name.
    pub const LONGEST: usize = 120;

    /// The name that somebody else gave a file, for example the attachment of a mail. A path counts with its last part.
    /// `fallback` is the name where nothing is left.
    #[must_use]
    pub fn received(name: &str, fallback: &str) -> Self {
        let last = name
            .trim_end_matches(['/', '\\'])
            .rsplit(['/', '\\'])
            .next();
        Self::whole(last.unwrap_or_default(), fallback)
    }

    /// A text that is one name with its ending: `Plan A/B.txt` is `Plan A_B.txt`. `fallback` is the name where nothing is left.
    #[must_use]
    pub fn whole(text: &str, fallback: &str) -> Self {
        Self(
            clean(text)
                .or_else(|| clean(fallback))
                .unwrap_or_else(|| String::from("file")),
        )
    }

    /// The name of a file that is written from something with a title: `Q1/Q2` and `pdf` give `Q1_Q2.pdf`. `fallback` stands for a
    /// title with nothing left.
    #[must_use]
    pub fn of_title(title: &str, fallback: &str, ending: &str) -> Self {
        let stem = Self::whole(title, fallback).0;
        let room = Self::LONGEST.saturating_sub(ending.chars().count() + 1);
        let stem: String = stem.chars().take(room).collect();
        Self::whole(&format!("{}.{ending}", stem.trim_end()), fallback)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for FileName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<Path> for FileName {
    fn as_ref(&self) -> &Path {
        Path::new(&self.0)
    }
}

impl From<FileName> for String {
    fn from(name: FileName) -> Self {
        name.0
    }
}

/// A letter that shows nothing, or that turns the direction of the ones after it. `azlin_lookalike::is_invisible` has the same list for
/// the text of a mail.
fn hides(c: char) -> bool {
    matches!(u32::from(c),
        0x00AD | 0x034F | 0x061C | 0x115F | 0x1160 | 0x17B4 | 0x17B5 | 0x180B..=0x180F | 0x200B..=0x200F | 0x202A..=0x202E
        | 0x2060..=0x206F | 0x3164 | 0xFE00..=0xFE0F | 0xFEFF | 0xFFA0 | 0xE0000..=0xE0FFF)
}

fn clean(text: &str) -> Option<String> {
    let shown: String = text
        .chars()
        .filter(|c| !hides(*c))
        .map(|c| if c == '/' { '_' } else { c })
        .collect();
    let shown = shown.trim_start_matches(|c: char| c == '.' || c.is_whitespace());
    let shown = shown.trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    let too_long = shown.chars().count() > FileName::LONGEST || shown.len() > MOST_BYTES;
    let short = if too_long {
        cut(shown)
    } else {
        shown.to_string()
    };
    crate::key::safe_file_name(&short)
}

/// What a name takes on the disk at most: a disk holds 255 bytes, and ` (2)` may follow. 120 letters can be 480 bytes.
const MOST_BYTES: usize = 240;

/// The start of `name`, and its ending if that is a short one.
fn cut(name: &str) -> String {
    const LONGEST_ENDING: usize = 16;
    let ending = name
        .rsplit_once('.')
        .map(|(_, ending)| ending)
        .filter(|ending| ending.chars().count() <= LONGEST_ENDING);
    let ending = ending
        .map(|ending| format!(".{ending}"))
        .unwrap_or_default();
    let mut stem = String::new();
    for c in name
        .chars()
        .take(FileName::LONGEST - ending.chars().count())
    {
        if stem.len() + c.len_utf8() + ending.len() > MOST_BYTES {
            break;
        }
        stem.push(c);
    }
    format!("{}{ending}", stem.trim_end())
}

#[cfg(test)]
#[path = "tests/file_name.rs"]
mod tests;

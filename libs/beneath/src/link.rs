//! The text of a link that stays in its folder, whatever other links lie there.
//!
//! Each of these two links looks harmless in the folder `drive`:
//!
//! ```text
//! drive/d/up       ->  ..
//! drive/note.txt   ->  d/up/../.ssh/id_ed25519
//! ```
//!
//! Read as words, `note.txt` goes to `d/up`, one step back to `d`, and stays in `drive`. The disk reads it another way: `d/up` is a link to
//! `drive` itself, and one step back from there is the folder that holds `drive`. So the two together lead to a key of the person.
//!
//! The rule: `..` stands only in front of the first name, and at most as often as the link has folders above it. Then `..` is a step from the
//! real folder of a link and never from a place that another link chose. When all links that a stranger chose keep to it, no chain of
//! them leaves the folder. A link that the person made and that leads out is not covered: whoever makes a link of a stranger looks whether
//! the way goes through one.
//!
//! ```
//! use azlin_beneath::{InnerLink, Rel, WhyOut};
//! let at = Rel::parse("d/note.txt").unwrap();
//! assert!(InnerLink::read(&at, "../plans/june.txt").is_ok());
//! assert_eq!(InnerLink::read(&at, "up/../../secret").unwrap_err().why, WhyOut::UpAfterName);
//! assert_eq!(InnerLink::read(&at, "../../secret").unwrap_err().why, WhyOut::Climbs);
//! ```

use std::{
    ffi::{OsStr, OsString},
    fmt,
};

use crate::{
    name::System,
    rel::{self, NoRel, WhyNot},
    Rel,
};

/// The longest text of a link, in bytes: what Linux takes as a path.
pub const LONGEST_LINK: usize = 4096;

/// Why a link may lead out of its folder, or is no link that every device reads the same way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhyOut {
    /// It has no text. (`.` is one: the folder of the link.)
    Empty,
    /// It begins at the top of the disk, `/etc`.
    Absolute,
    /// It has more `..` than the link has folders above it.
    Climbs,
    /// A `..` stands behind a name. The name can be a link itself, and then nobody knows from its text where `..` leads.
    UpAfterName,
    /// One of its names is none that a path below a folder may have: `.git`, a device of Windows.
    Name(WhyNot),
    /// It has more than [`rel::MOST_NAMES`] names.
    TooDeep,
    /// It is longer than [`LONGEST_LINK`].
    TooLong,
}

/// The text of a link that may lead out of its folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoInnerLink {
    /// The text, for a message.
    pub text: String,
    pub why: WhyOut,
}

impl fmt::Display for NoInnerLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let why = match self.why {
            WhyOut::Empty => "it has no text",
            WhyOut::Absolute => "it begins at the top of the disk and not in the folder",
            WhyOut::Climbs => "it leaves the folder (\"..\")",
            WhyOut::UpAfterName => "it has a \"..\" behind a name, and that name can be a link to another place",
            WhyOut::Name(why) => return write!(f, "a link to {}", NoRel { path: self.text.clone(), why }),
            WhyOut::TooDeep => return write!(f, "a link to {}", NoRel { path: self.text.clone(), why: WhyNot::TooDeep }),
            WhyOut::TooLong => return write!(f, "a link to {:?}...: it is longer than {LONGEST_LINK} bytes", self.text),
        };
        write!(f, "a link to {:?}: {why}", self.text)
    }
}

impl std::error::Error for NoInnerLink {}

/// The text of a link that stays in the folder.
///
/// The answer belongs to the place of the link: `../x` stays inside at `a/link` and leads out at `link`. So a link that moves nearer to the
/// top is read again, and so are all links in a folder that moves there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InnerLink {
    text: OsString,
}

impl InnerLink {
    /// Reads the text of a link that is or will be at `at`. A name `.git` in it is refused, unless `at` was read with
    /// [`Rel::parse_with_git`].
    ///
    /// # Errors
    ///
    /// [`NoInnerLink`] with the first rule that the text breaks.
    pub fn read(at: &Rel, text: impl AsRef<OsStr>) -> Result<InnerLink, NoInnerLink> {
        read(at, text.as_ref(), System::here())
    }

    /// The text, as the link has it.
    #[must_use]
    pub fn text(&self) -> &OsStr {
        &self.text
    }
}

/// The names are read for `system`, so that the rules of Windows are tested on every system.
pub(crate) fn read(at: &Rel, text: &OsStr, system: System) -> Result<InnerLink, NoInnerLink> {
    // Bytes that are no text become U+FFFD here, which is neither a dot nor a slash: the parts stay the same.
    let shown = text.to_string_lossy();
    let refuse = |why| Err(NoInnerLink { text: shown.chars().take(200).collect(), why });
    let between = |c: char| c == '/' || (system == System::Windows && c == '\\');
    if shown.is_empty() {
        return refuse(WhyOut::Empty);
    }
    if text.len() > LONGEST_LINK {
        return refuse(WhyOut::TooLong);
    }
    if shown.starts_with(between) {
        return refuse(WhyOut::Absolute);
    }
    let above = at.names().len() - 1;
    let (mut up, mut names) = (0, 0);
    for part in shown.split(between) {
        match part {
            "" | "." => {}
            ".." if names > 0 => return refuse(WhyOut::UpAfterName),
            ".." if up == above => return refuse(WhyOut::Climbs),
            ".." => up += 1,
            _ if names == rel::MOST_NAMES => return refuse(WhyOut::TooDeep),
            name => {
                if let Err(no) = rel::read(OsStr::new(name), system, at.git()) {
                    return refuse(WhyOut::Name(no.why));
                }
                names += 1;
            }
        }
    }
    Ok(InnerLink { text: text.to_os_string() })
}

#[cfg(test)]
#[path = "link_test.rs"]
mod link_test;

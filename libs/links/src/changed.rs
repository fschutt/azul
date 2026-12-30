//! How often a link was changed, and the last changes that somebody sent.
//!
//! Two things go wrong when a message only says "do this":
//!
//! - **Two people change one link.** Anna shortens its date on the phone while Bob switches the
//!   password on, and one of them replaces what the other one set. So a change names the number of the
//!   link that its sender has seen, and an older number is refused with the newer one.
//! - **An answer is lost.** Anna's phone asks again. The number has gone on by her own first try, so
//!   the second one would be refused, and she would think that it was not done. So the last changes are
//!   kept with the number that they named. The same change with the same number was done already, also
//!   when Bob has changed the link in between.
//!
//! ```
//! use azlin_links::{ChangeMark, Changed, Turn};
//!
//! let mut link = Changed::first();
//! let anna = ChangeMark::from_bytes([1; 32]);
//! assert_eq!(link.turn(1, &anna), Turn::Do);
//! link.made(1, anna);
//! let bob = ChangeMark::from_bytes([2; 32]);
//! assert_eq!(link.turn(1, &bob), Turn::Behind { changed: 2 });
//! assert_eq!(link.turn(2, &bob), Turn::Do);
//! link.made(2, bob);
//! assert_eq!(link.turn(1, &anna), Turn::Already);
//! ```
//!
//! Implements planning/architecture.md section 5.12 ("Changing a link").

use core::fmt;
use std::collections::VecDeque;

/// How many changes a link remembers. A sender who hears nothing asks again within seconds, so it
/// would take 16 other changes in between to be told "somebody else was faster" instead of "it was
/// done already". He then looks at the link and sees his change in it.
///
/// Implements planning/architecture.md section 1.4 (rule 4, limits).
///
/// Caller: `Changed`.
pub const CHANGES_KEPT: usize = 16;

/// Which change it was: a hash of the message with its body. The node makes it. Two messages have the
/// same one only when they ask for the same thing.
///
/// Implements planning/architecture.md section 5.12 ("Changing a link").
///
/// Caller: `Changed::turn`, `Changed::made`; Seam: LINKS-NODE.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChangeMark([u8; 32]);

impl ChangeMark {
    /// The mark with these bytes.
    pub const fn from_bytes(bytes: [u8; 32]) -> ChangeMark {
        ChangeMark(bytes)
    }

    /// The bytes of the mark.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Debug for ChangeMark {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ChangeMark(")?;
        for byte in self.0.iter().take(4) {
            write!(f, "{byte:02x}")?;
        }
        f.write_str("..)")
    }
}

/// What happens with a change that names the number its sender has seen.
///
/// Implements planning/architecture.md section 5.12 ("Changing a link").
///
/// Caller: `Changed::turn`; Seam: LINKS-NODE.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    /// He has seen the link as it is: the change is made.
    Do,
    /// This change was made before. The sender did not get the answer.
    Already,
    /// Somebody else has changed the link since. He looks at it and decides again.
    Behind {
        /// The number of the link now.
        changed: u64,
    },
}

/// One change that was made.
///
/// Implements planning/architecture.md section 5.12 ("Changing a link").
///
/// Caller: `Changed::kept`, `Changed::from_kept`; Seam: LINKS-NODE (it stores them with the link).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Made {
    /// The number that the sender had seen.
    pub seen: u64,
    /// Which change it was.
    pub mark: ChangeMark,
}

/// Why stored changes are none.
///
/// Implements planning/architecture.md section 1.4 (rule 4, limits).
///
/// Caller: `Changed::from_kept`; Seam: LINKS-NODE (a damaged row).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ChangedError {
    /// A link begins with the number 1.
    #[error("the number of a link is at least 1")]
    Zero,
    /// More changes than a link remembers.
    #[error("a link remembers {} changes, not {kept}", CHANGES_KEPT)]
    TooMany {
        /// How many there were.
        kept: usize,
    },
    /// A change that somebody made after having seen a number that the link never had.
    #[error("a change names a number that the link has not reached")]
    FromLater,
}

/// The number of a link and its last changes.
///
/// Implements planning/architecture.md section 5.12 ("Changing a link").
///
/// Caller: LINKS-NODE (it keeps one beside each `LinkRecord`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changed {
    number: u64,
    /// The oldest first, at most [`CHANGES_KEPT`].
    kept: VecDeque<Made>,
}

impl Changed {
    /// A link that was just made: number 1, no change yet.
    pub fn first() -> Changed {
        Changed {
            number: 1,
            kept: VecDeque::new(),
        }
    }

    /// Reads it back from a row, the oldest change first.
    pub fn from_kept(number: u64, kept: Vec<Made>) -> Result<Changed, ChangedError> {
        if number == 0 {
            return Err(ChangedError::Zero);
        }
        if kept.len() > CHANGES_KEPT {
            return Err(ChangedError::TooMany { kept: kept.len() });
        }
        if kept.iter().any(|made| made.seen >= number) {
            return Err(ChangedError::FromLater);
        }
        Ok(Changed {
            number,
            kept: kept.into(),
        })
    }

    /// The number of the link now.
    pub const fn number(&self) -> u64 {
        self.number
    }

    /// The last changes, the oldest first.
    pub fn kept(&self) -> impl Iterator<Item = &Made> {
        self.kept.iter()
    }

    /// Whether a change is made, was made already, or comes from somebody who has not seen the newest
    /// state. "Already" is asked first: after a change was made, its sender still names the number
    /// from before.
    pub fn turn(&self, seen: u64, mark: &ChangeMark) -> Turn {
        let before = self
            .kept
            .iter()
            .any(|made| made.seen == seen && made.mark == *mark);
        if before && !azlin_seams::mutant!("links_change_twice_refused") {
            return Turn::Already;
        }
        if seen == self.number || azlin_seams::mutant!("links_change_over_a_newer_one") {
            Turn::Do
        } else {
            Turn::Behind {
                changed: self.number,
            }
        }
    }

    /// Counts a change that somebody sent and that was made.
    pub fn made(&mut self, seen: u64, mark: ChangeMark) {
        while self.kept.len() >= CHANGES_KEPT {
            self.kept.pop_front();
        }
        self.raise();
        self.kept.push_back(Made { seen, mark });
    }

    /// Counts a change that no message of a person asked for: reports paused the link, or the operator.
    pub fn raise(&mut self) {
        // 2^64 changes are out of reach: the number stands still there and does not begin again
        self.number = self.number.saturating_add(1);
    }
}

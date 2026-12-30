//! Which spaces of an erased account stay, and until when (planning/architecture.md section 5.17 step 3, section 5.8 "Locks").
//!
//! Two things keep a space, because a law asks for them and the wish of the owner does not end them:
//!
//! - a **legal hold**, on the space or on something in it. It has no end of its own, so the group looks again every day.
//! - a **compliance lock** on an object that has not run out. Its end is known.
//!
//! A governance lock keeps no space: those who signed the deletion may also end such a lock.
//!
//! The whole space stays, not only the locked file. A pack without the list of files that names it cannot be read, and then the hold would be
//! worth little.
//!
//! Example: a company deletes its account on 1 March. A lawyer has put a hold on the space "Contracts". All other spaces go on 15 March.
//! "Contracts" can still be read by those who could read it before. In June the hold ends, and a day later the space goes, and with it the
//! rest of the account.

use azlin_keys::Span;
use azlin_regbase::{LeaderTime, SpaceId};
use azlin_sync_node::LockKind;

/// A hold does not say when it ends, so a space under one is looked at once a day (est.).
pub const HOLD_LOOK: Span = Span::days(1);

/// Whether somebody has to keep something of the space for a court or an authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// No hold is left.
    None,
    /// There is one, on the space or on an object in it.
    Stands,
}

/// A lock on an object or on a head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LockSeen {
    /// Who may end it early.
    pub kind: LockKind,
    /// Its end.
    pub until: LeaderTime,
}

/// The longest mark: a name of a repository has 255 bytes, and the store writes its kind and the space in front.
const MARK_MOST: usize = 512;

/// A place in the rows of a space. Only the store that gave it can read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark(Vec<u8>);

/// A mark has 1 to 512 bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("a mark of {0} bytes")]
pub struct MarkTooLong(pub usize);

impl Mark {
    /// The bytes that the store needs to find the place again.
    ///
    /// # Errors
    ///
    /// [`MarkTooLong`], for an empty one too.
    pub fn new(bytes: Vec<u8>) -> Result<Mark, MarkTooLong> {
        if bytes.is_empty() || bytes.len() > MARK_MOST {
            return Err(MarkTooLong(bytes.len()));
        }
        Ok(Mark(bytes))
    }

    /// The bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

/// Whether the store has more.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    /// The next page begins here.
    From(Mark),
    /// It was the last page.
    End,
}

/// Some rows of a space, and the locks in them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockPage {
    /// How many rows the store read for it, those without a lock too.
    pub read: u32,
    /// The locks, also those that have run out.
    pub locks: Vec<LockSeen>,
    /// Where it goes on.
    pub next: Next,
}

/// Why a space stays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeptWhy {
    /// A legal hold.
    Hold,
    /// A compliance lock, and this is the end of the last one.
    LockedUntil(LeaderTime),
}

/// A space that stays for now. The admins see this row, and it is the only thing that lets a space of an erased account be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kept {
    /// The space.
    pub space: SpaceId,
    /// Why.
    pub why: KeptWhy,
    /// When the group looks at it again.
    pub look_again: LeaderTime,
}

impl Kept {
    /// A space under a hold.
    #[must_use]
    pub fn by_hold(space: SpaceId, now: LeaderTime) -> Kept {
        Kept {
            space,
            why: KeptWhy::Hold,
            // At the end of all time it is looked at in every step. That costs a little and keeps the space.
            look_again: now.checked_add(HOLD_LOOK).unwrap_or(now),
        }
    }

    /// A space with a lock that ends at `until`.
    #[must_use]
    pub const fn by_lock(space: SpaceId, until: LeaderTime) -> Kept {
        Kept {
            space,
            why: KeptWhy::LockedUntil(until),
            look_again: until,
        }
    }
}

/// The latest end of a compliance lock, of those seen so far and those in `locks` that have not run out at `now`.
#[must_use]
pub(crate) fn latest(
    so_far: Option<LeaderTime>,
    locks: &[LockSeen],
    now: LeaderTime,
) -> Option<LeaderTime> {
    let ends = locks.iter().filter_map(|lock| match lock.kind {
        LockKind::Compliance if lock.until > now => Some(lock.until),
        LockKind::Compliance | LockKind::Governance => None,
    });
    ends.chain(so_far.filter(|end| *end > now)).max()
}

#[cfg(test)]
#[path = "spaces_test.rs"]
mod tests;

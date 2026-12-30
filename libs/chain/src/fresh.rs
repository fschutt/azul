//! What a document of the metadata group is good for: its signature was checked ([`Proven`]), and it was signed a
//! moment ago ([`Fresh`]) (planning/architecture.md section 5.9 "a device wraps a key only after it holds a
//! head that the metadata group signed at most 10 minutes before").
//!
//! An example. Anna's laptop makes a new key for the team. A server shows it the head of yesterday, in which Bob
//! is still there. The head is signed and right, and it is old. So the function that wraps the key takes a
//! `Fresh<TeamHead>`, and nobody can forget to ask for the age.

use core::ops::Deref;

use azlin_seams::{mutant, Span};

use crate::signed::Document;
use crate::signed_time::{AskAgain, GroupTime, Running};

/// How old a signed head may be when somebody decides something by it, for example gives a key to a member. And
/// how far it may lie ahead: more than that is a clock that is wrong.
///
/// Implements planning/architecture.md section 5.9 (a head that the metadata group signed at most 10 minutes
/// before).
///
/// Caller: `Proven::fresh`.
pub const HEAD_AGE_MOST: Span = Span::minutes(10);

/// What a document says, after its signature was checked. Only the `check` of a [`crate::Signed`] makes one.
///
/// Implements planning/architecture.md section 5.9 (what a device checks before it believes a head).
///
/// Caller: the client, which reads the fields through it; `Proven::fresh`.
#[derive(Debug, PartialEq, Eq)]
pub struct Proven<'a, T>(&'a T);

/// A document that the metadata group signed a moment ago. Only [`Proven::fresh`] makes one. Whatever gives a key
/// to somebody, names the end of a log or believes "there is nothing yet" takes this type.
///
/// Implements planning/architecture.md section 5.9 (at most 10 minutes before).
///
/// Caller: the client, before it wraps a key, makes a new key for a space, or begins with an empty folder.
#[derive(Debug, PartialEq, Eq)]
pub struct Fresh<'a, T>(&'a T);

/// Why nobody decides anything by a document whose signature is right.
///
/// Implements planning/architecture.md section 5.9 (at most 10 minutes before).
///
/// Caller: `Proven::fresh`; the client asks again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub enum NotFresh {
    /// Nobody knows how late it is. The device asks for the time first. "Cannot tell yet whether this is the newest",
    /// and never "nothing new".
    #[error("{0}: ask for the time first")]
    AskAgain(#[from] AskAgain),
    /// It is older than [`HEAD_AGE_MOST`]. That proves no lie: an answer can be held up on its way. The device
    /// asks for the document again.
    #[error("it was signed {by:?} ago")]
    TooOld {
        /// How old it is.
        by: Span,
    },
    /// It was signed more than [`HEAD_AGE_MOST`] after the time that this device knows. The device asks for the
    /// time first, because its own clock may have stood still, and then looks again. When it stays so, a clock of
    /// the servers was wrong, and the document counts for nothing. Otherwise a head of the year 2030 would be new
    /// until then.
    #[error("it was signed {by:?} after the time that is known here: ask for the time first")]
    Ahead {
        /// How far it lies ahead.
        by: Span,
    },
}

impl<'a, T: Document> Proven<'a, T> {
    /// Only for a document whose signature was checked.
    pub(crate) fn of(says: &'a T) -> Proven<'a, T> {
        Proven(says)
    }

    /// The document, when it was signed a moment ago. `time` is the one of the metadata group that signs for this
    /// account, and `now` a new reading of the clock.
    ///
    /// # Errors
    ///
    /// [`NotFresh`].
    pub fn fresh(self, time: &GroupTime, now: Running) -> Result<Fresh<'a, T>, NotFresh> {
        let signed = self.0.signed_at();
        let now = time.at(now)?;
        let age = now.elapsed_since(signed);
        let ahead = signed.elapsed_since(now);
        match (age, ahead) {
            (Some(by), _) if by > HEAD_AGE_MOST && !mutant!("chain_fresh_old_head_accepted") => {
                Err(NotFresh::TooOld { by })
            }
            (_, Some(by)) if by > HEAD_AGE_MOST && !mutant!("chain_fresh_future_head_accepted") => {
                Err(NotFresh::Ahead { by })
            }
            (Some(_) | None, Some(_) | None) => Ok(Fresh(self.0)),
        }
    }
}

impl<'a, T> Proven<'a, T> {
    /// What the document says.
    pub fn says(self) -> &'a T {
        self.0
    }
}

impl<'a, T> Fresh<'a, T> {
    /// What the document says.
    pub fn says(self) -> &'a T {
        self.0
    }
}

impl<T> Clone for Proven<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Proven<'_, T> {}

impl<T> Clone for Fresh<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Fresh<'_, T> {}

impl<T> Deref for Proven<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.0
    }
}

impl<T> Deref for Fresh<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.0
    }
}

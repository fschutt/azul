//! What goes out over a link, and when somebody has had all of it.
//!
//! A link can show ten thousand files. A visitor asks for one after the other, and for a large one piece by piece, so no question alone is "a
//! download". A download is complete when one visitor has had the last byte of each thing that the link shows, in whatever order he asks.
//!
//! An example. A link for one download shows two photos. Carl gets the first one, his train goes into a tunnel, and behind it he gets the second
//! one. With its last byte the link is used, and nobody opens it any more.
//!
//! Who has had what is in the memory of the leader. These functions say what a piece means for a link.

use azlin_links::resolve::over;
use azlin_links::PublicLinkId;
use azlin_regbase::{AccountId, LeaderTime, ObjectName};
use azlin_seams::ByteCount;
use azlin_wire::values::{Setting, Switch};
use azlin_wire::verbs::PartOfObject;

use super::look::{record_of, under_id, used, UnderId};
use crate::dispatch::team_log::TeamStates;
use crate::error::StoreError;
use crate::share_rows::LinkNow;
use crate::store::RegistryRead;

/// Some bytes of an object, on their way to a visitor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub object: ObjectName,
    /// The first byte.
    pub from: ByteCount,
    /// The byte behind the last one.
    pub to: ByteCount,
    /// How many bytes the object has.
    pub whole: ByteCount,
}

/// Whether a link opens for a number of downloads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Downloads {
    /// For one, or for as many as its maker has set.
    Numbered,
    AsManyAsCome,
}

/// How much may still go out over a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub downloads: Downloads,
    /// So many bytes. `None`: its maker has set no limit.
    pub bytes: Option<ByteCount>,
}

/// Whether the leader hears of a piece before it goes out, or after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Told {
    /// He can say no to it.
    Before,
    After,
}

impl Limits {
    fn of(row: &LinkNow, served: ByteCount) -> Limits {
        let options = &row.what.header().options;
        let numbered =
            options.one_time == Switch::On || matches!(&options.most_downloads, Setting::Is(_));
        Limits {
            downloads: if numbered {
                Downloads::Numbered
            } else {
                Downloads::AsManyAsCome
            },
            bytes: match &options.most_bytes {
                Setting::Is(most) => Some(ByteCount::new(most.get()).saturating_sub(served)),
                Setting::Unset => None,
            },
        }
    }

    #[must_use]
    pub const fn told(&self) -> Told {
        match (self.downloads, self.bytes) {
            (Downloads::AsManyAsCome, None) => Told::After,
            (Downloads::Numbered, _) | (Downloads::AsManyAsCome, Some(_)) => Told::Before,
        }
    }
}

/// Whether a link still opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stands {
    Open,
    /// It was ended or paused, or its last day is over. Whoever is in the middle of a large file gets no more of it.
    Shut,
}

/// What a piece means for a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shows {
    pub limits: Limits,
    pub stands: Stands,
    /// The number of its last change. After one it can show other things.
    pub changed: u64,
    /// How many things the link shows.
    pub things: usize,
    /// The ones whose last byte is in the piece, by their place in the list of the link.
    pub ends: Vec<usize>,
}

fn found<R: RegistryRead + ?Sized>(
    view: &R,
    account: &AccountId,
    link: &PublicLinkId,
) -> Result<Option<(Box<LinkNow>, Limits)>, StoreError> {
    let Some(UnderId::Link(row)) = under_id(view, account, link)? else {
        return Ok(None);
    };
    let limits = Limits::of(&row, used(view, account, link)?.bytes_served);
    Ok(Some((row, limits)))
}

/// How much may still go out over a link. `None`: it is not there, or it has got a new key.
///
/// # Errors
/// The store did not answer, or the row is damaged.
pub fn limits<R: RegistryRead + ?Sized>(
    view: &R,
    account: &AccountId,
    link: &PublicLinkId,
) -> Result<Option<Limits>, StoreError> {
    Ok(found(view, account, link)?.map(|(_, limits)| limits))
}

/// What a piece means for the link over which it goes out. `None`: see [`limits`].
///
/// # Errors
/// The store did not answer, or the row is damaged.
pub fn shows<R: RegistryRead + ?Sized>(
    view: &R,
    teams: &dyn TeamStates,
    account: &AccountId,
    link: &PublicLinkId,
    piece: &Piece,
    now: LeaderTime,
) -> Result<Option<Shows>, StoreError> {
    let Some((row, limits)) = found(view, account, link)? else {
        return Ok(None);
    };
    let record = record_of(view, teams, account, &row, now)?;
    let (things, ends) = piece.ends(&row);
    Ok(Some(Shows {
        limits,
        stands: if record.is_paused() || over(&record, now).is_some() {
            Stands::Shut
        } else {
            Stands::Open
        },
        changed: row.changed.number(),
        things,
        ends,
    }))
}

impl Piece {
    /// How many things the link shows, and the ones whose last byte is in this piece.
    fn ends(&self, row: &LinkNow) -> (usize, Vec<usize>) {
        let what = row.what.header();
        let grants = row.parts.header().grants.as_slice();
        if grants.is_empty() {
            // it shows its own list and no more
            let whole = what.manifest == self.object && self.has_the_end_of(&PartOfObject::Whole);
            return (1, whole.then_some(0).into_iter().collect());
        }
        let ends = grants.iter().enumerate().filter_map(|(n, grant)| {
            (grant.object == self.object && self.has_the_end_of(&grant.part)).then_some(n)
        });
        (grants.len(), ends.collect())
    }

    fn has_the_end_of(&self, part: &PartOfObject) -> bool {
        let whole = self.whole.get();
        let end = match part {
            PartOfObject::Whole => whole,
            PartOfObject::Bytes { from, count } => {
                from.get().saturating_add(count.get()).min(whole)
            }
        };
        self.from.get() < end && end <= self.to.get()
    }
}

#[cfg(test)]
#[path = "sent_test.rs"]
mod tests;

//! What an entry says about the ones before it, and what that means on the way back along a log.
//!
//! Every way back goes by these rules: that of a device from the newest entry to its own ([`crate::Walk`]), the search for what two histories
//! have in common ([`crate::Parting`]), the look back of a new device ([`crate::LookBack`]), the search for the authors of the versions
//! ([`crate::Origins`]) and the one for a new key ([`crate::to_name`]).
//!
//! # One bad entry stops nobody else
//!
//! Example: Eve is an editor. Her entry 101 has a signature that is wrong. Every device refuses it, and with it everything that stands on
//! it. So Anna's laptop makes entry 102, which sets the files back to entry 100 ([`crate::Kind::SetBack`]). It stands on 101, because the
//! storage knows no other head, and it names 100.
//!
//! From 102 two ways lead back. One goes through the entry before it, to 101. The entries on that way are **aside** as far as nothing else
//! names them: they lie between 102 and the entry whose files count again. When one of them is bad, or nobody can judge it, it is left out
//! ([`LeftOut`]), and what it says about the ones before it is not followed. The other way goes to 100 directly.
//!
//! An entry that is aside and good belongs to the log like any other one. Example: Anna does not like what Carl has changed with entry
//! 104, and sets the files back to 103. A device that stands on 104 finds it aside and goes on from there.
//!
//! As the numbers fall on the way back, whatever names an entry was read before it. So it is known by then whether something names it that
//! is not aside itself.
//!
//! # Two ways to name an entry
//!
//! The one that an entry has **before** it is the one that the head pointed to: the storage has compared the two when it took the entry, and
//! each reader compares them again ([`crate::Replaced`]). An entry to which the files are set back, and the one at which the list of a
//! checkpoint begins, are only the word of the author. So when both name the same entry, its place in the storage comes from the first
//! ([`one_more`]). When the word of an author does not fit the entry, his own entry is the false one, and not the one that he names.

use azlin_known::Read;
use azlin_regbase::LeaderTime;
use azlin_seams::RestoreEpoch;

use crate::body::{Author, Body, FilesRoot, Kind, Position};
use crate::check::{check_named, Ahead, Checked, Contradiction, NotTaken, Refusal};
use crate::names::{EntryNumber, EntryRef, UpTo};
use crate::places;
use crate::space::Space;

/// An entry on the way that somebody has set the files back over, and why it is no part of the log. The person gets to see it, with the
/// name in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LeftOut {
    /// The entry.
    pub entry: EntryRef,
    /// What is wrong with it, or why nobody can say.
    pub why: NotTaken,
}

/// What an entry says about itself, as far as it counts for the ones around it.
#[derive(Clone, Copy)]
pub(crate) struct Facts {
    entry: EntryRef,
    position: Position,
    restore_epoch: RestoreEpoch,
    /// The files; `None` for the last entry of a device, whose note does not have them.
    root: Option<FilesRoot>,
    /// Whether all places that it names are in the lists of today. Those of an entry from before a restore may be gone, and then its position
    /// says nothing.
    is_there: bool,
}

impl Facts {
    pub(crate) fn of(entry: &Checked, space: &Space<'_>) -> Facts {
        let body = entry.body();
        Facts {
            root: Some(body.root),
            ..Facts::noted(
                entry.entry(),
                &body.author,
                body.position,
                body.restore_epoch,
                space,
            )
        }
    }

    /// The same from the note of a device.
    pub(crate) fn noted(
        entry: &EntryRef,
        author: &Author,
        position: Position,
        restore_epoch: RestoreEpoch,
        space: &Space<'_>,
    ) -> Facts {
        Facts {
            entry: *entry,
            position,
            restore_epoch,
            root: None,
            is_there: places::all_there(space, author, &position),
        }
    }

    const fn number(&self) -> EntryNumber {
        self.entry.number()
    }
}

/// How a later entry names an earlier one.
#[derive(Clone, Copy)]
enum Named {
    /// As the entry before it.
    Before { with_a_gap: bool },
    /// As the entry before it, whose files it leaves as they are.
    BeforeWithItsFiles { with_a_gap: bool },
    /// In the list of a checkpoint. What lies in between was checked by the one who made the checkpoint.
    InAList {
        /// The entry that the restore of the checkpoint's epoch names, when the list does not have it.
        misses: Option<UpTo>,
    },
    /// As the one whose files count again.
    SetBackTo,
}

/// What a later entry says about one before it.
#[derive(Clone, Copy)]
pub(crate) struct Link {
    later: Facts,
    /// The entry that it names.
    names: EntryRef,
    named: Named,
    /// The later entry is aside itself.
    from_aside: bool,
    /// The later entry has set the files back over this one, or is aside.
    aside: bool,
    /// What the later entry says about this one without a look into it.
    ahead: Ahead,
}

impl Link {
    /// Whether nothing depends on this one: the later entry has set the files back over it.
    pub(crate) const fn is_aside(&self) -> bool {
        self.aside
    }

    /// Whether the later entry sets the files back to this one.
    pub(crate) const fn sets_back_to_it(&self) -> bool {
        matches!(self.named, Named::SetBackTo)
    }

    /// The later entry, and the files that it has.
    pub(crate) const fn later(&self) -> (EntryNumber, Option<FilesRoot>) {
        (self.later.number(), self.later.root)
    }

    /// Whether the later entry stands directly on this one.
    const fn stands_on_it(&self) -> bool {
        match self.named {
            Named::Before { .. } | Named::BeforeWithItsFiles { .. } => true,
            Named::InAList { .. } | Named::SetBackTo => false,
        }
    }

    /// The later entry names one that is not in the log.
    const fn names_a_stranger(&self) -> Refusal {
        Refusal::NotInItsHistory {
            number: self.later.number(),
            to: self.names.number(),
        }
    }

    /// What may never go down along a log has not gone down, the numbers leave a gap exactly where the storage was restored, and the files
    /// are the same where the later entry says so.
    pub(crate) fn fits(&self, earlier: &Facts) -> Result<(), Refusal> {
        let later = &self.later;
        if self.names != earlier.entry {
            return Err(self.names_a_stranger());
        }
        self.reaches(earlier)?;
        if later.restore_epoch < earlier.restore_epoch {
            return Err(Refusal::RestoreEpochFell {
                number: later.number(),
                before: earlier.restore_epoch,
            });
        }
        let restored = later.restore_epoch > earlier.restore_epoch;
        match self.named {
            Named::Before { with_a_gap } | Named::BeforeWithItsFiles { with_a_gap }
                if with_a_gap != restored =>
            {
                Err(Refusal::Numbers {
                    before: earlier.number().get(),
                    number: later.number(),
                })
            }
            // Between the two the storage was set back. The entries after that go on from the one that the restore names, so an honest list
            // has it.
            Named::InAList {
                misses: Some(set_back_to),
            } if restored => Err(Refusal::NotOnTheRestored {
                number: later.number(),
                epoch: later.restore_epoch,
                set_back_to,
            }),
            Named::BeforeWithItsFiles { .. } | Named::SetBackTo => self.has_its_files(earlier),
            Named::Before { .. } | Named::InAList { .. } => Ok(()),
        }
    }

    /// The author of the later entry had read the lists at least as far as the one of the earlier.
    ///
    /// This is asked of every entry that a good one names directly, also of one that it sets the files back over. Otherwise somebody who was
    /// taken out could name an old place and step over the entry of somebody who had read on.
    fn reaches(&self, earlier: &Facts) -> Result<(), Refusal> {
        let later = &self.later;
        if later.is_there && earlier.is_there && !later.position.reaches(&earlier.position) {
            return Err(Refusal::PositionFell {
                number: later.number(),
                named: later.position,
                before: earlier.position,
            });
        }
        Ok(())
    }

    fn has_its_files(&self, earlier: &Facts) -> Result<(), Refusal> {
        match (self.later.root, earlier.root) {
            (Some(files), Some(like)) if files != like => Err(Refusal::OtherFiles {
                number: self.later.number(),
                like: earlier.number(),
            }),
            (Some(_), Some(_)) | (None, _) | (_, None) => Ok(()),
        }
    }
}

/// Notes one more that names an entry. Where it lies comes from the first that stands on it.
pub(crate) fn one_more(entry: &mut EntryRef, links: &mut Vec<Link>, link: Link) {
    if link.stands_on_it() && !links.iter().any(Link::stands_on_it) {
        *entry = link.names;
    }
    links.push(link);
}

/// Whether an entry is aside, by what the later ones say about it. The entry from which a way begins has nothing after it.
pub(crate) fn all_aside(links: &[Link]) -> bool {
    !links.is_empty() && links.iter().all(Link::is_aside)
}

/// What is known of an entry before it is read.
pub(crate) fn ahead(links: &[Link]) -> Ahead {
    Ahead {
        vouched: links.iter().any(|link| link.ahead.vouched),
        since: links.iter().filter_map(|link| link.ahead.since).min(),
    }
}

/// Whether a good entry fits what the later ones say about it. One that is aside may contradict the others that are.
pub(crate) fn all_fit(links: &[Link], entry: &Facts) -> Result<(), Refusal> {
    for link in links {
        if !link.aside {
            link.fits(entry)?;
        } else if !link.from_aside {
            link.reaches(entry)?;
        }
    }
    if !all_aside(links) {
        return Ok(());
    }
    let mut first = None;
    for link in links {
        match link.fits(entry) {
            Ok(()) => return Ok(()),
            Err(why) => first = first.or(Some(why)),
        }
    }
    first.map_or(Ok(()), Err)
}

/// An entry on the way back.
pub(crate) enum OnTheWay {
    /// It belongs to the log.
    Taken(Checked),
    /// It is aside, and this is wrong with it.
    LeftOut(NotTaken),
}

/// Checks an entry that later ones name.
pub(crate) fn read_named(
    opened: Read<&[u8]>,
    space: &Space<'_>,
    entry: &EntryRef,
    links: &[Link],
) -> Result<OnTheWay, NotTaken> {
    read_named_as(opened, space, entry, links, ahead(links))
}

/// The same for a way that knows more of the entry than the later ones say, for example that this device took it itself.
pub(crate) fn read_named_as(
    opened: Read<&[u8]>,
    space: &Space<'_>,
    entry: &EntryRef,
    links: &[Link],
    ahead: Ahead,
) -> Result<OnTheWay, NotTaken> {
    let aside = all_aside(links);
    let judged = check_named(opened, space, entry, ahead);
    let checked = match judged.map_err(|why| who_is_wrong(why, links)) {
        Ok(checked) => checked,
        Err(why) if aside && why.leaves_it_out() => return Ok(OnTheWay::LeftOut(why)),
        Err(why) => return Err(why),
    };
    let facts = Facts::of(&checked, space);
    match all_fit(links, &facts) {
        Ok(()) => Ok(OnTheWay::Taken(checked)),
        // It is good by itself and does not fit the one that names it. That one was good too, and has set the files back over it.
        Err(why) if aside && !is_stepped_over(links, &facts) => Ok(OnTheWay::LeftOut(why.into())),
        Err(why) => Err(why.into()),
    }
}

/// The bytes are an entry, and another one than the later ones say. When none of these stands on it, the first of them has named an entry
/// that there is not.
fn who_is_wrong(why: NotTaken, links: &[Link]) -> NotTaken {
    match links.first() {
        Some(link) if is_another(&why) && !links.iter().any(Link::stands_on_it) => {
            link.names_a_stranger().into()
        }
        Some(_) | None => why,
    }
}

/// Whether an entry was read that is not the one that somebody has named: its hash is right, and the rest of the name is not.
pub(crate) const fn is_another(why: &NotTaken) -> bool {
    matches!(
        why,
        NotTaken::Refused(
            Refusal::Contradiction(Contradiction::Number { .. } | Contradiction::Replaced { .. })
                | Refusal::OtherSpace { .. }
        )
    )
}

/// Whether a good entry sets the files back over this one and names an earlier place in the lists.
fn is_stepped_over(links: &[Link], entry: &Facts) -> bool {
    let mut direct = links.iter().filter(|link| !link.from_aside);
    direct.any(|link| link.reaches(entry).is_err())
}

/// What an entry says about one directly before it (`names`), when it does not set the files back over that one. A checkpoint says it too,
/// although the way back goes on at the start of its list.
///
/// `links` is what the later ones say about this one.
pub(crate) fn as_before(
    entry: &Checked,
    names: &EntryRef,
    space: &Space<'_>,
    links: &[Link],
) -> Link {
    let (point, body) = (entry.entry().point, entry.body());
    let from_aside = all_aside(links);
    let known = ahead(links);
    let noted: Option<LeaderTime> = space.waits.since(&point);
    Link {
        later: Facts::of(entry, space),
        names: *names,
        named: Named::Before {
            with_a_gap: body.leaves_a_gap(),
        },
        from_aside,
        aside: from_aside,
        ahead: Ahead {
            vouched: known.vouched || space.is_named(&point),
            since: known.since.into_iter().chain(noted).min(),
        },
    }
}

/// The entries from which the way back goes on, each with what this one says about it: the ones before it, the one to which it sets the files
/// back, or the start of a checkpoint's list.
///
/// `links` is what the later ones say about this one.
pub(crate) fn named_by(
    entry: &Checked,
    space: &Space<'_>,
    links: &[Link],
) -> Vec<(EntryRef, Link)> {
    let body = entry.body();
    // Everything besides the entry that it names is the same for all of them.
    let from = as_before(entry, entry.entry(), space, links);
    let link = |names: &EntryRef, named, aside, ahead| {
        let link = Link {
            names: *names,
            named,
            aside: from.from_aside || aside,
            ahead,
            ..from
        };
        (*names, link)
    };
    let ahead = from.ahead;
    let with_a_gap = body.leaves_a_gap();
    match &body.kind {
        Kind::Checkpoint { start, listed, .. } => {
            let set_back_to = space.set_back_by(body.restore_epoch);
            let misses = set_back_to.filter(|end| match end {
                UpTo::Entry(end) => start.point != *end && !listed.contains(&end.hash),
                UpTo::Nothing => true,
            });
            let ahead = Ahead {
                vouched: ahead.vouched || space.names_one_of(listed),
                ..ahead
            };
            vec![link(start, Named::InAList { misses }, false, ahead)]
        }
        Kind::SetBack { to, .. } => {
            let named = Named::Before { with_a_gap };
            let before = body.before.entries();
            let mut all: Vec<_> = before
                .map(|entry| link(entry, named, entry.point != to.point, ahead))
                .collect();
            all.push(link(to, Named::SetBackTo, false, ahead));
            all
        }
        Kind::Yes { .. } => {
            let named = Named::BeforeWithItsFiles { with_a_gap };
            let before = body.before.entries();
            before
                .map(|entry| link(entry, named, false, ahead))
                .collect()
        }
        Kind::Change { .. } | Kind::Compaction { .. } => {
            let named = Named::Before { with_a_gap };
            let before = body.before.entries();
            before
                .map(|entry| link(entry, named, false, ahead))
                .collect()
        }
    }
}

/// The entries before this one, and the one to which it sets the files back. A way that reads every entry goes by this one, also past a
/// checkpoint.
pub(crate) fn each_before(
    entry: &Checked,
    space: &Space<'_>,
    links: &[Link],
) -> Vec<(EntryRef, Link)> {
    let body = entry.body();
    match &body.kind {
        Kind::Checkpoint { .. } => {
            let before = body.before.entries();
            before
                .map(|earlier| (*earlier, as_before(entry, earlier, space, links)))
                .collect()
        }
        Kind::Change { .. } | Kind::Compaction { .. } | Kind::SetBack { .. } | Kind::Yes { .. } => {
            named_by(entry, space, links)
        }
    }
}

/// The entries that only a set back names, as the state to which it goes. Behind a checkpoint, or behind an entry up to which a device has
/// read already, nobody needs them.
pub(crate) fn only_as_a_state(links: &[Link]) -> bool {
    !links.is_empty() && links.iter().all(Link::sets_back_to_it)
}

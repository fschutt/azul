//! What the restores of the storage have left of a signed list.
//!
//! An example. The storage burns down on Friday, and the newest copy is of Thursday. The team log went up to entry 10,
//! and in the copy it ends with entry 6. On Saturday Bob gets a new phone, and that is entry 7 of the log now.
//!
//! ```text
//!  before      1 2 3 4 5 6 7 8 9 10        each entry says: written after no restore
//!  the copy    1 2 3 4 5 6
//!  Saturday    1 2 3 4 5 6 7'              entry 7' says: written after restore 1767052800
//!                          ▲
//!                          the operator has signed that the log was cut here
//! ```
//!
//! Anna's laptop has seen entry 10. A server that hides four entries looks just the same, for example one that hides that a
//! stolen phone was taken out. So the laptop asks for the record of the restore, which no server can sign. It goes back to
//! entry 6 only with that, and from there on it takes only entries that name this restore. Entries 7 to 10 of the old log do
//! not count any more, whoever shows them.
//!
//! The record names the entry at which each list was cut, with its hash. A list that it leaves out is younger than the copy:
//! nothing of it was left, and it begins anew. Somebody who opens his account in April has such a list, and his first entry
//! names the restore of March.

use std::sync::Arc;

use azlin_chain::{ChainId, Common, Head, Restores, RowName};
use azlin_regbase::{Kept, Place};
use azlin_seams::{ChainSeq, RestoreEpoch, SpaceId};
use azlin_teamlog::TeamState;

use crate::{client::Client, objects::Found, restored::NoNotice};

use super::{
    bad::{BadList, List},
    read::NotRead,
};

/// How many records are read for one list. A storage that was set back more often than that is one that somebody makes up.
const RECORDS_MOST: usize = 64;

/// Where one restore has cut a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cut {
    number: RestoreEpoch,
    /// The last entry that is still there. `None`: the list has begun after this restore.
    last: Option<Head>,
}

/// The restores by which a device reads one list.
#[derive(Clone, Debug)]
pub(super) struct History {
    list: ChainId,
    restores: Arc<Restores>,
    /// The earliest first.
    cuts: Vec<Cut>,
}

impl History {
    /// No restore is known.
    pub(super) fn new(list: ChainId) -> History {
        History {
            list,
            restores: Arc::default(),
            cuts: Vec::new(),
        }
    }

    /// The history of a list by these records.
    ///
    /// # Errors
    ///
    /// The number of the restore whose record is missing.
    pub(super) fn by(list: ChainId, restores: Arc<Restores>) -> Result<History, RestoreEpoch> {
        Ok(History {
            cuts: cuts(&restores, &list)?,
            list,
            restores,
        })
    }

    pub(super) const fn restores(&self) -> &Arc<Restores> {
        &self.restores
    }

    /// The restore that every new entry of the list names.
    pub(super) fn newest(&self) -> RestoreEpoch {
        self.cuts
            .last()
            .map_or(RestoreEpoch::ZERO, |cut| cut.number)
    }

    /// The restore that the entry at this place has to name: the last one that has cut the list before it.
    pub(super) fn number_at(&self, at: ChainSeq) -> RestoreEpoch {
        let before = |cut: &&Cut| cut.last.is_none_or(|last| last.seq < at);
        self.cuts
            .iter()
            .rev()
            .find(before)
            .map_or(RestoreEpoch::ZERO, |cut| cut.number)
    }

    /// How many of these entries stand before the next cut, or at it. Behind it the entries name a later restore.
    pub(super) fn up_to_the_next_cut(
        &self,
        read: Option<ChainSeq>,
        entries: impl Iterator<Item = ChainSeq>,
    ) -> usize {
        let cuts = self.cuts.iter().filter_map(|cut| Some(cut.last?.seq));
        let next = cuts.filter(|cut| Some(*cut) > read).min();
        entries
            .take_while(|at| next.is_none_or(|next| *at <= next))
            .count()
    }

    /// Whether the entry at a cut is the one that the operator has signed.
    ///
    /// # Errors
    ///
    /// [`BadList::TwoHistories`].
    pub(super) fn is_cut_at(&self, end: &Head) -> Result<(), BadList> {
        let mut cuts = self.cuts.iter().filter_map(|cut| cut.last);
        if cuts.any(|last| last.seq == end.seq && last != *end) {
            return Err(BadList::TwoHistories { at: end.seq });
        }
        Ok(())
    }

    /// Whether a list that ends here goes at least as far as the newest restore has left it.
    ///
    /// Example: entry 5 has taken Mallory out, and the operator has signed that the list ends with entry 6 in the copy. Somebody
    /// has broken into the servers, shows the entries 1 to 4 and signs a head that ends there and names the restore. Entry 10,
    /// which Anna's phone has seen, is lost by the record, so it says nothing about entry 5. The cut does, and to a new phone
    /// as well.
    ///
    /// # Errors
    ///
    /// [`BadList::EndsBefore`]. A server that is behind says the same, so another one is asked first.
    pub(super) fn reaches_the_cut(&self, end: &Place) -> Result<(), BadList> {
        // No later restore ends below an earlier one that its copy knows (`Restores::add`), so the newest cut is enough.
        match self.cuts.last().and_then(|cut| cut.last) {
            Some(cut) if end.seq < cut.seq => Err(BadList::EndsBefore {
                known: Place {
                    seq: cut.seq,
                    hash: cut.hash,
                    restores: self.newest(),
                },
                shown: Some(end.seq),
            }),
            Some(_) | None => Ok(()),
        }
    }

    /// Whether a signed head is of the history by which this device reads the list. It is asked before the entries that came
    /// with the head: those behind a restore that this device does not know would look forged.
    ///
    /// # Errors
    ///
    /// [`BadList::SetBack`]: the record of a restore has to be read first. [`BadList::EndsBefore`]: the server shows the list
    /// from before the restore.
    pub(super) fn knows_restore_of(&self, head: &Place) -> Result<(), BadList> {
        let newest = self.newest();
        if head.restores > newest {
            return Err(BadList::SetBack {
                restores: head.restores,
            });
        }
        if head.restores < newest {
            return Err(BadList::EndsBefore {
                known: Place {
                    restores: newest,
                    ..*head
                },
                shown: Some(head.seq),
            });
        }
        Ok(())
    }

    /// How much of the list as it stood after the restore `since` is still there.
    pub(super) fn kept_since(&self, since: RestoreEpoch) -> Kept {
        self.restores.kept_since(&self.list, since, self.newest())
    }

    /// Takes a team that was read up to a cut to the history behind it.
    ///
    /// # Errors
    ///
    /// [`BadList::TwoHistories`]: the operator has signed another entry at the cut.
    pub(super) fn go_on(&self, team: &mut TeamState) -> Result<(), BadList> {
        let end = team.head();
        if let Some(end) = &end {
            self.is_cut_at(end)?;
        }
        let here = |cut: &&Cut| cut.last.map(|last| last.seq) == end.map(|end| end.seq);
        for cut in self.cuts.iter().filter(here) {
            self.raise(team, cut.number);
        }
        Ok(())
    }

    /// Takes a team to the history after the restore with this number. An entry that was checked before says itself after which
    /// one it was written.
    pub(super) fn raise(&self, team: &mut TeamState, number: RestoreEpoch) {
        if number > team.tip().epoch() {
            if let Some(record) = self.restores.get(number) {
                // drop: it only says that the team is there already, and that was asked just now
                drop(team.raise_floor(record));
            }
        }
    }
}

/// Goes back from the newest restore of the whole storage to the first one that this list knows. An error is the number of the
/// record that has to be read for that.
fn cuts(restores: &Restores, list: &ChainId) -> Result<Vec<Cut>, RestoreEpoch> {
    let newest = restores.of_the_storage().next_back();
    let mut here = newest.map_or(RestoreEpoch::ZERO, |record| record.epoch());
    let mut cuts = Vec::new();
    while here > RestoreEpoch::ZERO {
        let record = restores.get(here).ok_or(here)?;
        cuts.push(Cut {
            number: here,
            last: record.position(list).copied(),
        });
        // A row names only an earlier restore, so this ends.
        here = match record.row(&RowName::Chain(*list)) {
            Some(row) => row.before(),
            None => break,
        };
    }
    cuts.reverse();
    Ok(cuts)
}

/// The record that has to be read next, for a list of which this device has seen the place `known`. `None`: all are here.
fn missing(
    restores: &Restores,
    list: &ChainId,
    known: Option<RestoreEpoch>,
) -> Option<RestoreEpoch> {
    let newest = match cuts(restores, list) {
        Ok(cuts) => cuts.last()?.number,
        Err(missing) => return Some(missing),
    };
    match restores.common_chain(list, known?, newest) {
        Common::NotRead(missing) => Some(missing),
        Common::Whole | Common::UpTo(_) | Common::NotShown(_) => None,
    }
}

/// Whom a device asks for the records.
#[derive(Clone, Copy, Debug)]
pub(super) enum Through {
    /// The servers show the rows of this space with it, and the one of the team log to a member of the account.
    Space(SpaceId),
    /// Only the row of the own team log. Whoever has no space yet asks in this way.
    Team,
}

/// A list, and the restore that the last place names which this device has seen of it.
pub(super) type Seen = (ChainId, Option<RestoreEpoch>);

/// Reads the record of the restore with this number, and each earlier one that is needed to judge `lists` by it.
///
/// # Errors
///
/// The storage could not be asked, or it names a restore of which it has no record that the operator has signed
/// ([`BadList::NotAnnounced`]).
pub(super) async fn read_records(
    client: &Client,
    through: Through,
    of: List,
    lists: &[Seen],
    number: RestoreEpoch,
) -> Result<Arc<Restores>, NotRead> {
    let mut restores = Restores::new();
    let mut next = number;
    for _ in 0..RECORDS_MOST {
        let not_announced = || NotRead::List {
            list: of,
            why: BadList::NotAnnounced { restores: next },
        };
        let found = match through {
            Through::Space(space) => client.restore_record(space, next).await,
            Through::Team => client.restore_of_team(next).await,
        };
        let record = match found {
            Ok(Found::Here(record)) => record,
            Ok(Found::NotThere) | Err(NoNotice::Refused(_)) => return Err(not_announced()),
            Err(NoNotice::NotDone(why)) => return Err(why.into()),
        };
        // It does not fit to one that the operator has signed too.
        restores.add(record).map_err(|_| not_announced())?;
        let mut needed = lists
            .iter()
            .filter_map(|(list, known)| missing(&restores, list, *known));
        match needed.next() {
            Some(needed) => next = needed,
            None => return Ok(Arc::new(restores)),
        }
    }
    Err(NotRead::List {
        list: of,
        why: BadList::NotAnnounced { restores: next },
    })
}

#[cfg(test)]
#[path = "after_restore_test.rs"]
pub(super) mod tests;

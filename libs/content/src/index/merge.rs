//! Two indexes that went on apart.
//!
//! A storage server decides who comes first, so there one index follows the other. In a folder that another
//! program keeps the same on several computers nobody decides it: two computers write at the same time, and
//! then the two states are brought together, the files and the index.
//!
//! What comes out does not depend on who does it or in which order. For each pack two things count: whether
//! one of the two knows what lies in it, and whether one of the two has taken it out.
//!
//! Example: on the laptop a file uses pack 7. The desktop did not know that and has taken pack 7 out. In the
//! result pack 7 stays out, and what lies in it is still known. So the next
//! [`Cleaning`](crate::prune::Cleaning) copies what the file needs into a new pack before pack 7 goes.
//!
//! If pack 7 is gone already, the laptop has to store the content again. [`ChunkIndex::without_place`] says
//! which chunks that are.

use core::fmt;

use super::model::{ChunkIndex, EntryAt, PackIs, PackState, Row};

/// What a merge has changed in the index on which it began.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MergeReport {
    /// Packs that it did not have.
    pub added: usize,
    /// Packs that it used and that the other one has taken out.
    pub taken_out: usize,
}

/// Why two indexes cannot be brought together. The device then takes the other one, and puts its own work
/// on top of it ([`Work`](crate::dedup::Work)).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotMerged {
    /// They belong to different spaces.
    OtherSpace,
    /// They went apart so long ago that one of them does not know any more which packs were taken out since.
    /// A pack that is gone would look like one in use.
    TooFarApart {
        /// It has forgotten the packs that were taken out up to this entry.
        forgotten: EntryAt,
    },
    /// They say different things about the same pack, so one of them is wrong.
    OtherPack,
}

impl fmt::Display for NotMerged {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotMerged::OtherSpace => f.write_str("the two indexes belong to different spaces"),
            NotMerged::TooFarApart { forgotten } => write!(
                f,
                "the two indexes went apart before entry {forgotten}, and what was taken out until then is \
                 forgotten"
            ),
            NotMerged::OtherPack => {
                f.write_str("the two indexes say different things about the same pack")
            }
        }
    }
}

impl std::error::Error for NotMerged {}

impl ChunkIndex {
    /// Brings two indexes together. `common` is the newest entry that is in the history of both, `None` when
    /// they have none in common.
    ///
    /// # Errors
    ///
    /// [`NotMerged`].
    pub fn merged(
        &self,
        other: &ChunkIndex,
        common: Option<EntryAt>,
    ) -> Result<(ChunkIndex, MergeReport), NotMerged> {
        if self.space != other.space {
            return Err(NotMerged::OtherSpace);
        }
        let forgotten = self.forgotten.max(other.forgotten);
        match forgotten {
            Some(forgotten) if common.is_none_or(|common| common < forgotten) => {
                return Err(NotMerged::TooFarApart { forgotten });
            }
            Some(_) | None => {}
        }
        let mut both = self.clone();
        let mut report = MergeReport::default();
        both.at = self.at.max(other.at);
        both.forgotten = forgotten;
        for (id, at) in &other.gone {
            match both.packs.get_mut(id) {
                Some(row) => {
                    if row.state == PackState::Live {
                        report.taken_out = report.taken_out.saturating_add(1);
                    }
                    row.state = taken_out(row.state, PackState::Retired { at: *at });
                }
                None => {
                    let ours = both.gone.entry(*id).or_insert(*at);
                    *ours = (*ours).max(*at);
                }
            }
        }
        for (id, row) in &other.packs {
            let state = match self.pack(id) {
                PackIs::NotListed => {
                    report.added = report.added.saturating_add(1);
                    row.state
                }
                PackIs::Gone { at } => {
                    both.gone.remove(id);
                    taken_out(row.state, PackState::Retired { at })
                }
                PackIs::Live(info) | PackIs::Retired { info, .. } if *info != row.info => {
                    return Err(NotMerged::OtherPack);
                }
                PackIs::Live(_) => {
                    if row.state != PackState::Live {
                        report.taken_out = report.taken_out.saturating_add(1);
                    }
                    row.state
                }
                PackIs::Retired { at, .. } => taken_out(row.state, PackState::Retired { at }),
            };
            let info = row.info;
            both.packs.insert(*id, Row { info, state });
        }
        for (place, lies) in &other.chunks {
            let ours = both.chunks.entry(*place).or_insert(*lies);
            if (ours.offset, ours.len) != (lies.offset, lies.len) {
                return Err(NotMerged::OtherPack);
            }
            // One device that has looked is enough.
            ours.named = ours.named.max(lies.named);
        }
        if let Some(forgotten) = forgotten {
            both.forget(forgotten);
        }
        both.forget_the_oldest();
        both.cut_packs = self.cut_packs.max(other.cut_packs);
        both.cut_chunks = self.cut_chunks.max(other.cut_chunks);
        both.divide();
        both.stored.change_all();
        Ok((both, report))
    }
}

/// Whoever has taken a pack out is right. If both have, the later entry counts.
fn taken_out(ours: PackState, theirs: PackState) -> PackState {
    match (ours, theirs) {
        (PackState::Live, state) | (state, PackState::Live) => state,
        (PackState::Retired { at: ours }, PackState::Retired { at: theirs }) => {
            PackState::Retired {
                at: ours.max(theirs),
            }
        }
    }
}

//! What an entry did to the files, computed from the files before it and after it, and above which number a person is asked.
//!
//! Whoever makes an entry and whoever reads it use the same function ([`Difference::between`]). So an honest entry always names what it did,
//! and one that names less is not taken ([`Checked::names_the_difference`]). Example: "Carl's laptop says that it took away 3 files, but 4,000
//! are missing."
//!
//! # When somebody is asked
//!
//! The disk with the folder is unplugged. A program with a fault sees an empty folder and signs a state without files. The entry is real, and
//! its rows are right. So a number decides ([`Difference::asks`], [`most_at_once`]):
//!
//! | what is gone | from |
//! |---|---|
//! | a lot of the space | more than [`MANY`] files, and more than half of all |
//! | all of it | 2 files |
//! | everything that one folder had, and the folder stays | 2 files |
//! | many changed or gone from one device within [`AT_ONCE_SECS`] | more than [`MOST_AT_ONCE`] |
//!
//! The device that makes the entry asks before it makes it, and puts the yes into it ([`to_confirm`]). A device that reads an entry without one
//! keeps its files and asks: "Anna's laptop wants to delete 4,000 of 4,200 files. Delete, or keep?" The first answer counts for everybody:
//! [`crate::Kind::Yes`] ([`Checked::says_yes_to`]) or [`crate::Kind::SetBack`].
//!
//! The same is asked of the files of a day ago ([`LOOKS_BACK_SECS`]) against those of now, or of the files at the last yes when that was later.
//! Example: a program with a fault deletes 40 files every hour. No single entry is above a limit, and the day is.

use std::collections::{BTreeMap, VecDeque};

use azlin_regbase::PasskeyProof;
use azlin_seams::{hash48, Hash48, SpaceId, UnixTime};

use crate::body::{Before, Kind};
use crate::check::{Checked, NotTaken, Refusal, Unknown};
use crate::kind::{Losses, PathHash, Row};
use crate::names::{EntryNumber, EntryRef};
use crate::origins::list_of;
use crate::versions::{Lists, RowList, TooManyRows, VersionId};

/// The files of a space at one moment: the path of each, with `/` between the names, and its version.
pub type Files<'f> = BTreeMap<&'f str, VersionId>;

/// Up to so many files go without a question, except when they are all of the space or all that a folder had.
pub const MANY: u64 = 10;

/// Up to so many files of one device are changed or go within [`AT_ONCE_SECS`] without a question.
pub const MOST_AT_ONCE: u64 = 200;

/// The time in which [`MOST_AT_ONCE`] is counted.
pub const AT_ONCE_SECS: u64 = 300;

/// The files of now are compared with those from so long ago too.
pub const LOOKS_BACK_SECS: u64 = 86_400;

/// The hash domain of what a person says yes to before an entry is made.
const TAKEN_DOMAIN: &str = "azlin-space-taken-v1";

/// The difference between two states of the files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Difference<'f> {
    touched: Vec<Touched<'f>>,
    /// The files before.
    before: &'f Files<'f>,
}

/// A file that is not the same in the two states: the row of it, with the path that the row leaves out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Touched<'f> {
    /// [`Row::New`].
    New {
        /// Its path.
        path: &'f str,
        /// The version that is there now.
        now: VersionId,
    },
    /// [`Row::Changed`].
    Changed {
        /// Its path.
        path: &'f str,
        /// The version before.
        was: VersionId,
        /// The version that is there now.
        now: VersionId,
    },
    /// [`Row::Gone`].
    Gone {
        /// The path that it had.
        path: &'f str,
        /// The version that was there.
        was: VersionId,
    },
    /// [`Row::Moved`].
    Moved {
        /// The path that it had.
        from: &'f str,
        /// The path that it has now.
        path: &'f str,
        /// The version.
        version: VersionId,
    },
}

impl Touched<'_> {
    /// The row that names it in the list of an entry.
    #[must_use]
    pub fn row(&self) -> Row {
        match *self {
            Touched::New { now, .. } => Row::New { now },
            Touched::Changed { was, now, .. } => Row::Changed { was, now },
            Touched::Gone { was, .. } => Row::Gone { was },
            Touched::Moved { from, version, .. } => {
                let names: Vec<&str> = from.split('/').collect();
                let from = PathHash::of(&names);
                Row::Moved { from, version }
            }
        }
    }
}

/// Why a person is asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asks<'f> {
    /// All files of the space are gone.
    All {
        /// How many there were.
        of: u64,
    },
    /// More than [`MANY`], and more than half.
    MoreThanHalf {
        /// How many are gone.
        gone: u64,
        /// How many there were.
        of: u64,
    },
    /// A folder is still there, and every file that it had is gone.
    Folder {
        /// The path of the folder.
        path: &'f str,
        /// How many files it had.
        files: u64,
    },
}

impl<'f> Difference<'f> {
    /// Compares two states.
    ///
    /// A file with another path and the same version was moved. When several files have the same version, the first path that is gone belongs
    /// to the first new one, in the order of their bytes. So everybody gets the same rows.
    #[must_use]
    pub fn between(before: &'f Files<'f>, after: &'f Files<'f>) -> Difference<'f> {
        let mut touched = Vec::new();
        let mut away: BTreeMap<VersionId, VecDeque<&'f str>> = BTreeMap::new();
        for (path, was) in before {
            let (path, was) = (*path, *was);
            match after.get(path).copied() {
                Some(now) if now == was => {}
                Some(now) => touched.push(Touched::Changed { path, was, now }),
                None => away.entry(was).or_default().push_back(path),
            }
        }
        for (path, now) in after {
            let (path, now) = (*path, *now);
            if before.contains_key(path) {
                continue;
            }
            let version = now;
            let from = away.get_mut(&version).and_then(VecDeque::pop_front);
            touched.push(match from {
                Some(from) => Touched::Moved {
                    from,
                    path,
                    version,
                },
                None => Touched::New { path, now },
            });
        }
        for (was, paths) in away {
            touched.extend(paths.into_iter().map(|path| Touched::Gone { path, was }));
        }
        touched.sort_unstable();
        Difference { touched, before }
    }

    /// The files that are not the same, first the new ones, then the changed ones, those that are gone, and those with another path.
    #[must_use]
    pub fn files(&self) -> &[Touched<'f>] {
        &self.touched
    }

    /// The rows for the list of the entry.
    ///
    /// # Errors
    ///
    /// [`TooManyRows`]: the device makes several entries.
    pub fn rows(&self) -> Result<RowList, TooManyRows> {
        RowList::new(self.touched.iter().map(Touched::row))
    }

    /// The paths of the files that are gone. One with a new path is not among them.
    pub fn gone(&self) -> impl Iterator<Item = &'f str> + '_ {
        self.touched.iter().filter_map(|file| match file {
            Touched::Gone { path, .. } => Some(*path),
            Touched::New { .. } | Touched::Changed { .. } | Touched::Moved { .. } => None,
        })
    }

    /// How many files have another version now, or are gone. This is what [`most_at_once`] counts.
    #[must_use]
    pub fn changed_or_gone(&self) -> u64 {
        let counts = |file: &&Touched<'_>| match file {
            Touched::Changed { .. } | Touched::Gone { .. } => true,
            Touched::New { .. } | Touched::Moved { .. } => false,
        };
        self.touched.iter().filter(counts).count() as u64
    }

    /// What the entry says openly about it. The yes of a person comes later ([`to_confirm`]).
    #[must_use]
    pub fn losses(&self) -> Losses {
        Losses {
            taken: self.gone().count() as u64,
            ..Losses::none(self.before.len() as u64)
        }
    }

    /// Whether so much is gone that a person is asked, and why. `stays` says of a folder whether it is still there after the entry. Somebody
    /// who deletes a folder deletes it with its files, and that is no reason to ask.
    #[must_use]
    pub fn asks(&self, stays: &dyn Fn(&str) -> bool) -> Option<Asks<'f>> {
        let Losses {
            taken: gone, of, ..
        } = self.losses();
        if gone >= 2 && gone >= of {
            return Some(Asks::All { of });
        }
        if gone > MANY && gone.saturating_mul(2) > of {
            return Some(Asks::MoreThanHalf { gone, of });
        }
        let gone = in_folders(self.gone());
        let had = in_folders(self.before.keys().copied());
        let mut emptied = gone
            .into_iter()
            .filter(|(path, files)| *files >= 2 && had.get(path) == Some(files) && stays(path));
        emptied
            .next()
            .map(|(path, files)| Asks::Folder { path, files })
    }
}

/// How many of these files lie in each folder, or in a folder of it.
fn in_folders<'f>(files: impl Iterator<Item = &'f str>) -> BTreeMap<&'f str, u64> {
    let mut folders: BTreeMap<&'f str, u64> = BTreeMap::new();
    for file in files {
        for (end, _) in file.match_indices('/') {
            if let Some(folder) = file.get(..end) {
                let files = folders.entry(folder).or_default();
                *files = files.saturating_add(1);
            }
        }
    }
    folders
}

/// The most files that one device has changed or taken away within [`AT_ONCE_SECS`]. A person is asked when that is more than
/// [`MOST_AT_ONCE`].
///
/// `entries` are entries of one device, in any order: the time that each gives for itself, and what it has done ([`Difference::changed_or_gone`]).
/// The time is the word of that device. That is enough here, because the question is about a program with a fault, and not about somebody who
/// lies.
#[must_use]
pub fn most_at_once(entries: impl IntoIterator<Item = (UnixTime, u64)>) -> u64 {
    let mut entries: Vec<(u64, u64)> = entries
        .into_iter()
        .map(|(time, files)| (time.as_secs(), files))
        .collect();
    entries.sort_unstable();
    let up_to = |(at, _): &(u64, u64)| {
        let from = at.saturating_sub(AT_ONCE_SECS);
        let inside = entries
            .iter()
            .filter(|(time, _)| *time > from && time <= at);
        inside.fold(0u64, |sum, (_, files)| sum.saturating_add(*files))
    };
    entries.iter().map(up_to).max().unwrap_or(0)
}

/// What the passkey of a person signs before an entry is made that takes away so much ([`Losses::confirmed`]): the space, the number of the
/// entry, the entry before it and how many files go. When somebody else was faster the number is another one, and the device asks once more.
#[must_use]
pub fn to_confirm(space: SpaceId, number: EntryNumber, before: &EntryRef, taken: u64) -> Hash48 {
    let parts: [&[u8]; 5] = [
        space.as_bytes(),
        &number.get().to_be_bytes(),
        &before.number().get().to_be_bytes(),
        before.point.hash.as_bytes(),
        &taken.to_be_bytes(),
    ];
    hash48(TAKEN_DOMAIN, &parts)
}

/// The yes of a passkey, as an entry brings it. Whether the signature is right, and whether the passkey belongs to the author of the entry,
/// the program asks with the signed list of the team.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WithAPasskey<'e> {
    /// The proof.
    pub proof: &'e PasskeyProof,
    /// The hash that the passkey has to have signed.
    pub over: Hash48,
}

/// How an entry says yes to a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaysYes<'e> {
    /// With a passkey.
    WithAPasskey(WithAPasskey<'e>),
    /// Without one, by another device than the one that made the change. That is enough: a program with a fault runs on one of the two.
    AnotherDevice,
    /// Without one, by the device that made the change. This is no yes.
    TheSameDevice,
}

impl Checked {
    /// The yes that stands in the entry itself; `None` when it has none.
    #[must_use]
    pub fn confirmed(&self) -> Option<WithAPasskey<'_>> {
        let body = self.body();
        let losses = match &body.kind {
            Kind::Change { losses, .. } | Kind::SetBack { losses, .. } => losses,
            Kind::Compaction { .. } | Kind::Checkpoint { .. } | Kind::Yes { .. } => return None,
        };
        let proof = losses.confirmed.as_ref()?;
        let Before::After(before) = &body.before else {
            return None;
        };
        let over = to_confirm(body.space, body.number, before, losses.taken);
        Some(WithAPasskey { proof, over })
    }

    /// How this entry says yes to `change`; `None` when it does not speak of it.
    #[must_use]
    pub fn says_yes_to(&self, change: &Checked) -> Option<SaysYes<'_>> {
        let Kind::Yes { to, passkey } = &self.body().kind else {
            return None;
        };
        if to.point != change.entry().point {
            return None;
        }
        let over = to.point.hash;
        Some(match passkey {
            Some(proof) => SaysYes::WithAPasskey(WithAPasskey { proof, over }),
            None if self.body().author.signer == change.body().author.signer => {
                SaysYes::TheSameDevice
            }
            None => SaysYes::AnotherDevice,
        })
    }

    /// Compares what the entry says that it did with what it did, and gives the difference, for the files on this disk.
    ///
    /// `before` are the files before the entry ([`crate::ToCompare`]) and `after` those of its root. A device does this before it takes the
    /// entry and touches a file.
    ///
    /// # Errors
    ///
    /// [`Refusal::OtherRows`]: the list does not name what the entry did, or the open numbers are other ones. [`Refusal::OtherFiles`]: it says
    /// that it leaves the files as they are, and it does not. [`Unknown::Rows`]: the list cannot be used.
    ///
    /// Such an entry is not taken, and the program gives the fault to [`crate::last_good`].
    pub fn names_the_difference<'f>(
        &self,
        lists: &dyn Lists,
        before: &'f Files<'f>,
        after: &'f Files<'f>,
    ) -> Result<Difference<'f>, NotTaken> {
        let number = self.entry().number();
        let found = Difference::between(before, after);
        let real = found.losses();
        let other_rows = |says: &Losses| Refusal::OtherRows {
            number,
            says: says.taken,
            gone: real.taken,
        };
        let is_said = |says: &Losses| (says.taken, says.of) == (real.taken, real.of);
        match &self.body().kind {
            Kind::Change { losses, .. } => {
                let named = list_of(self, lists).map_err(Unknown::Rows)?;
                // More rows than an entry can have are in no list either.
                let is_named = found.rows().is_ok_and(|rows| rows == named);
                if !is_named || !is_said(losses) {
                    return Err(other_rows(losses).into());
                }
            }
            Kind::SetBack { losses, .. } => {
                if !is_said(losses) {
                    return Err(other_rows(losses).into());
                }
            }
            Kind::Compaction { .. } | Kind::Checkpoint { .. } | Kind::Yes { .. } => {
                if !found.files().is_empty() {
                    let before = self.body().before.entries().map(EntryRef::number).max();
                    let like = before.unwrap_or(number);
                    return Err(Refusal::OtherFiles { number, like }.into());
                }
            }
        }
        Ok(found)
    }
}

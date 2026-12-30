//! What the tests of this crate share: short names, waiting orders, and a registry in memory.
//!
//! The registry counts every row that it gives away, so a test can say "no step took more than ten rows", and it keeps its last committed
//! state, so a test can let the power go off in the middle of a step.

use std::cell::Cell;
use std::collections::BTreeMap;

use azlin_keys::Span;
use azlin_regbase::{AccountId, DeviceId, LeaderTime, MemberId, Place, SpaceId};
use azlin_seams::{hash48, ChainSeq, RestoreEpoch};
use azlin_sync_node::LockKind;
use azlin_teamlog::{Actor, EntitlementVersion, Op, Waiting};

use crate::journal::Erased;
use crate::order::{due_in, DueOrder};
use crate::parts::{LastPart, OncePart, Part, SpacePart};
use crate::spaces::{Hold, Kept, LockPage, LockSeen, Mark, Next};
use crate::steps::Erasing;
use crate::store::{AccountIs, AccountNow, Left, Store, Took};

/// Some other order that can wait.
pub(crate) const OTHER_ORDER: Op = Op::MemberRemove {
    member: MemberId::from_bytes([9; 16]),
};

pub(crate) const fn account(number: u8) -> AccountId {
    AccountId::from_bytes([number; 16])
}

pub(crate) const fn space(number: u8) -> SpaceId {
    SpaceId::from_bytes([number; 16])
}

/// The first second of a day in 2026 and later.
pub(crate) const fn at_day(day: u64) -> LeaderTime {
    LeaderTime::from_secs((20_500 + day) * 86_400)
}

pub(crate) fn place(seq: u64) -> Place {
    Place {
        seq: ChainSeq::new(seq),
        hash: hash48("azlin-erasure-test-entry", &[&seq.to_be_bytes()]),
        restores: RestoreEpoch::ZERO,
    }
}

/// An `account_delete` that waits, asked for at `asked_at`.
pub(crate) fn order_of(seq: u64, asked_at: LeaderTime) -> Waiting {
    Waiting {
        place: place(seq),
        order: Op::AccountDelete,
        by: Actor::Device {
            device: DeviceId::from_bytes([1; 16]),
            member: MemberId::from_bytes([1; 16]),
        },
        helpers: Vec::new(),
        asked_at,
        counts_from: asked_at.checked_add(Span::days(14)).unwrap(),
        sealed: None,
    }
}

/// The order of an account, due since `since`.
pub(crate) fn due(account: AccountId, since: LeaderTime) -> DueOrder {
    due_in(account, Some((place(7), since)), [].into_iter(), since).unwrap()
}

/// What the registry of the tests fails with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum ToyFault {
    #[error("the power went off")]
    PowerOff,
    #[error("a row cannot be read")]
    NotRead,
}

/// What a space of the tests has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ToySpace {
    pub(crate) keys: u32,
    /// Each file with its lock.
    pub(crate) files: Vec<Option<LockSeen>>,
    pub(crate) log: u32,
    pub(crate) rows: u32,
    pub(crate) hold: ToyHold,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToyHold {
    None,
    Stands,
    NotReadable,
}

impl ToySpace {
    pub(crate) fn with_files(files: usize) -> ToySpace {
        ToySpace {
            keys: 3,
            files: vec![None; files],
            log: 4,
            rows: 5,
            hold: ToyHold::None,
        }
    }

    pub(crate) fn held(files: usize) -> ToySpace {
        ToySpace {
            hold: ToyHold::Stands,
            ..ToySpace::with_files(files)
        }
    }

    pub(crate) fn locked(files: usize, kind: LockKind, until: LeaderTime) -> ToySpace {
        let mut space = ToySpace::with_files(files);
        space.files.push(Some(LockSeen { kind, until }));
        space
    }

    const fn is_empty(&self) -> bool {
        self.keys == 0 && self.files.is_empty() && self.log == 0 && self.rows == 0
    }
}

/// What an account of the tests has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ToyAccount {
    pub(crate) is: AccountIs,
    pub(crate) paper: EntitlementVersion,
    pub(crate) names_keys: u32,
    pub(crate) links: u32,
    pub(crate) spaces: BTreeMap<SpaceId, ToySpace>,
    pub(crate) last: BTreeMap<LastPart, u32>,
}

impl ToyAccount {
    pub(crate) fn deleting(spaces: impl IntoIterator<Item = (u8, ToySpace)>) -> ToyAccount {
        ToyAccount {
            is: AccountIs::Deleting,
            paper: EntitlementVersion(3),
            names_keys: 2,
            links: 7,
            spaces: spaces.into_iter().map(|(n, s)| (space(n), s)).collect(),
            last: [
                (LastPart::TeamKeys, 8),
                (LastPart::Groups, 5),
                (LastPart::Devices, 6),
                (LastPart::Members, 4),
                (LastPart::AccountLog, 12),
                (LastPart::Account, 1),
            ]
            .into(),
        }
    }
}

/// The rows that a snapshot has.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tables {
    pub(crate) accounts: BTreeMap<AccountId, ToyAccount>,
    pub(crate) erasing: BTreeMap<AccountId, Erasing>,
    pub(crate) lines: BTreeMap<AccountId, Erased>,
    pub(crate) kept: BTreeMap<(AccountId, SpaceId), Kept>,
}

/// A registry in memory.
#[derive(Clone, Debug, Default)]
pub(crate) struct Toy {
    pub(crate) now: Tables,
    /// The parts in the order in which their first row went.
    pub(crate) order: Vec<Part>,
    /// The rows that were read and taken since [`Toy::count`] was asked.
    touched: Cell<u32>,
    /// So many writes are done, and then the power goes off.
    pub(crate) writes_left: Option<u32>,
    /// It says that rows are left and takes none.
    pub(crate) broken: bool,
    /// It gives each page of files from the start.
    pub(crate) circles: bool,
}

impl Toy {
    /// A registry with these rows.
    pub(crate) fn of(now: Tables) -> Toy {
        Toy {
            now,
            ..Toy::default()
        }
    }

    pub(crate) fn with(accounts: impl IntoIterator<Item = (u8, ToyAccount)>) -> Toy {
        let accounts = accounts.into_iter().map(|(n, a)| (account(n), a));
        Toy::of(Tables {
            accounts: accounts.collect(),
            ..Tables::default()
        })
    }

    /// How many rows were touched since the last question.
    pub(crate) fn count(&self) -> u32 {
        self.touched.take()
    }

    fn touch(&self, rows: u32) {
        self.touched.set(self.touched.get() + rows);
    }

    /// One entry of the metadata log: all changes of `step`, or none when it fails.
    pub(crate) fn entry<T, E>(
        &mut self,
        step: impl FnOnce(&mut Toy) -> Result<T, E>,
    ) -> Result<T, E> {
        let before = self.now.clone();
        let done = step(self);
        if done.is_err() {
            self.now = before;
        }
        done
    }

    pub(crate) fn spaces_left(&self, of: AccountId) -> Vec<SpaceId> {
        let account = self.now.accounts.get(&of);
        account.map_or_else(Vec::new, |found| found.spaces.keys().copied().collect())
    }

    fn write(&mut self) -> Result<(), ToyFault> {
        match &mut self.writes_left {
            Some(0) => Err(ToyFault::PowerOff),
            Some(left) => {
                *left -= 1;
                Ok(())
            }
            None => Ok(()),
        }
    }
}

fn less(count: &mut u32, most: u32) -> Took {
    let rows = most.min(*count);
    *count -= rows;
    let left = if *count == 0 { Left::None } else { Left::Some };
    Took { rows, left }
}

impl Store for Toy {
    type Fault = ToyFault;

    fn account(&self, account: &AccountId, _: LeaderTime) -> Result<AccountNow, ToyFault> {
        Ok(match self.now.accounts.get(account) {
            None => AccountNow::Missing,
            Some(found) => AccountNow::There {
                is: found.is,
                paper: found.paper,
            },
        })
    }

    fn erasing(&self, account: &AccountId) -> Result<Option<Erasing>, ToyFault> {
        Ok(self.now.erasing.get(account).cloned())
    }

    fn line(&self, account: &AccountId) -> Result<Option<Erased>, ToyFault> {
        Ok(self.now.lines.get(account).copied())
    }

    fn space_after(
        &self,
        account: &AccountId,
        after: Option<&SpaceId>,
    ) -> Result<Option<SpaceId>, ToyFault> {
        let spaces = self.spaces_left(*account);
        Ok(spaces
            .into_iter()
            .find(|space| after.is_none_or(|after| space > after)))
    }

    fn hold(&self, account: &AccountId, space: &SpaceId) -> Result<Hold, ToyFault> {
        match self.now.accounts[account].spaces[space].hold {
            ToyHold::None => Ok(Hold::None),
            ToyHold::Stands => Ok(Hold::Stands),
            ToyHold::NotReadable => Err(ToyFault::NotRead),
        }
    }

    fn locks(
        &self,
        account: &AccountId,
        space: &SpaceId,
        from: Option<&Mark>,
        most: u32,
    ) -> Result<LockPage, ToyFault> {
        let files = &self.now.accounts[account].spaces[space].files;
        let from = from.filter(|_| !self.circles);
        let start = from.map_or(0, |mark| {
            u32::from_be_bytes(mark.as_bytes().try_into().unwrap()) as usize
        });
        let end = files.len().min(start + most as usize);
        let next = if end == files.len() {
            Next::End
        } else {
            let end = u32::try_from(end).unwrap();
            Next::From(Mark::new(end.to_be_bytes().to_vec()).unwrap())
        };
        let read = u32::try_from(end - start).unwrap();
        self.touch(read);
        Ok(LockPage {
            read,
            locks: files[start..end].iter().copied().flatten().collect(),
            next,
        })
    }

    fn kept(&self, account: &AccountId, space: &SpaceId) -> Result<Option<Kept>, ToyFault> {
        Ok(self.now.kept.get(&(*account, *space)).copied())
    }

    fn next_look(&self, account: &AccountId) -> Result<Option<LeaderTime>, ToyFault> {
        let all = self.now.kept.iter();
        let of_it = all.filter(|((of, _), _)| of == account);
        Ok(of_it.map(|(_, kept)| kept.look_again).min())
    }

    fn take(&mut self, account: &AccountId, part: Part, most: u32) -> Result<Took, ToyFault> {
        self.write()?;
        if !self.order.contains(&part) {
            self.order.push(part);
        }
        if self.broken {
            let left = Left::Some;
            return Ok(Took { rows: 0, left });
        }
        let Some(rows) = self.now.accounts.get_mut(account) else {
            let left = Left::None;
            return Ok(Took { rows: 0, left });
        };
        let took = match part {
            Part::Once(OncePart::NamesKeys) => less(&mut rows.names_keys, most),
            Part::Once(OncePart::Links) => less(&mut rows.links, most),
            Part::Last(last) => less(rows.last.get_mut(&last).unwrap(), most),
            Part::OfSpace(id, part) => {
                let space = rows.spaces.get_mut(&id).unwrap();
                let took = match part {
                    SpacePart::Keys => less(&mut space.keys, most),
                    SpacePart::Log => less(&mut space.log, most),
                    SpacePart::Rows => less(&mut space.rows, most),
                    SpacePart::Files => {
                        let mut count = u32::try_from(space.files.len()).unwrap();
                        let took = less(&mut count, most);
                        space.files.truncate(count as usize);
                        took
                    }
                };
                if space.is_empty() {
                    rows.spaces.remove(&id);
                }
                took
            }
        };
        if part == Part::Last(LastPart::Account) && took.left == Left::None {
            self.now.accounts.remove(account);
        }
        self.touch(took.rows);
        Ok(took)
    }

    fn keep(&mut self, account: &AccountId, kept: &Kept) -> Result<(), ToyFault> {
        self.write()?;
        self.now.kept.insert((*account, kept.space), *kept);
        Ok(())
    }

    fn keep_no_more(&mut self, account: &AccountId, space: &SpaceId) -> Result<(), ToyFault> {
        self.write()?;
        self.now.kept.remove(&(*account, *space));
        Ok(())
    }

    fn write_line(&mut self, line: &Erased) -> Result<(), ToyFault> {
        self.write()?;
        self.now.lines.insert(line.account, *line);
        Ok(())
    }

    fn write_erasing(&mut self, erasing: &Erasing) -> Result<(), ToyFault> {
        self.write()?;
        self.now.erasing.insert(erasing.account, erasing.clone());
        Ok(())
    }

    fn erasing_is_over(&mut self, account: &AccountId) -> Result<(), ToyFault> {
        self.write()?;
        self.now.erasing.remove(account);
        Ok(())
    }
}

//! What the registry keeps about accounts that are erased. The decisions stand in `azlin-erasure`, and the work in [`crate::erase`].
//!
//! | row | key | what |
//! |---|---|---|
//! | [`EraseRow::Line`] | account | one line of the journal of deletions. It stays for good |
//! | [`EraseRow::Under`] | account | how far the deletion is |
//! | [`EraseRow::Kept`] | account, space | a space that has to stay for a while, why, and when the group looks at it again |
//!
//! They are one table, `reg_erase_row`, and not among the rows of the account: those go, and the line stays. The bytes of a key sort like the
//! key itself, so the lines lie behind each other, and the deletions under way too.
//!
//! Whoever asks the registry about an account asks [`standing_of`] first. Example: a visitor opens a link of an account that was erased last
//! year. The registry still knows whose link it was, and `Standing::Gone` says that there is no such account any more.

use core::ops::Bound;
use std::collections::BTreeMap;

use azlin_erasure::{
    standing, Erased, Erasing, Journal, Kept, KeptWhy, LastPart, Mark, OncePart, SpacePart, Stage,
    Standing, There,
};
use azlin_keys::ChainSeq;
use azlin_regbase::{AccountId, DayStart, DeviceId, LeaderTime, MemberId, SpaceId, UserGroupId};
use azlin_seams::{Hash48, Hash48Writer};
use azlin_teamlog::EntitlementVersion;

use crate::canon::{Canon, Reader, Writer};
use crate::columns::{Column, ColumnKind, TimeKind};
use crate::error::{CanonError, StoreError};
use crate::rows::AccountDoor;
use crate::share_rows::ShareRowKey;
use crate::space_rows::{Further, SpaceRowKey};
use crate::store::{Change, PageLimit, RegistryRead, PAGE_MAX};

/// The domain of [`erase_rows_digest`].
const ERASE_ROWS_DOMAIN: &str = "azlin-erase-rows-v1";

/// `Mark` takes no longer one.
const MARK_MOST: usize = 512;

const LOWEST_SPACE: SpaceId = SpaceId::from_bytes([0; 16]);

// ---- the rows ----

/// The key of a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EraseRowKey {
    /// The line of an account.
    Line(AccountId),
    /// How far its deletion is.
    Under(AccountId),
    /// A space of it that stays.
    Kept(AccountId, SpaceId),
}

impl EraseRowKey {
    /// Where the lines begin, whether there is one or not.
    pub const FIRST: EraseRowKey = EraseRowKey::Line(AccountId::from_bytes([0; 16]));

    /// Where the deletions under way begin.
    pub const FIRST_UNDER: EraseRowKey = EraseRowKey::Under(AccountId::from_bytes([0; 16]));

    /// Where the spaces of an account begin that stay.
    #[must_use]
    pub const fn first_kept(account: AccountId) -> EraseRowKey {
        EraseRowKey::Kept(account, LOWEST_SPACE)
    }
}

/// One row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EraseRow {
    /// See [`EraseRowKey::Line`].
    Line(Erased),
    /// See [`EraseRowKey::Under`].
    Under(Erasing),
    /// See [`EraseRowKey::Kept`].
    Kept(AccountId, Kept),
}

impl EraseRow {
    /// Its key.
    #[must_use]
    pub const fn key(&self) -> EraseRowKey {
        match self {
            EraseRow::Line(line) => EraseRowKey::Line(line.account),
            EraseRow::Under(erasing) => EraseRowKey::Under(erasing.account),
            EraseRow::Kept(account, kept) => EraseRowKey::Kept(*account, kept.space),
        }
    }
}

/// A row that can be taken away again. A line of the journal is not among them: it is all that tells an erased account from one that never
/// was.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EraseDrop {
    /// How far the deletion is. The account is gone.
    Under,
    /// A space that has to stay no longer.
    Kept(SpaceId),
}

impl EraseDrop {
    /// The key of the row.
    #[must_use]
    pub const fn of(self, account: AccountId) -> EraseRowKey {
        match self {
            EraseDrop::Under => EraseRowKey::Under(account),
            EraseDrop::Kept(space) => EraseRowKey::Kept(account, space),
        }
    }
}

/// Whose something is that only one account of the whole cluster can have: a space, a link, a readable name of a link, a file request.
///
/// It is written with the first row about the thing, and it outlives that row. Example: Anna printed `azlin.io/l/summer-party` on posters and
/// had her account erased. The name then belongs to nobody, and Bob cannot take it: whoever still scans the poster would land at his files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// This account.
    Account(AccountId),
    /// The account that had it was erased. The number or the name is never given out again.
    Nobody,
}

impl Owner {
    /// The account, when there still is one.
    #[must_use]
    pub const fn account(self) -> Option<AccountId> {
        match self {
            Owner::Account(account) => Some(account),
            Owner::Nobody => None,
        }
    }

    /// Whether it is this account.
    #[must_use]
    pub fn is(self, account: &AccountId) -> bool {
        self == Owner::Account(*account)
    }
}

/// The columns of `reg_erase_row`.
pub const ERASE_ROW_COLUMNS: &[Column] = &[
    column("key", ColumnKind::Id),
    // Numbers, versions and times. No name, no address and no key is in them.
    column("row", ColumnKind::Word),
];

const fn column(name: &'static str, holds: ColumnKind) -> Column {
    Column {
        table: "reg_erase_row",
        name,
        time: TimeKind::NotATime,
        holds,
    }
}

// ---- what goes out of the other tables ----

/// Rows of an erased account that go. For most of them this is the only change that takes them away: outside of a deletion a member, a device
/// or an entry of a list stays, and only its state changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Taken {
    /// The row of the account.
    Account,
    /// All lines that say what was done to it.
    AccountLog,
    /// A member.
    Member(MemberId),
    /// A device.
    Device(DeviceId),
    /// A group.
    Group(UserGroupId),
    /// A row about a space. With the row that says what the space is, its owner becomes [`Owner::Nobody`].
    SpaceRow(SpaceRowKey),
    /// A row about a link or a file request. With the row that says what it is, its owner becomes [`Owner::Nobody`].
    ShareRow(ShareRowKey),
    /// The entries of the member list of a space, from the first one to this one. The team log has no such change: other accounts hold on to
    /// its end.
    Entries {
        /// The space.
        space: SpaceId,
        /// The last one that goes.
        through: ChainSeq,
    },
    /// The mark of the same list.
    Mark(SpaceId),
}

/// Rows that go, and of whom. Only [`crate::erase`] makes one, and a store takes it only while the deletion of the account is under way
/// ([`check_taken`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TakeOut {
    account: AccountId,
    what: Taken,
}

impl TakeOut {
    pub(crate) const fn new(account: AccountId, what: Taken) -> TakeOut {
        TakeOut { account, what }
    }

    /// One for a test of a store.
    #[cfg(any(test, feature = "testkit"))]
    #[must_use]
    pub const fn in_a_test(account: AccountId, what: Taken) -> TakeOut {
        TakeOut::new(account, what)
    }

    /// The account.
    #[must_use]
    pub const fn account(&self) -> AccountId {
        self.account
    }

    /// The rows.
    #[must_use]
    pub const fn what(&self) -> &Taken {
        &self.what
    }
}

/// What a store answers when rows are to go whose account is not being erased.
pub const NOT_BEING_ERASED: StoreError =
    StoreError::Corrupt("rows go of an account that is not being erased");

/// Whether each account of which rows go is being erased at that place in `changes`. `is_under` reads the store as it is before them.
///
/// # Errors
///
/// [`NOT_BEING_ERASED`], or a failed read.
///
/// Caller: every store, before the first write of a commit.
pub fn check_taken(
    changes: &[Change],
    is_under: impl Fn(&AccountId) -> Result<bool, StoreError>,
) -> Result<(), StoreError> {
    let mut seen: BTreeMap<AccountId, bool> = BTreeMap::new();
    for change in changes {
        match change {
            Change::PutEraseRow(EraseRow::Under(erasing)) => {
                seen.insert(erasing.account, true);
            }
            Change::DropEraseRow {
                account,
                which: EraseDrop::Under,
            } => {
                seen.insert(*account, false);
            }
            Change::TakeOut(out) => {
                let under = match seen.get(&out.account) {
                    Some(under) => *under,
                    None => is_under(&out.account)?,
                };
                if !under {
                    return Err(NOT_BEING_ERASED);
                }
                seen.insert(out.account, true);
            }
            _ => {}
        }
    }
    Ok(())
}

// ---- the bytes ----

impl Canon for Owner {
    fn put(&self, w: &mut Writer) {
        match self {
            Owner::Account(account) => {
                w.u8(1);
                account.put(w);
            }
            Owner::Nobody => w.u8(2),
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<Owner, CanonError> {
        match r.u8()? {
            1 => Ok(Owner::Account(AccountId::get(r)?)),
            2 => Ok(Owner::Nobody),
            _ => Err(CanonError::BadTag("Owner")),
        }
    }
}

/// The tags rise like the cases, so the bytes sort like the values.
impl Canon for EraseRowKey {
    fn put(&self, w: &mut Writer) {
        match self {
            EraseRowKey::Line(account) => {
                w.u8(1);
                account.put(w);
            }
            EraseRowKey::Under(account) => {
                w.u8(2);
                account.put(w);
            }
            EraseRowKey::Kept(account, space) => {
                w.u8(3);
                account.put(w);
                w.raw(space.as_bytes());
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<EraseRowKey, CanonError> {
        match r.u8()? {
            1 => Ok(EraseRowKey::Line(AccountId::get(r)?)),
            2 => Ok(EraseRowKey::Under(AccountId::get(r)?)),
            3 => Ok(EraseRowKey::Kept(AccountId::get(r)?, get_space(r)?)),
            _ => Err(CanonError::BadTag("EraseRowKey")),
        }
    }
}

fn get_space(r: &mut Reader<'_>) -> Result<SpaceId, CanonError> {
    Ok(SpaceId::from_bytes(r.array::<16>()?))
}

/// The bytes of an enum without values: one number for each case.
macro_rules! numbered {
    ($name:ident { $($tag:literal => $case:ident),+ $(,)? }) => {
        impl Canon for $name {
            fn put(&self, w: &mut Writer) {
                w.u8(match self {
                    $($name::$case => $tag,)+
                });
            }

            fn get(r: &mut Reader<'_>) -> Result<$name, CanonError> {
                match r.u8()? {
                    $($tag => Ok($name::$case),)+
                    _ => Err(CanonError::BadTag(stringify!($name))),
                }
            }
        }
    };
}

numbered! { OncePart { 1 => NamesKeys, 2 => Links } }
numbered! { SpacePart { 1 => Keys, 2 => Files, 3 => Log, 4 => Rows } }
numbered! { LastPart {
    1 => TeamKeys,
    2 => Groups,
    3 => Devices,
    4 => Members,
    5 => AccountLog,
    6 => Account,
} }

impl Canon for Mark {
    fn put(&self, w: &mut Writer) {
        w.blob(self.as_bytes());
    }

    fn get(r: &mut Reader<'_>) -> Result<Mark, CanonError> {
        Mark::new(r.blob(MARK_MOST)?.to_vec()).map_err(|_| CanonError::BadValue("Mark"))
    }
}

impl Canon for Stage {
    fn put(&self, w: &mut Writer) {
        match self {
            Stage::Once(part) => {
                w.u8(1);
                part.put(w);
            }
            Stage::NextSpace { after: None } => w.u8(2),
            Stage::NextSpace { after: Some(space) } => {
                w.u8(3);
                w.raw(space.as_bytes());
            }
            Stage::Looks {
                space,
                from,
                locked,
            } => {
                w.u8(4);
                w.raw(space.as_bytes());
                from.put(w);
                locked.put(w);
            }
            Stage::Goes { space, part } => {
                w.u8(5);
                w.raw(space.as_bytes());
                part.put(w);
            }
            Stage::Waits { until } => {
                w.u8(6);
                until.put(w);
            }
            Stage::Last(part) => {
                w.u8(7);
                part.put(w);
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<Stage, CanonError> {
        Ok(match r.u8()? {
            1 => Stage::Once(OncePart::get(r)?),
            2 => Stage::NextSpace { after: None },
            3 => Stage::NextSpace {
                after: Some(get_space(r)?),
            },
            4 => Stage::Looks {
                space: get_space(r)?,
                from: Option::<Mark>::get(r)?,
                locked: Option::<LeaderTime>::get(r)?,
            },
            5 => Stage::Goes {
                space: get_space(r)?,
                part: SpacePart::get(r)?,
            },
            6 => Stage::Waits {
                until: LeaderTime::get(r)?,
            },
            7 => Stage::Last(LastPart::get(r)?),
            _ => return Err(CanonError::BadTag("Stage")),
        })
    }
}

impl Canon for KeptWhy {
    fn put(&self, w: &mut Writer) {
        match self {
            KeptWhy::Hold => w.u8(1),
            KeptWhy::LockedUntil(until) => {
                w.u8(2);
                until.put(w);
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<KeptWhy, CanonError> {
        match r.u8()? {
            1 => Ok(KeptWhy::Hold),
            2 => Ok(KeptWhy::LockedUntil(LeaderTime::get(r)?)),
            _ => Err(CanonError::BadTag("KeptWhy")),
        }
    }
}

impl Canon for EraseRow {
    fn put(&self, w: &mut Writer) {
        // The key says which row it is and of whom, so it stands in front, and the values come behind it.
        self.key().put(w);
        match self {
            EraseRow::Line(line) => {
                w.u64(line.paper.0);
                line.day.put(w);
            }
            EraseRow::Under(erasing) => erasing.stage.put(w),
            EraseRow::Kept(_, kept) => {
                kept.why.put(w);
                kept.look_again.put(w);
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<EraseRow, CanonError> {
        Ok(match EraseRowKey::get(r)? {
            EraseRowKey::Line(account) => EraseRow::Line(Erased {
                account,
                paper: EntitlementVersion(r.u64()?),
                day: DayStart::get(r)?,
            }),
            EraseRowKey::Under(account) => EraseRow::Under(Erasing {
                account,
                stage: Stage::get(r)?,
            }),
            EraseRowKey::Kept(account, space) => EraseRow::Kept(
                account,
                Kept {
                    space,
                    why: KeptWhy::get(r)?,
                    look_again: LeaderTime::get(r)?,
                },
            ),
        })
    }
}

// ---- reading ----

const OTHER_ROW: StoreError = StoreError::Corrupt("reg_erase_row");

/// The line of an account in the journal of deletions. `None`: it was never erased.
///
/// # Errors
///
/// A failed read. It is not "never erased".
///
/// Caller: whoever writes what an account has paid for. A paper for an erased account makes no account.
pub fn erased(
    read: &(impl RegistryRead + ?Sized),
    account: AccountId,
) -> Result<Option<Erased>, StoreError> {
    match read.erase_row(&EraseRowKey::Line(account))? {
        None => Ok(None),
        Some(EraseRow::Line(line)) => Ok(Some(line)),
        Some(EraseRow::Under(_) | EraseRow::Kept(..)) => Err(OTHER_ROW),
    }
}

/// How far the deletion of an account is. `None`: none is under way.
///
/// # Errors
///
/// A failed read.
pub fn erasing(
    read: &(impl RegistryRead + ?Sized),
    account: AccountId,
) -> Result<Option<Erasing>, StoreError> {
    match read.erase_row(&EraseRowKey::Under(account))? {
        None => Ok(None),
        Some(EraseRow::Under(erasing)) => Ok(Some(erasing)),
        Some(EraseRow::Line(_) | EraseRow::Kept(..)) => Err(OTHER_ROW),
    }
}

/// The row that keeps a space of an erased account. `None`: the space is not kept.
///
/// # Errors
///
/// A failed read.
///
/// Caller: whoever answers a read in a space of an account whose deletion is under way. Only a space with this row can be read.
pub fn kept(
    read: &(impl RegistryRead + ?Sized),
    account: AccountId,
    space: SpaceId,
) -> Result<Option<Kept>, StoreError> {
    match read.erase_row(&EraseRowKey::Kept(account, space))? {
        None => Ok(None),
        Some(EraseRow::Kept(_, kept)) => Ok(Some(kept)),
        Some(EraseRow::Line(_) | EraseRow::Under(_)) => Err(OTHER_ROW),
    }
}

/// What the journal says about an account. It comes before every other question about it.
///
/// # Errors
///
/// A failed read, or a deletion without its line.
///
/// Caller: every check that begins with an account, a space, a link or a file request.
pub fn standing_of(
    read: &(impl RegistryRead + ?Sized),
    account: AccountId,
) -> Result<Standing, StoreError> {
    let line = erased(read, account)?;
    let under = erasing(read, account)?;
    let row = match read.account(&account)? {
        Some(_) => There::Yes,
        None => There::No,
    };
    standing(line.as_ref(), under.as_ref(), row)
        .map_err(|_| StoreError::Corrupt("a deletion without its line in the journal"))
}

/// What of an account is still open to its people, whatever else they may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenTo {
    /// All of it. It is not being erased.
    All,
    /// It is being erased, and some of its spaces have to stay. Whoever could read them before can read them still ([`kept`]). Nobody writes.
    KeptSpaces,
    /// The operator has closed it ([`AccountDoor::Closed`]), because the wrong person may be in it. No device, no
    /// app and no link reads or writes any of it. A paper or two contacts still bring their person back.
    WaysBack,
    /// It is closed for everybody.
    Nobody,
}

/// What of an account is still open.
///
/// Example: Anna's account is being erased, and no court wants to keep a part of it. Her laptop asks for its next credential, and gets none.
///
/// # Errors
///
/// A failed read. It is not "all of it".
///
/// Caller: whoever gives out a credential, and whoever checks one, before they look at the row of the account. That row says `Deleting` since
/// the order came, and lets people read for the 14 days.
pub fn open_to(
    read: &(impl RegistryRead + ?Sized),
    account: AccountId,
) -> Result<OpenTo, StoreError> {
    let door = match read.account(&account)? {
        Some(row) => row.door,
        None => AccountDoor::Open,
    };
    match standing_of(read, account)? {
        Standing::NotErased => Ok(match door {
            AccountDoor::Open => OpenTo::All,
            AccountDoor::Closed => OpenTo::WaysBack,
        }),
        Standing::SetAside | Standing::Gone => Ok(OpenTo::Nobody),
        Standing::Erasing => {
            let from = EraseRowKey::first_kept(account);
            let page = read.erase_rows_page(Bound::Included(&from), PageLimit::ONE)?;
            Ok(match page.first() {
                Some(EraseRow::Kept(of, _)) if *of == account => match door {
                    AccountDoor::Open => OpenTo::KeptSpaces,
                    // There is no way back into an account that is being erased.
                    AccountDoor::Closed => OpenTo::Nobody,
                },
                Some(EraseRow::Kept(..) | EraseRow::Line(_) | EraseRow::Under(_)) | None => {
                    OpenTo::Nobody
                }
            })
        }
    }
}

/// A page of a store and of changes over it that it does not have yet. `None` in `ours`: the row is taken away.
///
/// # Errors
///
/// A failed read.
pub(crate) fn page_over(
    base: &impl RegistryRead,
    ours: &BTreeMap<EraseRowKey, Option<EraseRow>>,
    from: Bound<&EraseRowKey>,
    limit: PageLimit,
) -> Result<Vec<EraseRow>, StoreError> {
    let mut rows: BTreeMap<EraseRowKey, EraseRow> = BTreeMap::new();
    let mut start = from.cloned();
    loop {
        let page = base.erase_rows_page(start.as_ref(), limit)?;
        let full = page.len() == limit.get();
        let last = page.last().map(EraseRow::key);
        for row in page {
            if !ours.contains_key(&row.key()) {
                rows.insert(row.key(), row);
            }
        }
        match last {
            Some(last) if full && rows.len() < limit.get() => start = Bound::Excluded(last),
            Some(_) | None => break,
        }
    }
    for (key, row) in ours.range((from, Bound::Unbounded)) {
        if let Some(row) = row {
            rows.insert(*key, row.clone());
        }
    }
    Ok(rows.into_values().take(limit.get()).collect())
}

/// Gives each row from `from` on to `each`, in the order of their keys, until it has enough or there are no more.
///
/// # Errors
///
/// A failed read, or what `each` says.
pub fn each_erase_row<R, E>(
    read: &R,
    from: EraseRowKey,
    mut each: impl FnMut(EraseRow) -> Result<Further, E>,
) -> Result<(), E>
where
    R: RegistryRead + ?Sized,
    E: From<StoreError>,
{
    let mut from = Bound::Included(from);
    loop {
        let page = read.erase_rows_page(from.as_ref(), PageLimit::MAX)?;
        let full = page.len() == PAGE_MAX;
        let mut last: Option<EraseRowKey> = None;
        for row in page {
            let key = row.key();
            let goes_on = match (last, from) {
                (Some(last), _) => key > last,
                (None, Bound::Included(from)) => key >= from,
                (None, Bound::Excluded(from)) => key > from,
                (None, Bound::Unbounded) => true,
            };
            if !goes_on {
                return Err(StoreError::Corrupt("a page of erase rows did not advance").into());
            }
            last = Some(key);
            match each(row)? {
                Further::Yes => {}
                Further::Enough => return Ok(()),
            }
        }
        match last {
            Some(last) if full => from = Bound::Excluded(last),
            Some(_) | None => return Ok(()),
        }
    }
}

/// All lines, for the file beside the database and the one off-site.
///
/// # Errors
///
/// A failed read. Half a journal would bring accounts back.
pub fn journal(read: &(impl RegistryRead + ?Sized)) -> Result<Journal, StoreError> {
    let mut journal = Journal::default();
    each_erase_row(read, EraseRowKey::FIRST, |row| match row {
        EraseRow::Line(line) => {
            journal.add_line(line);
            Ok::<Further, StoreError>(Further::Yes)
        }
        EraseRow::Under(_) | EraseRow::Kept(..) => Ok(Further::Enough),
    })?;
    Ok(journal)
}

/// The changes that bring the lines of `journal` into a registry that was set back to an older copy. An account with a line and rows is closed
/// from then on (`Standing::SetAside`). A second time there is no change left.
///
/// # Errors
///
/// A failed read.
///
/// Caller: whoever sets a group back, before the first question is answered.
pub fn carry_lines(
    read: &(impl RegistryRead + ?Sized),
    journal: &Journal,
) -> Result<Vec<Change>, StoreError> {
    let mut changes = Vec::new();
    for line in journal.lines() {
        let before = erased(read, line.account)?;
        let mut both = Journal::default();
        both.add_line(*line);
        if let Some(before) = before {
            both.add_line(before);
        }
        let after = both.line(&line.account).copied();
        if after != before {
            changes.extend(after.map(|line| Change::PutEraseRow(EraseRow::Line(line))));
        }
    }
    Ok(changes)
}

/// The hash over all of these rows, or `None` when there are none.
///
/// # Errors
///
/// A failed read.
pub fn erase_rows_digest(
    read: &(impl RegistryRead + ?Sized),
) -> Result<Option<Hash48>, StoreError> {
    let mut hash = Hash48Writer::new(ERASE_ROWS_DOMAIN);
    let mut any = false;
    each_erase_row(read, EraseRowKey::FIRST, |row| {
        any = true;
        let mut w = Writer::new();
        row.put(&mut w);
        hash.part(w.as_bytes());
        Ok::<Further, StoreError>(Further::Yes)
    })?;
    Ok(any.then(|| hash.finish()))
}

#[cfg(test)]
#[path = "erase_rows_test.rs"]
mod tests;

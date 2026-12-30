//! The deletion of a whole account in the registry (planning/architecture.md section 5.17 steps 3 and 4).
//!
//! `azlin-erasure` decides what goes, in which order, and what has to stay. Here are its steps over the tables: [`due`] says what the leader
//! has to do next, he asks the clocks (`azlin_erasure::propose`) and writes one order for each step into the log, and every server applies it
//! with [`apply`].
//!
//! ```text
//!  due -> propose (the clocks) -> EraseCmd in the log -> apply on every server
//!                                                          | the order in the team log is read again
//!                                                          | at most 500 rows go
//! ```
//!
//! No server takes the leader's word that an account wants to go. The first step reads the team log again and takes the proof from it that a
//! signed order stood there for 14 days.
//!
//! Example: Anna's order counts since this morning. The leader sees it at his next tick and writes `Begin`. A second later he writes `GoOn`,
//! and again, until the account is gone. Whoever watches a file in another account does not notice any of it.

use azlin_erasure::{
    begin, begin_again, due_order, go_on, AccountIs, AccountNow, Ask, DueOrder, EraseFault, Erased,
    Erasing, Hold, Kept, LastPart, Left, LockPage, LockSeen, Mark, Next, NotAgain, NotBegun,
    NotDue, OncePart, Part, Rows, SpacePart, Stage, Store, Took, Went,
};
use azlin_keys::{ChainSeq, Epoch, KeyId};
use azlin_regbase::{AccountId, DayStart, LeaderTime, MemberId, Place, RecordNumber, SpaceId};
use azlin_seams::{Hash48, RestoreEpoch};
use azlin_spaces::Grantee;
use azlin_sync_node::LockKind;
use azlin_teamlog::EntitlementVersion;
use azlin_wire::verbs::{WrapKind, WrapPlace};

use crate::account::purge_is_due;
use crate::apply::{Applied, ApplyCtx, Code, Refusal};
use crate::canon::{from_slice, to_vec, Canon, Reader, Writer};
use crate::dispatch::team_log::{team_now, NoTeam, TeamStates};
use crate::entries::{EntriesLimit, EntryKey, LogOf};
use crate::erase_rows::{
    each_erase_row, erased, erasing, kept, EraseDrop, EraseRow, EraseRowKey, TakeOut, Taken,
};
use crate::error::{ApplyError, CanonError, Invariant, StoreError};
use crate::rows::RevocationSubject;
// `azlin-erasure` has a `SpacePart` too.
use crate::space_rows::{Further, KeyFor, SpacePart as RowPart, SpaceRowKey, SpaceRowOf};
use crate::store::{Change, Overlay, PageLimit, RegistryRead, PAGE_MAX};
use crate::sync_rows::{
    ObjectAt, ObjectChange, ObjectMove, ObjectSeen, SyncFact, SyncPart, SyncRow, SyncRowKey,
};
use crate::team_rows::{TeamKeyOf, TeamRowKey};

pub use azlin_erasure::Command as EraseCmd;

// ---- what the leader does next ----

/// A step that is due.
#[derive(Debug)]
pub enum Due {
    /// The deletion of this account begins.
    Begin(DueOrder),
    /// It goes on.
    GoOn(Erasing),
}

impl Due {
    /// The question for `azlin_erasure::propose`.
    #[must_use]
    pub const fn ask(&self) -> Ask<'_> {
        match self {
            Due::Begin(order) => Ask::Begin(order),
            Due::GoOn(erasing) => Ask::GoOn(erasing),
        }
    }
}

/// What is due.
#[derive(Debug, Default)]
pub struct DueNow {
    /// The steps, at most one for each account.
    pub steps: Vec<Due>,
    /// The accounts whose team log is damaged. An operator has to look at them. The others go on.
    pub damaged: Vec<AccountId>,
}

/// The steps that are due at `now`, at most `limit` of each kind.
///
/// An account that an operator has closed is not among them, and one of which only spaces are left that have to stay comes again when the
/// first of them can go.
///
/// # Errors
///
/// The store did not answer.
///
/// Caller: the regular work of the leader. It writes no change; the order that he proposes does.
pub fn due(
    view: &impl RegistryRead,
    teams: &dyn TeamStates,
    now: LeaderTime,
    limit: PageLimit,
) -> Result<DueNow, StoreError> {
    let mut found = DueNow::default();
    each_erase_row(view, EraseRowKey::FIRST_UNDER, |row| {
        let EraseRow::Under(under) = row else {
            return Ok(Further::Enough);
        };
        let rests = match under.stage {
            Stage::Waits { until } => until > now,
            Stage::Once(_)
            | Stage::NextSpace { .. }
            | Stage::Looks { .. }
            | Stage::Goes { .. }
            | Stage::Last(_) => false,
        };
        if !rests && !is_banned(view, &under.account)? {
            found.steps.push(Due::GoOn(under));
        }
        Ok::<Further, StoreError>(if found.steps.len() < limit.get() {
            Further::Yes
        } else {
            Further::Enough
        })
    })?;
    for account in view.accounts_step_due(now, limit)? {
        let waits = view
            .account(&account)?
            .is_some_and(|row| purge_is_due(&row, now));
        if !waits || erasing(view, account)?.is_some() {
            continue;
        }
        match team_now(view, teams, &account, now) {
            Ok(team) => match due_order(&team, now) {
                Ok(order) => found.steps.push(Due::Begin(order)),
                // The registry says that the 14 days are over, and the log does not say it yet, or somebody has stopped the order.
                Err(NotDue::NoOrder | NotDue::Waits { .. } | NotDue::NotCountedYet) => {}
            },
            Err(NoTeam::Unreadable(StoreError::Unavailable)) => {
                return Err(StoreError::Unavailable)
            }
            Err(NoTeam::NotBegun | NoTeam::Unreadable(_)) => found.damaged.push(account),
        }
    }
    Ok(found)
}

/// A ban that is over counts too, until the regular work has taken it out of the row.
fn is_banned(view: &impl RegistryRead, account: &AccountId) -> Result<bool, StoreError> {
    let row = view.account(account)?;
    Ok(row.is_some_and(|row| row.ban_until.is_some()))
}

// ---- the order and its answer ----

/// What an order of a deletion came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EraseReply {
    /// The deletion has begun, and the account is closed.
    Begun,
    /// A step was done, or there was none to do.
    Went(Went),
    /// The deletion did not begin. The account stays as it is.
    Refused(EraseRefused),
}

/// Why a deletion did not begin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EraseRefused {
    /// The account has no team log, so there is no order in it.
    NoTeamLog,
    /// Nobody asked for it, or somebody stopped it.
    NoOrder,
    /// The order counts later.
    TooEarly,
    /// The order that counts is another one than the leader named.
    OtherOrder,
    /// It has begun already.
    UnderWay,
    /// There is no such account.
    NoAccount,
    /// The row of the account does not say that it is being deleted.
    InUse,
    /// An operator has closed the account. While that holds, all of it stays.
    Banned,
}

impl EraseRefused {
    /// Each of them once.
    pub const VARIANTS: [EraseRefused; 8] = [
        EraseRefused::NoTeamLog,
        EraseRefused::NoOrder,
        EraseRefused::TooEarly,
        EraseRefused::OtherOrder,
        EraseRefused::UnderWay,
        EraseRefused::NoAccount,
        EraseRefused::InUse,
        EraseRefused::Banned,
    ];
}

impl Refusal for EraseRefused {
    fn code(&self) -> Code {
        match self {
            EraseRefused::NoTeamLog | EraseRefused::NoAccount => Code::NotFound,
            EraseRefused::NoOrder
            | EraseRefused::OtherOrder
            | EraseRefused::UnderWay
            | EraseRefused::InUse
            | EraseRefused::Banned => Code::Conflict,
            EraseRefused::TooEarly => Code::NotReady,
        }
    }

    fn reason(&self) -> &'static str {
        match self {
            EraseRefused::NoTeamLog => "no_team_log",
            EraseRefused::NoOrder => "no_order_to_erase",
            EraseRefused::TooEarly => "order_still_waits",
            EraseRefused::OtherOrder => "another_order_counts",
            EraseRefused::UnderWay => "erasing_already",
            EraseRefused::NoAccount => "no_such_account",
            EraseRefused::InUse => "not_deleting",
            EraseRefused::Banned => "account_banned",
        }
    }

    fn spent_nothing(&self) -> bool {
        true
    }
}

/// Applies one step.
///
/// # Errors
///
/// The store failed, or the rows of the deletion contradict each other.
pub fn apply(
    view: &impl RegistryRead,
    teams: &dyn TeamStates,
    ctx: &ApplyCtx,
    order: &EraseCmd,
) -> Result<Applied<EraseReply>, ApplyError> {
    match order {
        EraseCmd::Begin { account, order } => begins(view, teams, ctx, account, order),
        EraseCmd::GoOn { account } => {
            let mut rows = RowsOf::new(view, ctx.now);
            let went = go_on(&mut rows, account, ctx.now, Rows::PLAN).map_err(|why| match why {
                EraseFault::Store(why) => ApplyError::Store(why),
                EraseFault::Stuck(_) => ApplyError::Invariant(Invariant::new("erase_stuck")),
                EraseFault::Circles(_) => ApplyError::Invariant(Invariant::new("erase_circles")),
                EraseFault::NoLine => ApplyError::Invariant(Invariant::new("erase_without_line")),
            })?;
            Ok(rows.done(EraseReply::Went(went)))
        }
    }
}

fn begins(
    view: &impl RegistryRead,
    teams: &dyn TeamStates,
    ctx: &ApplyCtx,
    account: &AccountId,
    named: &Place,
) -> Result<Applied<EraseReply>, ApplyError> {
    let refused = |why| Ok(Applied::nothing(EraseReply::Refused(why)));
    let team = match team_now(view, teams, account, ctx.now) {
        Ok(team) => team,
        Err(NoTeam::NotBegun) => return refused(EraseRefused::NoTeamLog),
        Err(NoTeam::Unreadable(why)) => return Err(ApplyError::Store(why)),
    };
    let order = match due_order(&team, ctx.now) {
        Ok(order) => order,
        Err(NotDue::NoOrder) => return refused(EraseRefused::NoOrder),
        Err(NotDue::Waits { .. } | NotDue::NotCountedYet) => {
            return refused(EraseRefused::TooEarly)
        }
    };
    if order.order() != *named {
        return refused(EraseRefused::OtherOrder);
    }
    if order.account() != *account {
        return Err(ApplyError::Invariant(Invariant::new("team_of_another")));
    }
    let mut rows = RowsOf::new(view, ctx.now);
    match begin(&mut rows, &order, ctx.now) {
        Ok(_) => {}
        Err(NotBegun::TooEarly) => return refused(EraseRefused::TooEarly),
        Err(NotBegun::UnderWay) => return refused(EraseRefused::UnderWay),
        Err(NotBegun::NoAccount) => return refused(EraseRefused::NoAccount),
        Err(NotBegun::InUse) => return refused(EraseRefused::InUse),
        Err(NotBegun::Banned) => return refused(EraseRefused::Banned),
        Err(NotBegun::Store(why)) => return Err(ApplyError::Store(why)),
    }
    // The account leaves the list of those with a step to do. A deletion can wait for years because of a hold, and a hundred of them at the
    // head of that list would keep the regular work from all others.
    if let Some(mut row) = view.account(account)? {
        row.step_due = None;
        rows.seen.push(&[Change::PutAccount(row)]);
    }
    Ok(rows.done(EraseReply::Begun))
}

/// The changes with which the deletion of an account begins once more after a restore. `day` is the day in its line, and the operator has
/// signed it together with the account.
///
/// They only close the account and write down where the deletion is. The leader asks the clocks before each step behind them, as always.
///
/// # Errors
///
/// [`NotAgain`]. There is no change then.
///
/// Caller: `account::apply_operator`, which has checked the signature. It writes the row of the account.
pub(crate) fn once_more(
    view: &impl RegistryRead,
    now: LeaderTime,
    account: AccountId,
    day: DayStart,
) -> Result<Vec<Change>, NotAgain<StoreError>> {
    let mut rows = RowsOf::new(view, now);
    begin_again(&mut rows, account, day, now)?;
    Ok(rows.seen.into_changes())
}

// ---- the tables, as azlin-erasure sees them ----

/// The registry with the changes of this step.
struct RowsOf<'a, R: RegistryRead> {
    seen: Overlay<'a, R>,
    now: LeaderTime,
}

/// What a row of a space says about locks.
enum InRow {
    /// Its locks. A row has at most one of each kind.
    Locks([Option<LockSeen>; 2]),
    /// This row and all behind it can have none.
    Behind,
}

impl<'a, R: RegistryRead> RowsOf<'a, R> {
    fn new(view: &'a R, now: LeaderTime) -> RowsOf<'a, R> {
        RowsOf {
            seen: Overlay::new(view),
            now,
        }
    }

    fn done(self, reply: EraseReply) -> Applied<EraseReply> {
        Applied {
            changes: self.seen.into_changes(),
            events: Vec::new(),
            effects: Vec::new(),
            reply,
        }
    }

    /// Takes one page of rows out, and says that more may be left when it was full. The step asks again then.
    fn goes(&mut self, changes: Vec<Change>, rows: usize, page: usize) -> Took {
        self.seen.push(&changes);
        Took {
            rows: u32::try_from(rows).unwrap_or(u32::MAX),
            left: if rows >= page { Left::Some } else { Left::None },
        }
    }

    /// The rows beside the team log from `from` on, as long as `belongs` says so.
    fn take_team_rows(
        &mut self,
        account: &AccountId,
        from: TeamRowKey,
        belongs: impl Fn(&TeamRowKey) -> bool,
        most: u32,
    ) -> Result<Took, StoreError> {
        let page = entries(most)?;
        let rows = self.seen.team_rows_page(account, &from, page)?;
        let changes: Vec<Change> = rows
            .iter()
            .map(|row| row.key())
            .take_while(belongs)
            .map(|key| Change::DropTeamRow {
                account: *account,
                key,
            })
            .collect();
        let rows = changes.len();
        Ok(self.goes(changes, rows, page.get()))
    }

    fn take_links(&mut self, account: &AccountId, most: u32) -> Result<Took, StoreError> {
        let page = entries(most)?;
        let rows = self
            .seen
            .share_rows_page(account, core::ops::Bound::Unbounded, page)?;
        let changes: Vec<Change> = rows
            .iter()
            .map(|row| out(account, Taken::ShareRow(row.key())))
            .collect();
        let rows = changes.len();
        Ok(self.goes(changes, rows, page.get()))
    }

    /// The wrapped keys of a space.
    fn take_space_keys(
        &mut self,
        account: &AccountId,
        space: SpaceId,
        most: u32,
    ) -> Result<Took, StoreError> {
        let first = RowPart::Key {
            to: KeyFor::Somebody(Grantee::Member(MemberId::from_bytes([0; 16]))),
            place: WrapPlace {
                epoch: Epoch::FIRST,
                kind: WrapKind::MemberKey,
                recipient: KeyId::from_bytes([0; 32]),
            },
        };
        let is_key = |row: &SpaceRowOf| match row.key() {
            SpaceRowKey::Of(of, RowPart::Key { .. }) => of == space,
            SpaceRowKey::Of(
                _,
                RowPart::Now | RowPart::Grant(_) | RowPart::Took(_) | RowPart::Moved(_),
            )
            | SpaceRowKey::Root => false,
        };
        let page = entries(most)?;
        let rows = self
            .seen
            .space_rows_page(account, &SpaceRowKey::Of(space, first), page)?;
        let changes: Vec<Change> = rows
            .iter()
            .take_while(|row| is_key(row))
            .map(|row| out(account, Taken::SpaceRow(row.key())))
            .collect();
        let rows = changes.len();
        Ok(self.goes(changes, rows, page.get()))
    }

    /// The objects of a space, and then the rows about its files and logs. An object that nobody has named in a head has no such row, so the
    /// tables of the objects are asked themselves.
    fn take_files(
        &mut self,
        account: &AccountId,
        space: SpaceId,
        most: u32,
    ) -> Result<Took, StoreError> {
        let page = pages(most)?;
        let objects = self.seen.objects_page(account, &space, None, page)?;
        if !objects.is_empty() {
            let mut changes = Vec::new();
            let rows = objects.len();
            for (name, was) in objects {
                let at = ObjectAt {
                    account: *account,
                    space,
                    name,
                };
                // The tables let only a hidden object go.
                let hidden = match was.seen {
                    ObjectSeen::Hidden { .. } => was,
                    ObjectSeen::There => {
                        let hide = ObjectChange {
                            at: at.clone(),
                            was,
                            to: ObjectMove::Hide { since: self.now },
                        };
                        let after = hide.after().unwrap_or(was);
                        changes.push(Change::ChangeObject(hide));
                        after
                    }
                };
                changes.push(Change::ChangeObject(ObjectChange {
                    at,
                    was: hidden,
                    to: ObjectMove::Purge,
                }));
            }
            self.seen.push(&changes);
            return Ok(Took {
                rows: u32::try_from(rows).unwrap_or(u32::MAX),
                left: Left::Some,
            });
        }
        let from = SyncRowKey::Of(space, SyncPart::Now);
        let rows = self.seen.sync_rows_page(account, &from, page)?;
        let keys = rows.iter().map(SyncRow::key);
        let changes: Vec<Change> = keys
            .take_while(|key| matches!(key, SyncRowKey::Of(of, _) if *of == space))
            .map(|key| Change::DropSyncRow {
                account: *account,
                key,
            })
            .collect();
        let rows = changes.len();
        Ok(self.goes(changes, rows, page.get()))
    }

    /// The entries of the member list, the oldest first, and at the end its mark.
    fn take_list(
        &mut self,
        account: &AccountId,
        space: SpaceId,
        most: u32,
    ) -> Result<Took, StoreError> {
        let log = LogOf::Space(space);
        let page = entries(most)?;
        let from = EntryKey::first_of(log);
        let rows = self.seen.entries_page(account, &from, page)?;
        let mine = rows.iter().take_while(|row| row.key.log == log);
        let (rows, last) = mine.fold((0_usize, None), |(rows, _), row| {
            (rows.saturating_add(1), Some(row.key.seq))
        });
        let mut changes = Vec::new();
        if let Some(through) = last {
            changes.push(out(account, Taken::Entries { space, through }));
        }
        if rows < page.get() {
            changes.push(out(account, Taken::Mark(space)));
        }
        Ok(self.goes(changes, rows, page.get()))
    }

    /// What is left of the rows of a space. The row that says that there is such a space goes last.
    fn take_space_rows(
        &mut self,
        account: &AccountId,
        space: SpaceId,
        most: u32,
    ) -> Result<Took, StoreError> {
        let now = SpaceRowKey::Of(space, RowPart::Now);
        // Two at least, to see whether there is another row beside it.
        let page = entries(most.max(2))?;
        let rows = self.seen.space_rows_page(account, &now, page)?;
        let mut keys: Vec<SpaceRowKey> = rows
            .iter()
            .map(SpaceRowOf::key)
            .take_while(|key| key.space() == Some(space))
            .collect();
        let found = keys.len();
        if keys.first() == Some(&now) && found > 1 {
            keys.remove(0);
            let changes: Vec<Change> = keys
                .into_iter()
                .map(|key| out(account, Taken::SpaceRow(key)))
                .collect();
            // the first row is left at least
            let rows = changes.len();
            return Ok(self.goes(changes, rows, 0));
        }
        let changes: Vec<Change> = keys
            .into_iter()
            .map(|key| out(account, Taken::SpaceRow(key)))
            .collect();
        Ok(self.goes(changes, found, page.get()))
    }

    /// The change that takes a revocation away, if there is one.
    fn note_about(&self, subject: RevocationSubject) -> Result<Option<Change>, StoreError> {
        let row = self.seen.revocation(&subject)?;
        Ok(row.map(|row| Change::DeleteRevocation(row.subject)))
    }

    /// Who is in the groups, then their rules, then the groups.
    fn take_groups(&mut self, account: &AccountId, most: u32) -> Result<Took, StoreError> {
        let page = pages(most)?;
        let members = self.seen.group_members_page(account, None, page)?;
        if !members.is_empty() {
            let changes: Vec<Change> = members
                .iter()
                .map(|row| Change::DeleteGroupMember {
                    account: *account,
                    group: row.group,
                    member: row.member,
                })
                .collect();
            let rows = changes.len();
            return Ok(self.goes(changes, rows, 0));
        }
        let rules = self.seen.group_policies_page(account, None, page)?;
        if !rules.is_empty() {
            let changes: Vec<Change> = rules
                .iter()
                .map(|row| Change::DeleteGroupPolicy {
                    account: *account,
                    group: row.group,
                })
                .collect();
            let rows = changes.len();
            return Ok(self.goes(changes, rows, 0));
        }
        let groups = self.seen.groups_page(account, None, page)?;
        let changes: Vec<Change> = groups
            .iter()
            .map(|row| out(account, Taken::Group(row.group)))
            .collect();
        let rows = changes.len();
        Ok(self.goes(changes, rows, page.get()))
    }

    fn take_devices(&mut self, account: &AccountId, most: u32) -> Result<Took, StoreError> {
        let page = pages(most)?;
        let rows = self.seen.devices_page(account, None, page)?;
        let mut changes = Vec::new();
        for row in &rows {
            changes.extend(self.note_about(RevocationSubject::Device(row.device))?);
            changes.push(out(account, Taken::Device(row.device)));
        }
        Ok(self.goes(changes, rows.len(), page.get()))
    }

    fn take_members(&mut self, account: &AccountId, most: u32) -> Result<Took, StoreError> {
        let page = pages(most)?;
        let rows = self.seen.members_page(account, None, page)?;
        let mut changes = Vec::new();
        for row in &rows {
            changes.extend(self.note_about(RevocationSubject::Member(*account, row.member))?);
            changes.push(out(account, Taken::Member(row.member)));
        }
        Ok(self.goes(changes, rows.len(), page.get()))
    }

    /// The lines that say what was done to the account. There are at most 200, and they go in one change.
    fn take_account_log(&mut self, account: &AccountId) -> Result<Took, StoreError> {
        let lines = self.seen.log_page(account, None, PageLimit::MAX)?.len();
        let changes = match lines {
            0 => Vec::new(),
            _ => vec![out(account, Taken::AccountLog)],
        };
        self.seen.push(&changes);
        Ok(Took {
            rows: u32::try_from(lines).unwrap_or(u32::MAX),
            left: Left::None,
        })
    }

    /// The rows about the account as a whole, and at last its own.
    fn take_account(&mut self, account: &AccountId, most: u32) -> Result<Took, StoreError> {
        let page = entries(most)?;
        let rows = self
            .seen
            .space_rows_page(account, &SpaceRowKey::Root, page)?;
        if !rows.is_empty() {
            let changes: Vec<Change> = rows
                .iter()
                .map(|row| out(account, Taken::SpaceRow(row.key())))
                .collect();
            let rows = changes.len();
            return Ok(self.goes(changes, rows, 0));
        }
        // What the operator signed when the team log was set back stays beside that log: without it nobody can check the entries behind it.
        // These rows are the last ones of an account.
        let changes: Vec<Change> = self
            .seen
            .sync_rows_page(account, &SyncRowKey::Account, pages(most)?)?
            .iter()
            .map(SyncRow::key)
            .take_while(|key| !matches!(key, SyncRowKey::OfTeam(_)))
            .map(|key| Change::DropSyncRow {
                account: *account,
                key,
            })
            .collect();
        if !changes.is_empty() {
            let rows = changes.len();
            return Ok(self.goes(changes, rows, 0));
        }
        self.seen.push(&[out(account, Taken::Account)]);
        Ok(Took {
            rows: 1,
            left: Left::None,
        })
    }
}

/// The change that takes rows of an erased account out.
fn out(account: &AccountId, what: Taken) -> Change {
    Change::TakeOut(TakeOut::new(*account, what))
}

/// A page of at most `most` rows.
fn pages(most: u32) -> Result<PageLimit, StoreError> {
    PageLimit::new(usize::try_from(most).unwrap_or(usize::MAX))
}

/// A page of at most `most` rows of those that can be long.
fn entries(most: u32) -> Result<EntriesLimit, StoreError> {
    EntriesLimit::new(usize::try_from(most).unwrap_or(usize::MAX))
}

/// The number behind this one. `None` behind the last one.
fn behind(space: &SpaceId) -> Option<SpaceId> {
    let next = u128::from_be_bytes(*space.as_bytes()).checked_add(1)?;
    Some(SpaceId::from_bytes(next.to_be_bytes()))
}

/// What a row says about locks. The rows of a space begin with its heads and its objects, and only these have locks.
fn lock_in(fact: &SyncFact, space: &SpaceId) -> InRow {
    match fact {
        SyncFact::Now(of, _) if of == space => InRow::Locks([None, None]),
        SyncFact::Head(of, head) if of == space => {
            let lock = head.locked.map(|lock| LockSeen {
                kind: lock.kind,
                until: lock.until,
            });
            InRow::Locks([lock, None])
        }
        SyncFact::Object(of, object) if of == space => {
            let seen =
                |kind, until: Option<LeaderTime>| until.map(|until| LockSeen { kind, until });
            InRow::Locks([
                seen(LockKind::Governance, object.locks.governance),
                seen(LockKind::Compliance, object.locks.compliance),
            ])
        }
        SyncFact::Now(..)
        | SyncFact::Head(..)
        | SyncFact::Object(..)
        | SyncFact::Account(_)
        | SyncFact::Person(_)
        | SyncFact::LogEnd(..)
        | SyncFact::Record(..)
        | SyncFact::Same(..)
        | SyncFact::Packed(..)
        | SyncFact::Hold(..)
        | SyncFact::Waits(..)
        | SyncFact::Restore(..)
        | SyncFact::Ends(..)
        | SyncFact::SetsBack(..)
        | SyncFact::Restores(_)
        | SyncFact::Signed(_)
        | SyncFact::OfTeam(_) => InRow::Behind,
    }
}

impl<R: RegistryRead> Store for RowsOf<'_, R> {
    type Fault = StoreError;

    fn account(&self, account: &AccountId, now: LeaderTime) -> Result<AccountNow, StoreError> {
        let Some(row) = self.seen.account(account)? else {
            return Ok(AccountNow::Missing);
        };
        let is = if row.ban_until.is_some() {
            AccountIs::Banned
        } else if purge_is_due(&row, now) {
            AccountIs::Deleting
        } else {
            AccountIs::InUse
        };
        Ok(AccountNow::There {
            is,
            paper: EntitlementVersion(row.entitlement_version),
        })
    }

    fn erasing(&self, account: &AccountId) -> Result<Option<Erasing>, StoreError> {
        erasing(&self.seen, *account)
    }

    fn line(&self, account: &AccountId) -> Result<Option<Erased>, StoreError> {
        erased(&self.seen, *account)
    }

    fn space_after(
        &self,
        account: &AccountId,
        after: Option<&SpaceId>,
    ) -> Result<Option<SpaceId>, StoreError> {
        let from = match after {
            None => SpaceId::from_bytes([0; 16]),
            Some(space) => match behind(space) {
                Some(next) => next,
                None => return Ok(None),
            },
        };
        let from = SpaceRowKey::Of(from, RowPart::Now);
        let page = self.seen.space_rows_page(account, &from, entries(1)?)?;
        Ok(page.first().and_then(|row| row.key().space()))
    }

    fn hold(&self, account: &AccountId, space: &SpaceId) -> Result<Hold, StoreError> {
        let now = SyncRowKey::Of(*space, SyncPart::Now);
        let counted = match self.seen.sync_row(account, &now)?.map(|row| row.fact) {
            None => 0,
            Some(SyncFact::Now(_, sync)) => sync.holds,
            Some(_) => return Err(StoreError::Corrupt("the row of a space")),
        };
        // The number counts the holds on the whole space. Each hold has a row too, also one on a single object.
        let first = SyncRowKey::Of(*space, SyncPart::Hold(RecordNumber::FIRST));
        let page = self.seen.sync_rows_page(account, &first, PageLimit::ONE)?;
        let has_a_row = page
            .first()
            .is_some_and(|row| matches!(&row.fact, SyncFact::Hold(of, _) if of == space));
        Ok(if counted > 0 || has_a_row {
            Hold::Stands
        } else {
            Hold::None
        })
    }

    fn locks(
        &self,
        account: &AccountId,
        space: &SpaceId,
        from: Option<&Mark>,
        most: u32,
    ) -> Result<LockPage, StoreError> {
        let from = match from {
            None => SyncRowKey::Of(*space, SyncPart::Now),
            Some(mark) => from_slice(mark.as_bytes())
                .map_err(|_| StoreError::Corrupt("the place of a deletion"))?,
        };
        let most = most.clamp(1, 900);
        // One more than asked: it is the first one of the next page.
        let page = pages(most.saturating_add(1))?;
        let rows = self.seen.sync_rows_page(account, &from, page)?;
        let mut locks = Vec::new();
        let mut read = 0_u32;
        for row in rows {
            let InRow::Locks(in_row) = lock_in(&row.fact, space) else {
                break;
            };
            if read == most {
                let mark = Mark::new(to_vec(&row.key()))
                    .map_err(|_| StoreError::TooLarge("the place of a deletion"))?;
                return Ok(LockPage {
                    read,
                    locks,
                    next: Next::From(mark),
                });
            }
            locks.extend(in_row.into_iter().flatten());
            read = read.saturating_add(1);
        }
        Ok(LockPage {
            read,
            locks,
            next: Next::End,
        })
    }

    fn kept(&self, account: &AccountId, space: &SpaceId) -> Result<Option<Kept>, StoreError> {
        kept(&self.seen, *account, *space)
    }

    fn next_look(&self, account: &AccountId) -> Result<Option<LeaderTime>, StoreError> {
        let mut first: Option<LeaderTime> = None;
        each_erase_row(
            &self.seen,
            EraseRowKey::first_kept(*account),
            |row| match row {
                EraseRow::Kept(of, kept) if of == *account => {
                    first = Some(first.map_or(kept.look_again, |time| time.min(kept.look_again)));
                    Ok::<Further, StoreError>(Further::Yes)
                }
                EraseRow::Kept(..) | EraseRow::Line(_) | EraseRow::Under(_) => Ok(Further::Enough),
            },
        )?;
        Ok(first)
    }

    fn take(&mut self, account: &AccountId, part: Part, most: u32) -> Result<Took, StoreError> {
        let names = TeamKeyOf::Names;
        match part {
            Part::Once(OncePart::NamesKeys) => self.take_team_rows(
                account,
                TeamRowKey::first_wrap(names, Epoch::FIRST),
                |key| matches!(key, TeamRowKey::Key { of, .. } if *of == names),
                most,
            ),
            Part::Once(OncePart::Links) => self.take_links(account, most),
            Part::OfSpace(space, SpacePart::Keys) => self.take_space_keys(account, space, most),
            Part::OfSpace(space, SpacePart::Files) => self.take_files(account, space, most),
            Part::OfSpace(space, SpacePart::Log) => self.take_list(account, space, most),
            Part::OfSpace(space, SpacePart::Rows) => self.take_space_rows(account, space, most),
            Part::Last(LastPart::TeamKeys) => {
                self.take_team_rows(account, TeamRowKey::FIRST, |_| true, most)
            }
            Part::Last(LastPart::Groups) => self.take_groups(account, most),
            Part::Last(LastPart::Devices) => self.take_devices(account, most),
            Part::Last(LastPart::Members) => self.take_members(account, most),
            Part::Last(LastPart::AccountLog) => self.take_account_log(account),
            Part::Last(LastPart::Account) => self.take_account(account, most),
        }
    }

    fn keep(&mut self, account: &AccountId, kept: &Kept) -> Result<(), StoreError> {
        self.seen
            .push(&[Change::PutEraseRow(EraseRow::Kept(*account, *kept))]);
        Ok(())
    }

    fn keep_no_more(&mut self, account: &AccountId, space: &SpaceId) -> Result<(), StoreError> {
        if kept(&self.seen, *account, *space)?.is_some() {
            self.seen.push(&[Change::DropEraseRow {
                account: *account,
                which: EraseDrop::Kept(*space),
            }]);
        }
        Ok(())
    }

    fn write_line(&mut self, line: &Erased) -> Result<(), StoreError> {
        self.seen
            .push(&[Change::PutEraseRow(EraseRow::Line(*line))]);
        Ok(())
    }

    fn write_erasing(&mut self, erasing: &Erasing) -> Result<(), StoreError> {
        self.seen
            .push(&[Change::PutEraseRow(EraseRow::Under(erasing.clone()))]);
        Ok(())
    }

    fn erasing_is_over(&mut self, account: &AccountId) -> Result<(), StoreError> {
        self.seen.push(&[Change::DropEraseRow {
            account: *account,
            which: EraseDrop::Under,
        }]);
        Ok(())
    }
}

// ---- the bytes of the order and of its answer ----

impl Canon for EraseCmd {
    fn put(&self, w: &mut Writer) {
        match self {
            EraseCmd::Begin { account, order } => {
                w.u8(1);
                account.put(w);
                w.u64(order.seq.get());
                w.raw(order.hash.as_bytes());
                w.u64(order.restores.get());
            }
            EraseCmd::GoOn { account } => {
                w.u8(2);
                account.put(w);
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<EraseCmd, CanonError> {
        match r.u8()? {
            1 => Ok(EraseCmd::Begin {
                account: AccountId::get(r)?,
                order: Place {
                    seq: ChainSeq::new(r.u64()?),
                    hash: Hash48::from_bytes(r.array::<48>()?),
                    restores: RestoreEpoch::new(r.u64()?),
                },
            }),
            2 => Ok(EraseCmd::GoOn {
                account: AccountId::get(r)?,
            }),
            _ => Err(CanonError::BadTag("EraseCmd")),
        }
    }
}

impl Canon for EraseReply {
    fn put(&self, w: &mut Writer) {
        match self {
            EraseReply::Begun => w.u8(1),
            EraseReply::Went(Went::More) => w.u8(2),
            EraseReply::Went(Went::Waits { until }) => {
                w.u8(3);
                until.put(w);
            }
            EraseReply::Went(Went::Banned) => w.u8(4),
            EraseReply::Went(Went::Gone) => w.u8(5),
            EraseReply::Went(Went::NotUnderWay) => w.u8(6),
            EraseReply::Refused(why) => {
                w.u8(7);
                w.u8(match why {
                    EraseRefused::NoTeamLog => 1,
                    EraseRefused::NoOrder => 2,
                    EraseRefused::TooEarly => 3,
                    EraseRefused::OtherOrder => 4,
                    EraseRefused::UnderWay => 5,
                    EraseRefused::NoAccount => 6,
                    EraseRefused::InUse => 7,
                    EraseRefused::Banned => 8,
                });
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<EraseReply, CanonError> {
        Ok(match r.u8()? {
            1 => EraseReply::Begun,
            2 => EraseReply::Went(Went::More),
            3 => EraseReply::Went(Went::Waits {
                until: LeaderTime::get(r)?,
            }),
            4 => EraseReply::Went(Went::Banned),
            5 => EraseReply::Went(Went::Gone),
            6 => EraseReply::Went(Went::NotUnderWay),
            7 => EraseReply::Refused(match r.u8()? {
                1 => EraseRefused::NoTeamLog,
                2 => EraseRefused::NoOrder,
                3 => EraseRefused::TooEarly,
                4 => EraseRefused::OtherOrder,
                5 => EraseRefused::UnderWay,
                6 => EraseRefused::NoAccount,
                7 => EraseRefused::InUse,
                8 => EraseRefused::Banned,
                _ => return Err(CanonError::BadTag("EraseRefused")),
            }),
            _ => return Err(CanonError::BadTag("EraseReply")),
        })
    }
}

const _: () = assert!(901 <= PAGE_MAX, "a page of locks and one row more");

#[cfg(test)]
#[path = "erase_test.rs"]
mod tests;

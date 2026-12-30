//! The state of a team: who belongs to the account, with which devices, in which groups, by which rules.
//!
//! It is worked out from the entries of the team log and is stored nowhere. So nobody can change it by writing into a table, and two
//! servers with the same entries have the same state. Reading a long log takes time (50,000 entries are about 400 MB), so a server keeps
//! the states that it used last in its memory ([`TeamStates`]). A state that is not there is read again, with the same result.

use std::collections::BTreeSet;
use std::sync::Arc;

use azlin_policy::Policy;
use azlin_regbase::{AccountId, LeaderTime, MemberId};
use azlin_seams::Span;
use azlin_teamlog::{
    apply_stored, next_end, read_entry, settle, settle_and_hold, InRole, Member, NotAnEntry,
    RawEntry, Role, SentEntry, TeamState,
};
use azlin_wire::head::Header;
use azlin_wire::values::Setting;
use azlin_wire::verbs::TeamEntry;

use crate::apply::{settles_to, Code, Refusal};
use crate::entries::{each_entry, EntryKey, EntryRow, LogMark, LogOf};
use crate::error::StoreError;
use crate::restore::history::Floors;
use crate::store::RegistryRead;

/// The states of teams that this server has in its memory.
///
/// A state is found by the whole mark of its log: the hash over all entries with their times, and the time up to which the orders that
/// wait are settled. So a state that was worked out for a change which nobody committed is never found by mistake.
pub trait TeamStates {
    /// The state of the log with this mark, if it is here.
    fn at(&self, mark: &LogMark) -> Option<Arc<TeamState>>;

    /// Keeps a state. It may be forgotten at any time.
    fn keep(&self, mark: &LogMark, state: Arc<TeamState>);
}

/// Why there is no state of a team.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoTeam {
    /// The log has no entry: nobody has opened the account yet.
    #[error("the team log of the account has no entry yet")]
    NotBegun,
    /// The store did not answer, or an entry in it is damaged. It is not a team without people, and nobody may read it as one.
    #[error("the team log cannot be read: {0}")]
    Unreadable(#[from] StoreError),
}

impl Refusal for NoTeam {
    fn code(&self) -> Code {
        match self {
            NoTeam::NotBegun => Code::NotFound,
            NoTeam::Unreadable(_) => Code::NotReady,
        }
    }

    fn reason(&self) -> &'static str {
        match self {
            NoTeam::NotBegun => "no_team_log",
            NoTeam::Unreadable(_) => "team_log_unreadable",
        }
    }

    fn spent_nothing(&self) -> bool {
        true
    }
}

/// The team of `account` with its newest entry, and the latest time up to `now` for which this state is right.
///
/// As a rule that is `now`. It is earlier while the servers cannot agree how late it is and the end of a wait lies between: then it is the last
/// second before that end. Example: a phone waits until noon, the servers lost the time at eleven, and somebody asks at three. The phone still
/// waits, and that is right up to 11:59:59. The next entry of the log gets this time too.
///
/// Ten minutes later nobody can sign that state any more: the program that holds the keys refuses a head whose time is that far from its own clock,
/// and a device would refuse it as too old. So a team in which a wait would have ended gets no new head until the servers agree about the time.
///
/// # Errors
///
/// See [`NoTeam`].
///
/// Caller: [`team_now`]; whoever has the state signed. Each device lets the orders count up to the time in the signed head and compares its
/// state with the one there. With the time of three o'clock and a phone that waits it would say that the server lies.
pub fn team_as_it_stands(
    rows: &(impl RegistryRead + ?Sized),
    teams: &dyn TeamStates,
    account: &AccountId,
    now: LeaderTime,
) -> Result<(Arc<TeamState>, LeaderTime), NoTeam> {
    let mark = rows
        .log_mark(account, &LogOf::Team)?
        .ok_or(NoTeam::NotBegun)?;
    let mut state = team_at(rows, teams, &mark)?;
    let until = settles_to(rows, now)?;
    // The day in the mark says when the regular work looks again. After a contradiction that is an hour later, and the wait has ended all the same.
    if next_end(&state, mark.settled).is_some_and(|end| end <= until) {
        let mut later = TeamState::clone(&state);
        settle(&mut later, until);
        state = Arc::new(later);
    }
    if until == now {
        return Ok((state, now));
    }
    let before_the_end = next_end(&state, until).and_then(|end| end.checked_sub(Span::secs(1)));
    let right_until = before_the_end.map_or(now, |last| now.min(last));
    Ok((state, right_until))
}

/// Since when everybody who is an owner or an admin now has been one, against whom it counts. Whoever opened the account is not there.
///
/// The first seven days in such a role are a wait: before that nobody of the same role has to give way. An entry begins one when somebody
/// stands here after it who did not before. Example: while the servers cannot agree how late it is, Alice makes Bob an admin with her finger on
/// the passkey. When they know the time again it is two days later, and Bob's seven days would be five.
pub(super) fn since_when_above(state: &TeamState) -> BTreeSet<(MemberId, Role, InRole)> {
    let above = |member: &Member| {
        let (against_owners, against_others) = (
            (member.id, Role::Owner, member.in_role),
            (member.id, Role::Admin, member.admin_since),
        );
        match member.role {
            Role::Owner => vec![against_owners, against_others],
            Role::Admin => vec![against_others],
            Role::GroupAdmin | Role::Helpdesk | Role::Member | Role::Guest => Vec::new(),
        }
    };
    state
        .members()
        .flat_map(above)
        .filter(|(_, _, since)| match since {
            InRole::FromTheStart => false,
            InRole::Since(_) => true,
        })
        .collect()
}

/// The state of the team of `account` at `now`: after the newest entry, with every order that waited and counts since then.
///
/// Example: a second owner is taken out on Friday, and that counts 48 hours later. On Sunday evening he is out for whoever asks here, also
/// when the regular work of the group has not come to this account yet.
///
/// While the servers cannot agree how late it is, no wait ends. The state is a copy then in which the open waits have no end, so it does not
/// matter that somebody asks it with his own clock whether a phone is in. Nobody signs this copy: for that there is [`team_as_it_stands`].
///
/// # Errors
///
/// See [`NoTeam`].
///
/// Caller: every order that asks who somebody is, `member_get`, the tables of the spaces.
pub fn team_now(
    rows: &(impl RegistryRead + ?Sized),
    teams: &dyn TeamStates,
    account: &AccountId,
    now: LeaderTime,
) -> Result<Arc<TeamState>, NoTeam> {
    let (state, right_until) = team_as_it_stands(rows, teams, account, now)?;
    if right_until == now {
        return Ok(state);
    }
    let mut without_an_end = TeamState::clone(&state);
    settle_and_hold(&mut without_an_end, right_until);
    Ok(Arc::new(without_an_end))
}

/// The rules that hold for somebody in the team, see [`TeamState::policy_for`].
///
/// Caller: [`member_policy`], the orders of the spaces.
pub fn policy_of(team: &TeamState, member: &MemberId, now: LeaderTime) -> Policy {
    team.policy_for(member, now)
}

/// [`policy_of`], for whoever has no state of the team at hand. The rows have the rules too, for the few questions that need one field.
/// This asks the log, because the rows of a group say only what the group itself makes stricter.
///
/// # Errors
///
/// See [`NoTeam`].
///
/// Caller: whoever makes a link or opens a file request.
pub fn member_policy(
    rows: &(impl RegistryRead + ?Sized),
    teams: &dyn TeamStates,
    account: &AccountId,
    member: &MemberId,
    now: LeaderTime,
) -> Result<Policy, NoTeam> {
    let team = team_now(rows, teams, account, now)?;
    Ok(policy_of(&team, member, now))
}

/// When all devices of this person but one, or all of them, were taken out for the last time.
///
/// Example: Anna's phone is stolen, and she locks everything but her laptop at noon. Her links from before noon do not open, because the thief may
/// have made some of them. Somebody who sells an old phone takes out this one device, and her links go on.
///
/// Caller: whoever opens a link, with the team of [`team_now`].
pub fn locked_at(team: &TeamState, member: &MemberId) -> Option<LeaderTime> {
    team.member(member)?.locked_at
}

/// The state of a team at the mark of its log, from the memory or from the entries.
pub(super) fn team_at(
    rows: &(impl RegistryRead + ?Sized),
    teams: &dyn TeamStates,
    mark: &LogMark,
) -> Result<Arc<TeamState>, StoreError> {
    if let Some(state) = teams.at(mark) {
        return Ok(state);
    }
    let state = Arc::new(read_again(rows, mark)?);
    teams.keep(mark, Arc::clone(&state));
    Ok(state)
}

/// The state of an account before its first entry: nobody is in it. After a restore of the storage that entry names the restore, as every other
/// does.
pub(super) fn before_the_first(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
) -> Result<TeamState, StoreError> {
    let mut state = TeamState::empty(*account);
    Floors::read(rows)?.raise_to_the_newest(&mut state)?;
    Ok(state)
}

/// Works the state out from the first entry on. Nobody asks the signatures again: they were right when the entry came, and a key that
/// signed last year may be gone since.
///
/// After a restore of the whole storage the next entry has to carry its number. Example: a laptop that was off sends the entry that it signed
/// before the restore, and it is refused, because it was written for a log that no longer goes on like that.
fn read_again(
    rows: &(impl RegistryRead + ?Sized),
    mark: &LogMark,
) -> Result<TeamState, StoreError> {
    let floors = Floors::read(rows)?;
    let mut state = TeamState::empty(mark.account);
    let mut read: Option<LogMark> = None;
    each_entry(
        rows,
        &mark.account,
        EntryKey::first_of(LogOf::Team),
        |row| -> Result<(), StoreError> {
            let entry = stored(&row)?;
            floors.raise(&mut state, entry.epoch)?;
            apply_stored(&mut state, &entry, row.time)
                .map_err(|_| StoreError::Corrupt("an entry of a team log that its log refuses"))?;
            read = Some(LogMark::after(read.as_ref(), &row, None));
            Ok(())
        },
    )?;
    if read.is_none_or(|read| read.run != mark.run) {
        return Err(StoreError::Corrupt("a team log beside its mark"));
    }
    floors.raise_to_the_newest(&mut state)?;
    settle(&mut state, mark.settled);
    Ok(state)
}

/// The entry in a row.
fn stored(row: &EntryRow) -> Result<RawEntry, StoreError> {
    const DAMAGED: StoreError = StoreError::Corrupt("an entry of a team log");
    let sent = TeamEntry::decode(&row.entry).map_err(|_| DAMAGED)?;
    let entry = raw(&sent).map_err(|_| DAMAGED)?;
    if entry.hash != row.hash || entry.seq != row.key.seq || entry.account != row.account {
        return Err(DAMAGED);
    }
    Ok(entry)
}

/// The entry of a message, as the rules of the team log read it. Its signatures are not checked yet.
pub(super) fn raw(sent: &TeamEntry) -> Result<RawEntry, NotAnEntry> {
    read_entry(SentEntry {
        entry: sent.entry.as_bytes().to_vec(),
        signatures: sent.signatures.as_bytes().to_vec(),
        cosigners: sent
            .cosigners
            .as_slice()
            .iter()
            .map(|cosigner| (cosigner.by, cosigner.signatures.as_bytes().to_vec()))
            .collect(),
        passkeys: sent.passkeys.as_slice().to_vec(),
        names: match &sent.names {
            Setting::Is(names) => Some(names.as_bytes().to_vec()),
            Setting::Unset => None,
        },
    })
}

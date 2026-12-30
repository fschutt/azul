//! What lies in the file requests of an account, for the device that takes it out, and who hears where a file is stored.
//!
//! ```text
//!  request 1 │ the scans of the printer, in "office"    ──► Anna changes "office": she gets them
//!  request 2 │ the applications, in "personnel"         ──► she is not in "personnel": the list leaves it out
//! ```

use std::collections::BTreeMap;
use std::ops::Bound;

use azlin_contract::native::Right;
use azlin_regbase::{AccountId, DropId, LeaderTime, ObjectName, RequestId, SpaceId};
use azlin_spaces::{GrantRole, Grantee};
use azlin_wire::values::{ObjectLength, Setting, Signatures};
use azlin_wire::verbs::{AfterDrop, InboxFile, InboxList, InboxOf, Rest};

use crate::check::Known;
use crate::dispatch::links::look::{has, request};
use crate::dispatch::team_log::{team_now, NoTeam, TeamStates};
use crate::error::StoreError;
use crate::share_rows::{each_share_row, Here, RequestPart, ShareFact, ShareRowKey};
use crate::space_rows::{Further, SpaceFact, SpacePart, SpaceRowKey};
use crate::store::RegistryRead;
use crate::sync_rows::{ObjectAt, ObjectSeen};

/// Behind every file of a request, whether it lies there or was taken out.
const BEHIND_ALL: RequestPart = RequestPart::Gone(DropId::from_bytes([0xff; 16]));

/// A part of the list, in the order of the requests and of the ids of the files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Files {
    /// The files.
    pub files: Vec<InboxFile>,
    /// Whether there are more behind them.
    pub rest: Rest,
}

/// Which spaces of the account he may change, as far as somebody has asked.
struct Mine<'a, R: RegistryRead + ?Sized> {
    view: &'a R,
    teams: &'a dyn TeamStates,
    by: &'a Known,
    now: LeaderTime,
    known: BTreeMap<SpaceId, bool>,
}

impl<R: RegistryRead + ?Sized> Mine<'_, R> {
    fn may_change(&mut self, space: SpaceId) -> Result<bool, StoreError> {
        if let Some(may) = self.known.get(&space) {
            return Ok(*may);
        }
        let may = has(
            self.view,
            self.teams,
            self.by,
            Right::Change,
            space,
            self.now,
        )?;
        self.known.insert(space, may);
        Ok(may)
    }
}

/// The files in the requests of `account` that `by` asks for.
///
/// Whether he may change the space of a request is looked up here, request by request and in the state from which the rows come. A request of a
/// space in which he only reads is left out: whoever takes a file out of a request writes it into the space.
///
/// # Errors
/// The store did not answer, or a row is damaged. It is never an empty list: a device would take that for "there is no mail".
pub fn files<R: RegistryRead + ?Sized>(
    view: &R,
    teams: &dyn TeamStates,
    by: &Known,
    account: &AccountId,
    ask: &InboxList,
    now: LeaderTime,
) -> Result<Files, StoreError> {
    let mut mine = Mine {
        view,
        teams,
        by,
        now,
        known: BTreeMap::new(),
    };
    let mut wanted = |space: SpaceId| -> Result<Option<SpaceId>, StoreError> {
        let asked = match ask.of {
            InboxOf::Everything | InboxOf::Request { .. } => true,
            InboxOf::Space { space: of } => of == space,
        };
        Ok((asked && mine.may_change(space)?).then_some(space))
    };
    let first = match ask.of {
        InboxOf::Everything | InboxOf::Space { .. } => RequestId::from_bytes([0; 16]),
        InboxOf::Request { request } => request,
    };
    // the space of the request in which the reading stands, when its files belong into the list
    let mut of: Option<SpaceId> = None;
    let mut from = match ask.after {
        AfterDrop::Start => Bound::Included(ShareRowKey::Request(first, RequestPart::Now)),
        AfterDrop::Drop { request: id, drop } => {
            if let Some(now) = request(view, account, &id)? {
                of = wanted(now.space)?;
            }
            Bound::Excluded(ShareRowKey::Request(id, RequestPart::Here(drop)))
        }
    };
    let most = usize::try_from(ask.most.get()).unwrap_or(usize::MAX);
    let mut found = Files {
        files: Vec::new(),
        rest: Rest::End,
    };
    // A request that has run for years has ten thousand rows of files that were taken out, and they stand behind the ones that lie there. The
    // reading goes on behind them all.
    loop {
        let mut next = None;
        each_share_row(view, account, from.as_ref(), |row| {
            match row.fact {
                ShareFact::Request(now) => {
                    let id = now.request();
                    if matches!(ask.of, InboxOf::Request { request } if request != id) {
                        return Ok(Further::Enough);
                    }
                    of = wanted(now.space)?;
                    if of.is_none() {
                        next = Some(id);
                        return Ok(Further::Enough);
                    }
                }
                ShareFact::Here(here) => {
                    let sent = here.row.what.sent;
                    let Some(space) = of else {
                        next = Some(sent.request);
                        return Ok(Further::Enough);
                    };
                    if is_hidden(view, account, space, &here)? {
                        return Ok(Further::Yes);
                    }
                    if found.files.len() >= most {
                        found.rest = Rest::More;
                        return Ok(Further::Enough);
                    }
                    found.files.push(shown(&here, space)?);
                }
                ShareFact::Gone(gone) => {
                    next = Some(gone.row.what.sent.request);
                    return Ok(Further::Enough);
                }
                ShareFact::Link(_)
                | ShareFact::Used(..)
                | ShareFact::Block(_)
                | ShareFact::Replaced(_)
                | ShareFact::Name(_) => {
                    return Err(StoreError::Corrupt("a row of a link behind the requests"))
                }
            }
            Ok::<Further, StoreError>(Further::Yes)
        })?;
        match next {
            Some(id) => from = Bound::Excluded(ShareRowKey::Request(id, BEHIND_ALL)),
            None => return Ok(found),
        }
    }
}

/// Whether nobody can read a file for now, although no device has taken it out of its request.
///
/// Somebody has given the order to erase it, and for two days another person can stop that. If nobody does, the file leaves the request then. If somebody
/// does, it stands in the list again. A file whose object is not there at all is still on its way out of a copy: the list has it, and whoever asks for
/// it hears when it comes.
fn is_hidden<R: RegistryRead + ?Sized>(
    view: &R,
    account: &AccountId,
    space: SpaceId,
    here: &Here,
) -> Result<bool, StoreError> {
    let sent = here.row.what.sent;
    let object = view.object(&ObjectAt {
        account: *account,
        space,
        name: ObjectName::Drop {
            request: sent.request,
            drop: sent.drop,
        },
    })?;
    Ok(object.is_some_and(|object| matches!(object.seen, ObjectSeen::Hidden { .. })))
}

fn shown(here: &Here, space: SpaceId) -> Result<InboxFile, StoreError> {
    const DAMAGED: StoreError = StoreError::Corrupt("a file that nobody can write down");
    let what = here.row.what;
    let sender = match &here.sender {
        Some(set) => Setting::Is(Signatures::new(set.as_bytes().to_vec()).ok_or(DAMAGED)?),
        None => Setting::Unset,
    };
    Ok(InboxFile {
        request: what.sent.request,
        drop: what.sent.drop,
        space,
        length: ObjectLength::new(what.sent.length).ok_or(DAMAGED)?,
        hash: what.sent.hash,
        time: here.row.at,
        sender,
        first: what.first.map_or(Setting::Unset, Setting::Is),
    })
}

/// Whether somebody has a grant in the space that lets him send files to this request. He hears then which servers have his file, so that his
/// program can delete its own copy. Whoever only found the address in a mail hears that the file is there, and not the names of our servers.
///
/// # Errors
/// The store did not answer. That is never "he has none".
pub fn sends_by_a_grant<R: RegistryRead + ?Sized>(
    view: &R,
    teams: &dyn TeamStates,
    by: &Known,
    (account, space): (AccountId, SpaceId),
    request: &RequestId,
    now: LeaderTime,
) -> Result<bool, StoreError> {
    // first whether his credential still counts, and reaches into this space
    if !has(view, teams, by, Right::Own, space, now)? {
        return Ok(false);
    }
    let who = by.who;
    let names = if who.account == account {
        let team = match team_now(view, teams, &account, now) {
            Ok(team) => team,
            Err(NoTeam::NotBegun) => return Ok(false),
            Err(NoTeam::Unreadable(why)) => return Err(why),
        };
        let groups = team.effective_groups(&who.member, now).into_iter();
        let mut names: Vec<Grantee> = groups.map(Grantee::Group).collect();
        names.push(Grantee::Member(who.member));
        names
    } else {
        vec![Grantee::External {
            account: who.account,
            member: who.member,
        }]
    };
    let role = GrantRole::Uploader { request: *request };
    for name in names {
        let key = SpaceRowKey::Of(space, SpacePart::Grant(name));
        match view.space_row(&account, &key)?.map(|row| row.fact) {
            None => {}
            Some(SpaceFact::Grant(_, grant)) if grant.is_active() && grant.role == role => {
                return Ok(true);
            }
            Some(SpaceFact::Grant(..)) => {}
            Some(_) => {
                return Err(StoreError::Corrupt(
                    "a grant with the row of something else",
                ))
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
#[path = "inbox_test.rs"]
mod tests;

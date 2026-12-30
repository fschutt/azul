//! File requests: a file comes in, and a device of the space takes it out.
//!
//! A file request is made and ended by an entry in the signed member list of its space, so nobody makes one here. What the servers add is how
//! much came in. When a file is taken in stands in libs/requests, once, for the server that is asked and for this order.
//!
//! ```text
//!  a stranger ──► request_upload ──► [Upload]        the file lies there, and the request counts it
//!  a device   ──► object_delete  ──► [`taken_out`]   its bytes go, and a row stays that says that it was there
//! ```
//!
//! Example: a printer in an office sends scans to a request. It sends one twice, because the answer to the first time got lost, and by then
//! Anna has already moved the scan into a folder. The row that stayed says that this scan was there, and nobody gets it a second time.

pub mod inbox;

use std::collections::BTreeMap;

use azlin_links::resolve::over;
use azlin_links::PublicLinkId;
use azlin_regbase::{AccountId, DropId, LeaderTime, RequestId, Sent, SignatureSet, SpaceId};
use azlin_requests::{receive, Coming, Counted, DropRow, Full, Known, Received, Refused};
use azlin_spaces::RequestRow;

use super::links::look::{record_of, request, under_id, when_locked, UnderId};
use super::team_log::TeamStates;
use super::{AccountNeeds, Entry, Kind, Order, Reply};
use crate::apply::{Applied, Code, Refusal};
use crate::error::{ApplyError, StoreError};
use crate::share_rows::{
    Gone, Here, RequestNow, RequestPart, ShareFact, ShareRowKey, ShareRowOf, SharedId,
};
use crate::store::{Change, RegistryRead};

/// A file, or a piece of one, that somebody sends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upload {
    /// Whose request it is.
    pub account: AccountId,
    /// What comes.
    pub coming: Coming,
    /// The signatures of the sender, for a request that takes files from one sender only.
    pub sender: Option<SignatureSet>,
}

/// The orders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestsCmd {
    /// `request_upload`. The bytes of the file are written in the same step, and only when this order takes it.
    Upload(Upload),
}

closed_enum! {
    /// Why nobody writes the bytes of a file.
    NotTaken, "refusal of a file for a request", {
        /// The account has no such request.
        NoRequest = 1 => "no_such_request",
        /// The same file is there already, or was. It is no fault: the sender did not get his answer.
        ThereAlready = 2 => "file_is_there",
        /// Another file has this number.
        IdTaken = 3 => "number_of_another_file",
        /// The request was ended, its time has passed, or its link is over or paused.
        Over = 4 => "request_is_over",
        /// The first piece of the file is not here.
        NoFirst = 5 => "no_first_piece",
        /// The sender of this request has not signed the file.
        OtherSender = 6 => "not_from_the_sender",
        /// The request holds as many files as it may.
        TooManyFiles = 7 => "too_many_files",
        /// The file does not fit into the bytes of the request.
        TooManyBytes = 8 => "too_many_bytes",
    }
}

impl Refusal for NotTaken {
    fn code(&self) -> Code {
        match self {
            NotTaken::NoRequest => Code::NotFound,
            NotTaken::ThereAlready | NotTaken::IdTaken | NotTaken::NoFirst => Code::Conflict,
            NotTaken::Over | NotTaken::OtherSender => Code::Forbidden,
            NotTaken::TooManyFiles | NotTaken::TooManyBytes => Code::QuotaExceeded,
        }
    }

    fn reason(&self) -> &'static str {
        self.as_str()
    }

    fn spent_nothing(&self) -> bool {
        true
    }
}

impl From<Refused> for NotTaken {
    fn from(why: Refused) -> NotTaken {
        match why {
            Refused::NoRequest => NotTaken::NoRequest,
            Refused::IdTaken => NotTaken::IdTaken,
            Refused::Over => NotTaken::Over,
            Refused::NoFirst => NotTaken::NoFirst,
            Refused::NotFromTheSender => NotTaken::OtherSender,
            Refused::Full(Full::Files) => NotTaken::TooManyFiles,
            Refused::Full(Full::Bytes) => NotTaken::TooManyBytes,
        }
    }
}

/// The answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestsReply {
    /// The file is in.
    Taken,
    /// Nobody writes its bytes.
    Refused(NotTaken),
}

impl Order for RequestsCmd {
    type Reply = RequestsReply;

    fn kind(&self) -> Kind {
        match self {
            RequestsCmd::Upload(_) => Kind::RequestUpload,
        }
    }

    fn account(&self) -> AccountId {
        match self {
            RequestsCmd::Upload(upload) => upload.account,
        }
    }

    fn needs(&self) -> AccountNeeds {
        match self {
            RequestsCmd::Upload(_) => AccountNeeds::Writes,
        }
    }

    fn apply(
        &self,
        view: &impl RegistryRead,
        entry: &Entry<'_>,
    ) -> Result<Applied<RequestsReply>, ApplyError> {
        let RequestsCmd::Upload(upload) = self;
        let taken = match take(view, entry.checks.teams, upload, entry.ctx.now)? {
            Ok(taken) => taken,
            Err(why) => return Ok(Applied::nothing(RequestsReply::Refused(why))),
        };
        let Taken { here, request } = taken;
        Ok(Applied {
            changes: vec![
                put(upload.account, ShareFact::Request(request)),
                put(upload.account, ShareFact::Here(here)),
            ],
            // The devices hear of the file from the feed, which reads the new file itself (`inbox_item`).
            events: Vec::new(),
            effects: Vec::new(),
            reply: RequestsReply::Taken,
        })
    }
}

impl Reply for RequestsReply {
    fn refusal(&self) -> Option<&dyn Refusal> {
        match self {
            RequestsReply::Taken => None,
            RequestsReply::Refused(why) => Some(why),
        }
    }
}

fn put(account: AccountId, fact: ShareFact) -> Change {
    Change::PutShareRow(ShareRowOf { account, fact })
}

/// The rows of a file that is taken in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Taken {
    /// The file.
    pub here: Here,
    /// Its request, with the new numbers.
    pub request: RequestNow,
}

/// Whether a file is taken in. A server asks this before it reads the bytes, so nobody sends a gigabyte to a request that is over, and the
/// order asks it again: of two senders at the same moment only one gets the last place.
///
/// # Errors
/// The store did not answer, or a row is damaged.
pub fn take<R: RegistryRead + ?Sized>(
    view: &R,
    teams: &dyn TeamStates,
    upload: &Upload,
    now: LeaderTime,
) -> Result<Result<Taken, NotTaken>, StoreError> {
    let Upload {
        account,
        coming,
        sender,
    } = upload;
    let sent = &coming.sent;
    let Some(row) = request(view, account, &sent.request)? else {
        return Ok(Err(NotTaken::NoRequest));
    };
    let same_id = drop_row(view, account, sent)?;
    let first = match &coming.first {
        // A first piece that a device has taken out is gone with its file, so nothing is added to it.
        Some(first) => here(view, account, &sent.request, first)?.map(|here| here.row),
        None => None,
    };
    let known = Known {
        request: Some(&row.row),
        counted: row.counted,
        same_id: same_id.as_ref(),
        first: first.as_ref(),
    };
    let (new, counted) = match receive(known, *coming, sender.as_ref(), now) {
        Received::Now { row, counted } => (row, counted),
        Received::Already { row: _ } => return Ok(Err(NotTaken::ThereAlready)),
        Received::Refused(why) => return Ok(Err(why.into())),
    };
    // Whoever set the request last has locked all his other devices since. Nobody knows then whether it was he or the thief with his phone.
    let set = &row.row;
    let locked = when_locked(view, teams, &set.by.account, &set.by.member, now)?;
    if locked.is_some_and(|locked| locked >= set.set_at) {
        return Ok(Err(NotTaken::Over));
    }
    if let Some(link) = &row.link {
        if link_is_over(view, teams, account, link, now)? {
            return Ok(Err(NotTaken::Over));
        }
    }
    Ok(Ok(Taken {
        here: Here {
            row: new,
            sender: sender.clone(),
        },
        request: RequestNow { counted, ..row },
    }))
}

/// Whether the link of a request is over, or waits. Its visitors know the address of the request, so it takes nothing while nobody can open the
/// link: Anna has paused it, or somebody has reported it and the operator has blocked it.
fn link_is_over<R: RegistryRead + ?Sized>(
    view: &R,
    teams: &dyn TeamStates,
    account: &AccountId,
    link: &PublicLinkId,
    now: LeaderTime,
) -> Result<bool, StoreError> {
    match under_id(view, account, link)? {
        Some(UnderId::Link(row)) => {
            let record = record_of(view, teams, account, &row, now)?;
            Ok(record.is_paused() || over(&record, now).is_some())
        }
        // the link got a new key, and a new request with it
        Some(UnderId::Replaced(_)) => Ok(true),
        None => Err(StoreError::Corrupt("a request of a link that is not there")),
    }
}

/// The row of a file that lies there.
///
/// # Errors
/// The store did not answer, or the row is damaged.
pub fn here<R: RegistryRead + ?Sized>(
    view: &R,
    account: &AccountId,
    request: &RequestId,
    drop: &DropId,
) -> Result<Option<Here>, StoreError> {
    let key = ShareRowKey::Request(*request, RequestPart::Here(*drop));
    match view.share_row(account, &key)?.map(|row| row.fact) {
        None => Ok(None),
        Some(ShareFact::Here(here)) => Ok(Some(here)),
        Some(_) => Err(StoreError::Corrupt("a file with the row of something else")),
    }
}

/// The row of a file with this number, whether it lies there or a device has taken it out.
fn drop_row<R: RegistryRead + ?Sized>(
    view: &R,
    account: &AccountId,
    sent: &Sent,
) -> Result<Option<DropRow>, StoreError> {
    if let Some(here) = here(view, account, &sent.request, &sent.drop)? {
        return Ok(Some(here.row));
    }
    let key = ShareRowKey::Request(sent.request, RequestPart::Gone(sent.drop));
    match view.share_row(account, &key)?.map(|row| row.fact) {
        None => Ok(None),
        Some(ShareFact::Gone(gone)) => Ok(Some(gone.row)),
        Some(_) => Err(StoreError::Corrupt("a file with the row of something else")),
    }
}

// ---- for the orders of the member list and of the files ----

/// The row of a file request after an entry of the member list has set or ended it. What came in is counted on: an entry that gives the
/// request more room does not give it more than that.
///
/// # Errors
/// The number of the request belongs to another account or to another space. The entry is refused then: nobody makes a request with a number
/// that somebody else has.
///
/// Caller: the orders `request_create`, `request_set` and `request_revoke` of the member list.
pub fn written<R: RegistryRead + ?Sized>(
    view: &R,
    account: AccountId,
    space: SpaceId,
    row: RequestRow,
) -> Result<Result<Change, NumberTaken>, StoreError> {
    let id = row.request.request;
    let before = match view.share_owner(&SharedId::Request(id))? {
        None => None,
        Some(owner) if owner.is(&account) => request(view, &account, &id)?,
        Some(_) => return Ok(Err(NumberTaken)),
    };
    let now = match before {
        Some(before) if before.space == space => RequestNow { row, ..before },
        Some(_) => return Ok(Err(NumberTaken)),
        None => RequestNow {
            space,
            row,
            counted: Counted::default(),
            link: None,
        },
    };
    Ok(Ok(put(account, ShareFact::Request(now))))
}

/// The number of a file request is the one of another request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("another file request has this number")]
pub struct NumberTaken;

/// The changes for files that a device takes out, all of them in one step. A file that lies there in five pieces goes with all five, so nobody
/// sees a part of it.
///
/// Files that are not there are passed over: the device did not get its first answer and asks again.
///
/// # Errors
/// The store did not answer, or a row is damaged.
///
/// Caller: the order `object_delete`, for the names [`azlin_regbase::ObjectName::Drop`] in it.
pub fn taken_out<R: RegistryRead + ?Sized>(
    view: &R,
    account: AccountId,
    files: &[(RequestId, DropId)],
    at: LeaderTime,
) -> Result<Vec<Change>, StoreError> {
    let mut changes = Vec::new();
    let mut requests: BTreeMap<RequestId, RequestNow> = BTreeMap::new();
    let mut seen = std::collections::BTreeSet::new();
    for (id, drop) in files {
        if !seen.insert((*id, *drop)) {
            continue;
        }
        let Some(Here { row, sender: _ }) = here(view, &account, id, drop)? else {
            continue;
        };
        let now = match requests.remove(id) {
            Some(now) => now,
            None => request(view, &account, id)?
                .ok_or(StoreError::Corrupt("a file without its request"))?,
        };
        let counted = row.taken_out(now.counted);
        requests.insert(*id, RequestNow { counted, ..now });
        changes.push(put(account, ShareFact::Gone(Gone { row, at })));
        changes.push(Change::DropShareRow {
            account,
            request: *id,
            drop: *drop,
        });
    }
    let requests = requests.into_values();
    changes.extend(requests.map(|now| put(account, ShareFact::Request(now))));
    Ok(changes)
}

// ---- the bytes in the log ----

variants_in_bytes! { RequestsCmd {
    1 => Upload(upload),
} }

fields_in_bytes! { Upload { account, coming, sender } }

variants_in_bytes! { RequestsReply {
    1 => Taken,
    2 => Refused(why),
} }

#[cfg(test)]
#[path = "requests_test.rs"]
mod tests;

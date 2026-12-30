//! Files that come in through a file request, and the list of them for the device that takes them out.
//!
//! ```text
//!  a tenant ──► request_upload ──► looks at the rows: "may it come at all?"
//!                              ──► the sealed bytes go to the disks
//!                              ──► one entry: the file, the count of the request, and its bytes  ──► "it is there"
//!  a device ──► inbox_list     ──► the files of the requests in spaces that it may change
//! ```
//!
//! Whether a request takes a file stands in `libs/requests`, and the registry asks it ([`azlin_registry::dispatch::requests`]). The making and the end of a
//! request are entries of the signed member list and go through `spaces.rs`.
//!
//! # What a stranger hears
//!
//! Everybody who has the address of a request may send, and most of them belong to no account. Such a sender hears that the file is there, or why not:
//! "the request is over", "it takes no file of this size". He does not hear that the account has not paid, how large it is, or which servers have the
//! file. Somebody with a grant for the request hears all of it. Example: the server that takes in mail deletes a mail on its own disk only when enough
//! of our servers have signed for it.

use std::sync::Arc;

use azlin_content::PackName;
use azlin_proto::units::ByteSize;
use azlin_regbase::{AccountId, Sent, SignatureSet};
use azlin_registry::dispatch::requests::inbox::{files, sends_by_a_grant};
use azlin_registry::dispatch::requests::{here, take, NotTaken, Upload};
use azlin_requests::{check_beginning, Coming as Piece};
use azlin_wire::bad::Bad;
use azlin_wire::ids::ObjectName;
use azlin_wire::refuse::Missing;
use azlin_wire::values::{List, Setting};
use azlin_wire::verbs::{
    DropReceipts, Dropped, Inbox, InboxList, InboxListAnswer, InboxOf, MayLose, ObjectClass,
    PackReceipt, Pieces, RequestUpload, RequestUploadAnswer,
};
use tokio::sync::mpsc;

use super::account::Writes;
use super::allowed::objects::TakenIn;
use super::allowed::{may, About, Allowed, Asked, Asker, Kind};
use super::answer::Refused;
use super::between::Body;
use super::limit::{BehindTheLine, Crossing, Line};
use super::links::known;
use super::mark::{Holds, Mark};
use super::packs::{beginning, bring, write, Coming, Piece as Part};
use super::reply::{receipts, Reply};
use super::room::Room;
use super::session::Guest;
use super::store::{Moves, Store, Way};
use super::verbs::Inner;

impl Asked for RequestUpload {
    fn about(&self) -> About {
        About::Request(self.request)
    }

    fn moves(&self) -> Moves {
        Moves::Bytes
    }
}

impl Asked for InboxList {
    fn about(&self) -> About {
        match self.of {
            InboxOf::Everything => About::Account,
            InboxOf::Space { space } => About::Space(space),
            InboxOf::Request { request } => About::Request(request),
        }
    }
}

// ---- a file comes in ----

/// What a sender hears besides "it is there".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hears {
    /// He has a grant for this request: where the file lies, and what is wrong with the account.
    All,
    /// He has the address of the request and nothing else.
    OnlyThatItIsThere,
}

/// What the rows say to a file before its first byte comes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Before {
    /// It may come.
    Comes,
    /// It came before, and lies there.
    LiesThere,
    /// It came before, and a device of the space has taken it out.
    WasTakenOut,
    Refused(NotTaken),
}

/// Takes in one sealed file, or one piece of a long one.
pub(super) async fn request_upload<S: Store>(
    allowed: Allowed<S, may::Drop>,
    ask: RequestUpload,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    let file = file_of(allowed.account(), &ask)?;
    let (before, hears) = asked_before(&allowed, &file).await?;
    let said = match before {
        Before::Comes => comes_in(allowed, file, hears, body).await,
        Before::LiesThere => is_there(&allowed, &file, hears, Again::Already).await,
        Before::WasTakenOut => match hears {
            Hears::All => Reply::header(RequestUploadAnswer {
                outcome: Dropped::TakenOut,
            }),
            Hears::OnlyThatItIsThere => came_before(),
        },
        Before::Refused(why) => not_taken(why),
    };
    said.or_else(|why| told(why, hears))
}

/// The question in the words of the registry.
fn file_of(account: AccountId, ask: &RequestUpload) -> Result<Upload, Refused> {
    let sender = match &ask.sender {
        Setting::Is(set) => {
            let set = SignatureSet::from_bytes(set.as_bytes());
            Some(set.map_err(|_| Refused::Bad(Bad::NotAllowed { field: "sender" }))?)
        }
        Setting::Unset => None,
    };
    Ok(Upload {
        account,
        coming: Piece {
            sent: Sent {
                request: ask.request,
                drop: ask.drop,
                length: ask.length.get(),
                hash: ask.hash,
            },
            first: match ask.first {
                Setting::Is(first) => Some(first),
                Setting::Unset => None,
            },
        },
        sender,
    })
}

/// Asks the rows of this server. They can be a second behind the leader, so a no is asked once more when this server has read on: the manager has just
/// given the request more room and told the tenant to send again.
async fn asked_before<S: Store>(
    allowed: &Allowed<S, may::Drop>,
    file: &Upload,
) -> Result<(Before, Hears), Refused> {
    let first = look(allowed, file).await?;
    match first.0 {
        Before::Comes | Before::LiesThere | Before::WasTakenOut => return Ok(first),
        Before::Refused(_) => {}
    }
    allowed.catch_up().await?;
    look(allowed, file).await
}

async fn look<S: Store>(
    allowed: &Allowed<S, may::Drop>,
    file: &Upload,
) -> Result<(Before, Hears), Refused> {
    let now = allowed.free().now();
    let by = match allowed.asker() {
        // The question itself needs no credential, so nobody has looked yet whether this one has run out.
        Asker::Known(known) if now < known.until => Some((**known).clone()),
        Asker::Known(_) | Asker::Stranger | Asker::OtherNode => None,
    };
    let (file, space) = (file.clone(), allowed.space());
    let looked = allowed.look_with(move |rows, checks| {
        let sent = &file.coming.sent;
        let before = match take(rows, checks.teams, &file, now)? {
            Ok(_) => Before::Comes,
            Err(NotTaken::ThereAlready) => {
                match here(rows, &file.account, &sent.request, &sent.drop)? {
                    Some(_) => Before::LiesThere,
                    None => Before::WasTakenOut,
                }
            }
            Err(why) => Before::Refused(why),
        };
        let hears = match &by {
            None => Hears::OnlyThatItIsThere,
            Some(by) => {
                let place = (file.account, space);
                if sends_by_a_grant(rows, checks.teams, by, place, &sent.request, now)? {
                    Hears::All
                } else {
                    Hears::OnlyThatItIsThere
                }
            }
        };
        Ok((before, hears))
    });
    looked.await
}

/// A file that is allowed to come. Its place among the bodies that move is free again when this is dropped.
struct Arrival<S: Store> {
    allowed: Allowed<S, may::Drop>,
    file: Upload,
    hears: Hears,
    room: Room,
    _turn: S::Turn,
}

async fn comes_in<S: Store>(
    allowed: Allowed<S, may::Drop>,
    file: Upload,
    hears: Hears,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    let length = file.coming.sent.length;
    let room = allowed.room(Writes::of(ObjectClass::Drop))?;
    let size = ByteSize::new(length);
    allowed.fits(room, size).await?;
    let first = beginning(body, length).await?;
    check_beginning(&first).map_err(Refused::NotSealed)?;
    let limit = allowed.rules().answer;
    let arrival = Arrival {
        _turn: allowed.turn(Way::In, size).await?,
        allowed,
        file,
        hears,
        room,
    };
    let work = |pieces, line| keep(arrival, pieces, line);
    bring(first, body, limit, BehindTheLine::MayBeDone, work).await
}

/// Writes a file to the disks and has the metadata group take it in. The line is that entry. Before it a file that breaks off leaves no trace, and the
/// sender begins again. After it he sends the same file once more and hears that it is there.
async fn keep<S: Store>(
    arrival: Arrival<S>,
    pieces: mpsc::Receiver<Part>,
    line: Line,
) -> Result<Reply<S>, Refused> {
    let Arrival {
        allowed,
        file,
        hears,
        room,
        _turn,
    } = arrival;
    let Sent { length, hash, .. } = file.coming.sent;
    let coming = Coming::new(&allowed, pieces);
    let written = write(room, length, &hash, coming).await?;
    match line.cross() {
        Crossing::Goes => {}
        Crossing::Closed => {
            allowed.forget(&written).await;
            return Err(Refused::TooFew);
        }
    }
    match allowed.take_in(&written, file.clone(), &mark(hash)).await? {
        TakenIn::Now => is_there(&allowed, &file, hears, Again::Now).await,
        // the same sender had two connections, and the other one was faster
        TakenIn::Refused(NotTaken::ThereAlready) => {
            is_there(&allowed, &file, hears, Again::Already).await
        }
        TakenIn::Refused(why) => not_taken(why),
        TakenIn::Full => Err(allowed.full(room).await),
    }
}

/// The mark of an object that came in through a request.
const fn mark(hash: PackName) -> Mark {
    Mark {
        holds: Holds::Files,
        hash,
    }
}

/// Whether a file came with this question or before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Again {
    Now,
    Already,
}

/// What somebody hears who has only the address of the request and sends a file for the second time.
///
/// It is the same answer whether the file lies there or a device has taken it out, and no server is asked for it: neither the words nor the time
/// that they take say when somebody reads his files. How safe the file is he has heard when it came.
fn came_before<S: Store>() -> Result<Reply<S>, Refused> {
    let pieces = Pieces::Home {
        may_lose: MayLose::NoServer,
    };
    dropped(Dropped::Already { pieces }, Vec::new())
}

/// "It is there", with what the sender may hear of where.
///
/// That nobody can tell where the pieces are is no failure of the upload: the file is in its request, and a sender who hears "no" would send it again
/// under a new number. He hears that no server may be lost now, and when he needs a receipt he asks once more.
async fn is_there<S: Store>(
    allowed: &Allowed<S, may::Drop>,
    file: &Upload,
    hears: Hears,
    again: Again,
) -> Result<Reply<S>, Refused> {
    match (again, hears) {
        (Again::Already, Hears::OnlyThatItIsThere) => return came_before(),
        (Again::Now, _) | (Again::Already, Hears::All) => {}
    }
    let sent = file.coming.sent;
    let name = ObjectName::Drop {
        request: sent.request,
        drop: sent.drop,
    };
    let (pieces, signed) = match allowed.stored(&name, &mark(sent.hash)).await {
        Ok(stored) => (stored.pieces, stored.receipts),
        Err(_) => {
            let may_lose = MayLose::NoServer;
            (Pieces::NotHome { may_lose }, Vec::new())
        }
    };
    let outcome = match again {
        Again::Now => Dropped::Now { pieces },
        Again::Already => Dropped::Already { pieces },
    };
    dropped(
        outcome,
        match hears {
            Hears::All => signed,
            Hears::OnlyThatItIsThere => Vec::new(),
        },
    )
}

fn dropped<S: Store>(outcome: Dropped, signed: Vec<PackReceipt>) -> Result<Reply<S>, Refused> {
    let signed = receipts(signed)?.map_or_else(Vec::new, |all| all.receipts.into_vec());
    let receipts = List::new(signed).ok_or(Refused::NotReadable)?;
    let answer = RequestUploadAnswer { outcome };
    Reply::checked(
        answer,
        "the receipts of a file for a request",
        &DropReceipts { receipts },
    )
}

/// What a sender hears of a file that the request does not take.
fn not_taken<S: Store>(why: NotTaken) -> Result<Reply<S>, Refused> {
    let outcome = match why {
        NotTaken::NoRequest => return Err(Refused::Missing(Missing::Request)),
        // whoever asks looks at this case before
        NotTaken::ThereAlready => return Err(Refused::NotNow),
        NotTaken::IdTaken => Dropped::IdTaken,
        NotTaken::Over => Dropped::Over,
        NotTaken::NoFirst => Dropped::NoFirst,
        NotTaken::OtherSender => Dropped::OtherSender,
        NotTaken::TooManyFiles => Dropped::TooManyFiles,
        NotTaken::TooManyBytes => Dropped::TooManyBytes,
    };
    Reply::header(RequestUploadAnswer { outcome })
}

/// A refusal that says something about the account becomes one about the request, for whoever only has its address.
fn told<S: Store>(why: Refused, hears: Hears) -> Result<Reply<S>, Refused> {
    match (hears, why) {
        (Hears::OnlyThatItIsThere, Refused::Full { .. }) => not_taken(NotTaken::TooManyBytes),
        (
            Hears::OnlyThatItIsThere,
            Refused::Unpaid | Refused::ReadOnly | Refused::Shut | Refused::ShutElsewhere,
        ) => not_taken(NotTaken::Over),
        (Hears::All | Hears::OnlyThatItIsThere, why) => Err(why),
    }
}

// ---- the list ----

/// Lists the files that lie in the requests: of one request, of a space, or of the whole account.
pub(super) async fn inbox_list<S: Store>(
    inner: &Arc<Inner<S>>,
    guest: &Guest,
    ask: InboxList,
) -> Result<Reply<S>, Refused> {
    match ask.of {
        InboxOf::Everything => {
            let allowed: Allowed<S, may::Own> = inner.enter(guest, &ask).await?;
            let account = allowed.owner().ok_or(Refused::NotReadable)?;
            listed(&allowed, account, ask).await
        }
        InboxOf::Space { .. } | InboxOf::Request { .. } => {
            let allowed: Allowed<S, may::Change> = inner.enter(guest, &ask).await?;
            allowed.lets_read()?;
            listed(&allowed, allowed.account(), ask).await
        }
    }
}

/// The list has every file whose sender has heard that it is there: a device that empties a mailbox must not miss the last mail.
async fn listed<S: Store, R: Kind>(
    allowed: &Allowed<S, R>,
    account: AccountId,
    ask: InboxList,
) -> Result<Reply<S>, Refused> {
    let by = known(allowed.asker())?;
    allowed.catch_up().await?;
    let now = allowed.free().now();
    let found = allowed
        .look_with(move |rows, checks| files(rows, checks.teams, &by, &account, &ask, now))
        .await?;
    let files = List::new(found.files).ok_or(Refused::NotReadable)?;
    let answer = InboxListAnswer { rest: found.rest };
    Reply::checked(answer, "the files of a request", &Inbox { files })
}

#[cfg(test)]
#[path = "requests_test.rs"]
pub(crate) mod tests;

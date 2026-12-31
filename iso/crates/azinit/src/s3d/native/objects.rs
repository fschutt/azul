//! Objects that are there: `object_get`, `object_delete`, `object_list`.

use azlin_content::PackName;
use azlin_proto::units::ByteSize;
use azlin_registry::dispatch::sync::{GivenOrder, OrderDone, OrderSays, OrderWay};
use azlin_registry::dispatch::sync::{SyncCmd, SyncReply};
use azlin_registry::restore::paper;
use azlin_seams::{ByteCount, RestoreEpoch};
use azlin_wire::head::Header as _;
use azlin_wire::ids::ObjectName;
use azlin_wire::refuse::Missing;
use azlin_wire::values::{List, ReadBytes, ReadLength};
use azlin_wire::verbs::{
    After, HowMuch, ObjectDelete, ObjectDeleteAnswer, ObjectGet, ObjectGetAnswer, ObjectList,
    ObjectListAnswer, Objects, Record, Wanted,
};
use bytes::Bytes;
use tokio::sync::mpsc;

use super::allowed::objects::{Shows, Sought};
use super::allowed::orders::other_reply;
use super::allowed::{may, About, Allowed, Asked, Part};
use super::answer::Refused;
use super::between::Body;
use super::mark::Mark;
use super::reply::{ours, read as read_body, Object, Reply};
use super::store::{Moves, Store, Way};
use crate::s3d::NodeError;

/// The name of the object that somebody wants. `None`: he wants the signed record of a restore.
fn named(wanted: &Wanted) -> Option<ObjectName> {
    match wanted {
        Wanted::Pack { id } => Some(ObjectName::Pack { id: *id }),
        Wanted::Repository { name } => Some(ObjectName::Repository { name: name.clone() }),
        Wanted::Drop { request, drop } => Some(ObjectName::Drop {
            request: *request,
            drop: *drop,
        }),
        Wanted::Restore { .. } => None,
    }
}

impl Asked for ObjectGet {
    fn about(&self) -> About {
        let Some(name) = named(&self.object) else {
            return About::Space(self.space);
        };
        // somebody may have the right to a part of an object and not to the whole of it
        match (self.from.get(), self.much) {
            (0, HowMuch::ToTheEnd) => About::Object(self.space, name),
            (from, much) => {
                let part = Part {
                    from: ByteCount::new(from),
                    much: match much {
                        HowMuch::ToTheEnd => None,
                        HowMuch::Bytes { count } => Some(ByteCount::new(count.get())),
                    },
                };
                About::Part(self.space, name, part)
            }
        }
    }

    fn moves(&self) -> Moves {
        Moves::Bytes
    }
}

impl Asked for ObjectDelete {
    fn about(&self) -> About {
        About::Space(self.space)
    }
}

impl Asked for ObjectList {
    fn about(&self) -> About {
        About::Space(self.space)
    }
}

/// The part of something with `whole` bytes that a question is about: from the first number up to and without the second.
/// A place behind the end has nothing after it.
fn part_of(ask: &ObjectGet, whole: u64) -> (u64, u64) {
    let from = ask.from.get().min(whole);
    let to = match ask.much {
        HowMuch::ToTheEnd => whole,
        HowMuch::Bytes { count } => from.saturating_add(count.get()).min(whole),
    };
    (from, to)
}

fn answer(whole: u64, hash: PackName, (from, to): (u64, u64)) -> Result<ObjectGetAnswer, Refused> {
    let length = to.saturating_sub(from);
    match (ReadLength::new(whole), ReadBytes::new(length)) {
        (Some(whole), Some(length)) => Ok(ObjectGetAnswer {
            whole,
            hash,
            length,
        }),
        (None, _) | (_, None) => {
            log::error!(target: "azlin::native", "azlin/1: an object has {whole} bytes, which no object can have");
            Err(Refused::NotReadable)
        }
    }
}

pub(super) async fn object_get<S: Store>(
    allowed: Allowed<S, may::Open>,
    ask: ObjectGet,
) -> Result<Reply<S>, Refused> {
    let what = match (&ask.object, named(&ask.object)) {
        (Wanted::Restore { number }, _) => return restore(&allowed, &ask, *number).await,
        (_, Some(name)) => name,
        // only a restore has no name
        (_, None) => return Err(Refused::NotReadable),
    };
    match shown(&allowed, &ask, what).await? {
        Shown::NoBytes(answer) => Reply::header(answer),
        Shown::Bytes(found) => {
            let rest = allowed.on_the_way(found.part, found.whole, found.rest);
            let rest = rest.await?;
            sent(allowed, Found { rest, ..found }).await
        }
    }
}

/// Gives a file that came in through a request to somebody who may take it into the space. Nobody gets here with a link, so there is no count of
/// bytes to keep.
pub(super) async fn request_file_get<S: Store>(
    allowed: Allowed<S, may::Change>,
    ask: ObjectGet,
) -> Result<Reply<S>, Refused> {
    // the record of a restore has no name, and it goes with another right
    let what = named(&ask.object).ok_or(Refused::NotReadable)?;
    match shown(&allowed, &ask, what).await? {
        Shown::NoBytes(answer) => Reply::header(answer),
        Shown::Bytes(found) => sent(allowed, found).await,
    }
}

/// What a question for an object finds.
enum Shown<S: Store> {
    /// The object is there, and the part that he wants has no bytes.
    NoBytes(ObjectGetAnswer),
    Bytes(Found<S>),
}

struct Found<S: Store> {
    answer: ObjectGetAnswer,
    /// From the first number up to and without the second.
    part: (u64, u64),
    /// How long the whole object is.
    whole: u64,
    rest: mpsc::Receiver<Result<Bytes, NodeError>>,
    turn: S::Turn,
}

async fn shown<S: Store, R: Shows>(
    allowed: &Allowed<S, R>,
    ask: &ObjectGet,
    what: ObjectName,
) -> Result<Shown<S>, Refused> {
    let found = allowed.shown(&what).await?;
    let found = found.ok_or_else(|| Refused::NoObjects(vec![what]))?;
    let row = found.object();
    let Some(Mark { hash, .. }) = Mark::parse(&row.etag) else {
        log::error!(target: "azlin::native", "azlin/1: an object is there that this door did not write");
        return Err(Refused::NotReadable);
    };
    let whole = row.size.get();
    let (from, to) = part_of(ask, whole);
    let answer = answer(whole, hash, (from, to))?;
    let length = to.saturating_sub(from);
    if length == 0 {
        return Ok(Shown::NoBytes(answer));
    }
    let turn = allowed.turn(Way::Out, ByteSize::new(length)).await?;
    let rest = allowed.bytes(&found, from, to)?;
    Ok(Shown::Bytes(Found {
        answer,
        part: (from, to),
        whole,
        rest,
        turn,
    }))
}

/// The answer begins when its first bytes are there. So "this server cannot read it" still is an answer, and not one that breaks off.
async fn sent<S: Store, R: Shows>(
    allowed: Allowed<S, R>,
    found: Found<S>,
) -> Result<Reply<S>, Refused> {
    let Found {
        answer,
        part: (from, to),
        whole: _,
        mut rest,
        turn,
    } = found;
    let first = first_piece(&mut rest).await?;
    let (share, seat) = allowed.leaves()?;
    let object = Object {
        share,
        first,
        rest,
        length: to.saturating_sub(from),
        seat,
        turn,
    };
    Reply::object(answer, object)
}

/// The signed record of a restore, as this space has it. It is a row of the registry and no object.
async fn restore<S: Store>(
    allowed: &Allowed<S, may::Open>,
    ask: &ObjectGet,
    number: RestoreEpoch,
) -> Result<Reply<S>, Refused> {
    allowed.lets_read()?;
    let (account, space) = (allowed.account(), allowed.space());
    let by = allowed.reads_restores_as();
    let record = allowed.look(move |rows| paper(rows, &account, &space, number, by));
    let record = record.await?;
    let record = record.ok_or(Refused::Missing(Missing::Restore))?;
    let document = record.encode();
    let document = document.map_err(|why| ours("the record of a restore", &why))?;
    let whole = document.len() as u64;
    let (from, to) = part_of(ask, whole);
    let answer = answer(
        whole,
        PackName::from_bytes(*blake3::hash(&document).as_bytes()),
        (from, to),
    )?;
    let part = usize::try_from(from).ok().zip(usize::try_from(to).ok());
    let part = part.and_then(|(from, to)| document.get(from..to));
    let part = part.ok_or(Refused::NotReadable)?;
    Reply::bytes(answer, Bytes::copy_from_slice(part))
}

/// Deletes objects by a signed order. They are hidden for some days and can come back.
///
/// The registry looks at the signature, at the locks and holds, and at what the head still needs, and writes the order into
/// the log of orders in the same step.
pub(super) async fn object_delete<S: Store>(
    allowed: Allowed<S, may::Change>,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    allowed.may_delete()?;
    let record: Record = read_body(body, Record::MOST).await?;
    let order = SyncCmd::Order(GivenOrder {
        account: allowed.account(),
        space: allowed.space(),
        way: OrderWay::Delete,
        record,
    });
    match allowed.order(order).await? {
        SyncReply::Ordered(OrderDone {
            again,
            says: OrderSays::Deleted(deletions),
        }) => Reply::document(
            ObjectDeleteAnswer { again },
            "what a delete did",
            &deletions,
        ),
        other => Err(other_reply(&other)),
    }
}

/// The objects of a space in the order of their names. The files that came in through requests are for those who may change the space.
pub(super) async fn object_list<S: Store, R: Shows>(
    allowed: Allowed<S, R>,
    ask: ObjectList,
) -> Result<Reply<S>, Refused> {
    let after = match &ask.after {
        After::Start => None,
        After::Name { name } => Some(name),
    };
    let sought = Sought {
        class: ask.class,
        which: ask.which,
    };
    let most = usize::try_from(ask.most.get()).unwrap_or(1);
    let (objects, rest) = allowed.list(sought, after, most).await?;
    // no more than were asked for
    let objects = List::new(objects).ok_or(Refused::NotReadable)?;
    let objects = Objects { objects };
    Reply::checked(ObjectListAnswer { rest }, "a list of objects", &objects)
}

/// The next bytes of an object that has some left.
async fn first_piece(
    pieces: &mut mpsc::Receiver<Result<Bytes, NodeError>>,
) -> Result<Bytes, Refused> {
    match pieces.recv().await {
        Some(Ok(piece)) => Ok(piece),
        Some(Err(why)) => Err(Refused::by_store(&why, "reading an object")),
        None => {
            log::warn!(target: "azlin::native", "azlin/1: an object ended before its length");
            Err(Refused::NotReadable)
        }
    }
}

#[cfg(test)]
#[path = "objects_test.rs"]
mod tests;

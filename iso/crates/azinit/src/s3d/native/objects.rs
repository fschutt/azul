//! Objects that are there: `object_get`, `object_delete`, `object_list`.

use azlin_proto::raft::{ListEntry, ObjectMeta};
use azlin_wire::head::Header;
use azlin_wire::ids::ObjectName;
use azlin_wire::refuse::Missing;
use azlin_wire::values::{List, ObjectLength, ReadBytes, ReadLength, WhyNotKnown};
use azlin_wire::verbs::{
    After, Deleted, Deletions, Held, HowMuch, Listed, ObjectDelete, ObjectDeleteAnswer,
    ObjectDeleteBody, ObjectGet, ObjectGetAnswer, ObjectList, ObjectListAnswer, Objects, Rest,
    Wanted,
};
use bytes::Bytes;
use futures::StreamExt;
use tokio::sync::mpsc;

use super::allowed::objects::{Reads, Removed};
use super::allowed::{may, About, Allowed, Asked, NotDone};
use super::answer::Refused;
use super::between::Body;
use super::commit::version_of;
use super::limit::End;
use super::mark::Mark;
use super::names::{Lies, Shelf};
use super::reply::{ours, whole, Object, Reply};
use super::store::{Moves, Store, Way};
use crate::s3d::NodeError;

/// How many objects of one `object_delete` go to the metadata group at the same time.
const AT_A_TIME: usize = 16;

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
        match name_of(&self.object) {
            Some(name) => About::Object(self.space, name),
            None => About::Space(self.space),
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

pub(super) async fn object_get<S: Store>(
    allowed: Allowed<S, may::Open>,
    ask: ObjectGet,
) -> Result<Reply<S>, Refused> {
    let Some(name) = name_of(&ask.object) else {
        // nothing was brought back from a copy here yet, and `head_get` says so
        return Err(Refused::Missing(Missing::Restore));
    };
    let what = Lies::Object(name);
    let row = allowed.row(&what, "looking for an object").await?;
    let row = row.ok_or(Refused::Missing(Missing::Object))?;
    let Some(Mark::Pack { hash, .. }) = Mark::parse(&row.etag) else {
        log::error!(target: "azlin::native", "azlin/1: an object is there that this door did not write");
        return Err(Refused::NotReadable);
    };
    let version = version_of(row.version, row.created_at)?.number;
    let whole = row.size.get();
    // a place behind the end has nothing after it
    let from = ask.from.get().min(whole);
    let to = match ask.much {
        HowMuch::ToTheEnd => whole,
        HowMuch::Bytes { count } => from.saturating_add(count.get()).min(whole),
    };
    let length = to.saturating_sub(from);
    let (Some(told_whole), Some(told_length)) = (ReadLength::new(whole), ReadBytes::new(length))
    else {
        log::error!(target: "azlin::native", "azlin/1: an object has {whole} bytes, which no object can have");
        return Err(Refused::NotReadable);
    };
    let answer = ObjectGetAnswer {
        whole: told_whole,
        hash,
        version,
        length: told_length,
    };
    if length == 0 {
        return Reply::header(answer);
    }
    let turn = allowed.turn(Way::Out).await?;
    let mut rest = allowed.bytes(&what, &row, from, to);
    let first = first_piece(&mut rest).await?;
    let (bucket, seat) = allowed.leaves()?;
    let object = Object {
        bucket,
        first,
        rest,
        length,
        seat,
        turn,
    };
    Reply::object(answer, object)
}

pub(super) async fn object_delete<S: Store>(
    allowed: Allowed<S, may::Change>,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    allowed.may_delete()?;
    let body = whole(body, ObjectDeleteBody::MOST).await?;
    let names = ObjectDeleteBody::decode(&body)?.names;
    let outcomes: Vec<Deleted> = match allowed.deletes_from() {
        Some(time) => {
            let held = Held::Until { time };
            names
                .as_slice()
                .iter()
                .map(|_| Deleted::Locked { held })
                .collect()
        }
        None => {
            // copied before the first one runs, so that nothing borrows from the list while they do
            let names = names.as_slice().to_vec();
            let end = End::after(allowed.rules().answer);
            let allowed = &allowed;
            let deletes = names.into_iter().map(|name| async move {
                let why = WhyNotKnown::NoAnswer;
                let late = Deleted::NotKnown { why };
                end.or(late, delete_one(allowed, name)).await
            });
            futures::stream::iter(deletes)
                .buffered(AT_A_TIME)
                .collect()
                .await
        }
    };
    // as many outcomes as names, so it is within its limits
    let outcomes = List::new(outcomes).ok_or(Refused::NotReadable)?;
    let told = Deletions { outcomes }.encode();
    let told = told.map_err(|why| ours("the outcome of a delete", &why))?;
    Reply::bytes(ObjectDeleteAnswer {}, Bytes::from(told))
}

async fn delete_one<S: Store>(allowed: &Allowed<S, may::Change>, name: ObjectName) -> Deleted {
    let error = match allowed.delete(name).await {
        Ok(Removed::Now) => return Deleted::Gone,
        Ok(Removed::NotThere) => return Deleted::NotThere,
        // Nothing was done. The next question of this client hears why.
        Err(NotDone::NoRight(_)) => {
            let why = WhyNotKnown::Failed;
            return Deleted::NotKnown { why };
        }
        Err(NotDone::Store(error)) => error,
    };
    log::info!(target: "azlin::native", "azlin/1: deleting an object: {error}");
    let why = match error {
        NodeError::Unavailable(_) | NodeError::MaybeApplied(_) => WhyNotKnown::NoAnswer,
        NodeError::Integrity
        | NodeError::TooLarge
        | NodeError::Body(_)
        | NodeError::Store(_)
        | NodeError::Internal(_)
        | NodeError::PieceMissing
        | NodeError::PieceCorrupt
        | NodeError::BodyTimeout
        | NodeError::BodyTooSlow
        | NodeError::QuotaExceeded => WhyNotKnown::Failed,
    };
    Deleted::NotKnown { why }
}

pub(super) async fn object_list<S: Store>(
    allowed: Allowed<S, may::Read>,
    ask: ObjectList,
) -> Result<Reply<S>, Refused> {
    let shelf = allowed.shelf(ask.class);
    let most = u32::try_from(ask.most.get()).unwrap_or(1);
    let mut after = match &ask.after {
        After::Start => None,
        After::Name { name } => Some(shelf.key(name)),
    };
    let mut objects = Vec::new();
    let rest = loop {
        let page = allowed.page(ask.class, after.as_deref(), most).await?;
        for entry in &page.entries {
            match listed(&shelf, entry) {
                Some(object) => objects.push(object),
                None => {
                    log::warn!(target: "azlin::native", "azlin/1: an object is there that this door did not write; a list leaves it out");
                }
            }
        }
        let last = page.entries.last().map(|entry| entry.key.clone());
        match (page.is_truncated, last) {
            (true, Some(last)) => after = Some(last),
            (false, _) | (true, None) => break Rest::End,
        }
        // the next question begins after the last name of this answer, so an answer that goes on has one
        if !objects.is_empty() {
            break Rest::More;
        }
    };
    // no page has more entries than were asked for
    let objects = List::new(objects).ok_or(Refused::NotReadable)?;
    let told = Objects { objects }.encode();
    let told = told.map_err(|why| ours("a list of objects", &why))?;
    Reply::bytes(ObjectListAnswer { rest }, Bytes::from(told))
}

/// Reads a small object whole.
pub(super) async fn small<S: Store, R: Reads>(
    allowed: &Allowed<S, R>,
    what: &Lies,
    row: &ObjectMeta,
) -> Result<Vec<u8>, Refused> {
    let whole = row.size.get();
    let mut pieces = allowed.bytes(what, row, 0, whole);
    let mut all = Vec::new();
    while (all.len() as u64) < whole {
        all.extend_from_slice(&first_piece(&mut pieces).await?);
    }
    Ok(all)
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

/// One line of a list. `None`: the object did not come through this door.
fn listed(shelf: &Shelf, entry: &ListEntry) -> Option<Listed> {
    let Some(Mark::Pack { .. }) = Mark::parse(&entry.etag) else {
        return None;
    };
    let version = version_of(entry.version, entry.last_modified).ok()?;
    Some(Listed {
        name: shelf.name(&entry.key)?,
        length: ObjectLength::new(entry.size.get())?,
        version: version.number,
        time: version.time,
    })
}

#[cfg(test)]
#[path = "objects_test.rs"]
mod tests;

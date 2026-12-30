//! Objects that are there: `object_get`, `object_delete`, `object_list`.

use azlin_content::PackName;
use azlin_registry::sync_rows::{SyncFact, SyncPart, SyncRowKey};
use azlin_seams::ByteCount;
use azlin_seams::RestoreEpoch;
use azlin_wire::ids::ObjectName;
use azlin_wire::refuse::Missing;
use azlin_wire::values::{ReadBytes, ReadLength};
use azlin_wire::verbs::{HowMuch, ObjectDelete, ObjectGet, ObjectGetAnswer, ObjectList, Wanted};
use bytes::Bytes;
use tokio::sync::mpsc;

use super::allowed::{may, About, Allowed, Asked, Part};
use super::answer::Refused;
use super::mark::Mark;
use super::reply::{Object, Reply};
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
    let found = allowed.row(&what, "looking for an object").await?;
    let found = found.ok_or_else(|| Refused::NoObjects(vec![what]))?;
    let row = found.object();
    let Some(Mark { hash, .. }) = Mark::parse(&row.etag) else {
        log::error!(target: "azlin::native", "azlin/1: an object is there that this door did not write");
        return Err(Refused::NotReadable);
    };
    let whole = row.size.get();
    let (from, to) = part_of(&ask, whole);
    let answer = answer(whole, hash, (from, to))?;
    let length = to.saturating_sub(from);
    if length == 0 {
        return Reply::header(answer);
    }
    let turn = allowed.turn(Way::Out).await?;
    let mut rest = allowed.bytes(&found, from, to)?;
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

/// The signed record of a restore, as this space has it. It is a row of the registry and no object.
async fn restore<S: Store>(
    allowed: &Allowed<S, may::Open>,
    ask: &ObjectGet,
    number: RestoreEpoch,
) -> Result<Reply<S>, Refused> {
    allowed.lets_read()?;
    let account = allowed.account();
    let key = SyncRowKey::Of(allowed.space(), SyncPart::Restore(number));
    let row = allowed.look(move |rows| rows.sync_row(&account, &key));
    let document = match row.await?.map(|row| row.fact) {
        Some(SyncFact::Restore(_, row)) => row.document,
        Some(_) => {
            log::error!(target: "azlin::native", "azlin/1: something else is in the place of the record of a restore");
            return Err(Refused::NotReadable);
        }
        None => return Err(Refused::Missing(Missing::Restore)),
    };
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

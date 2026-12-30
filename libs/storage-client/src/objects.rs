//! The calls that read, list and delete, and those about the node itself.

use std::collections::BTreeSet;

use azlin_content::{
    pack::{pack_id, pack_name},
    PackId,
};
use azlin_seams::SpaceId;
use azlin_sync_node::{Order, SignedRecord, What};
use azlin_wire::{
    claimed::Claimed,
    head::Header,
    ids::{Named, ObjectClass, ObjectName},
    limits::NAMES_MOST,
    refuse::{Missing, NotFound, Refusal},
    values::{Count, ReadBytes, ReadLength},
    verbs::{
        After, Deleted, Deletions, HowMuch, Listed, ObjectDelete, ObjectGet, ObjectList,
        ObjectRestore, Objects, PingAnswer, Rest, Returned, Returns, Wanted, WhichObjects,
    },
};
use bytes::Bytes;

use crate::{
    calls::signed,
    client::{unwritable, Client, Unanswered},
    fault::{Lost, NoLink, NotDone},
    nodes::Whom,
    signs::ping,
    unneeded::DeleteOrder,
};

/// How many pages of a list are read. A storage with as many packs has some 400 TB in one space, so a
/// longer list is one that a server makes up.
const PAGES_MOST: usize = 100_000;

/// What the storage has under a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found<T> {
    Here(T),
    /// The space is there, and it has no such object: two servers have said so, or the only one that
    /// this client knows. A space that is not there, or that belongs to somebody else, is
    /// [`NotDone::Refused`].
    ///
    /// Nobody has proved it. It is a reason to ask again later or to send the object, and never one to
    /// delete something here.
    NotThere,
}

/// A part of an object as the storage gave it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub bytes: Vec<u8>,
    /// The length of the whole object.
    pub whole: u64,
}

/// A page of a list.
///
/// It comes as [`Claimed`], and that is not the thing itself:
///
/// ```compile_fail,E0308
/// fn as_it_is(told: azlin_client::Claimed<azlin_client::Page>) -> azlin_client::Page {
///     told
/// }
/// ```
///
/// ```compile_fail,E0277
/// // And there is no way to make it one without a word.
/// fn made_true(told: azlin_client::Claimed<azlin_client::Page>) -> azlin_client::Page {
///     told.into()
/// }
/// ```
///
/// ```
/// // The control of the two above.
/// fn shown(told: &azlin_client::Claimed<azlin_client::Page>) -> usize {
///     told.to_show().objects.len()
/// }
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub objects: Vec<Listed>,
    /// Whether the list goes on after the last of them.
    pub rest: Rest,
}

impl Client {
    /// Reads a pack: its sealed bytes, whole. They are compared with the id, which is the beginning
    /// of their hash, so a node cannot give another pack for this one. The keys that open them are
    /// the caller's.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or what came is not this pack.
    pub async fn pack(&self, space: SpaceId, pack: PackId) -> Result<Found<Vec<u8>>, NotDone> {
        let read = self.read(space, Wanted::Pack { id: pack }, 0, HowMuch::ToTheEnd);
        match self.until_stopped(Box::pin(read)).await? {
            Found::Here(part) if pack_id(&pack_name(&part.bytes)) == pack => {
                Ok(Found::Here(part.bytes))
            }
            Found::Here(_) => Err(NotDone::NoAnswer(Lost::Odd)),
            Found::NotThere => Ok(Found::NotThere),
        }
    }

    /// Reads a part of an object: one piece of a file out of its pack, or an object of the
    /// repository. A part cannot be compared with the hash of the whole. The seal of the piece in it
    /// says whether it is the right one, when the caller opens it.
    ///
    /// # Errors
    ///
    /// The storage could not be asked.
    pub async fn part(
        &self,
        space: SpaceId,
        object: ObjectName,
        from: u64,
        length: u64,
    ) -> Result<Found<Part>, NotDone> {
        let count = ReadLength::new(length).ok_or_else(unwritable)?;
        let read = self.read(space, object.into(), from, HowMuch::Bytes { count });
        self.until_stopped(Box::pin(read)).await
    }

    pub(crate) async fn read(
        &self,
        space: SpaceId,
        object: Wanted,
        from: u64,
        much: HowMuch,
    ) -> Result<Found<Part>, NotDone> {
        // For the time that it may take. A whole object does not say before how long it is.
        let length = match much {
            HowMuch::ToTheEnd => object.most(),
            HowMuch::Bytes { count } => count.get(),
        };
        let question = ObjectGet {
            space,
            object,
            from: ReadBytes::new(from).ok_or_else(unwritable)?,
            much,
        };
        // A server that has not come as far as the others may not say "not there": it answers
        // `lagging`, and the question goes on to the one that leads. But one that hides an object says
        // it too. So a second server is asked, and when the storage has none, the word of the one
        // counts. A second one that cannot be reached is no answer.
        let mut whom = Whom::Anybody;
        let answer = loop {
            let is_second = matches!(whom, Whom::Others(_));
            let make = |_| Ok(question.clone());
            match self.ask(make, Bytes::new(), length, whom).await {
                Ok(answer) => break answer,
                // A space that is not there is another answer, and one for a person.
                Err(Unanswered::Refused { why, from, .. }) if is_not_there(&why) => {
                    if is_second {
                        return Ok(Found::NotThere);
                    }
                    whom = Whom::Others(vec![from]);
                }
                Err(Unanswered::Over(NotDone::NoNode(NoLink::NoneKnown))) if is_second => {
                    return Ok(Found::NotThere);
                }
                Err(why) => return Err(why.into_not_done()),
            }
        };
        // As much as was asked for, by the length that the node itself names.
        answer
            .said
            .to_show()
            .answers(&question)
            .map_err(|_| NotDone::NoAnswer(Lost::Odd))?;
        Ok(Found::Here(Part {
            bytes: answer.body,
            whole: answer.said.to_show().whole.get(),
        }))
    }

    /// Lists the objects of a space in the order of their names, at most 1,000 at a time. The next
    /// page begins after the last name of this one.
    ///
    /// It is what one server says. That a pack is missing in it is no reason to delete anything, and
    /// [`Client::not_listed`] says which ones to ask for.
    ///
    /// # Errors
    ///
    /// The storage could not be asked.
    pub async fn list(
        &self,
        space: SpaceId,
        class: ObjectClass,
        which: WhichObjects,
        after: After,
    ) -> Result<Claimed<Page>, NotDone> {
        let most = Count::new(u64::from(NAMES_MOST)).ok_or_else(unwritable)?;
        let make = |_| {
            Ok(ObjectList {
                space,
                class,
                which,
                after: after.clone(),
                most,
            })
        };
        self.until_stopped(Box::pin(async {
            let answer = self
                .ask(make, Bytes::new(), Objects::MOST, Whom::Anybody)
                .await;
            let answer = answer.map_err(Unanswered::into_not_done)?;
            let odd = |_| NotDone::NoAnswer(Lost::Odd);
            let objects = Objects::decode(&answer.body)
                .map_err(odd)?
                .objects
                .into_vec();
            // A node that begins the list anew each time would keep a caller busy for ever.
            let mut last = match &after {
                After::Start => None,
                After::Name { name } => Some(name),
            };
            for object in &objects {
                let is_of_the_class = match class {
                    // A pack with the records of a log has the name of a pack.
                    ObjectClass::Records => object.name.class() == ObjectClass::Pack,
                    ObjectClass::Pack | ObjectClass::Repository | ObjectClass::Drop => {
                        object.name.class() == class
                    }
                };
                if !is_of_the_class || last.is_some_and(|last| *last >= object.name) {
                    return Err(NotDone::NoAnswer(Lost::Odd));
                }
                last = Some(&object.name);
            }
            let rest = answer.said.to_ask_next().rest;
            rest.check_count(objects.len()).map_err(odd)?;
            Ok(Claimed::of(Page { objects, rest }))
        }))
        .await
    }

    /// Compares the list of the storage with the packs that the entries of a space name, and says which
    /// of them the list leaves out.
    ///
    /// Such a pack is not gone. Its server can be behind, and it can lie. The caller asks for the pack
    /// with [`Client::pack`], and when nobody has it, he stores it again from the files here.
    ///
    /// # Errors
    ///
    /// The storage could not be asked for the whole list. What is known by then is not said: half a list
    /// lacks every pack of its other half.
    pub async fn not_listed(
        &self,
        space: SpaceId,
        named: &BTreeSet<PackId>,
    ) -> Result<Claimed<Vec<PackId>>, NotDone> {
        let mut left = named.clone();
        let mut after = After::Start;
        for _ in 0..PAGES_MOST {
            // The list is in the order of the ids, so after the last one that is asked for nothing comes.
            let Some(last) = left.last().copied() else {
                return Ok(Claimed::of(Vec::new()));
            };
            let page = self.list(space, ObjectClass::Pack, WhichObjects::There, after);
            let page = page.await?;
            let Page { objects, rest } = page.to_ask_next();
            for object in objects {
                if let ObjectName::Pack { id } = &object.name {
                    left.remove(id);
                }
            }
            let is_past = |object: &Listed| object.name >= ObjectName::Pack { id: last };
            after = match (rest, objects.last()) {
                (Rest::More, Some(object)) if !is_past(object) => After::Name {
                    name: object.name.clone(),
                },
                (Rest::More | Rest::End, _) => {
                    return Ok(Claimed::of(left.into_iter().collect()));
                }
            };
        }
        Err(NotDone::NoAnswer(Lost::Odd))
    }

    /// Hides objects that nobody needs any more, and the storage deletes them when their time is over. Says for each one what it has done
    /// with it, in the order of [`Unneeded::objects`]. The signed order goes into the log of orders, so everybody can see later who deleted
    /// what.
    ///
    /// [`Unneeded::objects`]: crate::Unneeded::objects
    ///
    /// # Errors
    ///
    /// The storage could not be asked. After [`NotDone::Unknown`] some of them may be hidden; the same
    /// call again says which.
    pub async fn delete(
        &self,
        order: &DeleteOrder,
    ) -> Result<Claimed<Vec<(Named, Deleted)>>, NotDone> {
        let (space, objects) = (order.unneeded().space(), order.unneeded().objects());
        let body = signed(order.record())?;
        self.until_stopped(Box::pin(async {
            // The note of an upload goes first. Otherwise it would say of a pack that it is in the
            // storage, after this device itself has deleted it.
            for object in objects {
                if let ObjectName::Pack { id } = &object.name {
                    self.forget(space, *id).await?;
                }
            }
            let make = |_| Ok(ObjectDelete { space });
            let answer = self.ask(make, body, Deletions::MOST, Whom::Leader).await;
            let answer = answer.map_err(Unanswered::into_not_done)?;
            let odd = |_| NotDone::Unknown(Lost::Odd);
            let deletions = Deletions::decode(&answer.body).map_err(odd)?;
            let pairs = deletions.pairs(objects).map_err(odd)?.into_iter();
            Ok(Claimed::of(
                pairs
                    .map(|(object, became)| (object.clone(), *became))
                    .collect(),
            ))
        }))
        .await
    }

    /// Brings hidden objects back. The signed order names them ([`Order::Back`]). Says for each one what became of it.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or the record is another order. After [`NotDone::Unknown`] some of them may be back; the same call
    /// again says which.
    pub async fn restore(
        &self,
        order: &SignedRecord,
    ) -> Result<Claimed<Vec<(Named, Returned)>>, NotDone> {
        let What::Order(Order::Back { names: objects }) = &order.text().what else {
            return Err(unwritable());
        };
        let space = order.text().space;
        let body = signed(order)?;
        self.until_stopped(Box::pin(async {
            let make = |_| Ok(ObjectRestore { space });
            let answer = self.ask(make, body, Returns::MOST, Whom::Leader).await;
            let answer = answer.map_err(Unanswered::into_not_done)?;
            let odd = |_| NotDone::Unknown(Lost::Odd);
            let returns = Returns::decode(&answer.body).map_err(odd)?;
            let pairs = returns.pairs(objects).map_err(odd)?.into_iter();
            Ok(Claimed::of(
                pairs
                    .map(|(object, became)| (object.clone(), *became))
                    .collect(),
            ))
        }))
        .await
    }

    /// Asks whether the storage is there, and how much it has to do.
    ///
    /// # Errors
    ///
    /// No node could be asked.
    pub async fn ping(&self) -> Result<Claimed<PingAnswer>, NotDone> {
        self.until_stopped(Box::pin(async {
            let ping = ping()?;
            let make = |_| Ok(ping.clone());
            let answer = self.ask(make, Bytes::new(), 0, Whom::Anybody).await;
            Ok(answer.map_err(Unanswered::into_not_done)?.said)
        }))
        .await
    }
}

/// Whether the space is there and lacks the object or the notice that was asked for.
fn is_not_there(why: &Claimed<Refusal>) -> bool {
    let is_one = |missing: &NotFound| matches!(missing.what, Missing::Object | Missing::Restore);
    matches!(why.to_ask_next(), Refusal::NotFound(missing) if is_one(missing))
}

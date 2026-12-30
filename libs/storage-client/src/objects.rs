//! The calls that read, list and delete, and those about the node itself.

use std::{collections::BTreeSet, sync::Arc, time::Duration};

use azlin_content::{
    pack::{pack_id, pack_name},
    PackId,
};
use azlin_creds::refresh::RefreshAnswerWire;
use azlin_seams::SpaceId;
use azlin_wire::{
    head::Header,
    ids::ObjectName,
    limits::NAMES_MOST,
    question::Answered,
    refuse::{Forbidden, Missing, NotFound, Refusal, RetryAfter, WhyForbidden, WhyWait},
    values::{Count, List, ReadBytes, ReadLength},
    verbs::{
        After, Deleted, Deletions, HowMuch, Listed, ObjectClass, ObjectDelete, ObjectDeleteBody,
        ObjectGet, ObjectList, Objects, Ping, PingAnswer, Rest, SessionRefresh, Wanted,
    },
};
use azul_crypto::rng::OsRng;
use bytes::Bytes;

use crate::{
    claimed::Claimed,
    client::{unwritable, Client, Unanswered},
    fault::{Lost, NoLink, NotDone},
    link::{Broke, Sending},
    node::NodeAt,
    nodes::Whom,
    unneeded::Unneeded,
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
        after: After,
    ) -> Result<Claimed<Page>, NotDone> {
        let most = Count::new(u64::from(NAMES_MOST)).ok_or_else(unwritable)?;
        let make = |_| {
            Ok(ObjectList {
                space,
                class,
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
                if object.name.class() != class || last.is_some_and(|last| *last >= object.name) {
                    return Err(NotDone::NoAnswer(Lost::Odd));
                }
                last = Some(&object.name);
            }
            let rest = answer.said.to_ask_next().rest;
            if objects.is_empty() && rest == Rest::More {
                return Err(NotDone::NoAnswer(Lost::Odd));
            }
            Ok(Claimed::new(Page { objects, rest }))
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
                return Ok(Claimed::new(Vec::new()));
            };
            let page = self.list(space, ObjectClass::Pack, after).await?;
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
                    return Ok(Claimed::new(left.into_iter().collect()));
                }
            };
        }
        Err(NotDone::NoAnswer(Lost::Odd))
    }

    /// Deletes objects that nobody needs any more. Says for each one what the storage has done with it,
    /// in the order of [`Unneeded::objects`].
    ///
    /// # Errors
    ///
    /// The storage could not be asked. After [`NotDone::Unknown`] some of them may be gone; the same
    /// call again says which.
    pub async fn delete(
        &self,
        unneeded: &Unneeded,
    ) -> Result<Claimed<Vec<(ObjectName, Deleted)>>, NotDone> {
        let space = unneeded.space();
        let names = unneeded.objects().iter().map(|object| object.name.clone());
        let names = names.collect();
        let question = ObjectDeleteBody {
            names: List::<ObjectName, 1, NAMES_MOST>::new(names).ok_or_else(unwritable)?,
        };
        let body = Bytes::from(question.encode().map_err(|_| unwritable())?);
        self.until_stopped(Box::pin(async {
            // The note of an upload goes first. Otherwise it would say of a pack that it is in the
            // storage, after this device itself has deleted it.
            for name in question.names.as_slice() {
                if let ObjectName::Pack { id } = name {
                    self.forget(space, *id).await?;
                }
            }
            let make = |_| Ok(ObjectDelete { space });
            let answer = self.ask(make, body, Deletions::MOST, Whom::Leader).await;
            let answer = answer.map_err(Unanswered::into_not_done)?;
            let odd = |_| NotDone::Unknown(Lost::Odd);
            let deletions = Deletions::decode(&answer.body).map_err(odd)?;
            let pairs = deletions.pairs(&question).map_err(odd)?;
            let pairs = pairs.into_iter();
            Ok(Claimed::new(
                pairs
                    .map(|(name, became)| (name.clone(), *became))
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
            let answer = self
                .ask(|_| Ok(Ping {}), Bytes::new(), 0, Whom::Anybody)
                .await;
            Ok(answer.map_err(Unanswered::into_not_done)?.said)
        }))
        .await
    }

    /// Gets a new credential for the account of [`Client::sign_in`]. The question goes over a
    /// connection of its own, on which this device is a stranger: the old credential may have run
    /// out, and then a node lets nobody in with it.
    ///
    /// The caller writes the answer down before he does anything else: the old token is worth
    /// nothing any more. The next question of the client then asks the account for the new
    /// credential.
    ///
    /// A refusal is an answer too, and says why ([`RefreshAnswerWire::reason`]).
    ///
    /// # Errors
    ///
    /// No node could be asked, or the program could not make the question. After
    /// [`NotDone::Unknown`] the storage may have given out a new token that did not arrive. The
    /// caller asks again with the old one after a while: the storage takes it once more as long as
    /// nobody has used the new one. The client does not do that by itself. If the lost question
    /// were still on its way, it would come after the second one, and the storage would take the
    /// second token for a stolen one.
    pub async fn refresh(&self) -> Result<RefreshAnswerWire, NotDone> {
        self.until_stopped(Box::pin(async {
            let account = self
                .pool
                .account()
                .ok_or(NotDone::NoNode(NoLink::NoCredential))?;
            let tour = self
                .nodes
                .tour(Whom::Leader, &mut OsRng)
                .map_err(NotDone::NoNode)?;
            let mut last = NotDone::NoNode(NoLink::NoneKnown);
            let mut left: Vec<NodeAt> = tour.once(&self.limits).collect();
            while !left.is_empty() {
                let reached = Box::pin(self.pool.stranger(left.clone(), &self.nodes)).await;
                let (at, node) = match reached {
                    Ok(reached) => reached,
                    // None of them answers.
                    Err((_, why)) => {
                        last = NotDone::NoNode(why);
                        break;
                    }
                };
                left.retain(|other| *other != at);
                let link = match Box::pin(self.pool.greet(node, self.chart.has(), None)).await {
                    Ok(link) => link,
                    Err(why) => {
                        last = NotDone::NoNode(why);
                        continue;
                    }
                };
                let challenge = link.node().to_ask_next().challenge;
                let account = Arc::clone(&account);
                let made = self.tasks.blocking(move || {
                    let request = account
                        .renewal(&challenge)
                        .map_err(|_| NoLink::NoCredential)?;
                    request.encode().map_err(|_| NoLink::NoCredential)
                });
                let body = made
                    .await
                    .map_err(|_| NotDone::Stopped)?
                    .map_err(NotDone::NoNode)?;
                let body = Bytes::copy_from_slice(&body);
                let sending = Sending::new(SessionRefresh {}, body).ok_or_else(unwritable)?;
                let answered = link.ask(&sending, self.limits.answer).await;
                link.close();
                last = match answered {
                    Ok((
                        Answered::Done(_)
                        | Answered::Refused(Refusal::Forbidden(Forbidden {
                            why: WhyForbidden::Refresh,
                        })),
                        body,
                    )) => {
                        let odd = |_| NotDone::Unknown(Lost::Odd);
                        let answer = RefreshAnswerWire::decode(&body).map_err(odd)?;
                        // The next question says `hello` with the new credential.
                        self.pool.forget_links();
                        return Ok(answer);
                    }
                    Ok((Answered::Refused(why), _)) => match why {
                        Refusal::RetryAfter(RetryAfter {
                            why: WhyWait::Node, ..
                        }) => {
                            return Err(NotDone::Unknown(Lost::NotSaid));
                        }
                        Refusal::RetryAfter(RetryAfter {
                            why: WhyWait::TooFew,
                            wait,
                        }) => NotDone::Later {
                            why: Claimed::new(why),
                            after: Duration::from_millis(wait.get()),
                        },
                        why => NotDone::Refused(Claimed::new(why)),
                    },
                    Err(Broke::NotSent) => NotDone::NoNode(NoLink::Ended),
                    Err(Broke::Lost(lost)) => return Err(NotDone::Unknown(lost)),
                };
            }
            Err(last)
        }))
        .await
    }
}

/// Whether the space is there and lacks the object or the notice that was asked for.
fn is_not_there(why: &Claimed<Refusal>) -> bool {
    let is_one = |missing: &NotFound| matches!(missing.what, Missing::Object | Missing::Restore);
    matches!(why.to_ask_next(), Refusal::NotFound(missing) if is_one(missing))
}

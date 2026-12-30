//! The wrapped keys: those that a device needs, and those that it leaves for others.

use azlin_seams::{Epoch, SpaceId};
use azlin_wire::{
    body::Body,
    claimed::Claimed,
    head::Header,
    ids::RequestId,
    limits::PROOF_MOST,
    refuse::Refusal,
    values::{SealedNote, Setting},
    verbs::{
        CalledDamaged, KeyOf, KeysAdd, KeysOf, MissingWrap, MissingWraps, NewWraps, RightProof,
        SpaceKeyGet, SpaceKeyGetAnswer, WrapAdded, WrapAt, WrapPlace, WrappedKey, WrappedKeys,
        WrapsAdded,
    },
};
use bytes::Bytes;

use super::{checked, odd, odd_after_a_write};
use crate::{
    client::{unwritable, Client, Unanswered},
    fault::{Lost, NotDone},
    nodes::Whom,
    teller::Teller,
};

/// How many parts of a list of keys are read. With as many a device would have a million keys, so a longer list is one that a server
/// makes up.
const PARTS_MOST: usize = 1_000;

/// What became of the wraps that a device left for others, and of its word that some do not open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WrapsLeft {
    pub added: Vec<(WrappedKey, WrapAdded)>,
    /// Example: what lies there for Anna as "the key of sales" opens nothing. After [`CalledDamaged::Noted`] another member of the group hears
    /// that she misses the key ([`Client::missing_keys`]), and leaves her a new wrap.
    pub damaged: Vec<(WrapAt, CalledDamaged)>,
}

/// The note for a new device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LeftNote {
    /// Its hash stands in the signed entry that let this device in, and the device compares the two.
    Here(SealedNote),
    /// Nobody has left one, as the server says.
    NotThere,
}

impl Client {
    /// The keys that are wrapped to this device, to its owner or to a group of his, from the key `from` on. All parts of the list
    /// together, in the order of the numbers.
    ///
    /// A wrap counts only when this device can open it, and when a signed entry names the number of its key.
    ///
    /// # Errors
    ///
    /// The storage could not be asked for the whole list. Or it is [`KeysOf::Note`], [`KeysOf::Missing`] or [`KeysOf::Request`], which are no
    /// lists of keys: they have [`Client::note`], [`Client::missing_keys`] and [`Client::who_made_request`].
    pub async fn wrapped_keys(&self, of: KeysOf, from: Epoch) -> Result<Vec<WrappedKey>, NotDone> {
        match of {
            KeysOf::Owner | KeysOf::Space { .. } | KeysOf::Group { .. } => {}
            KeysOf::Note | KeysOf::Missing { .. } | KeysOf::Request { .. } => {
                return Err(unwritable());
            }
        }
        let mut keys = Vec::new();
        let next = |answer: &SpaceKeyGetAnswer, asked: &SpaceKeyGet, body: WrappedKeys| {
            let next = answer.next(asked, &body).map_err(odd)?;
            keys.extend(body.keys.into_vec());
            Ok(next)
        };
        self.parts(of, from, next).await?;
        Ok(keys)
    }

    /// Who should have this key and has no wrap of it yet. It is the word of the server: the device wraps the key only for somebody whom
    /// its own lists name.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or a newer key is there (`conflict`).
    pub async fn missing_keys(
        &self,
        of: KeyOf,
        key: Epoch,
    ) -> Result<Claimed<Vec<MissingWrap>>, NotDone> {
        let mut wraps = Vec::new();
        let next = |answer: &SpaceKeyGetAnswer, asked: &SpaceKeyGet, body: MissingWraps| {
            let next = answer.next_missing(asked, &body).map_err(odd)?;
            wraps.extend(body.wraps.into_vec());
            Ok(next)
        };
        self.parts(KeysOf::Missing { of }, key, next).await?;
        Ok(Claimed::of(wraps))
    }

    /// The note that the device which let this one in has left for it.
    ///
    /// # Errors
    ///
    /// The storage could not be asked.
    pub async fn note(&self) -> Result<LeftNote, NotDone> {
        let make = |_| {
            Ok(SpaceKeyGet {
                of: KeysOf::Note,
                from: Epoch::FIRST,
                after: Setting::Unset,
            })
        };
        self.until_stopped(Box::pin(async {
            let answer = self
                .ask(make, Bytes::new(), SealedNote::MOST as u64, Whom::Leader)
                .await;
            match answer {
                Ok(answer) => SealedNote::new(answer.body)
                    .map(LeftNote::Here)
                    .ok_or(NotDone::NoAnswer(Lost::Odd)),
                Err(Unanswered::Refused { why, .. })
                    if matches!(why.to_ask_next(), Refusal::NotFound(_)) =>
                {
                    Ok(LeftNote::NotThere)
                }
                Err(why) => Err(why.into_not_done()),
            }
        }))
        .await
    }

    /// The signed entries that show who has made a file request and with which key: the entry of the request, and those that made its signer a
    /// manager. A person who may only send files asks this, because he may not read the list of the space. Nothing of it is checked here.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or it has no such request.
    pub async fn who_made_request(
        &self,
        space: SpaceId,
        request: RequestId,
    ) -> Result<Claimed<RightProof>, NotDone> {
        self.who_made_request_by(space, request, &mut Teller::default())
            .await
    }

    /// The same for a caller who checks the entries and asks another server when they do not show it ([`Teller::doubt`]).
    ///
    /// # Errors
    ///
    /// As for [`Client::who_made_request`].
    pub async fn who_made_request_by(
        &self,
        space: SpaceId,
        request: RequestId,
        teller: &mut Teller,
    ) -> Result<Claimed<RightProof>, NotDone> {
        self.until_stopped(Box::pin(async {
            loop {
                match Box::pin(self.asked_who_made(space, request, teller)).await {
                    Err(why) if teller.asks_another(&why) => {}
                    done => return done,
                }
            }
        }))
        .await
    }

    async fn asked_who_made(
        &self,
        space: SpaceId,
        request: RequestId,
        teller: &mut Teller,
    ) -> Result<Claimed<RightProof>, NotDone> {
        let make = |_| {
            Ok(SpaceKeyGet {
                of: KeysOf::Request { space, request },
                from: Epoch::FIRST,
                after: Setting::Unset,
            })
        };
        let answer = self
            .ask(make, Bytes::new(), PROOF_MOST, teller.whom())
            .await
            .map_err(Unanswered::into_not_done)?;
        teller.has_answered(answer.from);
        Claimed::<RightProof>::read(&answer.body).map_err(odd)
    }

    /// Leaves wraps of keys that are there already, for people who have none yet, and says which of the own ones do not open. The answer has
    /// what became of each.
    ///
    /// # Errors
    ///
    /// The storage could not be asked. After [`NotDone::Unknown`] some of them may be there, and the same call again is safe: a wrap that
    /// is there stays, and the answer says so.
    pub async fn add_keys(&self, wraps: &NewWraps) -> Result<Claimed<WrapsLeft>, NotDone> {
        let body = checked(wraps)?;
        self.until_stopped(Box::pin(async {
            let make = |_| Ok(KeysAdd {});
            let answer = self.ask(make, body, WrapsAdded::MOST, Whom::Leader).await;
            let answer = answer.map_err(Unanswered::into_not_done)?;
            let added = WrapsAdded::decode(&answer.body).map_err(odd_after_a_write)?;
            let pairs = added.pairs(wraps).map_err(odd_after_a_write)?;
            let damaged = added.damaged_pairs(wraps).map_err(odd_after_a_write)?;
            Ok(Claimed::of(WrapsLeft {
                added: pairs
                    .into_iter()
                    .map(|(wrap, became)| (wrap.clone(), *became))
                    .collect(),
                damaged: damaged.into_iter().map(|(at, said)| (*at, *said)).collect(),
            }))
        }))
        .await
    }

    /// Asks for each part of a list of `space_key_get`. `next` takes a part and says where the next one begins. A part that does not go on from the
    /// one before it is asked at another server: the wraps have the same order at each.
    async fn parts<B: Body + Send>(
        &self,
        of: KeysOf,
        from: Epoch,
        mut next: impl FnMut(&SpaceKeyGetAnswer, &SpaceKeyGet, B) -> Result<Option<WrapPlace>, NotDone>
            + Send,
    ) -> Result<(), NotDone> {
        self.until_stopped(Box::pin(async {
            let mut teller = Teller::default();
            let mut asked = SpaceKeyGet {
                of,
                from,
                after: Setting::Unset,
            };
            for _ in 0..PARTS_MOST {
                let last = loop {
                    let part = self.part_of_keys::<B>(&asked, &mut teller).await;
                    match part.and_then(|(said, body)| next(&said, &asked, body)) {
                        Err(why) if teller.asks_another(&why) => {}
                        last => break last?,
                    }
                };
                match last {
                    Some(last) => asked.after = Setting::Is(last),
                    None => return Ok(()),
                }
            }
            Err(NotDone::NoAnswer(Lost::Odd))
        }))
        .await
    }

    async fn part_of_keys<B: Body + Send>(
        &self,
        asked: &SpaceKeyGet,
        teller: &mut Teller,
    ) -> Result<(SpaceKeyGetAnswer, B), NotDone> {
        let make = |_| Ok(asked.clone());
        let answer = self
            .ask(make, Bytes::new(), WrappedKeys::MOST, teller.whom())
            .await
            .map_err(Unanswered::into_not_done)?;
        teller.has_answered(answer.from);
        let body = B::read(&answer.body).map_err(odd)?;
        Ok((answer.said.to_ask_next().clone(), body))
    }
}

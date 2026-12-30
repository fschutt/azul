//! The signed notice of a restore: the one thing that takes this device back to an older state.
//!
//! An example. The storage burnt down on Friday, and the newest copy is of Thursday. A device has seen
//! entry 10 of a space, and the storage shows entry 6 now. That looks exactly like a server that hides
//! four entries. So the operator signs, with the key that signs the map, how far every space goes after
//! the restore, and a device takes the 6 only with that.
//!
//! The notice comes from a node, and nothing in it counts before the signature and the proof of each
//! row are checked. That happens here, so a caller never holds one that is not checked.

use std::sync::Arc;

use azlin_chain::{
    verify_record, RestoreNotice, RestoreRecord, RestoreRefusal, RestoreSig, RestoreSigVerifier,
    StrictTrust, VerifiedRestore,
};
use azlin_cluster_map::{
    keys::{MapTrust, RestoreSigRefusal},
    names::MapKeyId,
};
use azlin_regbase::Exporter;
use azlin_seams::{RestoreEpoch, SpaceId, VerifyError};
use azlin_wire::{
    head::Header,
    values::Setting,
    verbs::{HasMap, HowMuch, MapBody, MapGet, RestoreFound, RestoreGet, SignedRestore, Wanted},
};
use bytes::Bytes;

use crate::{
    client::{unwritable, Client, Unanswered},
    fault::{Lost, NotDone},
    link::Sending,
    node::NodeId,
    nodes::Whom,
    objects::Found,
    teller::Teller,
};

/// Why there is no notice of a restore that counts.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoNotice {
    #[error(transparent)]
    NotDone(#[from] NotDone),
    /// The node has sent one, and it does not count. The operator has not signed it, or it was
    /// changed on the way.
    #[error("the notice of the restore is not to be believed: {0}")]
    Refused(RestoreRefusal),
}

/// The map key of the newest map that this device has. Whoever stole an older one sets nobody back
/// with it.
struct ByMapKey(MapTrust);

impl RestoreSigVerifier for ByMapKey {
    fn verify_signature(
        &self,
        record: &RestoreRecord,
        sig: &RestoreSig,
    ) -> Result<(), VerifyError> {
        let key = MapKeyId::from_bytes(*sig.key.as_bytes());
        // A key ends when another one follows it, and here there is only one. If there were two one
        // day, the last moment of all times would refuse the older one, whatever the clock says.
        let checked = self
            .0
            .check_restore(&key, &record.signed_bytes(), &sig.sig, i64::MAX);
        checked.map_err(|why| match why {
            RestoreSigRefusal::UnknownKey { .. }
            | RestoreSigRefusal::RetiredKey { .. }
            | RestoreSigRefusal::NotItsUse { .. } => VerifyError::BadKey,
            RestoreSigRefusal::BadSignature { .. } => VerifyError::BadSignature,
        })
    }
}

impl Client {
    /// Asks for the signed notice of the restore with this number, as far as it is about this space,
    /// and checks it. After [`BadHead::UnannouncedRestore`](crate::BadHead::UnannouncedRestore) the
    /// caller asks for it, and looks at the head again with it.
    ///
    /// When the storage has no notice with this number, or none that has a row for the space, the
    /// head stays refused, and a person has to know.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or what it sent does not count.
    pub async fn restore_record(
        &self,
        space: SpaceId,
        number: RestoreEpoch,
    ) -> Result<Found<VerifiedRestore>, NoNotice> {
        let work = Box::pin(async {
            let read = self.read(space, Wanted::Restore { number }, 0, HowMuch::ToTheEnd);
            let Found::Here(part) = Box::pin(read).await? else {
                return Ok(Ok(Found::NotThere));
            };
            let odd = NotDone::NoAnswer(Lost::Odd);
            let document = match SignedRestore::decode(&part.bytes) {
                Ok(document) if document.number == number => document,
                Ok(_) | Err(_) => return Err(odd),
            };
            let notice = Arc::new(RestoreNotice::from(document));
            let mut checked = self.checked(&notice, self.chart.trust()).await?;
            if let Err(RestoreRefusal::BadSignature(_)) = checked {
                // The operator may have a new map key, and the map of this device is still by the one
                // before.
                Box::pin(self.fetch_map()).await?;
                checked = self.checked(&notice, self.chart.trust()).await?;
            }
            Ok(checked.map(Found::Here))
        });
        self.until_stopped(work).await?.map_err(NoNotice::Refused)
    }

    /// Asks for the signed record of the restore of the whole storage with this number, and checks it. It names no space, so it is there
    /// for a device that has none yet, and for one that has no credential.
    ///
    /// Example: the storage was set back to a copy in March. Anna's laptop reads the signed head of her team log, and it says restore 1. The laptop
    /// believes that only with the operator's record, which also has the row of her team log: how far the log goes in the copy. A person without a
    /// credential gets the record without a row.
    ///
    /// [`Found::NotThere`]: up to three servers were asked, and none has a record with this number. When a signed head names the number, that is a
    /// contradiction. The head stays refused, and a person has to know.
    ///
    /// # Errors
    ///
    /// Nobody can say it now, or what the servers sent does not count.
    pub async fn restore_of_team(
        &self,
        number: RestoreEpoch,
    ) -> Result<Found<VerifiedRestore>, NoNotice> {
        self.restore_of_storage(Setting::Is(number)).await
    }

    /// Asks for the record of the newest restore of the whole storage, for somebody who opens an account: his first entry carries its number.
    /// [`Found::NotThere`]: the storage was never set back, and the number is 0.
    ///
    /// Up to three servers are asked, and the highest number counts. Example: one server shows only the restore of March, and there was a second one
    /// in May. An entry with the number of March would be refused, and the next attempt could end at the same server again.
    ///
    /// # Errors
    ///
    /// Nobody can say it now, or what the servers sent does not count. It never means that there was no restore: ask again later.
    pub async fn newest_restore(&self) -> Result<Found<VerifiedRestore>, NoNotice> {
        self.restore_of_storage(Setting::Unset).await
    }

    async fn restore_of_storage(
        &self,
        number: Setting<RestoreEpoch>,
    ) -> Result<Found<VerifiedRestore>, NoNotice> {
        let work = Box::pin(async {
            let mut teller = Teller::default();
            let mut heard = Heard::default();
            loop {
                match Box::pin(self.record_by(number, &mut teller)).await {
                    Ok(Found::Here(record)) => match number {
                        Setting::Is(_) => return Ok(Ok(Found::Here(record))),
                        Setting::Unset => heard.record(record),
                    },
                    Ok(Found::NotThere) => heard.says_none = true,
                    Err(why) if is_about_the_answer(&why) => heard.wrong = Some(why),
                    Err(why) => return Ok(Err(why)),
                }
                if !teller.goes_to_another() {
                    return Ok(heard.end());
                }
            }
        });
        self.until_stopped(work).await?
    }

    /// What one server says.
    async fn record_by(
        &self,
        number: Setting<RestoreEpoch>,
        teller: &mut Teller,
    ) -> Result<Found<VerifiedRestore>, NoNotice> {
        let (most, whom) = (SignedRestore::MOST, teller.whom());
        let answer = if self.pool.is_stranger() {
            let sending = Sending::new(RestoreGet { number }, Bytes::new());
            let sending = sending.ok_or_else(unwritable)?;
            let write = move |_: &Exporter| Ok(sending.clone());
            self.ask_as_stranger(write, most, whom).await
        } else {
            let make = |_| Ok(RestoreGet { number });
            self.ask(make, Bytes::new(), most, whom).await
        };
        let answer = answer.map_err(Unanswered::into_not_done)?;
        teller.has_answered(answer.from);
        match answer.said.to_check().found {
            RestoreFound::Here => {}
            RestoreFound::NotThere => return Ok(Found::NotThere),
        }
        let record = SignedRestore::decode(&answer.body).map_err(|_| odd())?;
        let is_asked_for = RestoreGet { number }.check_record(&record);
        is_asked_for.map_err(|_| odd())?;
        let notice = Arc::new(RestoreNotice::from(record));
        let mut checked = self.checked(&notice, self.chart.trust()).await?;
        if let Err(RestoreRefusal::BadSignature(_)) = checked {
            // The operator may have a new map key, and a stranger has none at all before this.
            let trust = Box::pin(self.newer_trust(answer.from)).await?;
            checked = self.checked(&notice, trust).await?;
        }
        checked.map(Found::Here).map_err(NoNotice::Refused)
    }

    /// The map key of today. A stranger gets no map. The signed list of the first servers shows him the same key, with the word of the root for it.
    /// The server that has shown him the record is asked for the list, so when it lies in one of the two, another server is asked for both.
    async fn newer_trust(&self, from: NodeId) -> Result<MapTrust, NotDone> {
        if !self.pool.is_stranger() {
            Box::pin(self.fetch_map()).await?;
            return Ok(self.chart.trust());
        }
        let has = HasMap::Never;
        let sending = Sending::new(MapGet { has }, Bytes::new()).ok_or_else(unwritable)?;
        let write = move |_: &Exporter| Ok(sending.clone());
        let answer = self.ask_as_stranger(write, 0, Whom::Only(from)).await;
        let answer = answer.map_err(Unanswered::into_not_done)?;
        match answer.said.to_ask_next().body {
            MapBody::Seeds => {}
            MapBody::Map | MapBody::Same => return Err(odd()),
        }
        let read = self.chart.trust_of_list();
        let trust = self.tasks.blocking(move || read(&answer.body)).await;
        trust.map_err(|_| NotDone::Stopped)?.map_err(NotDone::Map)
    }

    /// Checks a notice by these map keys.
    async fn checked(
        &self,
        notice: &Arc<RestoreNotice>,
        trust: MapTrust,
    ) -> Result<Result<VerifiedRestore, RestoreRefusal>, NotDone> {
        let notice = Arc::clone(notice);
        let check = move || verify_record(&notice, &StrictTrust::new(&ByMapKey(trust)));
        let checked = self.tasks.blocking(check).await;
        checked.map_err(|_| NotDone::Stopped)
    }
}

/// What the servers have said about the newest restore, or about one that some of them do not have.
#[derive(Default)]
struct Heard {
    /// The record with the highest number.
    newest: Option<VerifiedRestore>,
    /// One of them says that there is none.
    says_none: bool,
    /// Why the last answer that does not count did not.
    wrong: Option<NoNotice>,
}

impl Heard {
    fn record(&mut self, record: VerifiedRestore) {
        let before = self.newest.take();
        self.newest = match before {
            Some(before) if before.epoch() >= record.epoch() => Some(before),
            Some(_) | None => Some(record),
        };
    }

    /// A signed record counts more than the word of a server that there is none, and that counts more than an answer that is wrong.
    fn end(self) -> Result<Found<VerifiedRestore>, NoNotice> {
        match self.newest {
            Some(record) => Ok(Found::Here(record)),
            None if self.says_none => Ok(Found::NotThere),
            None => Err(self.wrong.unwrap_or_else(|| odd().into())),
        }
    }
}

/// Whether the server has answered, and what it said does not count. The next one may say it right.
fn is_about_the_answer(why: &NoNotice) -> bool {
    match why {
        NoNotice::Refused(_)
        | NoNotice::NotDone(NotDone::NoAnswer(Lost::Odd) | NotDone::Map(_)) => true,
        NoNotice::NotDone(_) => false,
    }
}

fn odd() -> NotDone {
    NotDone::NoAnswer(Lost::Odd)
}

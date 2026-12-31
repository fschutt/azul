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
    verify_record, ChainId, RestoreNotice, RestoreRecord, RestoreRefusal, RestoreSig,
    RestoreSigVerifier, StrictTrust, VerifiedRestore,
};
use azlin_cluster_map::{
    keys::{MapTrust, RestoreSigRefusal},
    names::MapKeyId,
};
use azlin_creds::Credential;
use azlin_regbase::Exporter;
use azlin_seams::{AccountId, RestoreEpoch, SpaceId, VerifyError};
use azlin_wire::{
    head::Header,
    values::{ReadBytes, Setting},
    verbs::{
        HasMap, HowMuch, MapBody, MapGet, ObjectGet, RestoreFound, RestoreGet, RestoreOf,
        SignedRestore, Wanted, WhoseRow,
    },
};
use bytes::Bytes;

use crate::{
    client::{unwritable, Client, Unanswered},
    fault::{Lost, NoLink, NotDone},
    link::Sending,
    node::NodeId,
    nodes::Whom,
    objects::Found,
};

/// How many servers have to say that there is no record, or that it has no row for a list. A storage with one server is asked once.
const ANSWERS: usize = 2;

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

/// Which restore a device asks about.
#[derive(Clone, Copy)]
enum Asked {
    /// The one with this number, as far as it is about this space.
    InSpace {
        space: SpaceId,
        number: RestoreEpoch,
    },
    /// One of the whole storage, with one row at most. Without a number it is the last one.
    OfStorage {
        number: Setting<RestoreEpoch>,
        of: WhoseRow,
        as_whom: As,
    },
}

impl Asked {
    /// Whether the document of a server belongs to the question. `asker` is the account whose credential was shown with it.
    fn is_answered_by(self, document: &SignedRestore, asker: Option<AccountId>) -> bool {
        match self {
            Asked::InSpace { space, number } => {
                let is_about_it = match document.of {
                    RestoreOf::Storage => true,
                    RestoreOf::Space { space: of } => of == space,
                };
                document.number == number && is_about_it
            }
            Asked::OfStorage { number, of, .. } => {
                let checked = RestoreGet { number, of }.check_record(document, asker);
                checked.is_ok()
            }
        }
    }

    /// Whether no other server is asked after this record. A row that is there is proved. That one is missing is only the word of this server.
    ///
    /// A guest of a space never gets the row of a team log, because his own log has nothing to do with it. So two servers are asked for him.
    fn is_whole(self, record: &VerifiedRestore, asker: Option<AccountId>) -> bool {
        let has_team_log = |account| record.covers(&ChainId::team_log(account));
        match self {
            Asked::InSpace { space, .. } => {
                let has_lists = match record.of() {
                    azlin_chain::RestoreOf::Storage => {
                        asker.is_none_or(has_team_log) && record.covers(&ChainId::space(space))
                    }
                    azlin_chain::RestoreOf::Space { .. } => true,
                };
                has_lists && record.log(&space).is_some()
            }
            Asked::OfStorage { number, of, .. } => match (number, of) {
                // Another server may know a later one.
                (Setting::Unset, _) => false,
                (Setting::Is(_), WhoseRow::Own) => asker.is_none_or(has_team_log),
                (Setting::Is(_), WhoseRow::InSpace { account, .. }) => has_team_log(account),
            },
        }
    }
}

/// What the servers say. An error stands for an answer that does not count.
type Said = Result<Found<VerifiedRestore>, NoNotice>;

/// The answer of one server.
struct Told {
    from: NodeId,
    /// The account whose credential was shown with the question. `None`: it was asked as a stranger.
    asker: Option<AccountId>,
    said: Said,
}

impl Client {
    /// Asks for the signed notice of the restore with this number, as far as it is about this space,
    /// and checks it. After [`BadHead::UnannouncedRestore`](crate::BadHead::UnannouncedRestore) the
    /// caller asks for it, and looks at the head again with it.
    ///
    /// When the storage has no notice with this number, or none that has a row for the space, the
    /// head stays refused, and a person has to know. A second server is asked before that.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or what it sent does not count.
    pub async fn restore_record(
        &self,
        space: SpaceId,
        number: RestoreEpoch,
    ) -> Result<Found<VerifiedRestore>, NoNotice> {
        self.restore_by_servers(Asked::InSpace { space, number })
            .await
    }

    /// Asks for the signed record of the restore of the whole storage with this number, and checks it. It names no space, so it is there
    /// for a device that has none yet, and for one that has no credential.
    ///
    /// Example: the storage was set back to a copy in March. Anna's laptop reads the signed head of her team log, and it says restore 1. The laptop
    /// believes that only with the operator's record, which also has the row of her team log: how far the log goes in the copy. A person without a
    /// credential gets the record without a row.
    ///
    /// A record without the row says that the copy had no such log yet. One server could leave the row out, so another one is asked before that.
    ///
    /// [`Found::NotThere`]: two servers have no record with this number, or the only one that there is. When a signed head names the number, that is a
    /// contradiction. The head stays refused, and a person has to know.
    ///
    /// # Errors
    ///
    /// Nobody can say it now, or what the servers sent does not count.
    pub async fn restore_of_team(
        &self,
        number: RestoreEpoch,
    ) -> Result<Found<VerifiedRestore>, NoNotice> {
        let as_whom = if self.pool.is_stranger() {
            As::Stranger
        } else {
            As::Ourselves
        };
        self.restore_by_servers(Asked::OfStorage {
            number: Setting::Is(number),
            of: WhoseRow::Own,
            as_whom,
        })
        .await
    }

    /// Asks for the same record with the row of the team log of `account`: the account that has the space, or one that has or had a guest in it.
    ///
    /// Example: Carol of another company is a guest in "plans", and the storage was set back to a copy. Anna's laptop finds a file that Carol's phone has
    /// signed. Whether the key of the phone is from before the restore stands in the log of Carol's company, and this row says how far that log goes in the
    /// copy.
    ///
    /// Three answers are three things. A record with the row: the log goes so far. A record without the row, or [`Found::NotThere`]: two servers have said
    /// that there is none. An error: nobody knows it now, so the program judges nobody of that account and asks again later.
    ///
    /// # Errors
    ///
    /// Nobody can say it now, or what the servers sent does not count. [`NotDone::Refused`] when this device may not read in the space, or when the list of its
    /// members names nobody of the account.
    pub async fn restore_of_team_in(
        &self,
        space: SpaceId,
        account: AccountId,
        number: RestoreEpoch,
    ) -> Result<Found<VerifiedRestore>, NoNotice> {
        self.restore_by_servers(Asked::OfStorage {
            number: Setting::Is(number),
            of: WhoseRow::InSpace { space, account },
            as_whom: As::Ourselves,
        })
        .await
    }

    /// Asks for the record of the newest restore of the whole storage, for somebody who opens an account: his first entry carries its number.
    /// [`Found::NotThere`]: the storage was never set back, and the number is 0. It is asked as a stranger, so it shows the row of nobody.
    ///
    /// Two servers are asked, and the higher number counts. Example: one server shows only the restore of March, and there was a second one in May.
    /// An entry with the number of March would be refused, and the next attempt could end at the same server again.
    ///
    /// # Errors
    ///
    /// Nobody can say it now, or what the servers sent does not count. It never means that there was no restore: ask again later.
    pub async fn newest_restore(&self) -> Result<Found<VerifiedRestore>, NoNotice> {
        self.restore_by_servers(Asked::OfStorage {
            number: Setting::Unset,
            of: WhoseRow::Own,
            as_whom: As::Stranger,
        })
        .await
    }

    /// Asks one server after the other, until one shows a whole record or two of them have answered. A second one that cannot be reached is no answer.
    async fn restore_by_servers(&self, asked: Asked) -> Result<Found<VerifiedRestore>, NoNotice> {
        let work = Box::pin(async {
            let mut had = Vec::new();
            let mut heard = Heard::default();
            loop {
                let whom = match had.as_slice() {
                    [] => Whom::Anybody,
                    [_, ..] => Whom::Others(had.clone()),
                };
                let told = match Box::pin(self.restore_by(asked, whom)).await {
                    Ok(told) => told,
                    // This client knows no other server.
                    Err(NotDone::NoNode(NoLink::NoneKnown)) if !had.is_empty() => {
                        return Ok(heard.end());
                    }
                    Err(why) => return Err(why),
                };
                had.push(told.from);
                match told.said {
                    Ok(Found::Here(record)) if asked.is_whole(&record, told.asker) => {
                        return Ok(Ok(Found::Here(record)));
                    }
                    Ok(Found::Here(record)) => heard.record(record),
                    Ok(Found::NotThere) => heard.say_none += 1,
                    Err(why) => heard.wrong = Some(why),
                }
                if heard.show_one + heard.say_none == ANSWERS {
                    return Ok(heard.end());
                }
            }
        });
        self.until_stopped(work).await?
    }

    /// What one of these servers says.
    async fn restore_by(&self, asked: Asked, whom: Whom) -> Result<Told, NotDone> {
        // The credential goes out with the first question of a connection, so its account is known after the answer.
        let asker;
        let (from, document) = match asked {
            Asked::InSpace { space, number } => {
                let question = ObjectGet {
                    space,
                    object: Wanted::Restore { number },
                    from: ReadBytes::new(0).ok_or_else(unwritable)?,
                    much: HowMuch::ToTheEnd,
                };
                let (from, found) = Box::pin(self.read_by(&question, whom)).await?;
                asker = Some(self.own_account()?);
                (from, found.map(|part| part.bytes))
            }
            Asked::OfStorage {
                number,
                of,
                as_whom,
            } => {
                let answer = self.whole_restore(number, of, as_whom, whom).await?;
                asker = match as_whom {
                    As::Ourselves => Some(self.own_account()?),
                    As::Stranger => None,
                };
                answer
            }
        };
        let told = |said| Told { from, asker, said };
        let document = match document {
            Found::Here(bytes) => SignedRestore::decode(&bytes).ok(),
            Found::NotThere => return Ok(told(Ok(Found::NotThere))),
        };
        let Some(document) = document.filter(|document| asked.is_answered_by(document, asker))
        else {
            return Ok(told(Err(odd().into())));
        };
        let notice = Arc::new(RestoreNotice::from(document));
        let mut checked = self.checked(&notice, self.chart.trust()).await?;
        if let Err(RestoreRefusal::BadSignature(_)) = checked {
            // The operator may have a new map key, and a stranger can have none at all before this.
            let trust = match Box::pin(self.newer_trust(from)).await {
                Ok(trust) => trust,
                // Not the record, but the map or the list of this server is none.
                Err(why @ (NotDone::NoAnswer(Lost::Odd) | NotDone::Map(_))) => {
                    return Ok(told(Err(why.into())));
                }
                Err(why) => return Err(why),
            };
            checked = self.checked(&notice, trust).await?;
        }
        Ok(told(checked.map(Found::Here).map_err(NoNotice::Refused)))
    }

    /// The account of the credential that this device has shown.
    fn own_account(&self) -> Result<AccountId, NotDone> {
        let shown = self.pool.credential();
        let credential = shown.and_then(|shown| Credential::decode(shown.as_bytes()).ok());
        let account = credential.map(|credential| credential.claims().account);
        // Somebody has signed out meanwhile.
        account.ok_or(NotDone::NoNode(NoLink::NoCredential))
    }

    /// The question for a record of the whole storage.
    async fn whole_restore(
        &self,
        number: Setting<RestoreEpoch>,
        of: WhoseRow,
        as_whom: As,
        whom: Whom,
    ) -> Result<(NodeId, Found<Vec<u8>>), NotDone> {
        let most = SignedRestore::MOST;
        let answer = match as_whom {
            As::Stranger => {
                let sending = Sending::new(RestoreGet { number, of }, Bytes::new());
                let sending = sending.ok_or_else(unwritable)?;
                let write = move |_: &Exporter| Ok(sending.clone());
                Box::pin(self.ask_as_stranger(write, most, whom)).await
            }
            As::Ourselves => {
                let make = |_| Ok(RestoreGet { number, of });
                Box::pin(self.ask(make, Bytes::new(), most, whom)).await
            }
        };
        let answer = answer.map_err(Unanswered::into_not_done)?;
        let found = match answer.said.to_check().found {
            RestoreFound::Here => Found::Here(answer.body),
            RestoreFound::NotThere => Found::NotThere,
        };
        Ok((answer.from, found))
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

/// As whom a device asks for a restore of the whole storage.
#[derive(Clone, Copy)]
enum As {
    /// As the account that is signed in. Without [`WhoseRow::InSpace`] the record has the row of its team log.
    Ourselves,
    Stranger,
}

/// What the servers have said so far, while none of them has shown a whole record.
#[derive(Default)]
struct Heard {
    /// The record with the highest number, and of those the one with the most rows.
    best: Option<VerifiedRestore>,
    show_one: usize,
    say_none: usize,
    /// Why the last answer that does not count did not.
    wrong: Option<NoNotice>,
}

impl Heard {
    fn record(&mut self, record: VerifiedRestore) {
        self.show_one += 1;
        let worth = |record: &VerifiedRestore| (record.epoch(), record.rows().count());
        self.best = match self.best.take() {
            Some(before) if worth(&before) >= worth(&record) => Some(before),
            Some(_) | None => Some(record),
        };
    }

    /// A signed record counts more than the word of a server that there is none, and that counts more than an answer that is wrong.
    fn end(self) -> Said {
        match self.best {
            Some(record) => Ok(Found::Here(record)),
            None if self.say_none > 0 => Ok(Found::NotThere),
            None => Err(self.wrong.unwrap_or_else(|| odd().into())),
        }
    }
}

fn odd() -> NotDone {
    NotDone::NoAnswer(Lost::Odd)
}

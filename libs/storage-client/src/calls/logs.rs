//! The logs inside a space, such as the messages of a conversation.

use azlin_chain::{Signed, SignedEnds};
use azlin_regbase::AccountId;
use azlin_seams::{Epoch, SpaceId};
use azlin_spaces::TableName;
use azlin_sync_node::{SignedRecord, What, WhichLog};
use azlin_wire::{
    claimed::Claimed,
    ids::RecordNumber,
    limits::{LOG_ENDS_BODY_MOST, RECORDS_BODY_MOST},
    values::RecordCount,
    verbs::{
        GuestPlaces, LogAppend, LogAppendAnswer, LogEntryKind, LogGet, LogPage, LogWanted,
        LoggedRecord, Records, RecordsOf, Rest,
    },
};
use bytes::Bytes;

use super::{odd, signed};
use crate::{
    client::{unwritable, Client, Unanswered},
    fault::{Lost, NotDone},
    nodes::Whom,
    teller::Teller,
};

/// A part of a log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogPart {
    /// The records in the order of their numbers. Whoever reads them checks their signatures, and the running hash of each one against
    /// the place that a later one names: so a record that a server leaves out is noticed.
    Records {
        records: Vec<LoggedRecord>,
        rest: Rest,
    },
    /// The records up to this one lie in packs now, and the next question begins after it.
    InPacks { through: RecordNumber },
}

/// How far the logs of a space went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpaceEnds {
    /// The signature is checked. The document goes as it is into the change that brings a new key ([`Client::change_space`]).
    Signed(Signed<SignedEnds>),
    /// There was no log with a record when this key was made, as the server says. The entry of the key names the hash of the table, so a
    /// server that hides one is noticed.
    NoLog,
}

impl Client {
    /// Adds a message to a log, or the word that a pack has some of its records now. Which space and which log it is stands in the record. The
    /// same record can be sent again after a lost answer: it stands there once.
    ///
    /// The number and the running hash in the answer are the word of the server. The device computes the hash itself from the records
    /// that it has read.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or it refused. An order does not go this way ([`Client::delete`], [`Client::restore`]).
    pub async fn append(&self, record: &SignedRecord) -> Result<Claimed<LogAppendAnswer>, NotDone> {
        let kind = match &record.text().what {
            What::Message { .. } => LogEntryKind::Message,
            What::TidyUp(_) => LogEntryKind::TidyUp,
            What::Order(_) => return Err(unwritable()),
        };
        let WhichLog::Named { log } = record.text().log else {
            return Err(unwritable());
        };
        let ask = LogAppend {
            space: record.text().space,
            log,
            kind,
        };
        let body = signed(record)?;
        self.until_stopped(Box::pin(async {
            let make = |_| Ok(ask.clone());
            let answer = self.ask(make, body, 0, Whom::Leader).await;
            Ok(answer.map_err(Unanswered::into_not_done)?.said)
        }))
        .await
    }

    /// Reads the records of a log from the number `from` on.
    ///
    /// # Errors
    ///
    /// The storage could not be asked.
    pub async fn records(
        &self,
        space: SpaceId,
        of: RecordsOf,
        from: RecordNumber,
    ) -> Result<Claimed<LogPart>, NotDone> {
        self.records_by(space, of, from, &mut Teller::default())
            .await
    }

    /// The same for a caller who compares the records with those that he has, and who asks another server when they differ
    /// ([`Teller::doubt`]). Example: one server was set back to the disk of Friday and shows another record 41 than the one that this device
    /// has read. The others may show the right one.
    ///
    /// # Errors
    ///
    /// As for [`Client::records`].
    pub async fn records_by(
        &self,
        space: SpaceId,
        of: RecordsOf,
        from: RecordNumber,
        teller: &mut Teller,
    ) -> Result<Claimed<LogPart>, NotDone> {
        self.until_stopped(Box::pin(async {
            loop {
                let asked = Box::pin(self.log_part(space, of, from, teller)).await;
                match asked {
                    Err(why) if teller.asks_another(&why) => {}
                    done => return Ok(Claimed::of(done?)),
                }
            }
        }))
        .await
    }

    async fn log_part(
        &self,
        space: SpaceId,
        of: RecordsOf,
        from: RecordNumber,
        teller: &mut Teller,
    ) -> Result<LogPart, NotDone> {
        let most = RecordCount::new(RecordCount::MOST).ok_or_else(unwritable)?;
        let what = LogWanted::Records { of, from, most };
        let (page, body) = self.log_page(space, what, teller).await?;
        match page {
            LogPage::Records { rest } => {
                let records = Claimed::<Records>::read(&body).map_err(odd)?;
                let records = records.to_check().records.into_vec();
                // Older ones again, or a part without any before the end, would keep a caller busy for ever.
                let goes_on = match rest {
                    Rest::More => !records.is_empty(),
                    Rest::End => true,
                };
                if !goes_on || records.first().is_some_and(|first| first.number < from) {
                    return Err(odd(()));
                }
                Ok(LogPart::Records { records, rest })
            }
            LogPage::InPacks { through } if through >= from => Ok(LogPart::InPacks { through }),
            LogPage::InPacks { .. }
            | LogPage::Ends
            | LogPage::NoEnds
            | LogPage::Guests
            | LogPage::NoGuests => Err(odd(())),
        }
    }

    /// How far each log of the space goes now, signed by the metadata group. A device that makes a new key for the space asks for it.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or the table has no signature that counts here ([`NotDone::NoWord`]).
    pub async fn log_ends(&self, account: AccountId, space: SpaceId) -> Result<SpaceEnds, NotDone> {
        self.ends(account, space).await
    }

    /// The same table as it stood when the key with this number was made. `named` is what the entry of that key in the member list says about it.
    ///
    /// The signature under it is not checked here. A manager has signed the hash of the table, and his device checked the signature of the group before
    /// that. The group gets a new key every 30 days, so in March no device could check a table of January.
    ///
    /// `None`: no server shows this table. Up to three of them were asked.
    ///
    /// # Errors
    ///
    /// The storage could not be asked.
    pub async fn log_ends_of_key(
        &self,
        space: SpaceId,
        key_epoch: Epoch,
        named: &TableName,
    ) -> Result<Option<Signed<SignedEnds>>, NotDone> {
        self.until_stopped(Box::pin(async {
            let mut teller = Teller::default();
            loop {
                let asked = Box::pin(self.table_by(space, key_epoch, named, &mut teller)).await;
                match asked {
                    Ok(table) => return Ok(Some(table)),
                    Err(why) if teller.asks_another(&why) => {}
                    Err(NotDone::NoAnswer(Lost::Odd)) => return Ok(None),
                    Err(why) => return Err(why),
                }
            }
        }))
        .await
    }

    async fn table_by(
        &self,
        space: SpaceId,
        key_epoch: Epoch,
        named: &TableName,
        teller: &mut Teller,
    ) -> Result<Signed<SignedEnds>, NotDone> {
        let what = LogWanted::SignedEnds { key_epoch };
        let (page, body) = self.log_page(space, what, teller).await?;
        match page {
            LogPage::Ends if TableName::of(&body) == *named => {
                let table = Claimed::<Signed<SignedEnds>>::read(&body).map_err(odd)?;
                Ok(table.to_check())
            }
            LogPage::Ends
            | LogPage::NoEnds
            | LogPage::Records { .. }
            | LogPage::InPacks { .. }
            | LogPage::Guests
            | LogPage::NoGuests => Err(odd(())),
        }
    }

    /// How far the author of the key with this number had read the log of each guest's account. `named` is what the entry of that key in the
    /// member list says about the table.
    ///
    /// Nobody but the author has signed it: the entry names its hash, so a server can hold it back and cannot change it.
    ///
    /// `None`: no server shows this table. Up to three of them were asked.
    ///
    /// # Errors
    ///
    /// The storage could not be asked.
    pub async fn log_guests_of_key(
        &self,
        space: SpaceId,
        key_epoch: Epoch,
        named: &TableName,
    ) -> Result<Option<GuestPlaces>, NotDone> {
        self.until_stopped(Box::pin(async {
            let mut teller = Teller::default();
            loop {
                let asked = Box::pin(self.guests_by(space, key_epoch, named, &mut teller)).await;
                match asked {
                    Ok(table) => return Ok(Some(table)),
                    Err(why) if teller.asks_another(&why) => {}
                    Err(NotDone::NoAnswer(Lost::Odd)) => return Ok(None),
                    Err(why) => return Err(why),
                }
            }
        }))
        .await
    }

    async fn guests_by(
        &self,
        space: SpaceId,
        key_epoch: Epoch,
        named: &TableName,
        teller: &mut Teller,
    ) -> Result<GuestPlaces, NotDone> {
        let what = LogWanted::GuestsOfKey { key_epoch };
        let (page, body) = self.log_page(space, what, teller).await?;
        match page {
            LogPage::Guests if TableName::of(&body) == *named => {
                let table = Claimed::<GuestPlaces>::read(&body).map_err(odd)?;
                Ok(table.to_check())
            }
            LogPage::Guests
            | LogPage::NoGuests
            | LogPage::Ends
            | LogPage::NoEnds
            | LogPage::Records { .. }
            | LogPage::InPacks { .. } => Err(odd(())),
        }
    }

    async fn ends(&self, account: AccountId, space: SpaceId) -> Result<SpaceEnds, NotDone> {
        self.until_stopped(Box::pin(async {
            let mut teller = Teller::default();
            loop {
                let asked = Box::pin(self.ends_by(account, space, &mut teller)).await;
                match asked {
                    Err(why) if teller.asks_another(&why) => {}
                    done => return done,
                }
            }
        }))
        .await
    }

    async fn ends_by(
        &self,
        account: AccountId,
        space: SpaceId,
        teller: &mut Teller,
    ) -> Result<SpaceEnds, NotDone> {
        let (page, body) = self.log_page(space, LogWanted::Ends, teller).await?;
        match page {
            LogPage::Ends => {
                let ends = Claimed::<Signed<SignedEnds>>::read(&body).map_err(odd)?;
                let ends = ends.to_check();
                let document = ends.clone();
                self.says(account, ends, move |ends, by| {
                    ends.check(account, space, by).map(|_| ())
                })
                .await?;
                Ok(SpaceEnds::Signed(document))
            }
            LogPage::NoEnds => Ok(SpaceEnds::NoLog),
            LogPage::Records { .. }
            | LogPage::InPacks { .. }
            | LogPage::Guests
            | LogPage::NoGuests => Err(NotDone::NoAnswer(Lost::Odd)),
        }
    }

    async fn log_page(
        &self,
        space: SpaceId,
        what: LogWanted,
        teller: &mut Teller,
    ) -> Result<(LogPage, Vec<u8>), NotDone> {
        let make = |_| Ok(LogGet { space, what });
        let length = LOG_ENDS_BODY_MOST.max(RECORDS_BODY_MOST);
        let answer = self.ask(make, Bytes::new(), length, teller.whom()).await;
        let answer = answer.map_err(Unanswered::into_not_done)?;
        teller.has_answered(answer.from);
        Ok((answer.said.to_ask_next().page, answer.body))
    }
}

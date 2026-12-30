//! The logs inside a space, such as the messages of a conversation.

use azlin_chain::{Signed, SignedEnds};
use azlin_regbase::AccountId;
use azlin_seams::{Epoch, SpaceId};
use azlin_wire::{
    claimed::Claimed,
    ids::RecordNumber,
    limits::{LOG_ENDS_BODY_MOST, RECORDS_BODY_MOST},
    values::RecordCount,
    verbs::{
        LogAppend, LogAppendAnswer, LogGet, LogPage, LogWanted, LoggedRecord, Record, Records,
        RecordsOf, Rest,
    },
};
use bytes::Bytes;

use super::{odd, written};
use crate::{
    client::{unwritable, Client, Unanswered},
    fault::{Lost, NotDone},
    nodes::Whom,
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
    /// Adds a record to a log. The same record can be sent again after a lost answer: it stands there once.
    ///
    /// The number and the running hash in the answer are the word of the server. The device computes the hash itself from the records
    /// that it has read.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or it refused.
    pub async fn append(
        &self,
        ask: LogAppend,
        record: &Record,
    ) -> Result<Claimed<LogAppendAnswer>, NotDone> {
        let body = written(record)?;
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
        let most = RecordCount::new(RecordCount::MOST).ok_or_else(unwritable)?;
        let what = LogWanted::Records { of, from, most };
        self.until_stopped(Box::pin(async {
            let (page, body) = self.log_page(space, what).await?;
            Ok(Claimed::of(match page {
                LogPage::Records { rest } => {
                    let records = Claimed::<Records>::read(&body).map_err(odd)?;
                    let records = records.to_check().records.into_vec();
                    rest.check_count(records.len()).map_err(odd)?;
                    // Older ones again would keep a caller busy for ever.
                    if records.first().is_some_and(|first| first.number < from) {
                        return Err(odd(()));
                    }
                    LogPart::Records { records, rest }
                }
                LogPage::InPacks { through } if through >= from => LogPart::InPacks { through },
                LogPage::InPacks { .. } | LogPage::Ends | LogPage::NoEnds => {
                    return Err(odd(()));
                }
            }))
        }))
        .await
    }

    /// How far each log of the space goes now, signed by the metadata group. A device that makes a new key for the space asks for it.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or the table has no signature that counts here ([`NotDone::NoWord`]).
    pub async fn log_ends(&self, account: AccountId, space: SpaceId) -> Result<SpaceEnds, NotDone> {
        self.until_stopped(Box::pin(self.ends(account, space, LogWanted::Ends)))
            .await
    }

    /// The same table as it stood when the key with this number was made.
    ///
    /// # Errors
    ///
    /// As for [`Client::log_ends`].
    pub async fn log_ends_of_key(
        &self,
        account: AccountId,
        space: SpaceId,
        key_epoch: Epoch,
    ) -> Result<SpaceEnds, NotDone> {
        let what = LogWanted::SignedEnds { key_epoch };
        self.until_stopped(Box::pin(self.ends(account, space, what)))
            .await
    }

    async fn ends(
        &self,
        account: AccountId,
        space: SpaceId,
        what: LogWanted,
    ) -> Result<SpaceEnds, NotDone> {
        let (page, body) = self.log_page(space, what).await?;
        match page {
            LogPage::Ends => {
                let ends = Claimed::<Signed<SignedEnds>>::read(&body).map_err(odd)?;
                let ends = ends.to_check();
                let document = ends.clone();
                self.says(ends, move |ends, by| {
                    ends.check(account, space, by).map(|_| ())
                })
                .await?;
                Ok(SpaceEnds::Signed(document))
            }
            LogPage::NoEnds => Ok(SpaceEnds::NoLog),
            LogPage::Records { .. } | LogPage::InPacks { .. } => {
                Err(NotDone::NoAnswer(Lost::Odd))
            }
        }
    }

    async fn log_page(
        &self,
        space: SpaceId,
        what: LogWanted,
    ) -> Result<(LogPage, Vec<u8>), NotDone> {
        let make = |_| Ok(LogGet { space, what });
        let length = LOG_ENDS_BODY_MOST.max(RECORDS_BODY_MOST);
        let answer = self.ask(make, Bytes::new(), length, Whom::Anybody).await;
        let answer = answer.map_err(Unanswered::into_not_done)?;
        Ok((answer.said.to_ask_next().page, answer.body))
    }
}

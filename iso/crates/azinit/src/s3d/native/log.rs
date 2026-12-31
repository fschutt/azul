//! The logs inside a space: `log_append` and `log_get`.
//!
//! ```text
//!  a message ── the device seals and signs it ──► log_append ──► the group gives it a number and a running hash
//!
//!  a pack with the messages 1 to 5,000 ──► log_append "they are in this pack now"
//!       this server opens the pack and sums the messages up ──► the group sums up its own ones, and compares
//! ```
//!
//! The registry decides about everything ([`azlin_registry::dispatch::sync`]). This server does what the group cannot: it reads the pack.

use azlin_chain::{LogRecordEnd, SignedEnds};
use azlin_known::Read;
use azlin_proto::control::BucketOp;
use azlin_proto::units::ByteSize;
use azlin_registry::check::takes;
use azlin_registry::dispatch::sync::read::{self, LogRead};
use azlin_registry::dispatch::sync::refused::BadRecord;
use azlin_registry::dispatch::sync::{
    Appended, LogAppend as Append, NoSync, PackRead, SyncCmd, SyncReply,
};
use azlin_registry::sync_rows::pack_object;
use azlin_registry::{RegistryRead as _, StoreError};
use azlin_sync_node::{LogId, SignedRecord, TidyUp, What, WhichLog, RECORD_PACK_MAX};
use azlin_wire::bad::Bad;
use azlin_wire::head::Header;
use azlin_wire::ids::LogName;
use azlin_wire::limits::LOG_APPEND_MOST;
use azlin_wire::verbs::{
    LogAppend, LogAppendAnswer, LogGet, LogGetAnswer, LogPage, LogWanted, Record, RecordsOf,
};
use bytes::Bytes;

use super::allowed::objects::Reads;
use super::allowed::orders::other_reply;
use super::allowed::{may, About, Allowed, Asked};
use super::answer::Refused;
use super::between::Body;
use super::reply::{self, Reply};
use super::store::{Moves, Store, Way};

impl Asked for LogAppend {
    fn about(&self) -> About {
        About::Log(self.space, self.log)
    }

    fn moves(&self) -> Moves {
        Moves::Bytes
    }
}

impl Asked for LogGet {
    /// The log of the orders has a case of its own, because the owners of an account read it also when they are not in the space. The table of all ends is
    /// about the space, and every other question about one log.
    fn about(&self) -> About {
        match &self.what {
            LogWanted::Records {
                of: RecordsOf::Named { log } | RecordsOf::Comments { log },
                ..
            } => About::Log(self.space, *log),
            LogWanted::Records {
                of: RecordsOf::Orders,
                ..
            } => About::Orders(self.space),
            LogWanted::Ends | LogWanted::SignedEnds { .. } | LogWanted::GuestsOfKey { .. } => {
                About::Space(self.space)
            }
        }
    }

    fn moves(&self) -> Moves {
        Moves::Bytes
    }
}

// ---- log_append ----

fn appended<S: Store>(reply: SyncReply) -> Result<Reply<S>, Refused> {
    let Appended { again, place, time } = match reply {
        SyncReply::Appended(appended) => appended,
        other => return Err(other_reply(&other)),
    };
    Reply::header(LogAppendAnswer {
        number: place.number,
        time,
        running: place.running,
        again,
    })
}

/// A message, or a comment of somebody who has only a link.
pub(super) async fn message<S: Store>(
    allowed: Allowed<S, may::Append>,
    ask: LogAppend,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    let record: Record = reply::read(body, LOG_APPEND_MOST).await?;
    let sent = SyncCmd::LogAppend(Append {
        account: allowed.account(),
        ask,
        record,
        pack: None,
    });
    appended(allowed.order(sent).await?)
}

/// The word that a pack has old records of a log now.
pub(super) async fn tidy_up<S: Store>(
    allowed: Allowed<S, may::Change>,
    ask: LogAppend,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    let record: Record = reply::read(body, LOG_APPEND_MOST).await?;
    let tidy = tidy_of(&record)?;
    let pack = opened(&allowed, ask.log, &tidy).await?;
    let sent = SyncCmd::LogAppend(Append {
        account: allowed.account(),
        ask,
        record,
        pack: Some(pack),
    });
    appended(allowed.order(sent).await?)
}

fn tidy_of(record: &Record) -> Result<TidyUp, Refused> {
    let read = SignedRecord::read(
        record.text.as_bytes(),
        record.signatures.as_bytes().to_vec(),
        record.passkeys.as_slice().to_vec(),
    );
    let read = read.map_err(|_| Refused::from(NoSync::Record(BadRecord::Text)))?;
    match read.text().what {
        What::TidyUp(tidy) => Ok(tidy),
        What::Message { .. } | What::Order(_) => {
            Err(NoSync::Record(BadRecord::OtherMessage).into())
        }
    }
}

/// Reads the pack and sums its records up. The group compares the sums with its own records, so a wrong word of this server changes only that a good
/// pack is refused.
async fn opened<S: Store>(
    allowed: &Allowed<S, may::Change>,
    log: LogName,
    tidy: &TidyUp,
) -> Result<PackRead, Refused> {
    let not_the_records = || Refused::from(NoSync::Record(BadRecord::Pack));
    let name = pack_object(&tidy.pack);
    let found = allowed
        .row(&name, "looking for a pack with records")
        .await?;
    let found = found.ok_or_else(|| Refused::NoObjects(vec![name]))?;
    let length = found.object().size.get();
    if length > RECORD_PACK_MAX.get() {
        return Err(not_the_records());
    }
    let (account, space) = (allowed.account(), allowed.space());
    let older = allowed
        .look(move |rows| read::packed_through(rows, &account, &space, log))
        .await?;
    let _turn = allowed.turn(Way::Out, ByteSize::new(length)).await?;
    let mut pieces = allowed.bytes(&found, 0, length)?;
    let mut pack = Vec::new();
    while let Some(piece) = pieces.recv().await {
        let piece = piece.map_err(|why| Refused::by_store(&why, "reading a pack with records"))?;
        pack.extend_from_slice(&piece);
    }
    if pack.len() as u64 != length {
        log::warn!(target: "azlin::native", "azlin/1: a pack with records ended before its length");
        return Err(Refused::NotReadable);
    }
    let tidy = *tidy;
    let log = LogId {
        space,
        log: WhichLog::Named { log },
    };
    let read = tokio::task::spawn_blocking(move || PackRead::of(&tidy, log, &pack, older)).await;
    let read = read.map_err(|broken| {
        log::error!(target: "azlin::native", "azlin/1: summing up a pack with records broke off: {broken}");
        Refused::NotReadable
    })?;
    read.ok_or_else(not_the_records)
}

// ---- log_get ----

/// The messages of a log, or how far all of them go, for somebody who reads in the space.
pub(super) async fn log_get<S: Store>(
    allowed: Allowed<S, may::Read>,
    ask: LogGet,
) -> Result<Reply<S>, Refused> {
    let (account, space) = (allowed.account(), allowed.space());
    match ask.what {
        LogWanted::Records { .. } => records(allowed, &ask).await,
        LogWanted::Ends => {
            allowed.lets_read()?;
            let ends = allowed
                .look(move |rows| read::ends(rows, &account, &space))
                .await?;
            now(&allowed, ends).await
        }
        LogWanted::SignedEnds { key_epoch } => {
            allowed.lets_read()?;
            let kept = allowed.look(move |rows| read::kept_ends(rows, &account, &space, key_epoch));
            match kept.await? {
                Some(table) => {
                    let page = LogPage::Ends;
                    Reply::bytes(LogGetAnswer { page }, Bytes::from(table))
                }
                None => {
                    let page = LogPage::NoEnds;
                    Reply::header(LogGetAnswer { page })
                }
            }
        }
        LogWanted::GuestsOfKey { key_epoch } => {
            allowed.lets_read()?;
            let kept =
                allowed.look(move |rows| read::kept_guests(rows, &account, &space, key_epoch));
            match kept.await? {
                Some(table) => {
                    let page = LogPage::Guests;
                    Reply::bytes(LogGetAnswer { page }, Bytes::from(table))
                }
                None => {
                    let page = LogPage::NoGuests;
                    Reply::header(LogGetAnswer { page })
                }
            }
        }
    }
}

/// The comments that belong to a link.
pub(super) async fn comments<S: Store>(
    allowed: Allowed<S, may::Append>,
    ask: LogGet,
) -> Result<Reply<S>, Refused> {
    records(allowed, &ask).await
}

/// Who deleted, locked or held what.
pub(super) async fn orders<S: Store>(
    allowed: Allowed<S, may::Manage>,
    ask: LogGet,
) -> Result<Reply<S>, Refused> {
    records(allowed, &ask).await
}

/// Some records of one log. The rows and the right to see them come out of one state, so somebody who was taken out a second ago gets none.
async fn records<S: Store, R: Reads>(
    allowed: Allowed<S, R>,
    ask: &LogGet,
) -> Result<Reply<S>, Refused> {
    let LogWanted::Records { of, from, most } = ask.what else {
        return Err(Refused::Bad(Bad::NotAllowed { field: "what" }));
    };
    let log = match of {
        RecordsOf::Named { log } | RecordsOf::Comments { log } => WhichLog::Named { log },
        RecordsOf::Orders => WhichLog::Orders,
    };
    let (account, space) = (allowed.account(), allowed.space());
    let now = allowed.free().now();
    // the registry gives a page of its own size to whoever asks for more
    let most = u32::try_from(most.get()).unwrap_or(u32::MAX);
    let read = allowed.look(move |rows| {
        // The right to write or to manage says nothing about an account that is closed. Then nobody reads in it.
        let row = rows.account(&account)?;
        let row = row.ok_or(StoreError::Corrupt("a space without its account"))?;
        match takes(&row, now, BucketOp::Read) {
            Ok(()) => read::log_page(rows, &account, &space, log, from, most).map(Ok),
            Err(says) => Ok(Err(NoSync::Account(says))),
        }
    });
    match read.await?.map_err(Refused::from)? {
        LogRead::Records { records, rest } => {
            let page = LogPage::Records { rest };
            Reply::checked(LogGetAnswer { page }, "the records of a log", &records)
        }
        LogRead::InPacks { through } => {
            let page = LogPage::InPacks { through };
            Reply::header(LogGetAnswer { page })
        }
    }
}

/// The table of now, signed by the metadata group.
async fn now<S: Store>(
    allowed: &Allowed<S, may::Read>,
    ends: Vec<LogRecordEnd>,
) -> Result<Reply<S>, Refused> {
    let table = SignedEnds {
        account: allowed.account(),
        space: allowed.space(),
        at: allowed.free().now(),
        ends,
    };
    let signed = match allowed.free().log_ends(table).await {
        Read::Known(signed) => signed,
        // this server has no key of the group, or had to sign too much for this account
        Read::NotThere | Read::NotKnown(_) => return Err(Refused::NotReadable),
    };
    let page = LogPage::Ends;
    Reply::checked(
        LogGetAnswer { page },
        "where the logs of a space end",
        &signed,
    )
}

#[cfg(test)]
#[path = "log_test.rs"]
pub(super) mod tests;

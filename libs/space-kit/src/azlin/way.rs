//! The questions that a log asks the servers of the storage.
//!
//! What a server answers is a claim. The records are checked by [`super::lines`], and the table with the ends at a key by its
//! name in the member list, which a manager has signed.

use std::sync::Arc;

use azlin_chain::SignedEnds;
use azlin_client::{Client, Found, LogPart, NotDone, SpaceEnds, Teller};
use azlin_content::{pack::pack_id, PackName};
use azlin_regbase::{LogName, RecordNumber};
use azlin_seams::{AccountId, Epoch, SpaceId, Stamp};
use azlin_spaces::TableName;
use azlin_sync_node::SignedRecord;
use azlin_wire::verbs::{LoggedRecord, RecordsOf, Rest};
use azul_storage::{runtime::block_on, DriveError};

use crate::util::corrupt;

/// Why a question has no answer that can be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NoAnswer {
    /// The storage says it, or was not reached.
    Asked(NotDone),
    /// Something came that is not what was asked for.
    Odd(String),
    /// This computer cannot ask at all.
    Here(DriveError),
}

impl From<NotDone> for NoAnswer {
    fn from(why: NotDone) -> NoAnswer {
        NoAnswer::Asked(why)
    }
}

impl From<NoAnswer> for DriveError {
    fn from(why: NoAnswer) -> DriveError {
        match why {
            NoAnswer::Asked(why) => azcloud_kit::space::not_done("a log of the space", why),
            NoAnswer::Odd(why) => corrupt("a log of the space", why),
            NoAnswer::Here(why) => why,
        }
    }
}

/// A record as a server shows it, with its number and the time that the servers gave it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Shown {
    pub(crate) number: RecordNumber,
    pub(crate) time: Stamp,
    pub(crate) record: SignedRecord,
}

/// A part of a log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Records {
        records: Vec<Shown>,
        rest: Rest,
    },
    /// The records up to this one lie in packs. The next question begins behind it.
    InPacks { through: RecordNumber },
}

/// So many servers are asked for the same thing before a person hears that the storage is wrong.
pub(crate) const SERVERS_MOST: usize = 3;

/// The server that tells a log, for as long as this device reads it. When what it shows cannot be right, the next question goes to another one.
///
/// Example: the disk of server 2 came back from a copy of Friday, and it shows another record 41 than the one that this device has read. Server 3 shows the
/// right one. So nobody hears of it, and the messages that wait here go out.
#[derive(Debug, Default)]
pub(crate) struct Asked {
    teller: Teller,
    /// So many servers were doubted.
    doubted: usize,
}

/// Who answers the next question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    AnotherServer,
    /// Enough servers were asked.
    Nobody,
}

impl Asked {
    /// The last answer cannot be right.
    pub(crate) fn doubt(&mut self) -> Next {
        if self.doubted + 1 >= SERVERS_MOST {
            return Next::Nobody;
        }
        self.teller.doubt();
        self.doubted += 1;
        Next::AnotherServer
    }

    /// So many servers were doubted, for a storage in memory that has several of them.
    #[cfg(test)]
    pub(crate) const fn doubted(&self) -> usize {
        self.doubted
    }
}

/// The servers, as far as a log needs them. The one of the program is [`OverClient`]; a test writes its own.
pub(crate) trait Way: Send + Sync {
    /// Adds a record. The number is what the server says: whether the record stands there says only the log itself.
    fn append(&self, record: &SignedRecord) -> Result<RecordNumber, NoAnswer>;

    /// The records from `from` on, by the server that `asked` names.
    fn records(&self, space: SpaceId, log: LogName, from: RecordNumber, asked: &mut Asked) -> Result<Part, NoAnswer>;

    /// The table with the ends of the logs at this key: the one that `named` names, and no other one. A manager has signed that name in the entry of the key.
    /// `None`: no server shows it. Up to three of them were asked.
    fn ends(&self, space: SpaceId, epoch: Epoch, named: &TableName) -> Result<Option<SignedEnds>, NoAnswer>;

    /// The table with the ends of the logs as they are now. The signature of the servers under it is checked. `None`: a server says that no log has a record,
    /// and nobody has signed that.
    fn ends_now(&self, space: SpaceId) -> Result<Option<SignedEnds>, NoAnswer>;

    /// The bytes of a pack with older records. `None`: the storage does not have it.
    fn pack(&self, space: SpaceId, pack: PackName) -> Result<Option<Vec<u8>>, NoAnswer>;
}

/// The servers over the client of this computer.
pub(crate) struct OverClient {
    client: Arc<Client>,
    account: AccountId,
}

impl OverClient {
    /// `account` is the one that the space belongs to.
    pub(crate) const fn new(client: Arc<Client>, account: AccountId) -> OverClient {
        OverClient { client, account }
    }

    fn wait<T>(asked: impl std::future::Future<Output = Result<T, NotDone>>) -> Result<T, NoAnswer> {
        Ok(block_on(asked).map_err(NoAnswer::Here)??)
    }
}

impl Way for OverClient {
    fn append(&self, record: &SignedRecord) -> Result<RecordNumber, NoAnswer> {
        let said = OverClient::wait(self.client.append(record))?;
        Ok(said.to_ask_next().number)
    }

    fn records(&self, space: SpaceId, log: LogName, from: RecordNumber, asked: &mut Asked) -> Result<Part, NoAnswer> {
        let said = OverClient::wait(self.client.records_by(space, RecordsOf::Named { log }, from, &mut asked.teller))?;
        match said.to_check() {
            LogPart::InPacks { through } => Ok(Part::InPacks { through }),
            LogPart::Records { records, rest } => {
                let records = records.into_iter().map(read).collect::<Result<_, _>>()?;
                Ok(Part::Records { records, rest })
            }
        }
    }

    fn ends(&self, space: SpaceId, epoch: Epoch, named: &TableName) -> Result<Option<SignedEnds>, NoAnswer> {
        let table = OverClient::wait(self.client.log_ends_of_key(space, epoch, named))?;
        Ok(table.map(|table| table.told().clone()))
    }

    fn ends_now(&self, space: SpaceId) -> Result<Option<SignedEnds>, NoAnswer> {
        match OverClient::wait(self.client.log_ends(self.account, space))? {
            SpaceEnds::Signed(table) => Ok(Some(table.told().clone())),
            SpaceEnds::NoLog => Ok(None),
        }
    }

    fn pack(&self, space: SpaceId, pack: PackName) -> Result<Option<Vec<u8>>, NoAnswer> {
        match OverClient::wait(self.client.pack(space, pack_id(&pack)))? {
            Found::Here(bytes) => Ok(Some(bytes)),
            Found::NotThere => Ok(None),
        }
    }
}

/// A server gives out only what the storage has taken, and the storage takes nothing that is no record. So bytes that are none are the fault of this
/// server, and no line of anybody.
fn read(logged: LoggedRecord) -> Result<Shown, NoAnswer> {
    // Only an order to erase files can end without effect. Orders stand in the log of orders, and this one has lines.
    let LoggedRecord { number, time, record, without_effect: _ } = logged;
    let passkeys = record.passkeys.into_vec();
    let read = SignedRecord::read(record.text.as_bytes(), record.signatures.as_bytes().to_vec(), passkeys);
    match read {
        Ok(record) => Ok(Shown { number, time, record }),
        Err(why) => Err(NoAnswer::Odd(format!("record {number}: {why}"))),
    }
}

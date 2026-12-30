//! The questions that a log asks the servers of the storage.
//!
//! What a server answers is a claim. The records are checked by [`super::lines`], and a table with ends by its signature and its name in the member list.

use std::sync::Arc;

use azlin_chain::{Signed, SignedEnds};
use azlin_client::{Client, Found, LogPart, NotDone, SpaceEnds};
use azlin_content::PackId;
use azlin_regbase::{LogName, RecordNumber};
use azlin_seams::{AccountId, Epoch, SpaceId, Stamp};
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

/// The servers, as far as a log needs them. The one of the program is [`OverClient`]; a test writes its own.
pub(crate) trait Way: Send + Sync {
    /// Adds a record. The number is what the server says: whether the record stands there says only the log itself.
    fn append(&self, record: &SignedRecord) -> Result<RecordNumber, NoAnswer>;

    /// The records from `from` on.
    fn records(&self, space: SpaceId, log: LogName, from: RecordNumber) -> Result<Part, NoAnswer>;

    /// The table with the ends of the logs at this key. The signature of the servers under it is checked. `None`: no log had a record then.
    fn ends(&self, space: SpaceId, epoch: Epoch) -> Result<Option<Signed<SignedEnds>>, NoAnswer>;

    /// The bytes of a pack with older records. `None`: the storage does not have it.
    fn pack(&self, space: SpaceId, pack: PackId) -> Result<Option<Vec<u8>>, NoAnswer>;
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

    fn records(&self, space: SpaceId, log: LogName, from: RecordNumber) -> Result<Part, NoAnswer> {
        let said = OverClient::wait(self.client.records(space, RecordsOf::Named { log }, from))?;
        match said.to_check() {
            LogPart::InPacks { through } => Ok(Part::InPacks { through }),
            LogPart::Records { records, rest } => {
                let records = records.into_iter().map(read).collect::<Result<_, _>>()?;
                Ok(Part::Records { records, rest })
            }
        }
    }

    fn ends(&self, space: SpaceId, epoch: Epoch) -> Result<Option<Signed<SignedEnds>>, NoAnswer> {
        match OverClient::wait(self.client.log_ends_of_key(self.account, space, epoch))? {
            SpaceEnds::Signed(table) => Ok(Some(table)),
            SpaceEnds::NoLog => Ok(None),
        }
    }

    fn pack(&self, space: SpaceId, pack: PackId) -> Result<Option<Vec<u8>>, NoAnswer> {
        match OverClient::wait(self.client.pack(space, pack))? {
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

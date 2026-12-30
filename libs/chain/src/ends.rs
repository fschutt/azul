//! The ends of the logs of a space, as the metadata group signs them (planning/architecture.md section 5.13
//! "Append logs").
//!
//! An example. Bob is taken out of a project, and the project gets a new key. The device that makes the key
//! also says where each conversation ended, so that nobody can put a message of Bob behind that end later. A
//! device cannot read 20,000 conversations for that. It asks the metadata group for the ends, and the group
//! signs them, so an invented end has a name under it.

use azlin_cbor::{Limits, Value};
use azlin_regbase::written::{fields, group};
use azlin_regbase::{LogName, NotRead, RecordPlace, Written};
use azlin_seams::{AccountId, Domain, SpaceId, Stamp};

use crate::fresh::Proven;
use crate::signed::{Document, DocumentRefusal, DocumentVerifier, NoDocument, Signed, LOG_ENDS_V1};
use crate::text;

/// The most logs in one table: as many as a space may have.
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit, stated up front).
///
/// Caller: `SignedEnds`.
pub const LOG_ENDS_MOST: usize = 20_000;

/// A log takes nine items and at most 84 bytes, so the longest table has less than 1.7 MB.
const TABLE: Limits = Limits {
    max_input: 4 * 1024 * 1024,
    max_depth: 4,
    max_items: 20_000,
    max_total_items: 200_000,
    max_text: 64,
};

/// Where each log of a space ended at one moment.
///
/// In the signed text the fields have the numbers 1 to 4, in the order that they have here.
///
/// Implements planning/architecture.md section 5.13 (the append logs of a space).
///
/// Caller: `Signed`, `DocumentVerifier::verify_ends`; whoever makes a new key for a space.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedEnds {
    /// The account that the space belongs to.
    pub account: AccountId,
    /// The space.
    pub space: SpaceId,
    /// The leader's time when it was signed.
    pub at: Stamp,
    /// The ends in the order of the names, each log once and at most [`LOG_ENDS_MOST`]. Each log of the space that
    /// has a record is there, also one in which nobody has written since the last key. A log without a record is
    /// not among them.
    pub ends: Vec<LogRecordEnd>,
}

/// Where one log ended.
///
/// Implements planning/architecture.md section 5.13 (the append logs of a space).
///
/// Caller: `SignedEnds`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LogRecordEnd {
    /// The log.
    pub log: LogName,
    /// Its last record, with the running hash over everything up to it.
    pub end: RecordPlace,
}

impl SignedEnds {
    /// The end of this log; `None` when it had no record at that moment.
    #[must_use]
    pub fn end(&self, log: &LogName) -> Option<RecordPlace> {
        match self.ends.binary_search_by_key(log, |row| row.log) {
            Ok(found) => self.ends.get(found).map(|row| row.end),
            Err(_) => None,
        }
    }

    /// Whether each log is there once and in the order of the names, and not more than there may be. Two rows for
    /// one log would be two ends, and nobody could say which one was signed for.
    fn ordered(&self) -> Result<(), NoDocument> {
        if self.ends.len() > LOG_ENDS_MOST {
            return Err(NoDocument::TooLong);
        }
        let after = self.ends.iter().skip(1);
        if self.ends.iter().zip(after).all(|(a, b)| a.log < b.log) {
            Ok(())
        } else {
            Err(NoDocument::NotInOrder)
        }
    }
}

impl Document for SignedEnds {
    const DOMAIN: Domain = LOG_ENDS_V1;
    const LIMITS: Limits = TABLE;

    fn signed_at(&self) -> Stamp {
        self.at
    }

    fn obeys(&self) -> Result<(), NoDocument> {
        self.ordered()?;
        self.ends
            .iter()
            .try_for_each(|row| text::something(&row.end.running))
    }

    fn to_value(&self) -> Value {
        group([
            text::bytes(self.account.as_bytes()),
            self.space.to_value(),
            Value::Uint(self.at.as_secs()),
            Value::Array(self.ends.iter().map(Written::to_value).collect()),
        ])
    }

    fn from_value(value: &Value) -> Result<SignedEnds, NoDocument> {
        let [account, space, at, ends] = fields(value)?;
        let rows = ends.as_array().ok_or(NoDocument::Unreadable)?;
        Ok(SignedEnds {
            account: AccountId::from_bytes(text::exactly(account)?),
            space: SpaceId::from_value(space)?,
            at: Stamp::from_secs(text::number(at)?),
            ends: rows
                .iter()
                .map(LogRecordEnd::from_value)
                .collect::<Result<_, _>>()?,
        })
    }
}

impl Written for LogRecordEnd {
    fn to_value(&self) -> Value {
        group([self.log.to_value(), self.end.to_value()])
    }

    fn from_value(value: &Value) -> Result<LogRecordEnd, NotRead> {
        let [log, end] = fields(value)?;
        Ok(LogRecordEnd {
            log: LogName::from_value(log)?,
            end: RecordPlace::from_value(end)?,
        })
    }
}

impl Signed<SignedEnds> {
    /// The ends, when the metadata group signed them for this space of this account.
    ///
    /// Whoever names the ends in a new key takes the [`crate::Fresh`] of it: in a table of yesterday the messages of
    /// today are behind the end, and would count for nobody.
    ///
    /// The device compares them with what it has read itself. When one of the ends stands lower or has another
    /// hash, it puts its own name under none of them.
    ///
    /// # Errors
    ///
    /// [`DocumentRefusal`].
    pub fn check(
        &self,
        account: AccountId,
        space: SpaceId,
        by: &dyn DocumentVerifier,
    ) -> Result<Proven<'_, SignedEnds>, DocumentRefusal> {
        let says = self.told();
        if says.account != account || says.space != space {
            return Err(DocumentRefusal::OtherList);
        }
        by.verify_ends(self)
            .map_err(DocumentRefusal::BadSignature)?;
        Ok(Proven::of(says))
    }
}

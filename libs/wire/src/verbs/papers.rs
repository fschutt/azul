//! The signed documents that travel in more than one message: what the metadata group says about a list, the receipt of a server for a pack, and the proof
//! of a right or of its end.
//!
//! The heads, the time and the ends of the logs are types of `azlin_chain`, which also checks them. Here is only the form that they have in a message.
//! Reading one says nothing about its signature.

use core::num::NonZeroU64;

use azlin_cbor::Value;
use azlin_chain::{
    Document, LastEntry, LogRecordEnd, Signed, SignedEnds, SignedTime, SpaceHead, SpaceLog,
    TeamHead, TimeAnswer,
};
use azlin_content::PackName;
use azlin_merkle::{LeafIndex, TreeSize};
use azlin_regbase::{AccountId, Domain, LeaderTime, MetaGroupId, SignerId, SpaceId};
use azlin_seams::{Hash48, RestoreEpoch, Stamp};

use crate::{
    bad::Bad,
    body::Body,
    head::{Entries, Header, Parts, Worth},
    ids::{HeadNumber, LogName, MapMark, NodeId, ObjectName, Place, RecordPlace},
    limits::{LOG_ENDS_MOST, PROOF_ENTRIES_MOST, RECEIPTS_MOST, SHARDS_MOST, TIME_PATH_MOST},
    shape::Kind,
    values::{
        CertificateBytes, List, PublicKey, Setting, ShardPlace, Signatures, TreePlace, TreeRows,
    },
    verbs::chain::{SpaceEntry, TeamEntry},
};

// ---- what the metadata group signs ----

/// The signatures of a document of `azlin_chain`, which keeps them as plain bytes.
fn signatures_of(bytes: &[u8]) -> Value {
    Value::Bytes(bytes.to_vec())
}

/// A document of the metadata group with its signature, which nobody has checked yet. A document that breaks a rule of its own is none: nobody
/// signs it. Example: a head whose entry has a hash of zeros, or the time for no question.
fn made<T: Document>(says: T, signer: SignerId, signatures: &Signatures) -> Result<Signed<T>, Bad> {
    Signed::new(says, signer, signatures.as_bytes().to_vec())
        .map_err(|_| Bad::NotAllowed { field: "document" })
}

foreign_header! {
    /// The newest entry of the team log, and the root of the tree over everybody who belongs to the account now (`azlin-team-head-v1`). `times` is one
    /// hash over the times of all entries, so nobody shows an entry with another time than the one it got.
    ///
    /// A device gives a key to somebody only when it has one of these that is at most ten minutes old: a server that keeps the newest entries for
    /// itself cannot make it give the key to a member who was removed.
    "TeamHead" for Signed<TeamHead> as head {
        1 account: AccountId = head.told().account.to_value(),
        2 place: Place = head.told().place.to_value(),
        3 state: Hash48 = head.told().state.to_value(),
        4 times: Hash48 = head.told().times.to_value(),
        5 signed: Stamp = head.told().signed.to_value(),
        6 signer: SignerId = head.signer().to_value(),
        7 signatures: Signatures = signatures_of(head.signatures()),
    } => made(TeamHead { account, place, state, times, signed }, signer, &signatures)?
}

/// The number of an entry of the files, which `azlin_chain` keeps as a plain number. 0 is none.
impl Worth for NonZeroU64 {
    const KIND: Kind = HeadNumber::KIND;

    fn to_value(&self) -> Value {
        Value::Uint(self.get())
    }

    fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
        HeadNumber::from_value(value, field).map(HeadNumber::non_zero)
    }
}

/// The newest entry of the files of a space, its number and the hash of the opened entry.
impl Worth for LastEntry {
    const KIND: Kind = group! {
        1 number: NonZeroU64,
        2 hash: Hash48,
    };

    fn to_value(&self) -> Value {
        azlin_cbor::IntMapBuilder::new()
            .put(1, self.number.to_value())
            .put(2, self.hash.to_value())
            .build()
            // The two keys differ, so this cannot fail.
            .unwrap_or(Value::Null)
    }

    fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
        let map = Entries::of(value, field)?;
        Ok(LastEntry {
            number: map.must(1, "number")?,
            hash: map.must(2, "hash")?,
        })
    }
}

/// How far the files of a space go. The first entry always gets the number 1, so `Never` names none. `restores` counts for this space: a `restore_as_of` of this one space is in it too.
impl Worth for SpaceLog {
    const KIND: Kind = cases! {
        1 Never { restores: RestoreEpoch },
        2 At { entry: LastEntry, restores: RestoreEpoch },
    };

    fn to_value(&self) -> Value {
        Value::Array(match self {
            SpaceLog::Never { restores } => vec![Value::Uint(1), restores.to_value()],
            SpaceLog::At { entry, restores } => {
                vec![Value::Uint(2), entry.to_value(), restores.to_value()]
            }
        })
    }

    fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
        let (number, mut parts) = Parts::of(value, field)?;
        let log = match number {
            1 => SpaceLog::Never {
                restores: parts.take("restores")?,
            },
            2 => SpaceLog::At {
                entry: parts.take("entry")?,
                restores: parts.take("restores")?,
            },
            _ => return Err(Bad::UnknownWord { field }),
        };
        parts.end(field)?;
        Ok(log)
    }
}

foreign_header! {
    /// The newest entry of the list of the members of a space, and how far its files go (`azlin-space-head-v1`).
    ///
    /// The `restores` in `place` is the newest restore that brought back the metadata. A `restore_as_of` does not count there: its record has no row for a
    /// list of members.
    "SpaceHead" for Signed<SpaceHead> as head {
        1 account: AccountId = head.told().account.to_value(),
        2 space: SpaceId = head.told().space.to_value(),
        3 place: Place = head.told().place.to_value(),
        4 times: Hash48 = head.told().times.to_value(),
        5 log: SpaceLog = head.told().log.to_value(),
        6 signed: Stamp = head.told().signed.to_value(),
        7 signer: SignerId = head.signer().to_value(),
        8 signatures: Signatures = signatures_of(head.signatures()),
    } => made(SpaceHead { account, space, place, times, log, signed }, signer, &signatures)?
}

foreign_header! {
    /// The time, signed by the metadata group for whoever asked (`azlin-time-v1`). The group signs once for many who asked: `root` is over all
    /// their random numbers, and `path` shows that the one of this device is among them. So nobody can show it an old time. `place` and `path` belong to
    /// the one who asked, and are not signed.
    "TimeAnswer" for TimeAnswer as answer {
        1 group: MetaGroupId = answer.time.told().group.to_value(),
        2 time: Stamp = answer.time.told().time.to_value(),
        3 rows: TreeRows = Value::Uint(answer.time.told().rows.0),
        4 root: Hash48 = answer.time.told().root.to_value(),
        5 signer: SignerId = answer.time.signer().to_value(),
        6 signatures: Signatures = signatures_of(answer.time.signatures()),
        7 place: TreePlace = Value::Uint(answer.place.0),
        8 path: List<Hash48, 0, TIME_PATH_MOST> = Value::Array(answer.path.iter().map(Worth::to_value).collect()),
    } => TimeAnswer {
        time: made(SignedTime { group, time, rows: TreeSize(rows.get()), root }, signer, &signatures)?,
        place: LeafIndex(place.get()),
        path: path.into_vec(),
    }
}

/// How far one log goes.
impl Worth for LogRecordEnd {
    const KIND: Kind = group! {
        1 log: LogName,
        2 end: RecordPlace,
    };

    fn to_value(&self) -> Value {
        azlin_cbor::IntMapBuilder::new()
            .put(1, Worth::to_value(&self.log))
            .put(2, Worth::to_value(&self.end))
            .build()
            // The two keys differ, so this cannot fail.
            .unwrap_or(Value::Null)
    }

    fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
        let map = Entries::of(value, field)?;
        Ok(LogRecordEnd {
            log: map.must(1, "log")?,
            end: map.must(2, "end")?,
        })
    }
}

foreign_header! {
    /// How far each log of a space goes (`azlin-log-ends-v1`). A new key of the space names this table, and what somebody who was removed writes behind
    /// an end counts for nobody. Each log of the space that has a record is in the table, a quiet one too: a log that is missing has no record.
    "SignedEnds" for Signed<SignedEnds> as table {
        1 account: AccountId = table.told().account.to_value(),
        2 space: SpaceId = table.told().space.to_value(),
        3 at: Stamp = table.told().at.to_value(),
        4 ends: List<LogRecordEnd, 0, LOG_ENDS_MOST> = Value::Array(table.told().ends.iter().map(Worth::to_value).collect()),
        5 signer: SignerId = table.signer().to_value(),
        6 signatures: Signatures = signatures_of(table.signatures()),
    } => made(SignedEnds { account, space, at, ends: ends.into_vec() }, signer, &signatures)?
}

impl Body for Signed<SignedEnds> {
    /// Each log once and in the order of the names.
    fn check(&self) -> Result<(), Bad> {
        let ends = &self.told().ends;
        if ends.is_sorted_by(|one, next| one.log < next.log) {
            Ok(())
        } else {
            Err(Bad::NotAllowed { field: "ends" })
        }
    }
}

// ---- the receipt for a pack ----

/// What stands in front of the bytes of a [`ReceiptText`] when a server signs it.
pub const PACK_RECEIPT_V1: Domain = Domain::new("azlin-pack-receipt-v1");

header! {
    /// What a server signs in a [`PackReceipt`], as [`Header::encode`] writes it, under [`PACK_RECEIPT_V1`].
    ReceiptText {
        1 must node: NodeId,
        2 must space: SpaceId,
        3 must name: ObjectName,
        4 must hash: PackName,
        /// By their places, each once and in order. A part may stand in the receipt of another server too: it lies there a second time. Whoever counts
        /// takes different parts and never receipts.
        5 must parts: List<ShardPlace, 1, SHARDS_MOST>,
        /// The map by which this server checked the request.
        6 must map: MapMark,
        7 must time: LeaderTime,
    }
}

header! {
    /// One server says that these parts of the object lie on its disks. How many different parts are enough stands in the signed map.
    PackReceipt {
        1 must text: ReceiptText,
        2 must signatures: Signatures,
        /// The key of the server, whose hash is `text.node`. The map and the text name only this hash. With another key the receipt counts for nothing.
        3 must public: PublicKey,
    }
}

header! {
    /// The body of the answer to `pack_commit`: a receipt of each server that has parts of the object, in the order of the servers.
    PackReceipts {
        1 must receipts: List<PackReceipt, 1, RECEIPTS_MOST>,
    }
}

impl Body for PackReceipts {
    fn check(&self) -> Result<(), Bad> {
        receipts_of_servers(self.receipts.as_slice())
    }
}

/// One server has one receipt, and in it each part once. So the same receipt five times is not five servers.
pub(crate) fn receipts_of_servers(receipts: &[PackReceipt]) -> Result<(), Bad> {
    if !receipts.is_sorted_by(|one, next| one.text.node < next.text.node) {
        return Err(Bad::NotAllowed { field: "receipts" });
    }
    receipts
        .iter()
        .try_for_each(|receipt| receipt.text.parts.rises("parts"))
}

// ---- the proof of a right, or of its end ----

header! {
    /// The signed entries that prove a right, or that it has ended: the entry itself, those that gave its signer the right to make it, back to the first
    /// one, and the signed heads.
    ///
    /// It is the body of `revoked`, and of `forbidden` with [`crate::refuse::WhyForbidden::Ended`]. A device that is told to erase itself, or that it is
    /// out, checks this and acts. Without it the device closes and deletes nothing: a server alone cannot empty the computers of a company.
    ///
    /// Example: Carl takes Anna's laptop out. The laptop gets Carl's entry `device_remove`, the entries with which Carl became an admin, and the
    /// head of the team log.
    ///
    /// It is also the answer to `space_key_get` for [`crate::verbs::KeysOf::Request`], and then the last entry of the space is the `request_set`
    /// with the key of the file request.
    RightProof {
        /// The entries of the team log, in their order. Together with those of the space there are at most 32.
        1 must team: List<TeamEntry, 0, PROOF_ENTRIES_MOST>,
        /// The entries of the list of the members of the space, when the right was one in a space.
        2 must space: List<SpaceEntry, 0, PROOF_ENTRIES_MOST>,
        3 must team_head: Signed<TeamHead>,
        4 must space_head: Setting<Signed<SpaceHead>>,
        /// The certificate of the key that signed the heads, the same one that is in every credential of that time. This key changes every 30 days. A
        /// laptop that was off for a month knows only the one before it, and it gets no new credential when it is out.
        ///
        /// It counts when the identity key in the map of this device has signed it (`azlin_creds::verify_cert`), and only for the metadata group of
        /// this account.
        5 must certificate: CertificateBytes,
    }
}

impl Body for RightProof {
    fn check(&self) -> Result<(), Bad> {
        let (team, space) = (self.team.as_slice(), self.space.as_slice());
        match team.len() + space.len() {
            0 => return Err(Bad::Missing { field: "team" }),
            1..=32 => {}
            _ => return Err(Bad::OverLimit { field: "team" }),
        }
        match &self.space_head {
            Setting::Unset if !space.is_empty() => Err(Bad::Missing {
                field: "space_head",
            }),
            Setting::Unset | Setting::Is(_) => Ok(()),
        }
    }
}

const _: () = assert!(
    PROOF_ENTRIES_MOST == 32,
    "`RightProof::check` counts the entries of both lists together up to this number"
);

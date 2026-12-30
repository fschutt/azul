//! The bytes of an entry of a member list: what its device signs (planning/architecture.md section 5.9
//! "Space chains", section 2.5 "Signed structures").
//!
//! There is one way to write each entry, and it is that of [`azlin_regbase::Written`]:
//!
//! - The entry is a map: 1 the space, 2 its number, 3 the hash of the entry before, 4 the number of the
//!   newest restore that its author knew, 5 the device that signs, 6 how far the author had read the log of
//!   the team, 7 the order.
//! - A choice is a list, the number of the case first. The order "Bob does not belong to the space any more"
//!   is `[3, [1, h'..Bob..']]`.
//! - A field that may be missing is `[1]` without a value and `[2, value]` with one.
//! - A word is its number. The numbers are written down here and nowhere else. A number that was used is
//!   never given to something else.
//!
//! A reader takes exactly this. An entry with a field that it does not know is refused as a whole. Whoever
//! passed over it would show the person less than was signed.

use core::num::NonZeroU32;

use azlin_cbor::{decode, encode, DecodeError, Limits, Value};
use azlin_regbase::written::{case, case_of, fields, group, parts};
use azlin_regbase::{
    LeaderTime, NotRead, OwnNumber, Place, RequestId, SealPublic, SignerPublic, Written,
};
use azlin_seams::{AccountId, ByteCount, Epoch, Hash32, Hash48, KeyId, RestoreEpoch};
use azlin_space_log::{EntryNumber, LogPoint, UpTo};

use crate::grant::{Grantee, Payer};
use crate::keep::{HistoryDays, Keep, LockDays, LockRule};
use crate::kind::{HistoryMode, SpaceKind};
use crate::ops::{GrantTo, RekeyReason, SpaceOp, TableName};
use crate::proposal::EntryText;
use crate::request::FileRequest;
use crate::role::GrantRole;

/// The limits of the text of an entry. The largest order is a file request: the key of the request and the
/// key of the one who may send have about 4,300 bytes together.
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit, stated up front) and
/// section 5.9.
///
/// Caller: `write_entry`, `read_entry`.
pub const ENTRY_LIMITS: Limits = Limits {
    max_input: 16 * 1024,
    max_depth: 6,
    max_items: 32,
    max_total_items: 256,
    max_text: 4 * 1024,
};

/// Why bytes are no text of an entry, or an entry cannot be written.
///
/// Implements planning/architecture.md section 5.9.
///
/// Caller: `write_entry`, `read_entry`, `SpaceEntry::read`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum EntryFault {
    /// The entry is longer than [`ENTRY_LIMITS`] allow.
    #[error("the entry is longer than an entry may be")]
    TooLong,
    /// The bytes are not in the one form of the codec.
    #[error("the bytes are not in the one form of the codec: {0:?}")]
    NotInTheCodec(DecodeError),
    /// The codec reads the bytes, and they are no entry.
    #[error("the bytes are no entry of a member list: {0}")]
    NoEntry(NotRead),
}

/// The bytes of the text of an entry.
///
/// Implements planning/architecture.md section 5.9 and section 2.5 (a signature covers one form only).
///
/// # Errors
///
/// [`EntryFault::TooLong`].
///
/// Caller: `EntryText::preimage`; the device that makes an entry (CLIENT) sends them.
pub fn write_entry(text: &EntryText) -> Result<Vec<u8>, EntryFault> {
    encode(&text.to_value(), &ENTRY_LIMITS).map_err(|_a_limit| EntryFault::TooLong)
}

/// The text of an entry from its bytes. Whatever this takes, [`write_entry`] writes back byte for byte.
///
/// Implements planning/architecture.md section 5.9.
///
/// # Errors
///
/// [`EntryFault`].
///
/// Caller: `SpaceEntry::read`; `azlin-wire` (`SpaceEntryBytes`).
pub fn read_entry(bytes: &[u8]) -> Result<EntryText, EntryFault> {
    if ByteCount::of_len(bytes.len()) > ByteCount::new(u64::from(ENTRY_LIMITS.max_input)) {
        return Err(EntryFault::TooLong);
    }
    let value = decode(bytes, &ENTRY_LIMITS).map_err(EntryFault::NotInTheCodec)?;
    EntryText::from_value(&value).map_err(EntryFault::NoEntry)
}

/// A field that may be missing.
fn maybe<T>(value: Option<&T>, write: impl FnOnce(&T) -> Value) -> Value {
    match value {
        None => case(1, []),
        Some(value) => case(2, [write(value)]),
    }
}

fn read_maybe<T>(
    value: &Value,
    read: impl FnOnce(&Value) -> Result<T, NotRead>,
) -> Result<Option<T>, NotRead> {
    match case_of(value)? {
        (1, rest) => {
            let [] = parts(rest)?;
            Ok(None)
        }
        (2, rest) => {
            let [value] = parts(rest)?;
            read(value).map(Some)
        }
        _ => Err(NotRead::UnknownCase),
    }
}

/// Bytes of a fixed length whose type belongs to another crate.
fn bytes_of<const N: usize>(value: &Value) -> Result<[u8; N], NotRead> {
    let bytes = value.as_bytes().ok_or(NotRead::OtherKind)?;
    bytes.try_into().map_err(|_other_length| NotRead::OverLimit)
}

fn number_of(value: &Value) -> Result<u64, NotRead> {
    value.as_uint().ok_or(NotRead::OtherKind)
}

fn account(id: &AccountId) -> Value {
    Value::Bytes(id.as_bytes().to_vec())
}

fn read_account(value: &Value) -> Result<AccountId, NotRead> {
    bytes_of(value).map(AccountId::from_bytes)
}

fn key_id(id: &KeyId) -> Value {
    Value::Bytes(id.as_bytes().to_vec())
}

fn read_key_id(value: &Value) -> Result<KeyId, NotRead> {
    bytes_of(value).map(KeyId::from_bytes)
}

fn capability(hash: &Hash32) -> Value {
    Value::Bytes(hash.as_bytes().to_vec())
}

fn read_capability(value: &Value) -> Result<Hash32, NotRead> {
    bytes_of(value).map(Hash32::from_bytes)
}

fn epoch(epoch: Epoch) -> Value {
    Value::Uint(u64::from(epoch.get()))
}

fn read_epoch(value: &Value) -> Result<Epoch, NotRead> {
    let number = u32::try_from(number_of(value)?).map_err(|_too_large| NotRead::OverLimit)?;
    Epoch::new(number).ok_or(NotRead::OverLimit)
}

fn size(size: ByteCount) -> Value {
    Value::Uint(size.get())
}

fn read_size(value: &Value) -> Result<ByteCount, NotRead> {
    number_of(value).map(ByteCount::new)
}

/// A number of days.
fn read_days<T>(value: &Value, new: impl FnOnce(u16) -> Option<T>) -> Result<T, NotRead> {
    let days = u16::try_from(number_of(value)?).map_err(|_too_large| NotRead::OverLimit)?;
    new(days).ok_or(NotRead::OverLimit)
}

/// A hash that names something. Zeros stand for "there is none", and an entry never names that.
fn read_hash(value: &Value) -> Result<Hash48, NotRead> {
    let hash = Hash48::from_value(value)?;
    if hash.is_zero() {
        Err(NotRead::NotAllowed)
    } else {
        Ok(hash)
    }
}

/// How far the author of a new key had read the log of the space.
fn up_to(after: &UpTo) -> Value {
    match after {
        UpTo::Nothing => case(1, []),
        UpTo::Entry(point) => case(2, [Value::Uint(point.number.get()), point.hash.to_value()]),
    }
}

fn read_up_to(value: &Value) -> Result<UpTo, NotRead> {
    match case_of(value)? {
        (1, rest) => {
            let [] = parts(rest)?;
            Ok(UpTo::Nothing)
        }
        (2, rest) => {
            let [number, hash] = parts(rest)?;
            Ok(UpTo::Entry(LogPoint {
                number: EntryNumber::new(number_of(number)?).ok_or(NotRead::OverLimit)?,
                hash: read_hash(hash)?,
            }))
        }
        _ => Err(NotRead::UnknownCase),
    }
}

/// The number of each word of an enum. A word without a number does not compile.
macro_rules! numbers {
    ($($name:ident { $($number:literal $word:ident,)+ })+) => {
        $(impl Written for $name {
            fn to_value(&self) -> Value {
                Value::Uint(match self {
                    $($name::$word => $number,)+
                })
            }

            fn from_value(value: &Value) -> Result<Self, NotRead> {
                match number_of(value)? {
                    $($number => Ok($name::$word),)+
                    _ => Err(NotRead::UnknownCase),
                }
            }
        })+
    };
}

numbers! {
    SpaceKind {
        1 Root,
        2 Shared,
        3 Team,
        4 PrivateMember,
        5 Inbox,
        6 Conversation,
        7 SystemAudit,
    }
    HistoryMode {
        1 Full,
        2 Forward,
    }
    Payer {
        1 Owner,
        2 Grantee,
    }
    RekeyReason {
        1 Manual,
        2 Joiner,
        3 Removal,
    }
}

impl Written for EntryText {
    fn to_value(&self) -> Value {
        group([
            self.space.to_value(),
            OwnNumber(self.seq).to_value(),
            self.prev.to_value(),
            self.epoch.to_value(),
            self.signer.to_value(),
            self.team.to_value(),
            self.op.to_value(),
        ])
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let [space, seq, prev, epoch, signer, team, op] = fields(value)?;
        Ok(EntryText {
            space: Written::from_value(space)?,
            seq: OwnNumber::from_value(seq)?.0,
            // Zeros are right in the first entry, and the check of the chain says so.
            prev: Hash48::from_value(prev)?,
            epoch: RestoreEpoch::from_value(epoch)?,
            signer: Written::from_value(signer)?,
            team: Place::from_value(team)?,
            op: SpaceOp::from_value(op)?,
        })
    }
}

impl Written for Grantee {
    fn to_value(&self) -> Value {
        match self {
            Grantee::Member(member) => case(1, [member.to_value()]),
            Grantee::External {
                account: of,
                member,
            } => case(2, [account(of), member.to_value()]),
            Grantee::Group(group) => case(3, [group.to_value()]),
            Grantee::Capability(hash) => case(4, [capability(hash)]),
        }
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        match case_of(value)? {
            (1, rest) => {
                let [member] = parts(rest)?;
                Ok(Grantee::Member(Written::from_value(member)?))
            }
            (2, rest) => {
                let [account, member] = parts(rest)?;
                Ok(Grantee::External {
                    account: read_account(account)?,
                    member: Written::from_value(member)?,
                })
            }
            (3, rest) => {
                let [group] = parts(rest)?;
                Ok(Grantee::Group(Written::from_value(group)?))
            }
            (4, rest) => {
                let [hash] = parts(rest)?;
                Ok(Grantee::Capability(read_capability(hash)?))
            }
            _ => Err(NotRead::UnknownCase),
        }
    }
}

impl Written for GrantTo {
    fn to_value(&self) -> Value {
        match self {
            GrantTo::Member(member) => case(1, [member.to_value()]),
            GrantTo::ClearingApp(member) => case(2, [member.to_value()]),
            GrantTo::Guest {
                account: of,
                member,
                first_entry,
                log,
            } => case(
                3,
                [
                    account(of),
                    member.to_value(),
                    first_entry.to_value(),
                    log.to_value(),
                ],
            ),
            GrantTo::Group(group) => case(4, [group.to_value()]),
            GrantTo::Capability(hash) => case(5, [capability(hash)]),
        }
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        match case_of(value)? {
            (1, rest) => {
                let [member] = parts(rest)?;
                Ok(GrantTo::Member(Written::from_value(member)?))
            }
            (2, rest) => {
                let [member] = parts(rest)?;
                Ok(GrantTo::ClearingApp(Written::from_value(member)?))
            }
            (3, rest) => {
                let [account, member, first_entry, log] = parts(rest)?;
                Ok(GrantTo::Guest {
                    account: read_account(account)?,
                    member: Written::from_value(member)?,
                    first_entry: read_hash(first_entry)?,
                    log: Written::from_value(log)?,
                })
            }
            (4, rest) => {
                let [group] = parts(rest)?;
                Ok(GrantTo::Group(Written::from_value(group)?))
            }
            (5, rest) => {
                let [hash] = parts(rest)?;
                Ok(GrantTo::Capability(read_capability(hash)?))
            }
            _ => Err(NotRead::UnknownCase),
        }
    }
}

impl Written for GrantRole {
    fn to_value(&self) -> Value {
        match self {
            GrantRole::Manager => case(1, []),
            GrantRole::Editor => case(2, []),
            GrantRole::Viewer => case(3, []),
            GrantRole::Uploader { request } => case(4, [request.to_value()]),
        }
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let (number, rest) = case_of(value)?;
        let alone = |role: GrantRole| -> Result<GrantRole, NotRead> {
            let [] = parts(rest)?;
            Ok(role)
        };
        match number {
            1 => alone(GrantRole::Manager),
            2 => alone(GrantRole::Editor),
            3 => alone(GrantRole::Viewer),
            4 => {
                let [request] = parts(rest)?;
                Ok(GrantRole::Uploader {
                    request: RequestId::from_value(request)?,
                })
            }
            _ => Err(NotRead::UnknownCase),
        }
    }
}

impl Written for TableName {
    fn to_value(&self) -> Value {
        group([self.hash.to_value(), size(self.length)])
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let [hash, length] = fields(value)?;
        let length = read_size(length)?;
        if length.is_zero() {
            return Err(NotRead::OverLimit);
        }
        Ok(TableName {
            hash: read_hash(hash)?,
            length,
        })
    }
}

impl Written for LockRule {
    fn to_value(&self) -> Value {
        match self {
            LockRule::None => case(1, []),
            LockRule::Governance { days } => case(2, [Value::Uint(u64::from(days.get()))]),
            LockRule::Compliance { days } => case(3, [Value::Uint(u64::from(days.get()))]),
        }
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        match case_of(value)? {
            (1, rest) => {
                let [] = parts(rest)?;
                Ok(LockRule::None)
            }
            (2, rest) => {
                let [days] = parts(rest)?;
                let days = read_days(days, LockDays::new)?;
                Ok(LockRule::Governance { days })
            }
            (3, rest) => {
                let [days] = parts(rest)?;
                let days = read_days(days, LockDays::new)?;
                Ok(LockRule::Compliance { days })
            }
            _ => Err(NotRead::UnknownCase),
        }
    }
}

impl Written for Keep {
    fn to_value(&self) -> Value {
        match self {
            Keep::History { days } => case(1, [Value::Uint(u64::from(days.get()))]),
            Keep::NewObjects { rule } => case(2, [rule.to_value()]),
        }
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        match case_of(value)? {
            (1, rest) => {
                let [days] = parts(rest)?;
                let days = read_days(days, HistoryDays::new)?;
                Ok(Keep::History { days })
            }
            (2, rest) => {
                let [rule] = parts(rest)?;
                Ok(Keep::NewObjects {
                    rule: Written::from_value(rule)?,
                })
            }
            _ => Err(NotRead::UnknownCase),
        }
    }
}

impl Written for FileRequest {
    fn to_value(&self) -> Value {
        group([
            self.request.to_value(),
            Value::Bytes(self.key.to_bytes()),
            maybe(self.writer.as_ref(), |key| Value::Bytes(key.to_bytes())),
            maybe(self.expires.as_ref(), |at| Value::Uint(at.as_secs())),
            Value::Uint(u64::from(self.most_files.get())),
            size(self.most_bytes),
        ])
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let [request, key, writer, expires, most_files, most_bytes] = fields(value)?;
        let key = key.as_bytes().ok_or(NotRead::OtherKind)?;
        let most_files = u32::try_from(number_of(most_files)?).map_err(|_| NotRead::OverLimit)?;
        let most_bytes = read_size(most_bytes)?;
        if most_bytes.is_zero() {
            return Err(NotRead::OverLimit);
        }
        Ok(FileRequest {
            request: Written::from_value(request)?,
            key: SealPublic::from_bytes(key).map_err(|_no_key| NotRead::NotAllowed)?,
            writer: read_maybe(writer, |key| {
                let key = key.as_bytes().ok_or(NotRead::OtherKind)?;
                SignerPublic::from_bytes(key).map_err(|_no_key| NotRead::NotAllowed)
            })?,
            expires: read_maybe(expires, |at| number_of(at).map(LeaderTime::from_secs))?,
            most_files: NonZeroU32::new(most_files).ok_or(NotRead::OverLimit)?,
            most_bytes,
        })
    }
}

impl Written for SpaceOp {
    fn to_value(&self) -> Value {
        match self {
            SpaceOp::Create {
                kind,
                history,
                first_manager,
                key_id: key,
            } => case(
                1,
                [
                    kind.to_value(),
                    history.to_value(),
                    first_manager.to_value(),
                    key_id(key),
                ],
            ),
            SpaceOp::Grant {
                to,
                role,
                cap_bytes,
                payer,
            } => case(
                2,
                [
                    to.to_value(),
                    role.to_value(),
                    maybe(cap_bytes.as_ref(), |cap| size(*cap)),
                    payer.to_value(),
                ],
            ),
            SpaceOp::Revoke { grantee } => case(3, [grantee.to_value()]),
            SpaceOp::Rekey {
                epoch: number,
                key_id: key,
                reason,
                after,
                ends,
                guests,
            } => case(
                4,
                [
                    epoch(*number),
                    key_id(key),
                    reason.to_value(),
                    up_to(after),
                    maybe(ends.as_ref(), Written::to_value),
                    maybe(guests.as_ref(), Written::to_value),
                ],
            ),
            SpaceOp::History { mode } => case(5, [mode.to_value()]),
            SpaceOp::Keep(keep) => case(6, [keep.to_value()]),
            SpaceOp::RequestSet(request) => case(7, [request.to_value()]),
            SpaceOp::RequestEnd { request } => case(8, [request.to_value()]),
            SpaceOp::LogEndAdd {
                epoch: number,
                log,
                end,
            } => case(9, [epoch(*number), log.to_value(), end.to_value()]),
            SpaceOp::Stop { entry } => case(10, [entry.to_value()]),
        }
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        match case_of(value)? {
            (1, rest) => {
                let [kind, history, first_manager, key] = parts(rest)?;
                Ok(SpaceOp::Create {
                    kind: Written::from_value(kind)?,
                    history: Written::from_value(history)?,
                    first_manager: Written::from_value(first_manager)?,
                    key_id: read_key_id(key)?,
                })
            }
            (2, rest) => {
                let [to, role, cap_bytes, payer] = parts(rest)?;
                Ok(SpaceOp::Grant {
                    to: Written::from_value(to)?,
                    role: Written::from_value(role)?,
                    cap_bytes: read_maybe(cap_bytes, read_size)?,
                    payer: Written::from_value(payer)?,
                })
            }
            (3, rest) => {
                let [grantee] = parts(rest)?;
                Ok(SpaceOp::Revoke {
                    grantee: Written::from_value(grantee)?,
                })
            }
            (4, rest) => {
                let [epoch, key, reason, after, ends, guests] = parts(rest)?;
                Ok(SpaceOp::Rekey {
                    epoch: read_epoch(epoch)?,
                    key_id: read_key_id(key)?,
                    reason: Written::from_value(reason)?,
                    after: read_up_to(after)?,
                    ends: read_maybe(ends, Written::from_value)?,
                    guests: read_maybe(guests, Written::from_value)?,
                })
            }
            (5, rest) => {
                let [mode] = parts(rest)?;
                Ok(SpaceOp::History {
                    mode: Written::from_value(mode)?,
                })
            }
            (6, rest) => {
                let [keep] = parts(rest)?;
                Written::from_value(keep).map(SpaceOp::Keep)
            }
            (7, rest) => {
                let [request] = parts(rest)?;
                Written::from_value(request).map(SpaceOp::RequestSet)
            }
            (8, rest) => {
                let [request] = parts(rest)?;
                Ok(SpaceOp::RequestEnd {
                    request: Written::from_value(request)?,
                })
            }
            (9, rest) => {
                let [epoch, log, end] = parts(rest)?;
                Ok(SpaceOp::LogEndAdd {
                    epoch: read_epoch(epoch)?,
                    log: Written::from_value(log)?,
                    end: Written::from_value(end)?,
                })
            }
            (10, rest) => {
                let [entry] = parts(rest)?;
                Ok(SpaceOp::Stop {
                    entry: Written::from_value(entry)?,
                })
            }
            _ => Err(NotRead::UnknownCase),
        }
    }
}

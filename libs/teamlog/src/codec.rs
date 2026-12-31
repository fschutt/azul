//! The bytes of an entry of the team log: one writer and one reader (planning/architecture.md section 5.9
//! and section 2.5 "Signed structures, each with its own domain string").
//!
//! What is signed is `azlin-team-log-v1`, a zero byte, and the entry as a map with the keys 1 to 8: the
//! account, the position, the hash of the entry before, the time, the number of the restore, who signs, the
//! order, and the hash of the sealed names. The form of the values is the one of [`azlin_regbase::written`]:
//!
//! - a struct is a map with the keys 1, 2, 3 and so on, without a hole;
//! - a choice is a list, the number of the case first: `member_suspend` of a member is `[7, h'..16 bytes..']`;
//! - a word is its number;
//! - a value that may be missing is `[1]` when it is missing and `[2, value]` when it is there, so nobody
//!   leaves one out without saying it;
//! - a set is a list in rising order.
//!
//! So each entry has one form. The reader refuses every other one: a field that nobody knows, a list in
//! another order, a number written longer than it has to be. All numbers of this format stand in this file
//! and in `codec/policy.rs`, and in no other place.
//!
//! The writer makes the bytes from the entry. Nobody hands in bytes to sign: a device that signs shows the
//! order it signs and not a text that somebody gave it.

use std::collections::{BTreeMap, BTreeSet};

use azlin_cbor::{decode, encode, Limits, Value};
use azlin_policy::AdminQuorum;
use azlin_regbase::written::{case, case_of, fields, group, parts};
use azlin_regbase::{
    CosignedBy, NotRead, OwnNumber, PasskeyId, PasskeyProof, Place, SealPublic, SignerId,
    SignerPublic, StrongColumns, Way, Written,
};
use azlin_seams::{
    signing_input, AccountId, ByteCount, DeviceId, Epoch, GroupId, Hash48, KeyId, MemberId,
    MemberKind, RestoreEpoch, Stamp,
};

use crate::account::AccountRandom;
use crate::carry::CarriedOrder;
use crate::decode::{canonical_of, DecodedEntry, EntryDecoder, NotAnEntry};
use crate::devices::PublicKeys;
use crate::hash::entry_hash;
use crate::members::AppSpec;
use crate::ops::{
    AppName, EntitlementState, EntitlementVersion, EscrowReason, GroupKind, GroupRole, GroupState,
    InviteSecret, NameOf, NextGroupKey, NextMemberKeys, Op, OpName, PolicyScope, WayKeys, Which,
    Wipe, MOST_PASSKEYS, MOST_WAYS,
};
use crate::passkeys::PasskeyKey;
use crate::proposal::{RawEntry, Signer, PREIMAGE_MAX, TEAM_LOG_DOMAIN};
use crate::roles::Role;

/// The most bytes of an entry, as the codec counts them ([`PREIMAGE_MAX`]; a test holds them equal).
pub(crate) const MOST_BYTES: u32 = 64 * 1024;

/// What the reader takes at most. The longest list that an order can have is far below 1,024, and `admit`
/// has the limit of each one.
const ENTRY: Limits = Limits {
    max_input: MOST_BYTES,
    max_depth: 8,
    max_items: 1_024,
    max_total_items: 4_096,
    max_text: MOST_BYTES,
};

/// The entry is longer than an entry may be, so it has no bytes to sign.
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit, stated up front).
///
/// Caller: [`entry_bytes`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the entry is longer than an entry of the team log may be")]
pub struct TooLong;

/// The bytes that every signature of this entry covers, the name of the format in front.
///
/// # Errors
///
/// [`TooLong`].
///
/// Implements planning/architecture.md section 5.9 and section 2.5.
///
/// Caller: a device that signs an entry; the tests.
pub fn entry_bytes(entry: &DecodedEntry) -> Result<Vec<u8>, TooLong> {
    let text = encode(&entry.put(), &ENTRY).map_err(|_| TooLong)?;
    let bytes = signing_input(&TEAM_LOG_DOMAIN, &text);
    if ByteCount::of_len(bytes.len()) > PREIMAGE_MAX {
        return Err(TooLong);
    }
    Ok(bytes)
}

/// The reader of the signed bytes, for `verify_signatures` and `replay`.
///
/// Implements planning/architecture.md section 5.9.
///
/// Caller: the registry glue, every device that reads the log.
#[derive(Clone, Copy, Debug, Default)]
pub struct EntryCodec;

impl EntryDecoder for EntryCodec {
    fn decode(&self, canonical: &[u8]) -> Result<DecodedEntry, NotAnEntry> {
        let value = decode(canonical, &ENTRY).map_err(|_| NotAnEntry)?;
        let entry = DecodedEntry::take(&value).map_err(|_| NotAnEntry)?;
        // Every reader below takes one form only. This says it once more for all of them together: an entry
        // that could be written in two ways would have two hashes.
        match encode(&entry.put(), &ENTRY) {
            Ok(again) if again == canonical => Ok(entry),
            Ok(_) | Err(_) => Err(NotAnEntry),
        }
    }
}

/// Which order the signed bytes of an entry give, without the name of the format in front. Its parts are not read.
///
/// Caller: [`CarriedOrder::read`], before it reads an entry that stands inside another one.
pub(crate) fn name_of_the_order(canonical: &[u8]) -> Result<OpName, NotAnEntry> {
    let value = decode(canonical, &ENTRY).map_err(|_| NotAnEntry)?;
    let [_account, _seq, _prev, _at, _epoch, _signer, op, _names] =
        fields(&value).map_err(|_| NotAnEntry)?;
    let (number, _) = case_of(op).map_err(|_| NotAnEntry)?;
    // The names have the numbers of the orders.
    OpName::take(&Value::Uint(number)).map_err(|_| NotAnEntry)
}

/// An entry as a message carries it: the signed bytes, and what stands beside them.
///
/// Implements planning/architecture.md section 5.9.
///
/// Caller: the node (`team_log_append`), a device that reads the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SentEntry {
    /// The signed bytes, the name of the format in front.
    pub entry: Vec<u8>,
    /// The signatures of the one who signed.
    pub signatures: Vec<u8>,
    /// Who signed along.
    pub cosigners: Vec<(CosignedBy, Vec<u8>)>,
    /// What passkeys said to it.
    pub passkeys: Vec<PasskeyProof>,
    /// The names in it, sealed for the members.
    pub names: Option<Vec<u8>>,
}

/// Reads an entry out of a message. Its signatures are not checked yet: `verify_signatures` is next.
///
/// # Errors
///
/// [`NotAnEntry`]: the bytes are no entry of a team log, or an entry in another form than the one it has.
///
/// Implements planning/architecture.md section 5.9.
///
/// Caller: the node (`team_log_append`), a device that reads the log.
pub fn read_entry(sent: SentEntry) -> Result<RawEntry, NotAnEntry> {
    let canonical = canonical_of(&sent.entry).ok_or(NotAnEntry)?;
    let DecodedEntry {
        account,
        seq,
        prev,
        at,
        epoch,
        signer,
        op,
        names,
    } = EntryCodec.decode(canonical)?;
    Ok(RawEntry {
        account,
        seq,
        prev,
        hash: entry_hash(&sent.entry),
        at,
        epoch,
        signer,
        op,
        names,
        sig: sent.signatures,
        cosigs: sent.cosigners,
        passkeys: sent.passkeys,
        preimage: sent.entry,
        sealed: sent.names,
    })
}

// ---- the form of one value ----

/// A value of an entry with its one form.
pub(crate) trait Part: Sized {
    /// The value as it is written.
    fn put(&self) -> Value;

    /// The value that was written.
    fn take(value: &Value) -> Result<Self, NotRead>;
}

/// The types that have their form in `azlin-regbase`.
macro_rules! from_regbase {
    ($($name:ty,)+) => {
        $(impl Part for $name {
            fn put(&self) -> Value {
                self.to_value()
            }

            fn take(value: &Value) -> Result<Self, NotRead> {
                <$name as Written>::from_value(value)
            }
        })+
    };
}

from_regbase! {
    DeviceId,
    GroupId,
    Hash48,
    MemberId,
    OwnNumber,
    PasskeyId,
    Place,
    RestoreEpoch,
    Way,
}

/// Bytes of one length, no more and no less.
fn all_of<const N: usize>(bytes: &[u8]) -> Result<[u8; N], NotRead> {
    bytes.try_into().map_err(|_| NotRead::NotAllowed)
}

/// A value whose own type has refused it. Example: a public key that is no point of its curve.
fn if_allowed<T, E>(read: Result<T, E>) -> Result<T, NotRead> {
    read.map_err(|_| NotRead::NotAllowed)
}

/// A number that has to fit into a smaller type.
fn small<T: TryFrom<u64>>(number: u64) -> Result<T, NotRead> {
    T::try_from(number).map_err(|_| NotRead::OverLimit)
}

/// Bytes with a form of their own: ids, hashes, keys.
macro_rules! bytes {
    ($($name:ty, $write:expr, $read:expr;)+) => {
        $(impl Part for $name {
            fn put(&self) -> Value {
                let write: fn(&$name) -> Vec<u8> = $write;
                Value::Bytes(write(self))
            }

            fn take(value: &Value) -> Result<Self, NotRead> {
                let read: fn(&[u8]) -> Result<$name, NotRead> = $read;
                read(value.as_bytes().ok_or(NotRead::OtherKind)?)
            }
        })+
    };
}

bytes! {
    AccountId, |id| id.as_bytes().to_vec(), |bytes| all_of(bytes).map(AccountId::from_bytes);
    KeyId, |id| id.as_bytes().to_vec(), |bytes| all_of(bytes).map(KeyId::from_bytes);
    AccountRandom, |random| random.as_bytes().to_vec(),
        |bytes| all_of(bytes).map(AccountRandom::from_bytes);
    InviteSecret, |secret| secret.0.to_vec(), |bytes| all_of(bytes).map(InviteSecret);
    PasskeyKey, |key| key.as_bytes().to_vec(), |bytes| if_allowed(PasskeyKey::new(bytes));
    SignerId, |id| id.as_bytes().to_vec(), |bytes| all_of(bytes).map(SignerId::from_bytes);
    SignerPublic, |key| key.to_bytes(), |bytes| if_allowed(SignerPublic::from_bytes(bytes));
    SealPublic, |key| key.to_bytes(), |bytes| if_allowed(SealPublic::from_bytes(bytes));
    PublicKeys, |keys| keys.columns().to_bytes(),
        |bytes| if_allowed(PublicKeys::from_columns(if_allowed(StrongColumns::from_bytes(bytes))?));
    CarriedOrder, |order| order.as_bytes().to_vec(), |bytes| if_allowed(CarriedOrder::read(bytes));
    Vec<u8>, |bytes| bytes.clone(), |bytes| Ok(bytes.to_vec());
}

/// Numbers with a largest value.
macro_rules! numbers {
    ($($name:ty, $write:expr, $read:expr;)+) => {
        $(impl Part for $name {
            fn put(&self) -> Value {
                let write: fn(&$name) -> u64 = $write;
                Value::Uint(write(self))
            }

            fn take(value: &Value) -> Result<Self, NotRead> {
                let read: fn(u64) -> Result<$name, NotRead> = $read;
                read(value.as_uint().ok_or(NotRead::OtherKind)?)
            }
        })+
    };
}

numbers! {
    AdminQuorum, |people| u64::from(people.get()),
        |number| AdminQuorum::new(small(number)?).map_err(|_| NotRead::OverLimit);
    ByteCount, |count| count.get(), |number| Ok(ByteCount::new(number));
    EntitlementVersion, |version| version.0, |number| Ok(EntitlementVersion(number));
    Epoch, |epoch| u64::from(epoch.get()),
        |number| Epoch::new(small(number)?).ok_or(NotRead::OverLimit);
    Stamp, |at| at.as_secs(), |number| Ok(Stamp::from_secs(number));
    u32, |count| u64::from(*count), small;
    u8, |count| u64::from(*count), small;
}

/// Words: each has a number. A word without one does not compile.
macro_rules! words {
    ($($name:ident { $($number:literal $word:ident,)+ })+) => {
        $(impl Part for $name {
            fn put(&self) -> Value {
                Value::Uint(match self {
                    $($name::$word => $number,)+
                })
            }

            fn take(value: &Value) -> Result<Self, NotRead> {
                match value.as_uint().ok_or(NotRead::OtherKind)? {
                    $($number => Ok($name::$word),)+
                    _ => Err(NotRead::UnknownCase),
                }
            }
        })+
    };
}

words! {
    EntitlementState {
        1 Active,
        2 Lapsed,
    }
    EscrowReason {
        1 LeaverHandover,
        2 LegalRequest,
        3 Other,
    }
    GroupKind {
        1 Team,
        2 Department,
        3 Project,
        4 Everyone,
    }
    GroupRole {
        1 Member,
        2 Admin,
        3 Owner,
    }
    GroupState {
        1 Active,
        2 Archived,
    }
    MemberKind {
        1 Person,
        2 App,
    }
    Role {
        1 Owner,
        2 Admin,
        3 GroupAdmin,
        4 Helpdesk,
        5 Member,
        6 Guest,
    }
    Wipe {
        1 Keep,
        2 Erase,
    }
    // The names of the orders, for the list of what a delegate key may sign. The numbers are the ones of
    // the orders below; a test holds them equal.
    OpName {
        1 Genesis,
        2 DeviceAdd,
        3 DeviceRemove,
        4 MemberInvite,
        5 MemberJoin,
        6 MemberRole,
        7 MemberSuspend,
        8 MemberRemove,
        9 MemberManaged,
        10 GroupCreate,
        11 GroupMember,
        12 GroupMove,
        13 PolicySet,
        14 EscrowSet,
        15 AuditKeySet,
        16 AdminQuorumSet,
        17 EscrowOpen,
        18 Delegate,
        19 Entitlement,
        20 App,
        21 GroupKind,
        22 GroupRename,
        23 GroupState,
        24 GroupRole,
        25 DeviceRefuse,
        26 MemberRekey,
        27 GroupRekey,
        28 PasskeysSet,
        29 RecoverySet,
        30 Stop,
        31 AccountDelete,
        32 MemberResume,
        33 OrderCarry,
        34 Rename,
    }
}

impl Part for bool {
    fn put(&self) -> Value {
        Value::Bool(*self)
    }

    fn take(value: &Value) -> Result<Self, NotRead> {
        value.as_bool().ok_or(NotRead::OtherKind)
    }
}

impl Part for AppName {
    fn put(&self) -> Value {
        Value::Text(self.as_str().to_owned())
    }

    fn take(value: &Value) -> Result<Self, NotRead> {
        let text = value.as_text().ok_or(NotRead::OtherKind)?;
        AppName::new(text).map_err(|_| NotRead::NotAllowed)
    }
}

/// A value that may be missing.
impl<T: Part> Part for Option<T> {
    fn put(&self) -> Value {
        match self {
            None => case(1, []),
            Some(value) => case(2, [value.put()]),
        }
    }

    fn take(value: &Value) -> Result<Self, NotRead> {
        match case_of(value)? {
            (1, rest) => parts::<0>(rest).map(|_| None),
            (2, rest) => {
                let [value] = parts(rest)?;
                T::take(value).map(Some)
            }
            _ => Err(NotRead::UnknownCase),
        }
    }
}

/// A list in rising order with no key twice, at most `most` long.
fn rising<K: Ord, T>(
    value: &Value,
    most: usize,
    take: impl Fn(&Value) -> Result<(K, T), NotRead>,
) -> Result<BTreeMap<K, T>, NotRead> {
    let list = value.as_array().ok_or(NotRead::OtherKind)?;
    if list.len() > most {
        return Err(NotRead::OverLimit);
    }
    let mut found = BTreeMap::new();
    for item in list {
        let (key, item) = take(item)?;
        if found.last_key_value().is_some_and(|(last, _)| *last >= key) {
            return Err(NotRead::NotAllowed);
        }
        found.insert(key, item);
    }
    Ok(found)
}

impl<T: Part + Ord> Part for BTreeSet<T> {
    fn put(&self) -> Value {
        Value::Array(self.iter().map(Part::put).collect())
    }

    fn take(value: &Value) -> Result<Self, NotRead> {
        let most = ENTRY.max_items as usize;
        let found = rising(value, most, |item| Ok((T::take(item)?, ())))?;
        Ok(found.into_keys().collect())
    }
}

impl Part for BTreeMap<PasskeyId, PasskeyKey> {
    fn put(&self) -> Value {
        let row = |(id, key): (&PasskeyId, &PasskeyKey)| group([id.put(), key.put()]);
        Value::Array(self.iter().map(row).collect())
    }

    fn take(value: &Value) -> Result<Self, NotRead> {
        rising(value, MOST_PASSKEYS, |row| {
            let [id, key] = fields(row)?;
            Ok((Part::take(id)?, Part::take(key)?))
        })
    }
}

/// One way at least: a set without a way would leave a person with what is on his devices, and no more.
impl Part for BTreeMap<Way, WayKeys> {
    fn put(&self) -> Value {
        let row = |(way, keys): (&Way, &WayKeys)| {
            let WayKeys { sign, seal } = keys;
            group([way.put(), sign.put(), seal.put()])
        };
        Value::Array(self.iter().map(row).collect())
    }

    fn take(value: &Value) -> Result<Self, NotRead> {
        let ways = rising(value, MOST_WAYS, |row| {
            let [way, sign, seal] = fields(row)?;
            let keys = WayKeys {
                sign: Part::take(sign)?,
                seal: Part::take(seal)?,
            };
            Ok((Part::take(way)?, keys))
        })?;
        if ways.is_empty() {
            return Err(NotRead::OverLimit);
        }
        Ok(ways)
    }
}

/// Structs: the fields in the order of their numbers. A field that is not listed does not compile.
macro_rules! structs {
    ($($name:ident { $($field:ident,)+ })+) => {
        $(impl Part for $name {
            fn put(&self) -> Value {
                let $name { $($field,)+ } = self;
                group([$($field.put(),)+])
            }

            fn take(value: &Value) -> Result<Self, NotRead> {
                let [$($field,)+] = fields(value)?;
                Ok($name { $($field: Part::take($field)?,)+ })
            }
        })+
    };
}

/// Its own number is the only bare number of an entry in it.
impl Part for DecodedEntry {
    fn put(&self) -> Value {
        group([
            self.account.put(),
            OwnNumber(self.seq).put(),
            self.prev.put(),
            self.at.put(),
            self.epoch.put(),
            self.signer.put(),
            self.op.put(),
            self.names.put(),
        ])
    }

    fn take(value: &Value) -> Result<Self, NotRead> {
        let [account, seq, prev, at, epoch, signer, op, names] = fields(value)?;
        Ok(DecodedEntry {
            account: Part::take(account)?,
            seq: OwnNumber::take(seq)?.0,
            prev: Part::take(prev)?,
            at: Part::take(at)?,
            epoch: Part::take(epoch)?,
            signer: Part::take(signer)?,
            op: Part::take(op)?,
            names: Part::take(names)?,
        })
    }
}

structs! {
    AppSpec {
        scopes,
        expires_at,
    }
    NextMemberKeys {
        epoch,
        keys,
    }
    NextGroupKey {
        epoch,
        public,
    }
}

/// Choices: the number of the case, then its parts in their order. A case without a number, or a part that
/// is not listed, does not compile.
macro_rules! choices {
    ($($name:ident {
        $($number:literal $case:ident $(($plain:ident))? $({ $($field:ident),+ })?,)+
    })+) => {
        $(impl Part for $name {
            fn put(&self) -> Value {
                match self {
                    $($name::$case $(($plain))? $({ $($field),+ })? => {
                        case($number, [$($plain.put())? $($($field.put()),+)?])
                    })+
                }
            }

            fn take(value: &Value) -> Result<Self, NotRead> {
                match case_of(value)? {
                    $(($number, rest) => {
                        let [$($plain)? $($($field),+)?] = parts(rest)?;
                        Ok($name::$case
                            $((Part::take($plain)?))?
                            $({ $($field: Part::take($field)?),+ })?)
                    })+
                    _ => Err(NotRead::UnknownCase),
                }
            }
        })+
    };
}

choices! {
    Signer {
        1 Device(device),
        2 DelegateKey(key),
        3 PaymentsKey,
        4 Recovery { member, way },
    }
    PolicyScope {
        1 Account,
        2 Group(id),
    }
    NameOf {
        1 Member { member },
        2 Device { device },
    }
    Which {
        1 One { device },
        2 AllBut { member, device },
        3 All { member },
    }
    Op {
        1 Genesis { owner, device, member_keys, device_keys, random, policy, names_key },
        2 DeviceAdd { member, device, keys, note },
        3 DeviceRemove { which, wipe },
        4 MemberInvite { member, kind, role, invite_hash, groups, app },
        5 MemberJoin { member, device, member_keys, device_keys, secret },
        6 MemberRole { member, role, admin_scope },
        7 MemberSuspend { member },
        8 MemberRemove { member },
        9 MemberManaged { member, managed },
        10 GroupCreate { group, parent },
        11 GroupMember { group, member, present },
        12 GroupMove { group, new_parent },
        13 PolicySet { scope, patch },
        14 EscrowSet { escrow_pub, holders },
        15 AuditKeySet { audit_pub },
        16 AdminQuorumSet { quorum },
        17 EscrowOpen { member, reason },
        18 Delegate { key, ops, expires },
        19 Entitlement { version, state, quota, seats },
        20 App { name, body },
        21 GroupKind { group, kind },
        22 GroupRename { group },
        23 GroupState { group, state, ends },
        24 GroupRole { group, member, role, ends },
        25 DeviceRefuse { device, key },
        26 MemberRekey { member, keys },
        27 GroupRekey { group, keys },
        28 PasskeysSet { member, passkeys },
        29 RecoverySet { member, number, ways },
        30 Stop { entry },
        31 AccountDelete,
        32 MemberResume { member },
        33 OrderCarry { order },
        34 Rename { who },
    }
}

// After the macros, because it uses them.
mod policy;

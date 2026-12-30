//! A record of a log, as a device writes and signs it (planning/architecture.md section 5.13 "Append logs").
//!
//! An example. Carl writes "do not pay" in a conversation. His record names the last record that he had read, by
//! its number and by the running hash over everything before it. A server that leaves out Anna's message, shows
//! it twice or puts another in its place is noticed by everybody who reads a later record of somebody who saw
//! the right one.
//!
//! | who writes | what stands for the right to write |
//! |---|---|
//! | a device | the places of the two signed lists that it had read, [`Position`] |
//! | the metadata group | nothing: it writes only the log of accesses |
//! | a visitor of a link | the key of the link, which seals the comment; he reads no list |
//!
//! There are logs with a name, such as one conversation, and in each space the one log of orders. Orders are the
//! signed things that change what is stored: delete, lock, hold. They are records like all others.
//!
//! The bytes are deterministic CBOR in the forms of `azlin_regbase::written`, so each text has one form, and
//! whoever reads a record and writes it again gets the same bytes. A text that breaks a rule of this module can
//! be neither written nor read ([`NoRecord`]).

use azlin_cbor::{decode, encode, Limits, Value};
use azlin_chain::{DocumentVerifier, Home, NotByTheGroup, Position};
use azlin_content::PackName;
use azlin_links::PublicLinkId;
use azlin_regbase::written::{case, case_of, fields, group, parts};
use azlin_regbase::{
    LogName, Named, NotRead, PasskeyProof, RecordPlace, SignatureSet, SignerId, SignerPublic,
    Written,
};
use azlin_seams::{
    hash48, mutant, signing_input, AccountId, ByteCount, DeviceId, Domain, Epoch, Hash48, MemberId,
    RestoreEpoch, SignatureVerifier, SpaceId, Stamp, VerifyError,
};

/// What is signed in front of the text of a record.
///
/// Implements planning/architecture.md section 2.5 (each signed structure has its own domain string).
///
/// Caller: whoever signs a record or checks one.
pub const LOG_RECORD_V2: Domain = Domain::new("azlin-log-record-v2");

/// The most objects that one order names.
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit, stated up front).
///
/// Caller: the reader of an `Order`.
pub const ORDER_NAMES_MOST: usize = 1_000;

/// The most sealed bytes of one message: 64 KiB.
///
/// Implements planning/architecture.md section 2.5 (limits: `log_append` record).
///
/// Caller: the reader of a record; `RECORD_MOST` of libs/wire.
pub const RECORD_MAX: ByteCount = ByteCount::kib(64);

/// The most bytes of the text of a record: a message, and beside it who wrote it and what he had read. An
/// order with long names reaches it with fewer than [`ORDER_NAMES_MOST`] names, and then there are two orders.
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit, stated up front).
///
/// Caller: the reader of a record; `RECORD_TEXT_MOST` of libs/wire.
pub const RECORD_TEXT_MAX: ByteCount = ByteCount::kib(68);

/// The most bytes of the signatures of a record. One set of the strongest suite has 4,765 bytes.
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit, stated up front).
///
/// Caller: `SignedRecord::new`; `SIGNATURES_MOST` of libs/wire.
pub const RECORD_SIGNATURES_MAX: ByteCount = ByteCount::kib(7);

/// The most bytes of the sealed reason of a hold.
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit, stated up front).
///
/// Caller: the reader of a record.
pub const HOLD_WHY_MOST: ByteCount = ByteCount::kib(4);

/// The most proofs of a person beside one order: the one who orders, and a second one where two have to agree.
///
/// Implements planning/architecture.md section 5.8 (locks and holds).
///
/// Caller: `SignedRecord::new`.
pub const RECORD_PASSKEYS_MOST: usize = 2;

/// The name of the running hash.
const LOG_RUN_V1: &str = "azlin-log-run-v1";

/// What the codec takes for the text of a record. An object that an order names has at most nine values: the
/// map with two keys, the name with three parts, and the hash.
const TEXT_LIMITS: Limits = Limits {
    max_input: 68 * 1024,
    max_depth: 8,
    max_items: 1_024,
    max_total_items: 10_000,
    max_text: 64 * 1024,
};

/// The text of a record: what is signed, after [`LOG_RECORD_V2`]. The fields have the numbers 1 to 5 in the
/// order that they have here.
///
/// Implements planning/architecture.md section 5.13 (every record carries its author and a signature).
///
/// Caller: `SignedRecord`; `log_append`, `object_delete` and `object_restore`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordText {
    /// The space.
    pub space: SpaceId,
    /// Which log of the space.
    pub log: WhichLog,
    /// Who wrote it.
    pub author: RecordAuthor,
    /// The last record of this log that the author had read.
    pub before: BeforeRecord,
    /// What it says.
    pub what: What,
}

/// A record as it is sent and stored: its text with the bytes that were signed, the signatures, and for an
/// order the proofs that a person was there.
///
/// The signatures are not part of the running hash. They can be made twice for one text, and both are right.
///
/// Implements planning/architecture.md section 5.13 (every record carries its author and a signature).
///
/// Caller: `log_append`, `log_get`; the metadata group, which stores it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedRecord {
    text: RecordText,
    bytes: Vec<u8>,
    signatures: Vec<u8>,
    passkeys: Vec<PasskeyProof>,
}

impl SignedRecord {
    /// The record of this text and these signatures, `azlin_regbase::SignatureSet::as_bytes`.
    ///
    /// # Errors
    ///
    /// [`RecordText::to_bytes`], [`NoRecord::Passkeys`], and [`NoRecord::TooLong`] for the signatures.
    pub fn new(
        text: RecordText,
        signatures: Vec<u8>,
        passkeys: Vec<PasskeyProof>,
    ) -> Result<SignedRecord, NoRecord> {
        let bytes = text.to_bytes()?;
        SignedRecord::of(text, bytes, signatures, passkeys)
    }

    /// The record of these parts, as they came over the network or out of a table. No signature is checked.
    ///
    /// # Errors
    ///
    /// [`RecordText::read`], [`NoRecord::Passkeys`], and [`NoRecord::TooLong`] for the signatures.
    pub fn read(
        text: &[u8],
        signatures: Vec<u8>,
        passkeys: Vec<PasskeyProof>,
    ) -> Result<SignedRecord, NoRecord> {
        SignedRecord::of(RecordText::read(text)?, text.to_vec(), signatures, passkeys)
    }

    fn of(
        text: RecordText,
        bytes: Vec<u8>,
        signatures: Vec<u8>,
        passkeys: Vec<PasskeyProof>,
    ) -> Result<SignedRecord, NoRecord> {
        let most = match text.what {
            What::Order(_) => RECORD_PASSKEYS_MOST,
            What::Message { .. } | What::TidyUp(_) => 0,
        };
        if passkeys.len() > most {
            return Err(NoRecord::Passkeys);
        }
        if ByteCount::of_len(signatures.len()) > RECORD_SIGNATURES_MAX
            && !mutant!("sync_record_signatures_unbounded")
        {
            return Err(NoRecord::TooLong);
        }
        Ok(SignedRecord {
            text,
            bytes,
            signatures,
            passkeys,
        })
    }

    /// What it says.
    pub fn text(&self) -> &RecordText {
        &self.text
    }

    /// The bytes of its text, for the storage and for the running hash.
    pub fn text_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The signatures of its author.
    pub fn signatures(&self) -> &[u8] {
        &self.signatures
    }

    /// The proofs that a person was there.
    pub fn passkeys(&self) -> &[PasskeyProof] {
        &self.passkeys
    }

    /// The bytes under the signatures: the name of the structure, a zero byte, and the text.
    pub fn signed_bytes(&self) -> Vec<u8> {
        signing_input(&LOG_RECORD_V2, &self.bytes)
    }

    /// What a passkey signs: the hash of the text. It is not the running hash, because nobody knows yet where
    /// the record will stand.
    pub fn hash_for_a_person(&self) -> Hash48 {
        hash48(LOG_RECORD_V2.as_str(), &[&self.bytes])
    }

    /// Whether a device wrote this record and signed it with `key`, the one that the record names. The caller takes the key
    /// from the signed list in which the device stands. Whether this device may write here is another question, and the
    /// lists answer it.
    ///
    /// # Errors
    ///
    /// The refusal of the verifier; [`VerifyError::BadKey`] when the record names another key, or when no device wrote it.
    pub fn check_device(
        &self,
        key: &SignerPublic,
        by: &dyn SignatureVerifier,
    ) -> Result<(), VerifyError> {
        match &self.text.author {
            RecordAuthor::Device(device)
                if device.signer == key.id() || mutant!("sync_record_other_key_accepted") =>
            {
                self.signed_with(key, by)
            }
            RecordAuthor::Device(_) | RecordAuthor::Visitor { .. } | RecordAuthor::Group => {
                Err(VerifyError::BadKey)
            }
        }
    }

    /// Whether a visitor wrote this record and signed it with the key that stands in it. So all records with this key are by
    /// one browser, and more is not known about him. Whether his link was open at that moment is the word of the server.
    ///
    /// # Errors
    ///
    /// The refusal of the verifier; [`VerifyError::BadKey`] when no visitor wrote it.
    pub fn check_visitor(&self, by: &dyn SignatureVerifier) -> Result<(), VerifyError> {
        match &self.text.author {
            RecordAuthor::Visitor { signer, .. } => self.signed_with(signer, by),
            RecordAuthor::Device(_) | RecordAuthor::Group => Err(VerifyError::BadKey),
        }
    }

    /// Whether the metadata group of `account` wrote this record. `at` is the time that stands beside the record: the group
    /// has a new key from time to time, and each one counts only for its own time.
    ///
    /// That time is the word of the server, and the record does not sign it. So somebody who has stolen an old key of the
    /// group can still sign a record with it, and a server that helps him gives it a time from back then.
    ///
    /// # Errors
    ///
    /// The refusal of the verifier. A record by somebody else has a bad key.
    pub fn check_group(
        &self,
        account: &AccountId,
        at: Stamp,
        by: DocumentVerifier<'_>,
    ) -> Result<(), NotByTheGroup> {
        match &self.text.author {
            RecordAuthor::Group => {
                by.some_key_of(account, at, &self.signed_bytes(), &self.signatures)
            }
            RecordAuthor::Device(_) | RecordAuthor::Visitor { .. } => {
                Err(NotByTheGroup::BadSignature(VerifyError::BadKey))
            }
        }
    }

    fn signed_with(
        &self,
        key: &SignerPublic,
        by: &dyn SignatureVerifier,
    ) -> Result<(), VerifyError> {
        let set =
            SignatureSet::from_bytes(&self.signatures).map_err(|_| VerifyError::BadSignature)?;
        key.check(by, &self.signed_bytes(), &set)
    }

    /// The running hash at the place of this record, when `before` is the one at the place before it.
    pub fn running(&self, before: &Hash48) -> Hash48 {
        running(before, &self.bytes)
    }
}

/// The running hash of a log: over the running hash at the place before and the text of the record that stands
/// here. The log begins with a hash of zeros. Whoever knows one of them knows that every record up to it is
/// there, in this order.
///
/// This is the one place where it is computed. The metadata group and the devices both call it.
///
/// Implements planning/architecture.md section 5.13 (append logs).
///
/// Caller: `SignedRecord::running`, `ReadLog`; the registry, for a record in its table.
pub fn running(before: &Hash48, text: &[u8]) -> Hash48 {
    if mutant!("sync_run_forgets_the_place_before") {
        return hash48(LOG_RUN_V1, &[text]);
    }
    hash48(LOG_RUN_V1, &[before.as_bytes(), text])
}

/// Why some bytes are no record, or why a record cannot be written.
///
/// Implements planning/architecture.md section 5.13 (append logs).
///
/// Caller: `RecordText`, `SignedRecord`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoRecord {
    /// The bytes are not the one form of any value.
    #[error("it is not written in the one form that a record has")]
    Unreadable,
    /// The text, a part of it, or the signatures are longer than they may be.
    #[error("it is too long")]
    TooLong,
    /// A field is missing, or its value is not allowed.
    #[error("a field is wrong: {0}")]
    Field(NotRead),
    /// An order outside of the log of orders, or something else in it.
    #[error("it does not belong into this log")]
    WrongLog,
    /// Only a device gives orders and puts records into a pack.
    #[error("its author may only write messages")]
    WrongAuthor,
    /// An order names no object, too many, or not each one once and in the order of their names.
    #[error("the objects of the order are missing, too many or not in order")]
    Names,
    /// The records that are said to be in a pack are no stretch of a log.
    #[error("the stretch of records in the pack is not possible")]
    Stretch,
    /// Something without any sealed bytes.
    #[error("it is empty")]
    Empty,
    /// Proofs of a person beside something that is no order, or more than two.
    #[error("it has proofs of a person that do not belong to it")]
    Passkeys,
}

impl From<NotRead> for NoRecord {
    fn from(why: NotRead) -> NoRecord {
        NoRecord::Field(why)
    }
}

impl RecordText {
    /// The bytes of the text.
    ///
    /// # Errors
    ///
    /// The rule that it breaks. So nobody signs what no reader takes.
    pub fn to_bytes(&self) -> Result<Vec<u8>, NoRecord> {
        self.obeys()?;
        encode(&self.to_value(), &TEXT_LIMITS).map_err(|_| NoRecord::TooLong)
    }

    /// The text that these bytes are.
    ///
    /// # Errors
    ///
    /// They are no text, or they break one of the rules.
    pub fn read(bytes: &[u8]) -> Result<RecordText, NoRecord> {
        if ByteCount::of_len(bytes.len()) > RECORD_TEXT_MAX {
            return Err(NoRecord::TooLong);
        }
        let value = decode(bytes, &TEXT_LIMITS).map_err(|_| NoRecord::Unreadable)?;
        let text = RecordText::from_value(&value)?;
        text.obeys()?;
        Ok(text)
    }

    /// The rules that hold between the fields.
    fn obeys(&self) -> Result<(), NoRecord> {
        let of_orders = matches!(self.what, What::Order(_));
        if of_orders != (self.log == WhichLog::Orders) && !mutant!("sync_record_order_anywhere") {
            return Err(NoRecord::WrongLog);
        }
        match (&self.author, &self.what) {
            (RecordAuthor::Device(_), _) | (_, What::Message { .. }) => {}
            (RecordAuthor::Group | RecordAuthor::Visitor { .. }, _)
                if mutant!("sync_record_visitor_orders") => {}
            (RecordAuthor::Group | RecordAuthor::Visitor { .. }, _) => {
                return Err(NoRecord::WrongAuthor)
            }
        }
        match &self.what {
            What::Message { sealed } => sealed_bytes(sealed, RECORD_MAX),
            What::TidyUp(tidy) => tidy.obeys(),
            What::Order(order) => order.obeys(),
        }
    }
}

fn sealed_bytes(bytes: &[u8], most: ByteCount) -> Result<(), NoRecord> {
    if bytes.is_empty() {
        Err(NoRecord::Empty)
    } else if ByteCount::of_len(bytes.len()) > most {
        Err(NoRecord::TooLong)
    } else {
        Ok(())
    }
}

/// Each object once and in the order of their names, so one order has one text.
fn names_in_order(names: &[Named]) -> Result<(), NoRecord> {
    let counted = (1..=ORDER_NAMES_MOST).contains(&names.len());
    let rise = names.is_sorted_by(|one, next| one.name < next.name);
    if counted && rise {
        Ok(())
    } else {
        Err(NoRecord::Names)
    }
}

/// Which log of a space.
///
/// Implements planning/architecture.md section 5.13 (append logs).
///
/// Caller: `RecordText`; the running hash of the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WhichLog {
    /// A log with a name, such as one conversation.
    Named {
        /// The name.
        log: LogName,
    },
    /// The orders of the space.
    Orders,
}

/// Who wrote a record.
///
/// Implements planning/architecture.md section 5.13 (every record carries its author and a signature).
///
/// Caller: `RecordText`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum RecordAuthor {
    /// A device of the team or of a guest.
    Device(DeviceAuthor),
    /// The metadata group, in the log of accesses. No member can appear as the group, and the group cannot
    /// appear as a member. It names no key: the keys come with the certificates of the group.
    Group,
    /// Somebody who opened a link. His program draws a key at the first comment and keeps it in that browser.
    /// He is shown as "visitor over the link of Anna": there is no member here whom he could claim to be.
    Visitor {
        /// The link.
        link: PublicLinkId,
        /// The key of his browser. The whole key stands here and not only its name, because no signed list has
        /// it: without it nobody could check his signature.
        signer: SignerPublic,
    },
}

/// The device that wrote a record, and how far it had read.
///
/// Implements planning/architecture.md section 5.13 and section 5.9 (the right is looked up at the place that the
/// record names).
///
/// Caller: `RecordAuthor`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DeviceAuthor {
    /// In which account the member is.
    pub home: Home,
    /// The member.
    pub member: MemberId,
    /// The device.
    pub device: DeviceId,
    /// The name of the key that signs.
    pub signer: SignerId,
    /// How far the device had read the two lists that say who may write.
    pub position: Position,
    /// The key of the space with which the record is sealed. It stands only here: the comment of a visitor is
    /// sealed with the key of his link, and the metadata group seals nothing.
    pub key_epoch: Epoch,
}

/// What stood before a record, as far as its author had read.
///
/// Implements planning/architecture.md section 5.13 (append logs).
///
/// Caller: `RecordText`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BeforeRecord {
    /// The author saw an empty log.
    First,
    /// The last record that he had read.
    At {
        /// Its number, and the running hash up to it.
        place: RecordPlace,
    },
}

/// What a record says.
///
/// Implements planning/architecture.md section 5.13 (append logs, compacted by clients into packs).
///
/// Caller: `RecordText`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    /// Something for the readers of the space, which the server cannot read.
    Message {
        /// The sealed bytes.
        sealed: Vec<u8>,
    },
    /// The records of a stretch lie in a pack from now on.
    TidyUp(TidyUp),
    /// Something that the servers do. It is not sealed, and it stands only in the log of orders.
    Order(Order),
}

/// Old records of a log that a device has put into a pack.
///
/// Nobody believes it: the registry and the devices open the pack and compare ([`TidyUp::open`]). Otherwise an editor could
/// put an empty pack and say that it has 5,000 messages.
///
/// The packs of a log lie one after the other. A new one begins where the last one ends, or it takes the place of the last
/// one and goes on from there.
///
/// Implements planning/architecture.md section 5.13 (compacted by clients into packs).
///
/// Caller: `What`; the registry, and the device that reads such a pack.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TidyUp {
    /// The pack, by the hash over all of its bytes. Whoever makes a pack chooses its bytes, and he could find two
    /// packs with one half of a hash.
    pub pack: PackName,
    /// What stood before the first record in it. The running hash over the pack begins there.
    pub from: BeforeRecord,
    /// The last record in it.
    pub through: RecordPlace,
    /// How many records are in it: the place of the last one less the place of `from`. From 100 through 150 are 50.
    pub count: u64,
    /// The pack that it takes the place of; `None` for the first one of a stretch.
    pub instead_of: Option<PackName>,
}

impl TidyUp {
    /// The places have no gap, so they say how many records there are. And no record stands behind one that was written
    /// after a later restore.
    fn obeys(&self) -> Result<(), NoRecord> {
        let (before, restore) = match self.from {
            BeforeRecord::First => (0, RestoreEpoch::ZERO),
            BeforeRecord::At { place } => (place.number.place(), place.number.restore()),
        };
        let through = self.through.number;
        let records = through.place().checked_sub(before).map(u64::from);
        let possible =
            self.count > 0 && records == Some(self.count) && through.restore() >= restore;
        if possible && self.instead_of != Some(self.pack) {
            Ok(())
        } else {
            Err(NoRecord::Stretch)
        }
    }
}

/// A signed order to the servers about objects of the space. Each names every object with the hash of its bytes,
/// so an order says exactly what it is about.
///
/// Implements planning/architecture.md section 5.13 (append logs) and section 5.8 (locks and holds).
///
/// Caller: `What`; the node, which carries them out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Order {
    /// These objects go, as soon as no head, link or record needs them. They can be brought back for a while.
    Delete {
        /// The objects.
        names: Vec<Named>,
    },
    /// Deleted objects come back.
    Back {
        /// The objects.
        names: Vec<Named>,
    },
    /// Nobody deletes these objects before a day.
    Lock {
        /// The objects.
        names: Vec<Named>,
        /// How strict it is.
        kind: LockKind,
        /// The first moment at which they may go again.
        until: Stamp,
    },
    /// These objects go for good, also when something still needs them. For the cases in which the law says so.
    /// They cannot be read from the first moment on, and the waiting time in which somebody can stop it is 48
    /// hours.
    Erase {
        /// The objects.
        names: Vec<Named>,
    },
    /// Nothing of this may be deleted until the hold ends, for example during a lawsuit.
    Hold {
        /// What it is about.
        on: HoldOn,
        /// The reason, sealed with the key of the names in the team log: an admin may order this without having
        /// a key of the space.
        why: Vec<u8>,
    },
    /// A hold ends.
    HoldEnd {
        /// The record that began it.
        hold: RecordPlace,
    },
    /// An order that still waits is taken back.
    Stop {
        /// Its record.
        order: RecordPlace,
    },
}

impl Order {
    fn obeys(&self) -> Result<(), NoRecord> {
        match self {
            Order::Delete { names }
            | Order::Back { names }
            | Order::Lock { names, .. }
            | Order::Erase { names } => names_in_order(names),
            Order::Hold { on, why } => {
                sealed_bytes(why, HOLD_WHY_MOST)?;
                match on {
                    HoldOn::Space => Ok(()),
                    HoldOn::Objects { names } => names_in_order(names),
                }
            }
            Order::HoldEnd { .. } | Order::Stop { .. } => Ok(()),
        }
    }
}

/// How strict a lock is.
///
/// Implements planning/architecture.md section 5.8 (locks and holds).
///
/// Caller: `Order::Lock`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LockKind {
    /// A manager can make it shorter with a passkey and a waiting time.
    Governance,
    /// Nobody can make it shorter, the owner neither.
    Compliance,
}

/// What a hold is about.
///
/// Implements planning/architecture.md section 5.8 (locks and holds).
///
/// Caller: `Order::Hold`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HoldOn {
    /// Everything in the space, what comes later too.
    Space,
    /// These objects.
    Objects {
        /// The objects.
        names: Vec<Named>,
    },
}

// ---- the bytes ----

impl Written for RecordText {
    fn to_value(&self) -> Value {
        group([
            self.space.to_value(),
            self.log.to_value(),
            self.author.to_value(),
            self.before.to_value(),
            self.what.to_value(),
        ])
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let [space, log, author, before, what] = fields(value)?;
        Ok(RecordText {
            space: Written::from_value(space)?,
            log: Written::from_value(log)?,
            author: Written::from_value(author)?,
            before: Written::from_value(before)?,
            what: Written::from_value(what)?,
        })
    }
}

impl Written for WhichLog {
    fn to_value(&self) -> Value {
        match self {
            WhichLog::Named { log } => case(1, [log.to_value()]),
            WhichLog::Orders => case(2, []),
        }
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        match case_of(value)? {
            (1, rest) => {
                let [log] = parts(rest)?;
                Ok(WhichLog::Named {
                    log: Written::from_value(log)?,
                })
            }
            (2, rest) => {
                let [] = parts(rest)?;
                Ok(WhichLog::Orders)
            }
            _ => Err(NotRead::UnknownCase),
        }
    }
}

impl Written for RecordAuthor {
    fn to_value(&self) -> Value {
        match self {
            RecordAuthor::Device(device) => case(
                1,
                [
                    device.home.to_value(),
                    device.member.to_value(),
                    device.device.to_value(),
                    device.signer.to_value(),
                    device.position.to_value(),
                    device.key_epoch.to_value(),
                ],
            ),
            RecordAuthor::Group => case(2, []),
            RecordAuthor::Visitor { link, signer } => case(
                3,
                [Value::Bytes(link.as_bytes().to_vec()), signer.to_value()],
            ),
        }
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        match case_of(value)? {
            (1, rest) => {
                let [home, member, device, signer, position, key_epoch] = parts(rest)?;
                Ok(RecordAuthor::Device(DeviceAuthor {
                    home: Written::from_value(home)?,
                    member: Written::from_value(member)?,
                    device: Written::from_value(device)?,
                    signer: Written::from_value(signer)?,
                    position: Written::from_value(position)?,
                    key_epoch: Written::from_value(key_epoch)?,
                }))
            }
            (2, rest) => {
                let [] = parts(rest)?;
                Ok(RecordAuthor::Group)
            }
            (3, rest) => {
                let [link, signer] = parts(rest)?;
                let link = link.as_bytes().ok_or(NotRead::OtherKind)?;
                let link = link.try_into().map_err(|_| NotRead::OverLimit)?;
                Ok(RecordAuthor::Visitor {
                    link: PublicLinkId::from_bytes(link).map_err(|_| NotRead::OverLimit)?,
                    signer: Written::from_value(signer)?,
                })
            }
            _ => Err(NotRead::UnknownCase),
        }
    }
}

impl Written for BeforeRecord {
    fn to_value(&self) -> Value {
        match self {
            BeforeRecord::First => case(1, []),
            BeforeRecord::At { place } => case(2, [place.to_value()]),
        }
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        match case_of(value)? {
            (1, rest) => {
                let [] = parts(rest)?;
                Ok(BeforeRecord::First)
            }
            (2, rest) => {
                let [place] = parts(rest)?;
                Ok(BeforeRecord::At {
                    place: Written::from_value(place)?,
                })
            }
            _ => Err(NotRead::UnknownCase),
        }
    }
}

impl Written for What {
    fn to_value(&self) -> Value {
        match self {
            What::Message { sealed } => case(1, [Value::Bytes(sealed.clone())]),
            What::TidyUp(tidy) => case(
                2,
                [
                    tidy.pack.to_value(),
                    tidy.from.to_value(),
                    tidy.through.to_value(),
                    Value::Uint(tidy.count),
                    match &tidy.instead_of {
                        None => case(1, []),
                        Some(pack) => case(2, [pack.to_value()]),
                    },
                ],
            ),
            What::Order(order) => case(3, [order.to_value()]),
        }
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        match case_of(value)? {
            (1, rest) => {
                let [sealed] = parts(rest)?;
                Ok(What::Message {
                    sealed: bytes(sealed)?,
                })
            }
            (2, rest) => {
                let [pack, from, through, count, instead_of] = parts(rest)?;
                Ok(What::TidyUp(TidyUp {
                    pack: Written::from_value(pack)?,
                    from: Written::from_value(from)?,
                    through: Written::from_value(through)?,
                    count: count.as_uint().ok_or(NotRead::OtherKind)?,
                    instead_of: match case_of(instead_of)? {
                        (1, rest) => {
                            let [] = parts(rest)?;
                            None
                        }
                        (2, rest) => {
                            let [pack] = parts(rest)?;
                            Some(Written::from_value(pack)?)
                        }
                        _ => return Err(NotRead::UnknownCase),
                    },
                }))
            }
            (3, rest) => {
                let [order] = parts(rest)?;
                Ok(What::Order(Written::from_value(order)?))
            }
            _ => Err(NotRead::UnknownCase),
        }
    }
}

impl Written for Order {
    fn to_value(&self) -> Value {
        match self {
            Order::Delete { names } => case(1, [list(names)]),
            Order::Back { names } => case(2, [list(names)]),
            Order::Lock { names, kind, until } => case(
                3,
                [list(names), kind.to_value(), Value::Uint(until.as_secs())],
            ),
            Order::Erase { names } => case(4, [list(names)]),
            Order::Hold { on, why } => case(5, [on.to_value(), Value::Bytes(why.clone())]),
            Order::HoldEnd { hold } => case(6, [hold.to_value()]),
            Order::Stop { order } => case(7, [order.to_value()]),
        }
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        match case_of(value)? {
            (1, rest) => {
                let [names] = parts(rest)?;
                Ok(Order::Delete {
                    names: read(names)?,
                })
            }
            (2, rest) => {
                let [names] = parts(rest)?;
                Ok(Order::Back {
                    names: read(names)?,
                })
            }
            (3, rest) => {
                let [names, kind, until] = parts(rest)?;
                Ok(Order::Lock {
                    names: read(names)?,
                    kind: Written::from_value(kind)?,
                    until: Stamp::from_secs(until.as_uint().ok_or(NotRead::OtherKind)?),
                })
            }
            (4, rest) => {
                let [names] = parts(rest)?;
                Ok(Order::Erase {
                    names: read(names)?,
                })
            }
            (5, rest) => {
                let [on, why] = parts(rest)?;
                Ok(Order::Hold {
                    on: Written::from_value(on)?,
                    why: bytes(why)?,
                })
            }
            (6, rest) => {
                let [hold] = parts(rest)?;
                Ok(Order::HoldEnd {
                    hold: Written::from_value(hold)?,
                })
            }
            (7, rest) => {
                let [order] = parts(rest)?;
                Ok(Order::Stop {
                    order: Written::from_value(order)?,
                })
            }
            _ => Err(NotRead::UnknownCase),
        }
    }
}

impl Written for LockKind {
    fn to_value(&self) -> Value {
        Value::Uint(match self {
            LockKind::Governance => 1,
            LockKind::Compliance => 2,
        })
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        match value.as_uint().ok_or(NotRead::OtherKind)? {
            1 => Ok(LockKind::Governance),
            2 => Ok(LockKind::Compliance),
            _ => Err(NotRead::UnknownCase),
        }
    }
}

impl Written for HoldOn {
    fn to_value(&self) -> Value {
        match self {
            HoldOn::Space => case(1, []),
            HoldOn::Objects { names } => case(2, [list(names)]),
        }
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        match case_of(value)? {
            (1, rest) => {
                let [] = parts(rest)?;
                Ok(HoldOn::Space)
            }
            (2, rest) => {
                let [names] = parts(rest)?;
                Ok(HoldOn::Objects {
                    names: read(names)?,
                })
            }
            _ => Err(NotRead::UnknownCase),
        }
    }
}

fn bytes(value: &Value) -> Result<Vec<u8>, NotRead> {
    value
        .as_bytes()
        .map(<[u8]>::to_vec)
        .ok_or(NotRead::OtherKind)
}

fn list(names: &[Named]) -> Value {
    Value::Array(names.iter().map(Written::to_value).collect())
}

fn read(value: &Value) -> Result<Vec<Named>, NotRead> {
    let names = value.as_array().ok_or(NotRead::OtherKind)?;
    if names.len() > ORDER_NAMES_MOST {
        return Err(NotRead::OverLimit);
    }
    names.iter().map(Written::from_value).collect()
}

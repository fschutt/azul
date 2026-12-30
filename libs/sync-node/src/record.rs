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

use azlin_chain::{Home, Position};
use azlin_content::PackId;
use azlin_links::PublicLinkId;
use azlin_regbase::{
    LogName, Named, PasskeyProof, RecordNumber, RecordPlace, SignatureSet, SignerId,
};
use azlin_seams::{DeviceId, Domain, Epoch, MemberId, SpaceId, Stamp};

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

/// The text of a record: what is signed, after [`LOG_RECORD_V2`]. The fields have the numbers 1 to 6 in the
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
    /// The key of the space with which the record is sealed.
    pub key_epoch: Epoch,
    /// The last record of this log that the author had read.
    pub before: BeforeRecord,
    /// What it says.
    pub what: What,
}

/// A record as it is sent and stored.
///
/// The signatures are not part of the running hash. They can be made twice for one text, and both are right.
///
/// Implements planning/architecture.md section 5.13 (every record carries its author and a signature).
///
/// Caller: `log_append`, `log_get`; the metadata group, which stores it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedRecord {
    /// What it says.
    pub text: RecordText,
    /// The signatures of its author.
    pub signatures: SignatureSet,
    /// Proofs that a person was there, for an order that needs one. At most two: the person who orders, and a
    /// second one where two have to agree.
    pub passkeys: Vec<PasskeyProof>,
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RecordAuthor {
    /// A device of the team or of a guest.
    Device(DeviceAuthor),
    /// The metadata group, in the log of accesses. No member can appear as the group, and the group cannot
    /// appear as a member.
    Group,
    /// Somebody who opened a link. His program draws a key at the first comment and keeps it in that browser.
    /// He is shown as "visitor over the link of Anna": there is no member here whom he could claim to be.
    Visitor {
        /// The link.
        link: PublicLinkId,
        /// The key of his browser.
        signer: SignerId,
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
/// Implements planning/architecture.md section 5.13 (compacted by clients into packs).
///
/// Caller: `What`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TidyUp {
    /// The pack.
    pub pack: PackId,
    /// The first record in it.
    pub from: RecordNumber,
    /// The last record in it.
    pub through: RecordNumber,
    /// How many records are in it.
    pub count: u64,
    /// The pack that it takes the place of; `None` for the first one of a stretch.
    pub instead_of: Option<PackId>,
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

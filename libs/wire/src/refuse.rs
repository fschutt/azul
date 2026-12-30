//! The refusals: for each status that is not `ok` the fields with which the other side can do something.

use azlin_content::{pack::NotSealed as PackNotSealed, PackName};
use azlin_contract::native::{Status, REQUEST_HEADER_MAX_BYTES};
use azlin_regbase::{AccountKind, ClientVersion, LeaderTime};
use azlin_seams::{ChainSeq, Epoch, Hash48, RestoreEpoch};

use crate::{
    bad::{Bad, NotWritten},
    body::{Body, BodyLength},
    claimed::Claimed,
    head::Header,
    ids::{LinkRevision, LogName, MapMark, NodeId, ObjectName, Place},
    limits::{LOGS_NAMED_MOST, NEEDS_MOST, OTHERS_MOST, PROOF_MOST, REFRESH_ANSWER_MOST},
    values::{Amount, List, Setting, Wait},
    verbs::{data::Held, space::HeadNow, KeyOf, WhyUnsound, WrapPlace},
};

choice! {
    /// What another device did first.
    #[derive(Copy)]
    Lost {
        /// The head that is there, as `head_get` answers it and with the same body, so the client can merge without another question. It is `Never`
        /// when the question expected a head and the space has none.
        1 Head { head: HeadNow },
        /// The question builds on an object that is not there any more.
        2 NoObject,
        /// The space has another key by now, because a member was removed. This one counts. The device seals its entry with it and tries again.
        3 KeyEpoch { epoch: Epoch },
        /// The signed list has this entry as its newest, so the one that was sent does not follow it. The device reads the new ones and signs again.
        4 Entry { seq: ChainSeq, hash: Hash48 },
        /// The storage has another restore with this number, or one with a higher number. This is the number of the newest restore, so `azctl` makes the
        /// record again with a number above it.
        5 Restore { newest: RestoreEpoch },
        /// There is an object with this name and other bytes. An object never changes, so the device takes another name.
        6 OtherBytes { hash: PackName },
        /// The right was looked up at this place, and a newer entry of the team log or of the member list may have changed it. The device reads the lists up to
        /// here, and asks again when it still may.
        7 Right { places: RightPlaces },
        /// The link was changed in the meantime, and this is the number of the last change.
        8 Link { changed: LinkRevision },
        /// The table of a new key does not have the ends of these logs, or has a record of somebody who loses his right behind them. The names are in the
        /// body, a [`LogNames`].
        9 Ends,
        /// The change makes a new key and leaves somebody out who has to have it. This is the wrap that did not come: the key of whom, its number, and
        /// the public key to which it has to be sealed. The device makes this one wrap and sends the change again. When several are missing, this is
        /// the first one.
        ///
        /// Example: Anna's laptop makes her a new key, and the app does not know that the company may open her files on the day on which she leaves.
        /// Without this answer the company would hear on that day that it cannot.
        10 NoWrap { of: KeyOf, place: WrapPlace },
    }
}

header! {
    /// How far the signed lists went when a right was looked up.
    #[derive(Copy)]
    RightPlaces {
        1 must team: Place,
        /// For a right in a space.
        2 must space: Setting<Place>,
    }
}

header! {
    Conflict {
        1 must with: Lost,
    }
}

header! {
    /// The body of `conflict` with [`Lost::Ends`]. When there are more logs, these are the first ones.
    LogNames {
        1 must logs: List<LogName, 1, LOGS_NAMED_MOST>,
    }
}

impl Body for LogNames {
    fn check(&self) -> Result<(), Bad> {
        self.logs.rises("logs")
    }
}

header! {
    /// The client chose this node by an old map.
    MapStale {
        /// The map that this node goes by.
        1 must map: MapMark,
    }
}

header! {
    Overloaded {
        /// Servers that can answer the same question. The list may be empty.
        1 must others: List<NodeId, 0, OTHERS_MOST>,
    }
}

choice! {
    /// The leader of the metadata group, as far as this server knows.
    #[derive(Copy)]
    Leader {
        1 Node { node: NodeId },
        /// The servers are choosing one now.
        2 Electing,
    }
}

header! {
    /// This server has not applied what the question is about yet.
    Lagging {
        1 must leader: Leader,
    }
}

words! {
    /// What the client waits for.
    WhyWait {
        /// The device has as many uploads open as it may.
        1 Uploads,
        /// The client asked too many questions in a short time, or wrote too many new heads.
        2 Questions,
        /// The node cannot read or write what it needs now, for example because a disk failed or the answer to a write got lost inside the group.
        /// Nothing is known about the object, in particular not that it is missing. A write may still have happened: whoever asks again learns it.
        3 Node,
        /// Too few servers of the group are there, or none leads it, for example because they choose a new leader. Nothing of this question was done:
        /// whoever asks again later loses nothing. A node says this only when it knows it. When a write may have happened, it says `Node`.
        /// It speaks of this question only. When the one before it got no answer, that one may still have been done. Example: a `pack_commit` gets no
        /// answer, the client asks again and hears `TooFew`. Then it does not say "nothing was done", because the first one may have landed.
        4 TooFew,
        /// A server is away, and the others have no room for the parts that would keep new data safe without it.
        5 NoRoomWhileAway,
        /// The servers cannot agree how late it is, so an order that waits cannot begin: its time would end too early or never. Example: a new device that
        /// counts in 48 hours. Nothing was done, and another server says the same. What stops an order or locks something goes on.
        6 Time,
        /// The operator is setting the files of this space back. Nobody writes a new head in these seconds.
        7 SetBack,
    }
}

header! {
    RetryAfter {
        1 must wait: Wait,
        2 must why: WhyWait,
    }
}

header! {
    /// The cluster takes no data of accounts yet, because it has no copy at another place.
    NotReady {
        1 must wait: Wait,
    }
}

words! {
    /// What there is none of.
    Missing {
        /// The space. It is the same answer for a space that belongs to somebody else: a stranger does not find out which ids are taken.
        1 Space,
        2 Object,
        /// The upload: it never was, it was cancelled, or it waited too long for its `pack_commit`.
        3 Upload,
        /// The link. It is the same answer for an id that was never given out and for one that a new id replaced.
        4 Link,
        /// The file request.
        5 Request,
        /// The account, the person or the device that a new device names.
        6 Person,
        7 Group,
        /// The log inside the space.
        8 Log,
        /// The restore: the cluster never announced one with this number.
        9 Restore,
        /// The former head: the space never had one with this number, or it was deleted by now.
        10 Head,
    }
}

header! {
    /// For [`Missing::Object`] the body is an [`ObjectNames`].
    NotFound {
        1 must what: Missing,
    }
}

header! {
    /// The objects that are not there. Example: a `head_set` names 40 packs that the new entry needs, and one of them was deleted in the meantime. The device
    /// sends this one again, and not all 40.
    ObjectNames {
        1 must names: List<ObjectName, 1, NEEDS_MOST>,
    }
}

impl Body for ObjectNames {
    fn check(&self) -> Result<(), Bad> {
        self.names.rises("names")
    }
}

choice! {
    /// How a right ended.
    #[derive(Copy)]
    HowEnded {
        /// Somebody took it back with this entry.
        1 ByEntry { place: Place },
        /// It was given for a time, and that is over.
        2 OnDay { time: LeaderTime },
    }
}

choice! {
    #[derive(Copy)]
    WhyForbidden {
        /// Only a device with a credential may ask this.
        1 Stranger,
        /// The credential is good, and its role may not do this. A reader wants to write, for example.
        2 Role,
        /// Only the operator of the cluster may ask this.
        3 Operator,
        /// The answer to `session_refresh`. The body is an `azlin_creds::RefreshAnswerWire`, and the `reason` in its case `Refused` says why.
        4 Refresh,
        /// The credential or a signature in `hello` does not verify, or it is for another connection.
        5 NotProven,
        /// The credential ran out. A `session_refresh` helps.
        6 Expired,
        /// The paid period of the account is over. It can be read, and its owner can still delete.
        7 Unpaid,
        /// The account takes no writes for another reason: its operator holds it, its recovery code was used, or it is being closed.
        8 ReadOnly,
        /// The device had a right in this space, and it has ended. The body is a [`crate::verbs::RightProof`]: the entry that ended it, or the one that gave it
        /// for a time. Whether files go from the disk stands there under a signature.
        9 Ended { how: HowEnded },
        /// The entry of a signed log needs the signatures of more people.
        10 Quorum,
        /// A signature of the entry does not verify, or its signer is no active device.
        11 EntrySignature,
        /// The policy of the account or of a group does not allow it.
        12 Policy,
        /// The plan of the account does not have it.
        13 Plan,
        /// The order needs a person: the signature of a passkey.
        14 NoPerson,
        /// This server cannot check this kind of question yet, so it does not do it.
        15 NotYet,
        /// The first entry of a new account came, and nothing allows this account.
        16 NewAccount { why: WhyNoAccount },
        /// The rule for the smallest version of the program asks for a newer one than the program that signs it, which is the version `most`. With such a
        /// rule the one who made it, and everybody else, would be shut out at once.
        17 NewerThanThis { most: ClientVersion },
    }
}

choice! {
    /// Why a new account is not opened. An invitation is known by its secret of 32 bytes, so only somebody who has it hears what became of it.
    #[derive(Copy)]
    WhyNoAccount {
        /// Nobody has paid for it, and no invitation came with the entry. The app offers to pay.
        1 NobodyPaid,
        /// No invitation has this secret. The link was not copied whole, for example.
        2 InvitationUnknown,
        /// Somebody has opened an account with it. When that was not the one who was invited, he knows now that somebody else had his link.
        3 InvitationUsed,
        /// Its last day is over, or the key that signed it counts no more. The one who sent it can make another one.
        4 InvitationOver,
        /// The account is one of this kind, and the first entry has softer rules than such an account begins with. The app draws the account again with
        /// this kind. Example: the operator invited a company, and the app drew the account of a private person, where one administrator is enough and
        /// files may leave the company.
        5 SofterRules { kind: AccountKind },
    }
}

header! {
    Forbidden {
        1 must why: WhyForbidden,
    }
}

header! {
    /// The verb is one of the protocol, and this node does not do it.
    UnsupportedVerb {}
}

choice! {
    /// Why a question is no question. It is a fault of the program that asked, so this is for its log.
    #[derive(Copy)]
    WhyBad {
        1 TooLong,
        2 CutOff,
        3 MoreBytes,
        4 Spelling,
        5 UnknownKey,
        6 Missing,
        7 OtherKind,
        8 OverLimit,
        9 UnknownWord,
        10 NotAllowed,
        11 Flags,
        /// There is a body where none belongs, or none where one belongs, or its hash is not the one of the header.
        12 Body,
        /// It came before `hello`, or `hello` came twice.
        13 Order,
        /// A wrap of the key `epoch` in a change of the team or of a space does not hold, for example because another device signed it. The same bytes
        /// would not hold a second time, so nobody sends them again. In `keys_add` each wrap has its own outcome, [`crate::verbs::WrapAdded::Unsound`].
        14 Wrap { epoch: Epoch, why: WhyUnsound },
    }
}

header! {
    BadRequest {
        1 must why: WhyBad,
    }
}

words! {
    /// Why bytes are no sealed pack. The words are those of `azlin_content::pack::NotSealed`.
    WhyNotSealed {
        1 BadMagic,
        2 OtherVersion,
        3 BadClass,
        4 Sizes,
        5 NotRandom,
        6 TooShort,
    }
}

impl From<PackNotSealed> for WhyNotSealed {
    fn from(why: PackNotSealed) -> WhyNotSealed {
        match why {
            PackNotSealed::BadMagic => WhyNotSealed::BadMagic,
            PackNotSealed::UnsupportedVersion(_) => WhyNotSealed::OtherVersion,
            PackNotSealed::BadClass(_) => WhyNotSealed::BadClass,
            PackNotSealed::SizesInconsistent => WhyNotSealed::Sizes,
            PackNotSealed::NotRandom => WhyNotSealed::NotRandom,
            PackNotSealed::TooShort => WhyNotSealed::TooShort,
        }
    }
}

header! {
    NotSealed {
        1 must why: WhyNotSealed,
    }
}

words! {
    /// Who was taken out. A single credential is never on this list: it ends after some hours, or with its device.
    WhatRevoked {
        1 Device,
        2 Member,
        3 Account,
    }
}

words! {
    /// Whether the proof stands behind a `revoked`.
    ProofSent {
        /// The body is a [`crate::verbs::RightProof`].
        1 Follows,
        /// There is no body. The server cannot show the entry now, or nobody signed one, because the operator closed the account.
        2 NotHere,
    }
}

header! {
    /// The device stops asking this server. It does what the signed entry in the proof says, and only when the proof is right. Without one it keeps
    /// everything that it has, closed, because a server alone could say this about anybody.
    Revoked {
        1 must what: WhatRevoked,
        2 must proof: ProofSent,
    }
}

words! {
    /// The line of a plan that is used up.
    QuotaLine {
        /// The bytes of all objects of the account.
        1 Storage,
        /// The bytes of its logs that no checkpoint has replaced yet. The devices write one, then there is room again.
        2 Logs,
        /// What one person has in the logs of the account. Others still have room there. Old records in a pack make room again.
        3 LogsOfOne,
        /// The spaces that were made in the account. An archived one counts too, because the list of its members stays.
        4 Spaces,
        /// The spaces that one person has made in the account. The others can still make some.
        5 SpacesOfOne,
    }
}

header! {
    QuotaExceeded {
        1 must line: QuotaLine,
        2 must used: Amount,
        3 must limit: Amount,
    }
}

header! {
    Locked {
        1 must held: Held,
    }
}

header! {
    ClientTooOld {
        1 must smallest: ClientVersion,
    }
}

macro_rules! refusals {
    ($($(#[$note:meta])* $status:ident,)+) => {
        /// Why a node did not do what it was asked: one case for each status that is not `ok`. What a client does with it says
        /// `Status::class`.
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub enum Refusal {
            $($(#[$note])* $status($status),)+
        }

        impl Refusal {
            #[must_use]
            pub const fn status(&self) -> Status {
                match self {
                    $(Refusal::$status(_) => Status::$status,)+
                }
            }

            /// The bytes of the header.
            ///
            /// # Errors
            ///
            /// See [`Header::encode`].
            pub fn encode(&self) -> Result<Vec<u8>, NotWritten> {
                match self {
                    $(Refusal::$status(header) => header.encode(),)+
                }
            }

            pub(crate) fn read(status: Status, header: &[u8]) -> Result<Refusal, Bad> {
                match status {
                    Status::Ok => Err(Bad::NoRefusal),
                    $(Status::$status => $status::decode(header).map(Refusal::$status),)+
                }
            }

            /// The most bytes that the header of this status can have. Nothing for `ok`, whose header belongs to the verb.
            #[must_use]
            pub const fn header_most(status: Status) -> Option<u64> {
                match status {
                    Status::Ok => None,
                    $(Status::$status => Some($status::MOST),)+
                }
            }
        }

        $(impl From<$status> for Refusal {
            fn from(header: $status) -> Refusal {
                Refusal::$status(header)
            }
        }

        const _: () = assert!($status::MOST <= REQUEST_HEADER_MAX_BYTES, "a header that no frame can carry");)+
    };
}

refusals! {
    Conflict,
    MapStale,
    Overloaded,
    Lagging,
    RetryAfter,
    NotReady,
    NotFound,
    Forbidden,
    UnsupportedVerb,
    BadRequest,
    NotSealed,
    Revoked,
    QuotaExceeded,
    Locked,
    ClientTooOld,
}

impl Refusal {
    /// A refusal as a server sent it. It is told like everything else: "your device was removed" counts with its proof and not before.
    ///
    /// # Errors
    ///
    /// The header is not the one of this status, or the status is `ok`.
    pub fn decode(status: Status, header: &[u8]) -> Result<Claimed<Refusal>, Bad> {
        Refusal::read(status, header).map(Claimed::of)
    }

    /// The body behind this refusal.
    pub const fn body(&self) -> BodyLength {
        match self {
            Refusal::Conflict(Conflict { with }) => match with {
                Lost::Head { head } => head.body(),
                Lost::Ends => BodyLength::UpTo(LogNames::MOST),
                Lost::NoObject
                | Lost::KeyEpoch { .. }
                | Lost::Entry { .. }
                | Lost::Restore { .. }
                | Lost::OtherBytes { .. }
                | Lost::Right { .. }
                | Lost::Link { .. }
                | Lost::NoWrap { .. } => BodyLength::None,
            },
            Refusal::NotFound(NotFound { what }) => match what {
                Missing::Object => BodyLength::UpTo(ObjectNames::MOST),
                Missing::Space
                | Missing::Upload
                | Missing::Link
                | Missing::Request
                | Missing::Person
                | Missing::Group
                | Missing::Log
                | Missing::Restore
                | Missing::Head => BodyLength::None,
            },
            Refusal::Forbidden(Forbidden { why }) => match why {
                WhyForbidden::Refresh => BodyLength::UpTo(REFRESH_ANSWER_MOST),
                WhyForbidden::Ended { .. } => BodyLength::UpTo(PROOF_MOST),
                WhyForbidden::Stranger
                | WhyForbidden::Role
                | WhyForbidden::Operator
                | WhyForbidden::NotProven
                | WhyForbidden::Expired
                | WhyForbidden::Unpaid
                | WhyForbidden::ReadOnly
                | WhyForbidden::Quorum
                | WhyForbidden::EntrySignature
                | WhyForbidden::Policy
                | WhyForbidden::Plan
                | WhyForbidden::NoPerson
                | WhyForbidden::NotYet
                | WhyForbidden::NewAccount { .. }
                | WhyForbidden::NewerThanThis { .. } => BodyLength::None,
            },
            Refusal::Revoked(Revoked { proof, .. }) => match proof {
                ProofSent::Follows => BodyLength::UpTo(PROOF_MOST),
                ProofSent::NotHere => BodyLength::None,
            },
            Refusal::MapStale(_)
            | Refusal::Overloaded(_)
            | Refusal::Lagging(_)
            | Refusal::RetryAfter(_)
            | Refusal::NotReady(_)
            | Refusal::UnsupportedVerb(_)
            | Refusal::BadRequest(_)
            | Refusal::NotSealed(_)
            | Refusal::QuotaExceeded(_)
            | Refusal::Locked(_)
            | Refusal::ClientTooOld(_) => BodyLength::None,
        }
    }
}

/// What a node answers to bytes that are no question.
impl From<Bad> for Refusal {
    fn from(bad: Bad) -> Refusal {
        let why = match bad {
            Bad::TooLong { .. } => WhyBad::TooLong,
            Bad::CutOff => WhyBad::CutOff,
            Bad::MoreBytes => WhyBad::MoreBytes,
            Bad::Spelling => WhyBad::Spelling,
            Bad::UnknownKey { .. } => WhyBad::UnknownKey,
            Bad::Missing { .. } => WhyBad::Missing,
            Bad::OtherKind { .. } => WhyBad::OtherKind,
            Bad::OverLimit { .. } => WhyBad::OverLimit,
            Bad::UnknownWord { .. } => WhyBad::UnknownWord,
            Bad::NotAllowed { .. } | Bad::NoRefusal => WhyBad::NotAllowed,
            Bad::Flags => WhyBad::Flags,
            Bad::Body => WhyBad::Body,
        };
        BadRequest { why }.into()
    }
}

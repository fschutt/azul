//! The refusals: for each status that is not `ok` the fields with which the other side can do something.

use azlin_content::pack::NotSealed as PackNotSealed;
use azlin_contract::native::{Status, REQUEST_HEADER_MAX_BYTES};
use azlin_regbase::ClientVersion;
use azlin_seams::{ChainSeq, Epoch, Hash48, RestoreEpoch};

use crate::{
    bad::{Bad, NotWritten},
    body::BodyLength,
    head::Header,
    ids::{MapEpoch, NodeId, ObjectVersion},
    limits::{OTHERS_MOST, REFRESH_ANSWER_MOST},
    values::{Amount, List, Wait},
    verbs::{data::Held, space::HeadNow},
};

choice! {
    /// What another device did first.
    #[derive(Copy)]
    Lost {
        /// The head that is there, as `head_get` answers it and with the same body, so the client can merge without another question. It is `Never`
        /// when the question expected a head and the space has none.
        1 Head { head: HeadNow },
        /// The object has this version.
        2 Version { version: ObjectVersion },
        /// The question expected a version, and there is no such object.
        3 NoObject,
        /// The space has another key by now, because a member was removed. This one counts. The device seals its entry with it and tries again.
        4 KeyEpoch { epoch: Epoch },
        /// The signed log has this entry as its newest, so the one that was sent does not follow it. Whoever lost the answer to his own entry finds
        /// it again by this hash.
        5 Entry { seq: ChainSeq, hash: Hash48 },
        /// The storage has another restore with this number, or the number is not the next one. This is the number of the newest restore, so `azctl`
        /// makes the record again with the one after it.
        6 Restore { newest: RestoreEpoch },
    }
}

header! {
    Conflict {
        1 must with: Lost,
    }
}

header! {
    /// The client chose this node by an old map.
    MapStale {
        /// The map that this node goes by.
        1 must epoch: MapEpoch,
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
        /// The client asked too many questions in a short time.
        2 Questions,
        /// The node cannot read or write what it needs now, for example because a disk failed or the answer to a write got lost inside the group.
        /// Nothing is known about the object, in particular not that it is missing. A write may still have happened: whoever asks again learns it.
        3 Node,
        /// Too few servers of the group are there, or none leads it, for example because they choose a new leader. Nothing of this question was done:
        /// whoever asks again later loses nothing. A node says this only when it knows it. When a write may have happened, it says `Node`.
        /// It speaks of this question only. When the one before it got no answer, that one may still have been done. Example: a `pack_commit` gets no
        /// answer, the client asks again and hears `TooFew`. Then it does not say "nothing was done", because the first one may have landed.
        4 TooFew,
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
    NotFound {
        1 must what: Missing,
    }
}

words! {
    WhyForbidden {
        /// Only a device with a credential may ask this.
        1 Stranger,
        /// The credential is good, and its role may not do this. A reader wants to write, for example.
        2 Role,
        /// Only the operator of the cluster may ask this.
        3 Operator,
        /// The answer to `session_refresh`. The body is an `azlin_creds::RefreshAnswerWire`, and its `reason` says why.
        4 Refresh,
        /// The credential or a signature in `hello` does not verify, or it is for another connection.
        5 NotProven,
        /// The credential ran out. A `session_refresh` helps.
        6 Expired,
        /// The paid period of the account is over. It can be read, and its owner can still delete.
        7 Unpaid,
        /// The account takes no writes for another reason: its operator holds it, its recovery code was used, or it is being closed.
        8 ReadOnly,
        /// The device had a right in this space, and it has ended. It tries nothing again, and the files stay on the device.
        9 Ended,
        /// The entry of a signed log needs the signatures of more people.
        10 Quorum,
        /// A signature of the entry does not verify, or its signer is no active device.
        11 EntrySignature,
        /// The policy of the account or of a group does not allow it.
        12 Policy,
        /// The plan of the account does not have it.
        13 Plan,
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

words! {
    /// Why a question is no question. It is a fault of the program that asked, so this is for its log.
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
    /// What was taken back.
    WhatRevoked {
        1 Credential,
        2 Device,
        3 Member,
        4 Account,
    }
}

header! {
    /// The device stops and its user signs in again.
    Revoked {
        1 must what: WhatRevoked,
    }
}

words! {
    /// The line of a plan that is used up.
    QuotaLine {
        /// The bytes of all objects of the account.
        1 Storage,
        /// The bytes of its logs that no checkpoint has replaced yet. The devices write one, then there is room again.
        2 Logs,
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

            /// # Errors
            ///
            /// The header is not the one of this status, or the status is `ok`.
            pub fn decode(status: Status, header: &[u8]) -> Result<Refusal, Bad> {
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
    /// The body behind this refusal. Two have one: the head that is there, and the refused refresh.
    pub const fn body(&self) -> BodyLength {
        match self {
            Refusal::Conflict(Conflict {
                with: Lost::Head { head },
            }) => head.body(),
            Refusal::Forbidden(Forbidden {
                why: WhyForbidden::Refresh,
            }) => BodyLength::UpTo(REFRESH_ANSWER_MOST),
            _ => BodyLength::None,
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

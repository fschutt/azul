//! From the first bytes of a stream to a question, and from an answer back to bytes.
//!
//! A node reads a stream like this:
//!
//! 1. eight bytes, `RequestPrefix::parse`;
//! 2. [`room`] says how many bytes the header has, or refuses it. Only now the node takes memory for it;
//! 3. [`Question::decode`] with these bytes;
//! 4. [`Question::body`] says how long the body may be.
//!
//! A client reads the answer in the same steps, with [`Answered`].

use azlin_contract::native::{
    RequestPrefix, ResponsePrefix, Status, Verb, FLAG_IDEMPOTENT, REQUEST_HEADER_MAX_BYTES,
};

use crate::{
    bad::{Bad, NotWritten},
    body::{within, BodyLength},
    head::Header,
    refuse::Refusal,
    verbs::*,
};

/// A question: the header behind a verb.
pub trait Ask: Header {
    const VERB: Verb;
    type Answer: Answer;

    /// What a client writes on a new stream before the body: the prefix and the header.
    ///
    /// # Errors
    ///
    /// Fields that contradict each other.
    fn start(&self) -> Result<Vec<u8>, NotWritten> {
        let header = written_question(self)?;
        let prefix = RequestPrefix {
            verb: Self::VERB,
            flags: flags_of(Self::VERB),
            header_len: length_of(&header)?,
        };
        Ok(framed(&prefix.to_bytes(), &header))
    }

    fn body(&self) -> BodyLength {
        BodyLength::None
    }

    /// What one field says about another.
    ///
    /// # Errors
    ///
    /// Two fields that contradict each other: a pack whose id does not belong to its hash.
    fn check(&self) -> Result<(), Bad> {
        Ok(())
    }
}

/// The answer `ok` to a question.
pub trait Answer: Header {
    fn body(&self) -> BodyLength {
        BodyLength::None
    }

    /// See [`Ask::check`].
    ///
    /// # Errors
    ///
    /// Two fields that contradict each other.
    fn check(&self) -> Result<(), Bad> {
        Ok(())
    }
}

/// The flags of a verb that is not sent before the handshake is over. The bit "idempotent" says what the contract says about the verb, so a
/// client cannot call a `head_set` harmless.
fn flags_of(verb: Verb) -> u16 {
    if verb.repeats_without_reading() {
        FLAG_IDEMPOTENT
    } else {
        0
    }
}

fn written_question<Q: Ask>(question: &Q) -> Result<Vec<u8>, NotWritten> {
    question.check()?;
    question.encode()
}

fn read_question<Q: Ask>(header: &[u8]) -> Result<Q, Bad> {
    let question = Q::decode(header)?;
    question.check()?;
    Ok(question)
}

/// Joins the fixed part of a frame and a header. A header that has more bytes than a `u32` can say does not come out of this crate.
fn framed(prefix: &[u8], header: &[u8]) -> Vec<u8> {
    [prefix, header].concat()
}

fn length_of(header: &[u8]) -> Result<u32, NotWritten> {
    u32::try_from(header.len()).map_err(|_| {
        NotWritten::Bad(Bad::TooLong {
            bytes: header.len() as u64,
            most: REQUEST_HEADER_MAX_BYTES,
        })
    })
}

macro_rules! questions {
    ($($verb:ident -> $answer:ident,)+) => {
        /// A question, whichever verb it has.
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub enum Question {
            $($verb($verb),)+
        }

        impl Question {
            #[must_use]
            pub const fn verb(&self) -> Verb {
                match self {
                    $(Question::$verb(_) => Verb::$verb,)+
                }
            }

            /// # Errors
            ///
            /// Bytes that are not the header of this verb.
            pub fn decode(verb: Verb, header: &[u8]) -> Result<Question, Bad> {
                match verb {
                    $(Verb::$verb => read_question::<$verb>(header).map(Question::$verb),)+
                }
            }

            /// The bytes of the header.
            ///
            /// # Errors
            ///
            /// Fields that contradict each other.
            pub fn encode(&self) -> Result<Vec<u8>, NotWritten> {
                match self {
                    $(Question::$verb(question) => written_question(question),)+
                }
            }

            /// See [`Ask::start`].
            ///
            /// # Errors
            ///
            /// Fields that contradict each other.
            pub fn start(&self) -> Result<Vec<u8>, NotWritten> {
                match self {
                    $(Question::$verb(question) => question.start(),)+
                }
            }

            pub fn body(&self) -> BodyLength {
                match self {
                    $(Question::$verb(question) => Ask::body(question),)+
                }
            }
        }

        /// The most bytes that the header of a question with this verb can have.
        #[must_use]
        pub const fn header_most(verb: Verb) -> u64 {
            match verb {
                $(Verb::$verb => <$verb as Header>::MOST,)+
            }
        }

        $(impl From<$verb> for Question {
            fn from(question: $verb) -> Question {
                Question::$verb(question)
            }
        }

        const _: () = {
            // The answer of this name is the answer of this question.
            const fn same<Q: Ask<Answer = A>, A: Answer>() {}
            same::<$verb, $answer>();
            assert!(<$verb as Ask>::VERB as u16 == Verb::$verb as u16, "a question with the verb of another");
            assert!(<$verb as Header>::MOST <= REQUEST_HEADER_MAX_BYTES, "a header that no frame can carry");
            assert!(<$answer as Header>::MOST <= REQUEST_HEADER_MAX_BYTES, "a header that no frame can carry");
        };)+
    };
}

questions! {
    Hello -> HelloAnswer,
    Ping -> PingAnswer,
    MapGet -> MapGetAnswer,
    PriceList -> PriceListAnswer,
    SessionRefresh -> SessionRefreshAnswer,
    Watch -> WatchAnswer,
    AccountLockdown -> AccountLockdownAnswer,
    DeviceEnrollBegin -> DeviceEnrollBeginAnswer,
    DeviceEnrollFinish -> DeviceEnrollFinishAnswer,
    DeviceRemove -> DeviceRemoveAnswer,
    MemberAssert -> MemberAssertAnswer,
    PushRegister -> PushRegisterAnswer,
    PackPut -> PackPutAnswer,
    ShardPut -> ShardPutAnswer,
    ShardForward -> ShardForwardAnswer,
    PackCommit -> PackCommitAnswer,
    ObjectGet -> ObjectGetAnswer,
    ObjectLocate -> ObjectLocateAnswer,
    ObjectDelete -> ObjectDeleteAnswer,
    PackCancel -> PackCancelAnswer,
    ObjectList -> ObjectListAnswer,
    HeadGet -> HeadGetAnswer,
    HeadSet -> HeadSetAnswer,
    HeadList -> HeadListAnswer,
    RestoreAsOf -> RestoreAsOfAnswer,
    SpaceKeyGet -> SpaceKeyGetAnswer,
    SpaceCreate -> EntryAdded,
    SpaceKeyRotate -> EntryAdded,
    LogAppend -> LogAppendAnswer,
    LogGet -> LogGetAnswer,
    RetentionSet -> RetentionSetAnswer,
    SpaceChainGet -> EntriesAnswer,
    SpaceHistorySet -> EntryAdded,
    LinkCreate -> LinkCreateAnswer,
    LinkUpdate -> LinkUpdateAnswer,
    LinkRevoke -> LinkRevokeAnswer,
    LinkList -> LinkListAnswer,
    LinkResolve -> LinkResolveAnswer,
    LinkLogin -> LinkLoginAnswer,
    GrantSet -> EntryAdded,
    GrantRevoke -> EntryAdded,
    RequestCreate -> RequestCreateAnswer,
    RequestUpload -> RequestUploadAnswer,
    RequestRevoke -> RequestRevokeAnswer,
    InboxList -> InboxListAnswer,
    TeamLogAppend -> EntryAdded,
    TeamLogGet -> EntriesAnswer,
    EntitlementPut -> EntitlementPutAnswer,
    AuditGet -> AuditGetAnswer,
    MemberGet -> MemberGetAnswer,
    ObjectVerify -> ObjectVerifyAnswer,
    LockSet -> LockSetAnswer,
    LockGet -> LockGetAnswer,
    HoldSet -> HoldSetAnswer,
    ReplicateStream -> ReplicateStreamAnswer,
    ReplicaStatus -> ReplicaStatusAnswer,
    SpacePromote -> SpacePromoteAnswer,
}

/// How many bytes to read for the header behind `prefix`.
///
/// # Errors
///
/// The flags are not those of the verb, or the prefix says a longer header than the fields of the verb can have. The flag for data before the end of
/// the handshake is refused on every verb: such data would go out before the node has proven who it is.
pub fn room(prefix: &RequestPrefix) -> Result<usize, Bad> {
    if prefix.flags != flags_of(prefix.verb) {
        return Err(Bad::Flags);
    }
    within(prefix.header_len, header_most(prefix.verb))
}

/// What a node said to a question: it did it, or it refused.
///
/// `Answered<PackPutAnswer>` is the answer to a [`PackPut`].
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answered<A> {
    Done(A),
    Refused(Refusal),
}

impl<A: Answer> Answered<A> {
    /// How many bytes to read for the header behind `prefix`.
    ///
    /// # Errors
    ///
    /// It says a longer header than the fields of this status can have.
    pub fn room(prefix: &ResponsePrefix) -> Result<usize, Bad> {
        within(
            prefix.header_len,
            Refusal::header_most(prefix.status).unwrap_or(A::MOST),
        )
    }

    /// # Errors
    ///
    /// The header is not the one of this status. The node is broken then, or no node.
    pub fn decode(status: Status, header: &[u8]) -> Result<Answered<A>, Bad> {
        if status != Status::Ok {
            return Refusal::decode(status, header).map(Answered::Refused);
        }
        let answer = A::decode(header)?;
        answer.check()?;
        Ok(Answered::Done(answer))
    }

    pub fn body(&self) -> BodyLength {
        match self {
            Answered::Done(answer) => answer.body(),
            Answered::Refused(refusal) => refusal.body(),
        }
    }

    #[must_use]
    pub const fn status(&self) -> Status {
        match self {
            Answered::Done(_) => Status::Ok,
            Answered::Refused(refusal) => refusal.status(),
        }
    }

    /// What a node writes on the stream before the body: the prefix and the header.
    ///
    /// # Errors
    ///
    /// Fields that contradict each other.
    pub fn start(&self) -> Result<Vec<u8>, NotWritten> {
        let header = match self {
            Answered::Done(answer) => {
                answer.check()?;
                answer.encode()?
            }
            Answered::Refused(refusal) => refusal.encode()?,
        };
        let prefix = ResponsePrefix {
            status: self.status(),
            header_len: length_of(&header)?,
        };
        Ok(framed(&prefix.to_bytes(), &header))
    }
}

impl<A> From<Refusal> for Answered<A> {
    fn from(refusal: Refusal) -> Answered<A> {
        Answered::Refused(refusal)
    }
}

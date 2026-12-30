//! From the first bytes of a stream to a question, and from an answer back to bytes.
//!
//! A node reads a stream like this:
//!
//! 1. eight bytes, `RequestPrefix::parse`;
//! 2. [`room`] says how many bytes the header has, or refuses it. Only now the node takes memory for it;
//! 3. [`Question::decode`] with these bytes;
//! 4. [`Question::right`] says what somebody needs for this question. The node refuses it here, before it reads the body;
//! 5. [`Question::body`] says how long the body may be.
//!
//! A client reads the answer in the same steps, with [`Answered`]. What it gets is [`Claimed`]: a server said it, and nobody has proven it.

use azlin_contract::native::{
    RequestPrefix, ResponsePrefix, Right, Status, Verb, REQUEST_HEADER_MAX_BYTES,
};

use crate::{
    bad::{Bad, NotWritten},
    body::{within, BodyLength},
    claimed::Claimed,
    head::Header,
    refuse::Refusal,
    verbs::*,
};

/// A question: the header behind a verb.
pub trait Ask: Header {
    const VERB: Verb;
    type Answer: Answer;

    /// What somebody needs to ask this. There is no default, so a new verb does not compile before somebody has thought about it. Where it depends on a
    /// field, such as the log of `log_get`, the header has this field.
    fn right(&self) -> Right;

    /// What a client writes on a new stream before the body: the prefix and the header.
    ///
    /// # Errors
    ///
    /// Fields that contradict each other.
    fn start(&self) -> Result<Vec<u8>, NotWritten> {
        let header = written_question(self)?;
        let prefix = RequestPrefix {
            verb: Self::VERB,
            // The one flag that the frame knows, data before the end of the handshake, is refused for every verb ([`room`]).
            flags: 0,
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

            /// See [`Ask::right`].
            #[must_use]
            pub fn right(&self) -> Right {
                match self {
                    $(Question::$verb(question) => Ask::right(question),)+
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
    DeviceEnrollBegin -> DeviceEnrollBeginAnswer,
    DeviceRemove -> EntryAdded,
    MemberAssert -> MemberAssertAnswer,
    PushRegister -> PushRegisterAnswer,
    NodeOrder -> NodeOrderAnswer,
    RestoreGet -> RestoreGetAnswer,
    PackPut -> PackPutAnswer,
    ShardPut -> ShardPutAnswer,
    ShardForward -> ShardForwardAnswer,
    PackCommit -> PackCommitAnswer,
    ObjectGet -> ObjectGetAnswer,
    ObjectLocate -> ObjectLocateAnswer,
    ObjectDelete -> ObjectDeleteAnswer,
    PackCancel -> PackCancelAnswer,
    ObjectList -> ObjectListAnswer,
    ObjectRestore -> ObjectRestoreAnswer,
    HeadGet -> HeadGetAnswer,
    HeadSet -> HeadSetAnswer,
    HeadList -> HeadListAnswer,
    RestoreAsOf -> RestoreAsOfAnswer,
    SpaceKeyGet -> SpaceKeyGetAnswer,
    SpaceCreate -> EntryAdded,
    SpaceKeyRotate -> EntryAdded,
    LogAppend -> LogAppendAnswer,
    LogGet -> LogGetAnswer,
    RetentionSet -> EntryAdded,
    SpaceChainGet -> SpaceChainGetAnswer,
    SpaceHistorySet -> EntryAdded,
    KeysAdd -> KeysAddAnswer,
    SpaceList -> SpaceListAnswer,
    LinkCreate -> LinkCreateAnswer,
    LinkUpdate -> LinkUpdateAnswer,
    LinkRevoke -> LinkRevokeAnswer,
    LinkList -> LinkListAnswer,
    LinkResolve -> LinkResolveAnswer,
    LinkLogin -> LinkLoginAnswer,
    GrantSet -> EntryAdded,
    GrantRevoke -> EntryAdded,
    RequestCreate -> EntryAdded,
    RequestUpload -> RequestUploadAnswer,
    RequestRevoke -> EntryAdded,
    InboxList -> InboxListAnswer,
    TeamLogAppend -> EntryAdded,
    TeamLogGet -> TeamLogGetAnswer,
    EntitlementPut -> EntitlementPutAnswer,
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
/// There is a flag, or the prefix says a longer header than the fields of the verb can have. The flag for data before the end of the handshake is refused on
/// every verb: such data would go out before the node has proven who it is.
pub fn room(prefix: &RequestPrefix) -> Result<usize, Bad> {
    if prefix.flags != 0 {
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
    pub fn decode(status: Status, header: &[u8]) -> Result<Claimed<Answered<A>>, Bad> {
        if status != Status::Ok {
            let refusal = Refusal::read(status, header)?;
            return Ok(Claimed::of(Answered::Refused(refusal)));
        }
        let answer = A::decode(header)?;
        answer.check()?;
        Ok(Claimed::of(Answered::Done(answer)))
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

impl<A: Answer> Claimed<Answered<A>> {
    /// How long the body is that follows.
    #[must_use]
    pub fn body(&self) -> BodyLength {
        self.to_ask_next().body()
    }

    #[must_use]
    pub const fn status(&self) -> Status {
        self.to_ask_next().status()
    }

    /// Whether the node says that it did it.
    ///
    /// # Errors
    ///
    /// Its refusal, which is only told as well.
    pub fn done(self) -> Result<Claimed<A>, Claimed<Refusal>> {
        match self.to_check() {
            Answered::Done(answer) => Ok(Claimed::of(answer)),
            Answered::Refused(refusal) => Err(Claimed::of(refusal)),
        }
    }
}

impl<A> From<Refusal> for Answered<A> {
    fn from(refusal: Refusal) -> Answered<A> {
        Answered::Refused(refusal)
    }
}

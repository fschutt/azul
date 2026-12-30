//! The protocol `azlin/1` over QUIC, as tables (planning/architecture.md 2.5): the verbs and their numbers,
//! the status codes and their classes, the limits, the flag bits and the frame layouts.
//!
//! Build unit S5, "Contract 4 first": these are the plan's own tables as constants, so that the node (S6),
//! the client library, the apps and the tests all read one thing. azlin-proto's `contract4` tests parse
//! `planning/architecture.md` and fail when a row of its tables and a constant here differ; the golden
//! tables in `fixtures/c4/native_protocol.json` are written from these constants.
//!
//! The plan lists the verbs "per range" and the statuses by name; the numbers follow two rules that the drift
//! register records (X-DELTA-W1S5-1 and -2) and the doc tests hold to the plan's tables:
//!
//! - a **verb number** is `(range << 8) | position`, the position counted from 1 in the range's row of the
//!   verb table (0 is never a verb, so an all-zero frame is no verb);
//! - a **status number** is the status's position in the status table, counted from 0 (`ok`) in reading order.
//!
//! Both are append-only: a row added in the middle of a table renumbers the rows after it, and the doc tests
//! fail until the numbers are renumbered on purpose.

// ---- verbs --------------------------------------------------------------------------------------

/// The range of a verb: the high byte of its number (2.5 "Verbs").
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum VerbRange {
    Session = 0x00,
    Data = 0x01,
    Space = 0x02,
    Sharing = 0x03,
    Team = 0x04,
    Durability = 0x05,
    Region = 0x07,
}

/// 0x06 is reserved: no verb has it, and a frame with it answers `unsupported_verb`.
pub const RESERVED_RANGE: u8 = 0x06;

impl VerbRange {
    pub const ALL: &'static [VerbRange] = &[
        VerbRange::Session,
        VerbRange::Data,
        VerbRange::Space,
        VerbRange::Sharing,
        VerbRange::Team,
        VerbRange::Durability,
        VerbRange::Region,
    ];

    #[must_use]
    pub const fn number(self) -> u8 {
        self as u8
    }

    /// The word the plan's table gives the range (`0x01 data`).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            VerbRange::Session => "session",
            VerbRange::Data => "data",
            VerbRange::Space => "space",
            VerbRange::Sharing => "sharing",
            VerbRange::Team => "team",
            VerbRange::Durability => "durability",
            VerbRange::Region => "region",
        }
    }
}

macro_rules! verbs {
    ($($variant:ident = $num:literal, $name:literal, $range:ident;)+) => {
        /// A verb of `azlin/1`: the only verb table (2.5). A number is its range and its position in the
        /// range's row, so a number is part of the contract.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[repr(u16)]
        pub enum Verb {
            $($variant = $num,)+
        }

        impl Verb {
            /// Every verb, in the plan's table order.
            pub const ALL: &'static [Verb] = &[$(Verb::$variant,)+];

            #[must_use]
            pub const fn number(self) -> u16 {
                self as u16
            }

            /// The name the plan writes in backticks.
            #[must_use]
            pub const fn name(self) -> &'static str {
                match self {
                    $(Verb::$variant => $name,)+
                }
            }

            #[must_use]
            pub const fn range(self) -> VerbRange {
                match self {
                    $(Verb::$variant => VerbRange::$range,)+
                }
            }

            /// The verb with this number, if there is one: 0x06xx, position 0 and anything past a row's end
            /// are none (a node answers `unsupported_verb`).
            #[must_use]
            pub fn from_number(n: u16) -> Option<Verb> {
                match n {
                    $($num => Some(Verb::$variant),)+
                    _ => None,
                }
            }

            #[must_use]
            pub fn from_name(name: &str) -> Option<Verb> {
                match name {
                    $($name => Some(Verb::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

verbs! {
    Hello = 0x0001, "hello", Session;
    Ping = 0x0002, "ping", Session;
    MapGet = 0x0003, "map_get", Session;
    PriceList = 0x0004, "price_list", Session;
    SessionRefresh = 0x0005, "session_refresh", Session;
    Watch = 0x0006, "watch", Session;
    AccountLockdown = 0x0007, "account_lockdown", Session;
    DeviceEnrollBegin = 0x0008, "device_enroll_begin", Session;
    DeviceEnrollFinish = 0x0009, "device_enroll_finish", Session;
    DeviceRemove = 0x000a, "device_remove", Session;
    MemberAssert = 0x000b, "member_assert", Session;
    PushRegister = 0x000c, "push_register", Session;
    PackPut = 0x0101, "pack_put", Data;
    ShardPut = 0x0102, "shard_put", Data;
    ShardForward = 0x0103, "shard_forward", Data;
    PackCommit = 0x0104, "pack_commit", Data;
    ObjectGet = 0x0105, "object_get", Data;
    ObjectLocate = 0x0106, "object_locate", Data;
    ObjectDelete = 0x0107, "object_delete", Data;
    PackCancel = 0x0108, "pack_cancel", Data;
    ObjectList = 0x0109, "object_list", Data;
    HeadGet = 0x0201, "head_get", Space;
    HeadSet = 0x0202, "head_set", Space;
    HeadList = 0x0203, "head_list", Space;
    RestoreAsOf = 0x0204, "restore_as_of", Space;
    SpaceKeyGet = 0x0205, "space_key_get", Space;
    SpaceCreate = 0x0206, "space_create", Space;
    SpaceKeyRotate = 0x0207, "space_key_rotate", Space;
    LogAppend = 0x0208, "log_append", Space;
    LogGet = 0x0209, "log_get", Space;
    RetentionSet = 0x020a, "retention_set", Space;
    SpaceChainGet = 0x020b, "space_chain_get", Space;
    SpaceHistorySet = 0x020c, "space_history_set", Space;
    LinkCreate = 0x0301, "link_create", Sharing;
    LinkUpdate = 0x0302, "link_update", Sharing;
    LinkRevoke = 0x0303, "link_revoke", Sharing;
    LinkList = 0x0304, "link_list", Sharing;
    LinkResolve = 0x0305, "link_resolve", Sharing;
    LinkLogin = 0x0306, "link_login", Sharing;
    GrantSet = 0x0307, "grant_set", Sharing;
    GrantRevoke = 0x0308, "grant_revoke", Sharing;
    RequestCreate = 0x0309, "request_create", Sharing;
    RequestUpload = 0x030a, "request_upload", Sharing;
    RequestRevoke = 0x030b, "request_revoke", Sharing;
    InboxList = 0x030c, "inbox_list", Sharing;
    TeamLogAppend = 0x0401, "team_log_append", Team;
    TeamLogGet = 0x0402, "team_log_get", Team;
    EntitlementPut = 0x0403, "entitlement_put", Team;
    AuditGet = 0x0404, "audit_get", Team;
    MemberGet = 0x0405, "member_get", Team;
    ObjectVerify = 0x0501, "object_verify", Durability;
    LockSet = 0x0502, "lock_set", Durability;
    LockGet = 0x0503, "lock_get", Durability;
    HoldSet = 0x0504, "hold_set", Durability;
    ReplicateStream = 0x0701, "replicate_stream", Region;
    ReplicaStatus = 0x0702, "replica_status", Region;
    SpacePromote = 0x0703, "space_promote", Region;
}

/// The verbs whose write the client must find out about before it repeats them: a lost connection or a
/// timeout is not `elsewhere` for them (2.5: "For the others (`head_set`, ..) the client first reads
/// whether the write landed"). Each of them would happen twice, or its repeat would be refused with a
/// `conflict` that comes from the client's own write. Example: a second `link_create` makes a second link.
pub const READ_BEFORE_REPEAT: &[Verb] = &[
    Verb::HeadSet,
    Verb::LogAppend,
    Verb::TeamLogAppend,
    Verb::DeviceRemove,
    Verb::SpaceCreate,
    Verb::SpaceKeyRotate,
    Verb::SpaceHistorySet,
    Verb::GrantSet,
    Verb::GrantRevoke,
    Verb::LinkCreate,
    Verb::LinkUpdate,
    Verb::SpacePromote,
];

/// The verbs that may carry the 0-RTT flag: a shard is named by (pack id, position) and verified by its
/// BLAKE3 hash, so a repeated write is harmless (2.5 "Idempotent by construction").
pub const ZERO_RTT_VERBS: &[Verb] = &[Verb::ShardPut];

impl Verb {
    /// Whether a lost connection on this verb may simply be repeated elsewhere without first reading
    /// whether the write landed (2.5).
    #[must_use]
    pub fn repeats_without_reading(self) -> bool {
        !READ_BEFORE_REPEAT.contains(&self)
    }

    /// Whether a question with this verb only reads. When its answer gets lost, the storage is as it was before, so the client
    /// says "no answer" and not "it may have been done". A server may still count the question, for example as a download.
    ///
    /// It is not the opposite of [`READ_BEFORE_REPEAT`]: `pack_commit` may be repeated without a look, and it writes. A verb that
    /// gives out a credential or opens a stream that goes on (`hello`, `link_resolve`, `watch`) is not among those that only read.
    #[must_use]
    pub const fn only_reads(self) -> bool {
        match self {
            Verb::Ping
            | Verb::MapGet
            | Verb::PriceList
            | Verb::ObjectGet
            | Verb::ObjectLocate
            | Verb::ObjectList
            | Verb::HeadGet
            | Verb::HeadList
            | Verb::SpaceKeyGet
            | Verb::LogGet
            | Verb::SpaceChainGet
            | Verb::LinkList
            | Verb::InboxList
            | Verb::TeamLogGet
            | Verb::AuditGet
            | Verb::MemberGet
            | Verb::ObjectVerify
            | Verb::LockGet
            | Verb::ReplicaStatus => true,
            Verb::Hello
            | Verb::SessionRefresh
            | Verb::Watch
            | Verb::AccountLockdown
            | Verb::DeviceEnrollBegin
            | Verb::DeviceEnrollFinish
            | Verb::DeviceRemove
            | Verb::MemberAssert
            | Verb::PushRegister
            | Verb::PackPut
            | Verb::ShardPut
            | Verb::ShardForward
            | Verb::PackCommit
            | Verb::ObjectDelete
            | Verb::PackCancel
            | Verb::HeadSet
            | Verb::RestoreAsOf
            | Verb::SpaceCreate
            | Verb::SpaceKeyRotate
            | Verb::LogAppend
            | Verb::RetentionSet
            | Verb::SpaceHistorySet
            | Verb::LinkCreate
            | Verb::LinkUpdate
            | Verb::LinkRevoke
            | Verb::LinkResolve
            | Verb::LinkLogin
            | Verb::GrantSet
            | Verb::GrantRevoke
            | Verb::RequestCreate
            | Verb::RequestUpload
            | Verb::RequestRevoke
            | Verb::TeamLogAppend
            | Verb::EntitlementPut
            | Verb::LockSet
            | Verb::HoldSet
            | Verb::ReplicateStream
            | Verb::SpacePromote => false,
        }
    }

    /// Whether the 0-RTT flag is allowed on this verb.
    #[must_use]
    pub fn allows_zero_rtt(self) -> bool {
        ZERO_RTT_VERBS.contains(&self)
    }
}

/// What somebody needs before a node looks at the body of his question (2.5 "The rights"). Each question says itself which one it needs,
/// `azlin_wire::question::Ask::right`, so a new verb does not compile before it has one. There is no "none": a question that strangers may ask
/// says [`Right::Anybody`].
///
/// Two verbs with one right are not the same door: [`Right::Signed`] says that the signature in the body decides, and by which table is the
/// matter of the verb.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Right {
    /// Everybody, without a credential too.
    Anybody = 1,
    /// A device or an app, and only about itself, its person and its spaces. Never a link.
    Own = 2,
    /// A device of an active member of the account. No app and no guest of the account: neither of them sees the team log.
    Member = 3,
    /// Whoever reads in this space: a viewer, an editor, a manager, an app with that permission.
    Read = 4,
    /// [`Right::Read`], or a link whose record names exactly this object.
    Open = 5,
    /// Whoever reads and writes in this space: an editor, a manager, an app with both.
    Change = 6,
    /// [`Right::Change`], or a link for its own log of comments.
    Append = 7,
    /// Whoever holds the address of the file request.
    Drop = 8,
    /// A manager of the space, or an app with that permission.
    Manage = 9,
    /// Somebody known sends it, and the signature in the body decides.
    Signed = 10,
    /// Whoever began this upload, with the same device.
    OwnUpload = 11,
    /// A server of this cluster, by its key in the signed map.
    OtherNode = 12,
    /// The payments service or the operator, by a key that the signed map names.
    Service = 13,
    /// Somebody without a credential who names an open invitation, or an account that has no first entry yet. Both are looked up before the
    /// body is read.
    Joining = 14,
    /// Whoever proved a way back into his account, for ten minutes: he reads the team log and sends his new device, and nothing else.
    Recovering = 15,
}

impl Right {
    pub const ALL: &'static [Right] = &[
        Right::Anybody,
        Right::Own,
        Right::Member,
        Right::Read,
        Right::Open,
        Right::Change,
        Right::Append,
        Right::Drop,
        Right::Manage,
        Right::Signed,
        Right::OwnUpload,
        Right::OtherNode,
        Right::Service,
        Right::Joining,
        Right::Recovering,
    ];

    #[must_use]
    pub const fn number(self) -> u8 {
        self as u8
    }

    /// The word that the plan writes in backticks.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Right::Anybody => "Anybody",
            Right::Own => "Own",
            Right::Member => "Member",
            Right::Read => "Read",
            Right::Open => "Open",
            Right::Change => "Change",
            Right::Append => "Append",
            Right::Drop => "Drop",
            Right::Manage => "Manage",
            Right::Signed => "Signed",
            Right::OwnUpload => "OwnUpload",
            Right::OtherNode => "OtherNode",
            Right::Service => "Service",
            Right::Joining => "Joining",
            Right::Recovering => "Recovering",
        }
    }
}

// ---- statuses -----------------------------------------------------------------------------------

text_enum! {
    /// What a client does with an answer (2.5 "Status codes", 1.4 rule 10).
    pub enum StatusClass {
        /// Show the problem, do not repeat.
        Fatal = "fatal",
        /// Repeat at once, after the fix the code names.
        Retry = "retry",
        /// Repeat on another node.
        Elsewhere = "elsewhere",
        /// Repeat after the delay the answer gives.
        After = "after",
    }
}

macro_rules! statuses {
    ($($variant:ident = $num:literal, $name:literal, $class:expr;)+) => {
        /// A status of a response: each has one class (2.5, 1.4 rule 10). The number is the status's
        /// position in the plan's table, from 0.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[repr(u16)]
        pub enum Status {
            $($variant = $num,)+
        }

        impl Status {
            /// Every status, in the plan's table order.
            pub const ALL: &'static [Status] = &[$(Status::$variant,)+];

            #[must_use]
            pub const fn number(self) -> u16 {
                self as u16
            }

            #[must_use]
            pub const fn name(self) -> &'static str {
                match self {
                    $(Status::$variant => $name,)+
                }
            }

            /// The class; none for `ok`.
            #[must_use]
            pub const fn class(self) -> Option<StatusClass> {
                match self {
                    $(Status::$variant => $class,)+
                }
            }

            #[must_use]
            pub fn from_number(n: u16) -> Option<Status> {
                match n {
                    $($num => Some(Status::$variant),)+
                    _ => None,
                }
            }

            #[must_use]
            pub fn from_name(name: &str) -> Option<Status> {
                match name {
                    $($name => Some(Status::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

statuses! {
    Ok = 0, "ok", None;
    Conflict = 1, "conflict", Some(StatusClass::Retry);
    MapStale = 2, "map_stale", Some(StatusClass::Retry);
    Overloaded = 3, "overloaded", Some(StatusClass::Elsewhere);
    Lagging = 4, "lagging", Some(StatusClass::Elsewhere);
    RetryAfter = 5, "retry_after", Some(StatusClass::After);
    NotReady = 6, "not_ready", Some(StatusClass::After);
    NotFound = 7, "not_found", Some(StatusClass::Fatal);
    Forbidden = 8, "forbidden", Some(StatusClass::Fatal);
    UnsupportedVerb = 9, "unsupported_verb", Some(StatusClass::Fatal);
    BadRequest = 10, "bad_request", Some(StatusClass::Fatal);
    NotSealed = 11, "not_sealed", Some(StatusClass::Fatal);
    Revoked = 12, "revoked", Some(StatusClass::Fatal);
    QuotaExceeded = 13, "quota_exceeded", Some(StatusClass::Fatal);
    Locked = 14, "locked", Some(StatusClass::Fatal);
    ClientTooOld = 15, "client_too_old", Some(StatusClass::Fatal);
}

/// "Retries are bounded (five attempts **est.**, with jittered backoff); then the error surfaces" (2.5).
pub const RETRY_ATTEMPTS: u32 = 5;

// ---- framing ------------------------------------------------------------------------------------

/// "request: `u16 verb | u16 flags | u32 header length | header (deterministic CBOR) | body`" (2.5), in
/// big-endian: X-DELTA-W1S5-3 (the plan names no byte order).
pub const REQUEST_LAYOUT: &str =
    "u16 verb | u16 flags | u32 header length | header (deterministic CBOR) | body";
/// "response: `u16 status | u32 header length | header | body`" (2.5).
pub const RESPONSE_LAYOUT: &str = "u16 status | u32 header length | header | body";
/// The fixed part of a request: `u16 verb | u16 flags | u32 header length`.
pub const REQUEST_PREFIX_BYTES: usize = 8;
/// The fixed part of a response: `u16 status | u32 header length`.
pub const RESPONSE_PREFIX_BYTES: usize = 6;
/// "flag bits: idempotent, 0-RTT allowed" (2.5): bit 0.
pub const FLAG_IDEMPOTENT: u16 = 0x0001;
/// Bit 1.
pub const FLAG_ZERO_RTT: u16 = 0x0002;
/// Every other bit is reserved and a frame that sets one is `bad_request`.
pub const FLAGS_KNOWN: u16 = FLAG_IDEMPOTENT | FLAG_ZERO_RTT;

/// Why bytes are not the start of a frame of `azlin/1`, and the status a node answers for it. The header
/// bytes stay opaque at this layer: the fields of each verb are in `azlin-wire`, which refuses a header with a
/// key that the verb does not have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameError {
    /// Fewer bytes than the fixed prefix, or than the prefix says the header has.
    Truncated,
    /// A verb number that is not in the table (the reserved range included): `unsupported_verb`.
    UnknownVerb(u16),
    /// A status number that is not in the table.
    UnknownStatus(u16),
    /// A flag bit the contract does not define.
    ReservedFlags(u16),
    /// The 0-RTT flag on a verb whose repeat is not harmless (2.5: 0-RTT is safe for shard writes).
    ZeroRttNotAllowed(Verb),
    /// A header over the limit (`REQUEST_HEADER_MAX_BYTES`).
    HeaderTooLong(u32),
}

impl FrameError {
    /// The status a node answers for the frame.
    #[must_use]
    pub const fn status(&self) -> Status {
        match self {
            FrameError::UnknownVerb(_) => Status::UnsupportedVerb,
            _ => Status::BadRequest,
        }
    }

    /// The stable name the fixtures record.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            FrameError::Truncated => "truncated",
            FrameError::UnknownVerb(_) => "unknown_verb",
            FrameError::UnknownStatus(_) => "unknown_status",
            FrameError::ReservedFlags(_) => "reserved_flags",
            FrameError::ZeroRttNotAllowed(_) => "zero_rtt_not_allowed",
            FrameError::HeaderTooLong(_) => "header_too_long",
        }
    }
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FrameError::Truncated => f.write_str("the frame ends before its prefix or its header"),
            FrameError::UnknownVerb(n) => write!(f, "verb {n:#06x} is not in the verb table"),
            FrameError::UnknownStatus(n) => write!(f, "status {n} is not in the status table"),
            FrameError::ReservedFlags(n) => write!(f, "flag bits {n:#06x} are reserved"),
            FrameError::ZeroRttNotAllowed(v) => {
                write!(f, "`{}` may not be sent in 0-RTT", v.name())
            }
            FrameError::HeaderTooLong(n) => write!(f, "a header of {n} bytes is over the limit"),
        }
    }
}

impl std::error::Error for FrameError {}

/// The fixed part of a request, `u16 verb | u16 flags | u32 header length`, read first off a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestPrefix {
    pub verb: Verb,
    /// Only the defined bits ([`FLAGS_KNOWN`]).
    pub flags: u16,
    pub header_len: u32,
}

fn be16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*bytes.get(at)?, *bytes.get(at + 1)?]))
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes([
        *bytes.get(at)?,
        *bytes.get(at + 1)?,
        *bytes.get(at + 2)?,
        *bytes.get(at + 3)?,
    ]))
}

fn check_header_len(header_len: u32) -> Result<(), FrameError> {
    if u64::from(header_len) > REQUEST_HEADER_MAX_BYTES {
        Err(FrameError::HeaderTooLong(header_len))
    } else {
        Ok(())
    }
}

impl RequestPrefix {
    /// The prefix of `bytes` (at least [`REQUEST_PREFIX_BYTES`] of them).
    ///
    /// # Errors
    ///
    /// Fewer than eight bytes; a verb not in the table; a reserved flag bit; 0-RTT on a verb that does not
    /// allow it; a header over the limit.
    pub fn parse(bytes: &[u8]) -> Result<RequestPrefix, FrameError> {
        let (Some(verb), Some(flags), Some(header_len)) =
            (be16(bytes, 0), be16(bytes, 2), be32(bytes, 4))
        else {
            return Err(FrameError::Truncated);
        };
        let verb = Verb::from_number(verb).ok_or(FrameError::UnknownVerb(verb))?;
        if flags & !FLAGS_KNOWN != 0 {
            return Err(FrameError::ReservedFlags(flags));
        }
        if flags & FLAG_ZERO_RTT != 0 && !verb.allows_zero_rtt() {
            return Err(FrameError::ZeroRttNotAllowed(verb));
        }
        check_header_len(header_len)?;
        Ok(RequestPrefix {
            verb,
            flags,
            header_len,
        })
    }

    /// The eight bytes of the prefix.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; REQUEST_PREFIX_BYTES] {
        let v = self.verb.number().to_be_bytes();
        let f = self.flags.to_be_bytes();
        let h = self.header_len.to_be_bytes();
        [v[0], v[1], f[0], f[1], h[0], h[1], h[2], h[3]]
    }

    #[must_use]
    pub const fn idempotent(&self) -> bool {
        self.flags & FLAG_IDEMPOTENT != 0
    }

    #[must_use]
    pub const fn zero_rtt(&self) -> bool {
        self.flags & FLAG_ZERO_RTT != 0
    }
}

/// The fixed part of a response, `u16 status | u32 header length`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResponsePrefix {
    pub status: Status,
    pub header_len: u32,
}

impl ResponsePrefix {
    /// The prefix of `bytes` (at least [`RESPONSE_PREFIX_BYTES`] of them).
    ///
    /// # Errors
    ///
    /// Fewer than six bytes; a status not in the table; a header over the limit.
    pub fn parse(bytes: &[u8]) -> Result<ResponsePrefix, FrameError> {
        let (Some(status), Some(header_len)) = (be16(bytes, 0), be32(bytes, 2)) else {
            return Err(FrameError::Truncated);
        };
        let status = Status::from_number(status).ok_or(FrameError::UnknownStatus(status))?;
        check_header_len(header_len)?;
        Ok(ResponsePrefix { status, header_len })
    }

    /// The six bytes of the prefix.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; RESPONSE_PREFIX_BYTES] {
        let s = self.status.number().to_be_bytes();
        let h = self.header_len.to_be_bytes();
        [s[0], s[1], h[0], h[1], h[2], h[3]]
    }
}

/// A whole request split into its three parts: the prefix, the header bytes (deterministic CBOR, opaque
/// here) and the body (everything after the header).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestFrame<'a> {
    pub prefix: RequestPrefix,
    pub header: &'a [u8],
    pub body: &'a [u8],
}

impl<'a> RequestFrame<'a> {
    /// Splits a whole request.
    ///
    /// # Errors
    ///
    /// Anything [`RequestPrefix::parse`] refuses, and a frame that ends inside its header.
    pub fn split(bytes: &'a [u8]) -> Result<RequestFrame<'a>, FrameError> {
        let prefix = RequestPrefix::parse(bytes)?;
        let end = REQUEST_PREFIX_BYTES + prefix.header_len as usize;
        let header = bytes
            .get(REQUEST_PREFIX_BYTES..end)
            .ok_or(FrameError::Truncated)?;
        let body = bytes.get(end..).ok_or(FrameError::Truncated)?;
        Ok(RequestFrame {
            prefix,
            header,
            body,
        })
    }

    /// The bytes of a request.
    ///
    /// # Errors
    ///
    /// Reserved flag bits, 0-RTT on a verb that does not allow it, or a header over the limit.
    pub fn join(verb: Verb, flags: u16, header: &[u8], body: &[u8]) -> Result<Vec<u8>, FrameError> {
        let header_len =
            u32::try_from(header.len()).map_err(|_| FrameError::HeaderTooLong(u32::MAX))?;
        let prefix = RequestPrefix {
            verb,
            flags,
            header_len,
        };
        // the same refusals as a reader's
        RequestPrefix::parse(&prefix.to_bytes())?;
        let mut out = Vec::with_capacity(REQUEST_PREFIX_BYTES + header.len() + body.len());
        out.extend_from_slice(&prefix.to_bytes());
        out.extend_from_slice(header);
        out.extend_from_slice(body);
        Ok(out)
    }
}

/// A whole response split into its three parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResponseFrame<'a> {
    pub prefix: ResponsePrefix,
    pub header: &'a [u8],
    pub body: &'a [u8],
}

impl<'a> ResponseFrame<'a> {
    /// Splits a whole response.
    ///
    /// # Errors
    ///
    /// Anything [`ResponsePrefix::parse`] refuses, and a frame that ends inside its header.
    pub fn split(bytes: &'a [u8]) -> Result<ResponseFrame<'a>, FrameError> {
        let prefix = ResponsePrefix::parse(bytes)?;
        let end = RESPONSE_PREFIX_BYTES + prefix.header_len as usize;
        let header = bytes
            .get(RESPONSE_PREFIX_BYTES..end)
            .ok_or(FrameError::Truncated)?;
        let body = bytes.get(end..).ok_or(FrameError::Truncated)?;
        Ok(ResponseFrame {
            prefix,
            header,
            body,
        })
    }

    /// The bytes of a response.
    ///
    /// # Errors
    ///
    /// A header over the limit.
    pub fn join(status: Status, header: &[u8], body: &[u8]) -> Result<Vec<u8>, FrameError> {
        let header_len =
            u32::try_from(header.len()).map_err(|_| FrameError::HeaderTooLong(u32::MAX))?;
        check_header_len(header_len)?;
        let prefix = ResponsePrefix { status, header_len };
        let mut out = Vec::with_capacity(RESPONSE_PREFIX_BYTES + header.len() + body.len());
        out.extend_from_slice(&prefix.to_bytes());
        out.extend_from_slice(header);
        out.extend_from_slice(body);
        Ok(out)
    }
}

/// The features `hello` names (2.5: "`delta`, `teams`, `links.v2`, `lock`, `sso`, `watch.stream`, `p2p`,
/// ..."): an open list, so a client ignores a name it does not know.
pub const FEATURES_KNOWN: &[&str] = &[
    "delta",
    "teams",
    "links.v2",
    "lock",
    "sso",
    "watch.stream",
    "p2p",
];

// ---- limits -------------------------------------------------------------------------------------

/// What a limit's default is (2.5 "Limits": the plan's second column). Sizes are bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitValue {
    Count(u64),
    Bytes(u64),
    /// "the path's bandwidth-delay product, at most 64 MiB": the cap; the value follows the path.
    PathBound {
        max_bytes: u64,
    },
    /// "one per (space, kind)".
    OnePerSpaceKind,
}

/// The rows of the plan's limits table, by the plan's label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LimitId {
    ConnectionsPerNode,
    ConnectionsPerDevice,
    OpenStreamsPerConnection,
    BytesInFlightPerConnection,
    OpenUploadSessionsPerDevice,
    RequestHeader,
    LogAppendRecord,
    UncompactedLogBytesPerAccount,
    WatchStreamsPerNode,
    SpacesPerWatch,
    QueuedEventsPerWatcher,
}

const KIB: u64 = 1 << 10;
const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

/// connections per node: new handshakes get Retry, then `overloaded` (3.5).
pub const CONNECTIONS_PER_NODE: u64 = 100_000;
/// connections per device: `overloaded` for the extra one.
pub const CONNECTIONS_PER_DEVICE: u64 = 8;
/// open streams per connection: no new stream credit (QUIC flow control).
pub const OPEN_STREAMS_PER_CONNECTION: u64 = 256;
/// bytes in flight per connection: the path's bandwidth-delay product, at most this many bytes.
pub const BYTES_IN_FLIGHT_MAX_BYTES: u64 = 64 * MIB;
/// open upload sessions per device: `retry_after`.
pub const OPEN_UPLOAD_SESSIONS_PER_DEVICE: u64 = 64;
/// request header, in bytes: `bad_request`.
pub const REQUEST_HEADER_MAX_BYTES: u64 = 16 * KIB;
/// `log_append` record, in bytes: `bad_request`.
pub const LOG_APPEND_RECORD_MAX_BYTES: u64 = 64 * KIB;
/// uncompacted append-log bytes per account (they count against its quota): `quota_exceeded`.
pub const UNCOMPACTED_LOG_MAX_BYTES: u64 = GIB;
/// `watch` streams per node: `overloaded`; the device goes to its backup home node (5.13).
pub const WATCH_STREAMS_PER_NODE: u64 = 50_000;
/// spaces in one `watch` subscription: `bad_request`.
pub const SPACES_PER_WATCH: u64 = 20_000;

impl LimitId {
    pub const ALL: &'static [LimitId] = &[
        LimitId::ConnectionsPerNode,
        LimitId::ConnectionsPerDevice,
        LimitId::OpenStreamsPerConnection,
        LimitId::BytesInFlightPerConnection,
        LimitId::OpenUploadSessionsPerDevice,
        LimitId::RequestHeader,
        LimitId::LogAppendRecord,
        LimitId::UncompactedLogBytesPerAccount,
        LimitId::WatchStreamsPerNode,
        LimitId::SpacesPerWatch,
        LimitId::QueuedEventsPerWatcher,
    ];

    /// The label of the plan's table row, with the backticks left out.
    #[must_use]
    pub const fn doc_label(self) -> &'static str {
        match self {
            LimitId::ConnectionsPerNode => "connections per node",
            LimitId::ConnectionsPerDevice => "connections per device",
            LimitId::OpenStreamsPerConnection => "open streams per connection",
            LimitId::BytesInFlightPerConnection => "bytes in flight per connection",
            LimitId::OpenUploadSessionsPerDevice => "open upload sessions per device",
            LimitId::RequestHeader => "request header",
            LimitId::LogAppendRecord => "log_append record",
            LimitId::UncompactedLogBytesPerAccount => {
                "uncompacted append-log bytes per account (they count against its quota)"
            }
            LimitId::WatchStreamsPerNode => "watch streams per node",
            LimitId::SpacesPerWatch => "spaces in one watch subscription",
            LimitId::QueuedEventsPerWatcher => "queued events per watcher",
        }
    }

    /// The name `hello` gives the limit.
    #[must_use]
    pub const fn wire_name(self) -> &'static str {
        match self {
            LimitId::ConnectionsPerNode => "connections_per_node",
            LimitId::ConnectionsPerDevice => "connections_per_device",
            LimitId::OpenStreamsPerConnection => "open_streams_per_connection",
            LimitId::BytesInFlightPerConnection => "bytes_in_flight_per_connection",
            LimitId::OpenUploadSessionsPerDevice => "open_upload_sessions_per_device",
            LimitId::RequestHeader => "request_header",
            LimitId::LogAppendRecord => "log_append_record",
            LimitId::UncompactedLogBytesPerAccount => "uncompacted_log_bytes_per_account",
            LimitId::WatchStreamsPerNode => "watch_streams_per_node",
            LimitId::SpacesPerWatch => "spaces_per_watch",
            LimitId::QueuedEventsPerWatcher => "queued_events_per_space_kind",
        }
    }

    /// The default of the plan's second column (**est.**: the values come from the signed `node_config`).
    #[must_use]
    pub const fn default_value(self) -> LimitValue {
        match self {
            LimitId::ConnectionsPerNode => LimitValue::Count(CONNECTIONS_PER_NODE),
            LimitId::ConnectionsPerDevice => LimitValue::Count(CONNECTIONS_PER_DEVICE),
            LimitId::OpenStreamsPerConnection => LimitValue::Count(OPEN_STREAMS_PER_CONNECTION),
            LimitId::BytesInFlightPerConnection => LimitValue::PathBound {
                max_bytes: BYTES_IN_FLIGHT_MAX_BYTES,
            },
            LimitId::OpenUploadSessionsPerDevice => {
                LimitValue::Count(OPEN_UPLOAD_SESSIONS_PER_DEVICE)
            }
            LimitId::RequestHeader => LimitValue::Bytes(REQUEST_HEADER_MAX_BYTES),
            LimitId::LogAppendRecord => LimitValue::Bytes(LOG_APPEND_RECORD_MAX_BYTES),
            LimitId::UncompactedLogBytesPerAccount => LimitValue::Bytes(UNCOMPACTED_LOG_MAX_BYTES),
            LimitId::WatchStreamsPerNode => LimitValue::Count(WATCH_STREAMS_PER_NODE),
            LimitId::SpacesPerWatch => LimitValue::Count(SPACES_PER_WATCH),
            LimitId::QueuedEventsPerWatcher => LimitValue::OnePerSpaceKind,
        }
    }

    /// The status a request that goes over the limit gets, when the plan's third column names one.
    #[must_use]
    pub const fn at_limit(self) -> Option<Status> {
        match self {
            LimitId::ConnectionsPerNode
            | LimitId::ConnectionsPerDevice
            | LimitId::WatchStreamsPerNode => Some(Status::Overloaded),
            LimitId::OpenStreamsPerConnection
            | LimitId::BytesInFlightPerConnection
            | LimitId::QueuedEventsPerWatcher => None,
            LimitId::OpenUploadSessionsPerDevice => Some(Status::RetryAfter),
            LimitId::RequestHeader | LimitId::LogAppendRecord | LimitId::SpacesPerWatch => {
                Some(Status::BadRequest)
            }
            LimitId::UncompactedLogBytesPerAccount => Some(Status::QuotaExceeded),
        }
    }
}

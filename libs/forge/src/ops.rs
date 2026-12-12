//! The Azlin ops format ("azlin-ops"): what a repository keeps about an issue or a pull request
//! when it keeps it itself (brief section 4.2). This file is the WRITE and READ side of one
//! record, the op pack. [`crate::fold`] turns a set of packs into an issue.
//!
//! A pack is one deterministic CBOR map (`azlin-cbor`, canonical), written once and never
//! changed. Its id is `{hash algorithm, digest}` of those bytes, so the algorithm is part of the id
//! and a later hash can be accepted without rewriting the old ones. The hash goes through the
//! [`PackHasher`] seam: this crate holds no hash function; [`crate::hasher::CryptoHasher`] (or a
//! test double) brings one. Signatures are NOT inside a pack; they are sidecar files beside it
//! (made with `azul_crypto::sig`), so a pack id never changes when a stronger signature is added
//! later.
//!
//! What a pack holds:
//!
//! - `entity`: the id of the pack that CREATED the issue (the entity id), or nothing when this
//!   pack is the creating one (its own id is then the entity id).
//! - `author`: an identity id (text). An imported person is `import:<host>:<numeric id>`, never an
//!   email.
//! - `lamport`: a hybrid clock, `max(seen + 1, now in ms)` ([`next_lamport`]). An import takes the
//!   source's time, so the same source gives the same pack, byte for byte.
//! - `parents`: the packs the author had seen. A remove of a label covers the adds that are in the
//!   causal past of its pack; an add it never saw survives (add wins). The clock of a pack is
//!   greater than the clock of each parent: a pack that follows an earlier pack of its own
//!   (an importer's chain) takes `next_lamport(parent clock, source time)`, which also keeps the
//!   chain the same on every run.
//! - A pack cannot name an op of ITSELF (its id is the hash of its bytes), so a reply, an edit or
//!   a resolve is always in a later pack than the thing it is about.
//! - `ops`: what happened, in order ([`Op`]).
//! - `source`: where an imported item came from (forge, host, remote id, `updated_at`).
//!
//! Unknown things are kept, never guessed: an op code this build does not know stays an
//! [`Op::Unknown`] and keeps its bytes; a key the reader never asked for is ignored unless the
//! writer listed it in `crit`, in which case the pack is refused with a diagnostic
//! ([`OpsError::Shape`]) and the file is still kept by the store.
//!
//! Input limits: nothing here crashes on a long or a large input. [`Pack::capped`] cuts every
//! text and list to its bound and says what it cut; [`Pack::encode`] and [`Pack::decode`] refuse a
//! pack that is over a bound with [`OpsError::TooLarge`].

use std::fmt;

use azlin_cbor::{
    decode, encode, DecodeError, EncodeError, IntMap, IntMapBuilder, Limits, MapError, ShapeError,
    Value,
};

use azul_crypto::hash::HashAlg;

use crate::algs::{default_hash, AlgId, HashId};
use crate::limits::{
    cap_text, Notes, MAX_BODY_LEN, MAX_DIGEST_BYTES, MAX_KEY_ID_LEN, MAX_TITLE_LEN, MAX_URL_LEN,
};
use crate::model::{Anchor, ItemState, ReviewState, Side};

/// The format number written as key 1 of every pack.
pub const FORMAT: u64 = 1;
/// Ops in one pack. An import writes one pack per event; a person's burst is far below this.
pub const MAX_OPS_PER_PACK: usize = 4096;
/// Parents of one pack (the heads a writer had seen).
pub const MAX_PARENTS: usize = 1024;
/// A label, an assignee, a milestone, a reaction, a branch name, a media type, a file name.
pub const MAX_NAME_LEN: usize = 256;
/// A path in a repository (Linux: 4096).
pub const MAX_PATH_LEN: usize = 4096;
/// Lines of context kept with a review anchor.
pub const MAX_CONTEXT_LINES: usize = 64;
/// One line of that context.
pub const MAX_CONTEXT_LINE_LEN: usize = 1024;
/// A nonce that makes a new issue's id unique.
pub const MAX_NONCE_BYTES: usize = 64;

/// Which kind of thing an entity is. The numbers are written to disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EntityKind {
    Issue,
    Pull,
}

impl EntityKind {
    pub(crate) fn code(self) -> u64 {
        match self {
            EntityKind::Issue => 1,
            EntityKind::Pull => 2,
        }
    }

    pub(crate) fn from_code(code: u64) -> Result<Self, OpsError> {
        match code {
            1 => Ok(EntityKind::Issue),
            2 => Ok(EntityKind::Pull),
            _ => Err(OpsError::BadCode {
                what: "entity kind",
                code,
            }),
        }
    }
}

/// One op inside one pack: the pack's id and the place of the op in its list. Comments, threads,
/// reviews and attachments are named by it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OpRef {
    pub pack: HashId,
    pub index: u32,
}

/// What an edit, a delete or a reaction is about: the issue's own description, or one op.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Target {
    Body,
    Op(OpRef),
}

/// How one item points at another thing (a number, a URL, a commit).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LinkKind {
    Mentions,
    Closes,
    DuplicateOf,
    Blocks,
}

impl LinkKind {
    fn code(self) -> u64 {
        match self {
            LinkKind::Mentions => 1,
            LinkKind::Closes => 2,
            LinkKind::DuplicateOf => 3,
            LinkKind::Blocks => 4,
        }
    }

    fn from_code(code: u64) -> Result<Self, OpsError> {
        match code {
            1 => Ok(LinkKind::Mentions),
            2 => Ok(LinkKind::Closes),
            3 => Ok(LinkKind::DuplicateOf),
            4 => Ok(LinkKind::Blocks),
            _ => Err(OpsError::BadCode {
                what: "link kind",
                code,
            }),
        }
    }
}

/// What only a pull request has, written with its Create op.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PullInfo {
    /// The branch the change goes into.
    pub base: String,
    /// The branch the change comes from.
    pub head: String,
    pub head_sha: Option<String>,
    pub draft: bool,
}

/// Where an imported record came from. The same source twice gives the same pack.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Source {
    /// `github`, `gitlab`, ...
    pub forge: String,
    pub host: String,
    /// The forge's own id of the record (a node id, a comment id).
    pub remote_id: String,
    /// The forge's `updated_at`, in UTC milliseconds.
    pub updated_at: u64,
}

/// One thing that happened. The numbers of the codes are written to disk and never reused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    /// The first op of the creating pack: title, description, the forge's number when imported,
    /// a nonce when born here (so two new issues with one title have two ids).
    Create {
        title: String,
        body: String,
        number: Option<u64>,
        nonce: Vec<u8>,
        pull: Option<PullInfo>,
    },
    /// A comment on the conversation, or a reply in a code thread (`reply_to` is the thread's op).
    Comment {
        body: String,
        reply_to: Option<OpRef>,
    },
    /// A new text for the description or for one comment, review or thread starter.
    Edit {
        target: Target,
        text: String,
    },
    /// A tombstone: the text goes, the place stays. Deleting the body deletes the whole item.
    Delete {
        target: Target,
    },
    SetTitle(String),
    SetState {
        state: ItemState,
        reason: Option<String>,
    },
    /// Adds or removes a label.
    Label {
        name: String,
        add: bool,
    },
    /// Adds or removes an assignee (an identity id).
    Assignee {
        who: String,
        add: bool,
    },
    /// The milestone, or none.
    Milestone(Option<String>),
    /// Adds or removes the author's reaction.
    React {
        target: Target,
        content: String,
        add: bool,
    },
    /// A review of a pull request.
    Review {
        state: ReviewState,
        body: String,
        commit: Option<String>,
    },
    /// A discussion on code, with its first comment.
    Thread {
        anchor: Anchor,
        body: String,
    },
    /// Resolves or reopens a thread.
    Resolve {
        thread: OpRef,
        resolved: bool,
    },
    /// Adds or removes a link.
    Link {
        kind: LinkKind,
        to: String,
        add: bool,
    },
    /// A file that belongs to the item: a name, a media type, a size and where it is. The bytes
    /// are not in the pack.
    Attach {
        name: String,
        mime: String,
        size: u64,
        digest: Option<HashId>,
        url: Option<String>,
    },
    Lock {
        locked: bool,
        reason: Option<String>,
    },
    /// A pull request is a draft, or is ready.
    Draft(bool),
    /// The head commit of a pull request.
    Head(String),
    /// The two branches of a pull request: the one it goes into and the one it comes from.
    Branches {
        base: String,
        head: String,
    },
    /// The number the numbers chain gave the item.
    Number(u64),
    /// An op code this build does not know. It keeps its value so the pack can be written again.
    Unknown {
        code: u64,
        raw: Value,
    },
}

impl Op {
    /// The code written to disk (an unknown op keeps its own).
    #[must_use]
    pub fn code(&self) -> u64 {
        match self {
            Op::Create { .. } => C_CREATE,
            Op::Comment { .. } => C_COMMENT,
            Op::Edit { .. } => C_EDIT,
            Op::Delete { .. } => C_DELETE,
            Op::SetTitle(_) => C_SET_TITLE,
            Op::SetState { .. } => C_SET_STATE,
            Op::Label { .. } => C_LABEL,
            Op::Assignee { .. } => C_ASSIGNEE,
            Op::Milestone(_) => C_MILESTONE,
            Op::React { .. } => C_REACT,
            Op::Review { .. } => C_REVIEW,
            Op::Thread { .. } => C_THREAD,
            Op::Resolve { .. } => C_RESOLVE,
            Op::Link { .. } => C_LINK,
            Op::Attach { .. } => C_ATTACH,
            Op::Lock { .. } => C_LOCK,
            Op::Draft(_) => C_DRAFT,
            Op::Head(_) => C_HEAD,
            Op::Number(_) => C_NUMBER,
            Op::Branches { .. } => C_BRANCHES,
            Op::Unknown { code, .. } => *code,
        }
    }
}

const C_CREATE: u64 = 1;
const C_COMMENT: u64 = 2;
const C_EDIT: u64 = 3;
const C_DELETE: u64 = 4;
const C_SET_TITLE: u64 = 5;
const C_SET_STATE: u64 = 6;
const C_LABEL: u64 = 7;
const C_ASSIGNEE: u64 = 8;
const C_MILESTONE: u64 = 9;
const C_REACT: u64 = 10;
const C_REVIEW: u64 = 11;
const C_THREAD: u64 = 12;
const C_RESOLVE: u64 = 13;
const C_LINK: u64 = 14;
const C_ATTACH: u64 = 15;
const C_LOCK: u64 = 16;
const C_DRAFT: u64 = 17;
const C_HEAD: u64 = 18;
const C_NUMBER: u64 = 19;
const C_BRANCHES: u64 = 20;

/// One op pack: the record that is written once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pack {
    pub kind: EntityKind,
    /// The entity this pack belongs to; `None` when this pack creates it.
    pub entity: Option<HashId>,
    pub author: String,
    pub lamport: u64,
    pub parents: Vec<HashId>,
    pub ops: Vec<Op>,
    pub source: Option<Source>,
}

/// Why a pack could not be written, read or checked. A typed code, never a panic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpsError {
    /// Not valid canonical CBOR (or over the codec's limits).
    Decode(DecodeError),
    /// Valid CBOR of the wrong shape, or `crit` names a key this build does not understand.
    Shape(ShapeError),
    Map(MapError),
    Encode(EncodeError),
    /// A format number this build does not read.
    Format(u64),
    /// A code of an enum this build does not know (a state, a kind).
    BadCode {
        what: &'static str,
        code: u64,
    },
    /// Over a bound. Nothing is cut silently: [`Pack::capped`] cuts and says so.
    TooLarge {
        what: &'static str,
        limit: u64,
        seen: u64,
    },
    /// A pack without ops, or without an author.
    Empty(&'static str),
    /// A hash value that is not `[algorithm, digest]`.
    BadHash,
    /// A new id may not use this hash ([`azul_crypto::hash::HashAlg::for_ids`]).
    HashNotForIds(AlgId),
    /// This build cannot compute that hash.
    HashUnknown(AlgId),
    /// The bytes do not have the id the file claims.
    IdMismatch,
}

impl OpsError {
    /// A stable code for the UI's words.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            OpsError::Decode(_) => "ops-decode",
            OpsError::Shape(_) => "ops-shape",
            OpsError::Map(_) => "ops-map",
            OpsError::Encode(_) => "ops-encode",
            OpsError::Format(_) => "ops-format",
            OpsError::BadCode { .. } => "ops-bad-code",
            OpsError::TooLarge { .. } => "ops-too-large",
            OpsError::Empty(_) => "ops-empty",
            OpsError::BadHash => "ops-bad-hash",
            OpsError::HashNotForIds(_) => "ops-hash-not-for-ids",
            OpsError::HashUnknown(_) => "ops-hash-unknown",
            OpsError::IdMismatch => "ops-id-mismatch",
        }
    }
}

impl fmt::Display for OpsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpsError::Decode(e) => write!(f, "the pack is not canonical CBOR: {e}"),
            OpsError::Shape(e) => write!(f, "the pack has the wrong shape: {e}"),
            OpsError::Map(e) => write!(f, "a map could not be built: {e}"),
            OpsError::Encode(e) => write!(f, "the pack could not be written: {e}"),
            OpsError::Format(n) => write!(f, "format {n} is not read by this build"),
            OpsError::BadCode { what, code } => write!(f, "unknown {what} {code}"),
            OpsError::TooLarge { what, limit, seen } => {
                write!(f, "{what} is {seen}, the limit is {limit}")
            }
            OpsError::Empty(what) => write!(f, "the pack has no {what}"),
            OpsError::BadHash => f.write_str("a hash is not [algorithm, digest]"),
            OpsError::HashNotForIds(a) => write!(f, "hash {} is not for new ids", a.0),
            OpsError::HashUnknown(a) => write!(f, "this build cannot compute hash {}", a.0),
            OpsError::IdMismatch => f.write_str("the bytes do not match the id"),
        }
    }
}

impl std::error::Error for OpsError {}

impl From<DecodeError> for OpsError {
    fn from(e: DecodeError) -> Self {
        OpsError::Decode(e)
    }
}

impl From<ShapeError> for OpsError {
    fn from(e: ShapeError) -> Self {
        OpsError::Shape(e)
    }
}

impl From<MapError> for OpsError {
    fn from(e: MapError) -> Self {
        OpsError::Map(e)
    }
}

impl From<EncodeError> for OpsError {
    fn from(e: EncodeError) -> Self {
        OpsError::Encode(e)
    }
}

/// The hash seam. This crate computes no hash: the app gives it one (`azlin-crypto`, later), and a
/// test gives it a double. `None` means this build does not implement `alg`.
pub trait PackHasher {
    fn digest(&self, alg: AlgId, bytes: &[u8]) -> Option<Vec<u8>>;
}

/// A pack with its bytes and its id: what the store keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sealed {
    pub id: HashId,
    pub bytes: Vec<u8>,
    pub pack: Pack,
}

/// A pack read from a file, and whether its id was checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub sealed: Sealed,
    /// `false` when this build cannot compute the file's hash: the pack is kept and read, the id
    /// is taken from the file name and shown as "not checked".
    pub verified: bool,
}

/// The hybrid clock: later than anything seen and not behind the wall clock.
#[must_use]
pub fn next_lamport(seen_max: u64, now_ms: u64) -> u64 {
    seen_max.saturating_add(1).max(now_ms)
}

/// The shard of an entity id: the first byte of its digest (`refs/azlin/meta/issues/<xx>`).
#[must_use]
pub fn shard_of(id: &HashId) -> u8 {
    id.digest.first().copied().unwrap_or(0)
}

/// The shard as two lowercase hex digits.
#[must_use]
pub fn shard_name(id: &HashId) -> String {
    format!("{:02x}", shard_of(id))
}

/// The id as text: the algorithm in decimal, a dot, the digest in lowercase hex. It is the name of
/// the pack file without `.cbor`.
#[must_use]
pub fn id_text(id: &HashId) -> String {
    format!("{}.{}", id.alg.0, hex(&id.digest))
}

/// The id of [`id_text`]. `None` for anything else (no panic on odd input).
#[must_use]
pub fn parse_id_text(text: &str) -> Option<HashId> {
    let (alg, digest) = text.split_once('.')?;
    let alg: u16 = alg.parse().ok()?;
    let digest = unhex(digest)?;
    if digest.is_empty() || digest.len() > MAX_DIGEST_BYTES {
        return None;
    }
    Some(HashId {
        alg: AlgId(alg),
        digest,
    })
}

/// The file name of a pack in the shard tree: `<entity id>/<pack id>.cbor` is the path, this is
/// the last part.
#[must_use]
pub fn pack_file_name(id: &HashId) -> String {
    format!("{}.cbor", id_text(id))
}

/// The pack id of a file name made by [`pack_file_name`].
#[must_use]
pub fn parse_pack_file_name(name: &str) -> Option<HashId> {
    parse_id_text(name.strip_suffix(".cbor")?)
}

/// The short id a person sees before the number is claimed: the first five hex digits (`a3f9c`).
#[must_use]
pub fn short_id(id: &HashId) -> String {
    hex(&id.digest).chars().take(5).collect()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(char::from(DIGITS[usize::from(b >> 4)]));
        out.push(char::from(DIGITS[usize::from(b & 0x0f)]));
    }
    out
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let raw = text.as_bytes();
    if !raw.len().is_multiple_of(2) {
        return None;
    }
    let nibble = |c: u8| -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            _ => None,
        }
    };
    raw.chunks(2)
        .map(|pair| match pair {
            [hi, lo] => Some((nibble(*hi)? << 4) | nibble(*lo)?),
            _ => None,
        })
        .collect()
}

impl Pack {
    /// A pack that follows what `entity` showed: its parents are the heads, its clock is past the
    /// latest one seen. The writer's op list is `ops`.
    #[must_use]
    pub fn follow(entity: &crate::fold::Entity, author: &str, now_ms: u64, ops: Vec<Op>) -> Pack {
        Pack {
            kind: entity.kind,
            entity: Some(entity.id.clone()),
            author: author.to_string(),
            lamport: next_lamport(entity.lamport_max, now_ms),
            parents: entity.heads.clone(),
            ops,
            source: None,
        }
    }

    /// The pack with every text and list cut to its bound, and what was cut.
    #[must_use]
    pub fn capped(mut self) -> (Pack, Notes) {
        let notes = self.cap_in_place();
        (self, notes)
    }

    fn cap_in_place(&mut self) -> Notes {
        let mut notes = Notes::default();
        cap_string(&mut self.author, MAX_KEY_ID_LEN, "author", &mut notes);
        if self.parents.len() > MAX_PARENTS {
            notes.add("parents", MAX_PARENTS as u64, self.parents.len() as u64);
            self.parents.truncate(MAX_PARENTS);
        }
        if self.ops.len() > MAX_OPS_PER_PACK {
            notes.add("ops", MAX_OPS_PER_PACK as u64, self.ops.len() as u64);
            self.ops.truncate(MAX_OPS_PER_PACK);
        }
        if let Some(src) = self.source.as_mut() {
            cap_string(&mut src.forge, MAX_NAME_LEN, "source forge", &mut notes);
            cap_string(&mut src.host, MAX_NAME_LEN, "source host", &mut notes);
            cap_string(&mut src.remote_id, MAX_KEY_ID_LEN, "remote id", &mut notes);
        }
        for op in &mut self.ops {
            cap_op(op, &mut notes);
        }
        notes
    }

    /// Whether every bound holds and the pack has an author and ops.
    ///
    /// # Errors
    ///
    /// [`OpsError::Empty`] or [`OpsError::TooLarge`] for the first thing that is wrong.
    pub fn check(&self) -> Result<(), OpsError> {
        if self.author.is_empty() {
            return Err(OpsError::Empty("author"));
        }
        if self.ops.is_empty() {
            return Err(OpsError::Empty("ops"));
        }
        let mut copy = self.clone();
        let notes = copy.cap_in_place();
        match notes.0.first() {
            Some(note) => Err(OpsError::TooLarge {
                what: note.what,
                limit: note.limit,
                seen: note.seen,
            }),
            None => Ok(()),
        }
    }

    /// The pack as a CBOR value. Parents are written sorted and without repeats, so two writers
    /// that saw the same packs write the same bytes.
    ///
    /// # Errors
    ///
    /// A map that cannot be built (a programming error, never input).
    pub fn to_value(&self) -> Result<Value, OpsError> {
        let mut parents = self.parents.clone();
        parents.sort();
        parents.dedup();
        let ops = self
            .ops
            .iter()
            .map(op_to_value)
            .collect::<Result<Vec<_>, _>>()?;
        let mut m = IntMapBuilder::new()
            .put(1, Value::Uint(FORMAT))
            .put(2, Value::Uint(self.kind.code()))
            .put(4, Value::Text(self.author.clone()))
            .put(5, Value::Uint(self.lamport))
            .put(6, Value::Array(parents.iter().map(hash_to_value).collect()))
            .put(7, Value::Array(ops));
        if let Some(entity) = &self.entity {
            m = m.put(3, hash_to_value(entity));
        }
        if let Some(source) = &self.source {
            m = m.put(8, source_to_value(source)?);
        }
        Ok(m.build()?)
    }

    /// The canonical bytes of the pack.
    ///
    /// # Errors
    ///
    /// [`OpsError::Empty`] or [`OpsError::TooLarge`] from [`Pack::check`]; the codec's refusal.
    pub fn encode(&self) -> Result<Vec<u8>, OpsError> {
        self.check()?;
        Ok(encode(&self.to_value()?, &Limits::OBJECT)?)
    }

    /// A pack from CBOR bytes.
    ///
    /// # Errors
    ///
    /// The codec's refusal, a wrong shape, a `crit` key this build does not know, or a pack over
    /// a bound.
    pub fn decode(bytes: &[u8]) -> Result<Pack, OpsError> {
        let value = decode(bytes, &Limits::OBJECT)?;
        let pack = Pack::from_value(&value)?;
        pack.check()?;
        Ok(pack)
    }

    /// A pack from a decoded value.
    ///
    /// # Errors
    ///
    /// As [`Pack::decode`], without the bounds.
    pub fn from_value(v: &Value) -> Result<Pack, OpsError> {
        let mut m = IntMap::new(v)?;
        let format = m.req_u64(1)?;
        if format != FORMAT {
            return Err(OpsError::Format(format));
        }
        let kind = EntityKind::from_code(m.req_u64(2)?)?;
        let entity = match m.opt_value(3)? {
            Some(v) => Some(hash_from_value(v)?),
            None => None,
        };
        let author = m.req_text(4)?.to_string();
        let lamport = m.req_u64(5)?;
        let parents = m
            .req_array(6)?
            .iter()
            .map(hash_from_value)
            .collect::<Result<Vec<_>, _>>()?;
        let ops = m
            .req_array(7)?
            .iter()
            .map(op_from_value)
            .collect::<Result<Vec<_>, _>>()?;
        let source = match m.opt_value(8)? {
            Some(v) => Some(source_from_value(v)?),
            None => None,
        };
        m.finish()?;
        Ok(Pack {
            kind,
            entity,
            author,
            lamport,
            parents,
            ops,
            source,
        })
    }
}

/// Writes a pack and gives it its id: the digest of its bytes under `alg` (SHA-384 when `None`).
///
/// # Errors
///
/// [`OpsError::HashNotForIds`] for a hash that is not for new ids, [`OpsError::HashUnknown`] when
/// the hasher does not implement it, and what [`Pack::encode`] says.
pub fn seal(pack: Pack, hasher: &dyn PackHasher, alg: Option<AlgId>) -> Result<Sealed, OpsError> {
    let alg = alg.unwrap_or_else(|| default_hash().id());
    if !HashAlg::from_id(alg).is_ok_and(HashAlg::for_ids) {
        return Err(OpsError::HashNotForIds(alg));
    }
    let bytes = pack.encode()?;
    let digest = hasher
        .digest(alg, &bytes)
        .ok_or(OpsError::HashUnknown(alg))?;
    Ok(Sealed {
        id: HashId { alg, digest },
        bytes,
        pack,
    })
}

/// Reads a pack file whose name says it has id `id`. The id is checked when the hasher can
/// compute that hash; otherwise the pack is still read and kept, and `verified` is `false`.
///
/// # Errors
///
/// What [`Pack::decode`] says, or [`OpsError::IdMismatch`] when the digest differs.
pub fn open(bytes: &[u8], id: &HashId, hasher: &dyn PackHasher) -> Result<Opened, OpsError> {
    let pack = Pack::decode(bytes)?;
    let verified = match hasher.digest(id.alg, bytes) {
        Some(digest) if digest == id.digest => true,
        Some(_) => return Err(OpsError::IdMismatch),
        None => false,
    };
    Ok(Opened {
        sealed: Sealed {
            id: id.clone(),
            bytes: bytes.to_vec(),
            pack,
        },
        verified,
    })
}

fn cap_string(s: &mut String, max: usize, what: &'static str, notes: &mut Notes) {
    if s.len() > max {
        let seen = s.len() as u64;
        let (cut, _) = cap_text(s, max);
        *s = cut;
        notes.add(what, max as u64, seen);
    }
}

fn cap_opt(s: &mut Option<String>, max: usize, what: &'static str, notes: &mut Notes) {
    if let Some(s) = s {
        cap_string(s, max, what, notes);
    }
}

fn cap_op(op: &mut Op, notes: &mut Notes) {
    match op {
        Op::Create {
            title,
            body,
            nonce,
            pull,
            ..
        } => {
            cap_string(title, MAX_TITLE_LEN, "title", notes);
            cap_string(body, MAX_BODY_LEN, "body", notes);
            if nonce.len() > MAX_NONCE_BYTES {
                notes.add("nonce", MAX_NONCE_BYTES as u64, nonce.len() as u64);
                nonce.truncate(MAX_NONCE_BYTES);
            }
            if let Some(p) = pull {
                cap_string(&mut p.base, MAX_NAME_LEN, "branch", notes);
                cap_string(&mut p.head, MAX_NAME_LEN, "branch", notes);
                cap_opt(&mut p.head_sha, MAX_NAME_LEN, "commit", notes);
            }
        }
        Op::Comment { body, .. } => cap_string(body, MAX_BODY_LEN, "body", notes),
        Op::Edit { text, .. } => cap_string(text, MAX_BODY_LEN, "body", notes),
        Op::SetTitle(title) => cap_string(title, MAX_TITLE_LEN, "title", notes),
        Op::SetState { reason, .. } | Op::Lock { reason, .. } => {
            cap_opt(reason, MAX_NAME_LEN, "reason", notes);
        }
        Op::Label { name, .. } => cap_string(name, MAX_NAME_LEN, "label", notes),
        Op::Assignee { who, .. } => cap_string(who, MAX_KEY_ID_LEN, "assignee", notes),
        Op::Milestone(name) => cap_opt(name, MAX_NAME_LEN, "milestone", notes),
        Op::React { content, .. } => cap_string(content, MAX_NAME_LEN, "reaction", notes),
        Op::Review { body, commit, .. } => {
            cap_string(body, MAX_BODY_LEN, "body", notes);
            cap_opt(commit, MAX_NAME_LEN, "commit", notes);
        }
        Op::Thread { anchor, body } => {
            cap_string(body, MAX_BODY_LEN, "body", notes);
            cap_string(&mut anchor.commit, MAX_NAME_LEN, "commit", notes);
            cap_string(&mut anchor.path, MAX_PATH_LEN, "path", notes);
            if anchor.context.len() > MAX_CONTEXT_LINES {
                notes.add(
                    "context lines",
                    MAX_CONTEXT_LINES as u64,
                    anchor.context.len() as u64,
                );
                anchor.context.truncate(MAX_CONTEXT_LINES);
            }
            for line in &mut anchor.context {
                cap_string(line, MAX_CONTEXT_LINE_LEN, "context line", notes);
            }
        }
        Op::Link { to, .. } => cap_string(to, MAX_URL_LEN, "link", notes),
        Op::Attach {
            name, mime, url, ..
        } => {
            cap_string(name, MAX_NAME_LEN, "file name", notes);
            cap_string(mime, MAX_NAME_LEN, "media type", notes);
            cap_opt(url, MAX_URL_LEN, "url", notes);
        }
        Op::Head(sha) => cap_string(sha, MAX_NAME_LEN, "commit", notes),
        Op::Branches { base, head } => {
            cap_string(base, MAX_NAME_LEN, "branch", notes);
            cap_string(head, MAX_NAME_LEN, "branch", notes);
        }
        Op::Delete { .. }
        | Op::Resolve { .. }
        | Op::Draft(_)
        | Op::Number(_)
        | Op::Unknown { .. } => {}
    }
}

fn text(s: &str) -> Value {
    Value::Text(s.to_string())
}

pub(crate) fn hash_to_value(id: &HashId) -> Value {
    Value::Array(vec![
        Value::Uint(u64::from(id.alg.0)),
        Value::Bytes(id.digest.clone()),
    ])
}

pub(crate) fn hash_from_value(v: &Value) -> Result<HashId, OpsError> {
    let items = v.as_array().ok_or(OpsError::BadHash)?;
    let (alg, digest) = match items {
        [alg, digest] => (alg, digest),
        _ => return Err(OpsError::BadHash),
    };
    let alg = alg
        .as_uint()
        .and_then(|n| u16::try_from(n).ok())
        .ok_or(OpsError::BadHash)?;
    let digest = digest.as_bytes().ok_or(OpsError::BadHash)?;
    if digest.is_empty() || digest.len() > MAX_DIGEST_BYTES {
        return Err(OpsError::BadHash);
    }
    Ok(HashId {
        alg: AlgId(alg),
        digest: digest.to_vec(),
    })
}

fn opref_to_value(r: &OpRef) -> Value {
    Value::Array(vec![
        Value::Uint(u64::from(r.pack.alg.0)),
        Value::Bytes(r.pack.digest.clone()),
        Value::Uint(u64::from(r.index)),
    ])
}

fn opref_from_value(v: &Value) -> Result<OpRef, OpsError> {
    let items = v.as_array().ok_or(OpsError::BadHash)?;
    let [alg, digest, index] = items else {
        return Err(OpsError::BadHash);
    };
    let pack = hash_from_value(&Value::Array(vec![alg.clone(), digest.clone()]))?;
    let index = index
        .as_uint()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or(OpsError::BadHash)?;
    Ok(OpRef { pack, index })
}

fn target_to_value(t: &Target) -> Value {
    match t {
        Target::Body => Value::Null,
        Target::Op(r) => opref_to_value(r),
    }
}

fn target_from_value(v: &Value) -> Result<Target, OpsError> {
    if v.is_null() {
        Ok(Target::Body)
    } else {
        Ok(Target::Op(opref_from_value(v)?))
    }
}

fn state_code(s: ItemState) -> u64 {
    match s {
        ItemState::Open => 1,
        ItemState::Closed => 2,
        ItemState::Merged => 3,
    }
}

fn state_from_code(code: u64) -> Result<ItemState, OpsError> {
    match code {
        1 => Ok(ItemState::Open),
        2 => Ok(ItemState::Closed),
        3 => Ok(ItemState::Merged),
        _ => Err(OpsError::BadCode {
            what: "state",
            code,
        }),
    }
}

fn review_code(s: ReviewState) -> u64 {
    match s {
        ReviewState::Commented => 1,
        ReviewState::Approved => 2,
        ReviewState::ChangesRequested => 3,
        ReviewState::Dismissed => 4,
        ReviewState::Pending => 5,
    }
}

fn review_from_code(code: u64) -> Result<ReviewState, OpsError> {
    match code {
        1 => Ok(ReviewState::Commented),
        2 => Ok(ReviewState::Approved),
        3 => Ok(ReviewState::ChangesRequested),
        4 => Ok(ReviewState::Dismissed),
        5 => Ok(ReviewState::Pending),
        _ => Err(OpsError::BadCode {
            what: "review state",
            code,
        }),
    }
}

fn side_code(s: Side) -> u64 {
    match s {
        Side::Old => 1,
        Side::New => 2,
    }
}

fn side_from_code(code: u64) -> Result<Side, OpsError> {
    match code {
        1 => Ok(Side::Old),
        2 => Ok(Side::New),
        _ => Err(OpsError::BadCode { what: "side", code }),
    }
}

fn source_to_value(s: &Source) -> Result<Value, OpsError> {
    Ok(IntMapBuilder::new()
        .put(1, text(&s.forge))
        .put(2, text(&s.host))
        .put(3, text(&s.remote_id))
        .put(4, Value::Uint(s.updated_at))
        .build()?)
}

fn source_from_value(v: &Value) -> Result<Source, OpsError> {
    let mut m = IntMap::new(v)?;
    let source = Source {
        forge: m.req_text(1)?.to_string(),
        host: m.req_text(2)?.to_string(),
        remote_id: m.req_text(3)?.to_string(),
        updated_at: m.req_u64(4)?,
    };
    m.finish()?;
    Ok(source)
}

fn pull_to_value(p: &PullInfo) -> Result<Value, OpsError> {
    let mut m = IntMapBuilder::new()
        .put(1, text(&p.base))
        .put(2, text(&p.head))
        .put(4, Value::Bool(p.draft));
    if let Some(sha) = &p.head_sha {
        m = m.put(3, text(sha));
    }
    Ok(m.build()?)
}

fn pull_from_value(v: &Value) -> Result<PullInfo, OpsError> {
    let mut m = IntMap::new(v)?;
    let pull = PullInfo {
        base: m.req_text(1)?.to_string(),
        head: m.req_text(2)?.to_string(),
        head_sha: m.opt_text(3)?.map(str::to_string),
        draft: m.opt_bool(4)?.unwrap_or(false),
    };
    m.finish()?;
    Ok(pull)
}

fn anchor_to_value(a: &Anchor) -> Result<Value, OpsError> {
    let mut m = IntMapBuilder::new()
        .put(1, text(&a.commit))
        .put(2, text(&a.path))
        .put(3, Value::Uint(side_code(a.side)))
        .put(6, Value::Array(a.context.iter().map(|l| text(l)).collect()));
    if let Some(n) = a.start_line {
        m = m.put(4, Value::Uint(u64::from(n)));
    }
    if let Some(n) = a.end_line {
        m = m.put(5, Value::Uint(u64::from(n)));
    }
    Ok(m.build()?)
}

fn anchor_from_value(v: &Value) -> Result<Anchor, OpsError> {
    let mut m = IntMap::new(v)?;
    let line = |n: Option<u64>| -> Result<Option<u32>, OpsError> {
        match n {
            None => Ok(None),
            Some(n) => u32::try_from(n).map(Some).map_err(|_| OpsError::BadCode {
                what: "line",
                code: n,
            }),
        }
    };
    let commit = m.req_text(1)?.to_string();
    let path = m.req_text(2)?.to_string();
    let side = side_from_code(m.req_u64(3)?)?;
    let start_line = line(m.opt_u64(4)?)?;
    let end_line = line(m.opt_u64(5)?)?;
    let mut context = Vec::new();
    for item in m.opt_array(6)?.unwrap_or_default() {
        context.push(item.as_text().ok_or(OpsError::BadHash)?.to_string());
    }
    m.finish()?;
    Ok(Anchor {
        commit,
        path,
        side,
        start_line,
        end_line,
        context,
    })
}

fn op_to_value(op: &Op) -> Result<Value, OpsError> {
    let head = |code: u64| IntMapBuilder::new().put(1, Value::Uint(code));
    let value = match op {
        Op::Create {
            title,
            body,
            number,
            nonce,
            pull,
        } => {
            let mut m = head(C_CREATE)
                .put(2, text(title))
                .put(3, text(body))
                .put(5, Value::Bytes(nonce.clone()));
            if let Some(n) = number {
                m = m.put(4, Value::Uint(*n));
            }
            if let Some(p) = pull {
                m = m.put(6, pull_to_value(p)?);
            }
            m.build()?
        }
        Op::Comment { body, reply_to } => {
            let mut m = head(C_COMMENT).put(2, text(body));
            if let Some(r) = reply_to {
                m = m.put(3, opref_to_value(r));
            }
            m.build()?
        }
        Op::Edit { target, text: t } => head(C_EDIT)
            .put(2, target_to_value(target))
            .put(3, text(t))
            .build()?,
        Op::Delete { target } => head(C_DELETE).put(2, target_to_value(target)).build()?,
        Op::SetTitle(title) => head(C_SET_TITLE).put(2, text(title)).build()?,
        Op::SetState { state, reason } => {
            let mut m = head(C_SET_STATE).put(2, Value::Uint(state_code(*state)));
            if let Some(r) = reason {
                m = m.put(3, text(r));
            }
            m.build()?
        }
        Op::Label { name, add } => head(C_LABEL)
            .put(2, text(name))
            .put(3, Value::Bool(*add))
            .build()?,
        Op::Assignee { who, add } => head(C_ASSIGNEE)
            .put(2, text(who))
            .put(3, Value::Bool(*add))
            .build()?,
        Op::Milestone(name) => {
            let mut m = head(C_MILESTONE);
            if let Some(n) = name {
                m = m.put(2, text(n));
            }
            m.build()?
        }
        Op::React {
            target,
            content,
            add,
        } => head(C_REACT)
            .put(2, target_to_value(target))
            .put(3, text(content))
            .put(4, Value::Bool(*add))
            .build()?,
        Op::Review {
            state,
            body,
            commit,
        } => {
            let mut m = head(C_REVIEW)
                .put(2, Value::Uint(review_code(*state)))
                .put(3, text(body));
            if let Some(c) = commit {
                m = m.put(4, text(c));
            }
            m.build()?
        }
        Op::Thread { anchor, body } => head(C_THREAD)
            .put(2, anchor_to_value(anchor)?)
            .put(3, text(body))
            .build()?,
        Op::Resolve { thread, resolved } => head(C_RESOLVE)
            .put(2, opref_to_value(thread))
            .put(3, Value::Bool(*resolved))
            .build()?,
        Op::Link { kind, to, add } => head(C_LINK)
            .put(2, Value::Uint(kind.code()))
            .put(3, text(to))
            .put(4, Value::Bool(*add))
            .build()?,
        Op::Attach {
            name,
            mime,
            size,
            digest,
            url,
        } => {
            let mut m = head(C_ATTACH)
                .put(2, text(name))
                .put(3, text(mime))
                .put(4, Value::Uint(*size));
            if let Some(d) = digest {
                m = m.put(5, hash_to_value(d));
            }
            if let Some(u) = url {
                m = m.put(6, text(u));
            }
            m.build()?
        }
        Op::Lock { locked, reason } => {
            let mut m = head(C_LOCK).put(2, Value::Bool(*locked));
            if let Some(r) = reason {
                m = m.put(3, text(r));
            }
            m.build()?
        }
        Op::Draft(draft) => head(C_DRAFT).put(2, Value::Bool(*draft)).build()?,
        Op::Head(sha) => head(C_HEAD).put(2, text(sha)).build()?,
        Op::Number(n) => head(C_NUMBER).put(2, Value::Uint(*n)).build()?,
        Op::Branches { base, head: from } => head(C_BRANCHES)
            .put(2, text(base))
            .put(3, text(from))
            .build()?,
        Op::Unknown { raw, .. } => raw.clone(),
    };
    Ok(value)
}

fn op_from_value(v: &Value) -> Result<Op, OpsError> {
    let mut m = IntMap::new(v)?;
    let code = m.req_u64(1)?;
    let op = match code {
        C_CREATE => Op::Create {
            title: m.req_text(2)?.to_string(),
            body: m.req_text(3)?.to_string(),
            number: m.opt_u64(4)?,
            nonce: m.opt_bytes(5)?.unwrap_or_default().to_vec(),
            pull: match m.opt_value(6)? {
                Some(p) => Some(pull_from_value(p)?),
                None => None,
            },
        },
        C_COMMENT => Op::Comment {
            body: m.req_text(2)?.to_string(),
            reply_to: match m.opt_value(3)? {
                Some(r) => Some(opref_from_value(r)?),
                None => None,
            },
        },
        C_EDIT => Op::Edit {
            target: target_from_value(m.req_value(2)?)?,
            text: m.req_text(3)?.to_string(),
        },
        C_DELETE => Op::Delete {
            target: target_from_value(m.req_value(2)?)?,
        },
        C_SET_TITLE => Op::SetTitle(m.req_text(2)?.to_string()),
        C_SET_STATE => Op::SetState {
            state: state_from_code(m.req_u64(2)?)?,
            reason: m.opt_text(3)?.map(str::to_string),
        },
        C_LABEL => Op::Label {
            name: m.req_text(2)?.to_string(),
            add: m.req_bool(3)?,
        },
        C_ASSIGNEE => Op::Assignee {
            who: m.req_text(2)?.to_string(),
            add: m.req_bool(3)?,
        },
        C_MILESTONE => Op::Milestone(m.opt_text(2)?.map(str::to_string)),
        C_REACT => Op::React {
            target: target_from_value(m.req_value(2)?)?,
            content: m.req_text(3)?.to_string(),
            add: m.req_bool(4)?,
        },
        C_REVIEW => Op::Review {
            state: review_from_code(m.req_u64(2)?)?,
            body: m.req_text(3)?.to_string(),
            commit: m.opt_text(4)?.map(str::to_string),
        },
        C_THREAD => Op::Thread {
            anchor: anchor_from_value(m.req_value(2)?)?,
            body: m.req_text(3)?.to_string(),
        },
        C_RESOLVE => Op::Resolve {
            thread: opref_from_value(m.req_value(2)?)?,
            resolved: m.req_bool(3)?,
        },
        C_LINK => Op::Link {
            kind: LinkKind::from_code(m.req_u64(2)?)?,
            to: m.req_text(3)?.to_string(),
            add: m.req_bool(4)?,
        },
        C_ATTACH => Op::Attach {
            name: m.req_text(2)?.to_string(),
            mime: m.req_text(3)?.to_string(),
            size: m.req_u64(4)?,
            digest: match m.opt_value(5)? {
                Some(d) => Some(hash_from_value(d)?),
                None => None,
            },
            url: m.opt_text(6)?.map(str::to_string),
        },
        C_LOCK => Op::Lock {
            locked: m.req_bool(2)?,
            reason: m.opt_text(3)?.map(str::to_string),
        },
        C_DRAFT => Op::Draft(m.req_bool(2)?),
        C_HEAD => Op::Head(m.req_text(2)?.to_string()),
        C_NUMBER => Op::Number(m.req_u64(2)?),
        C_BRANCHES => Op::Branches {
            base: m.req_text(2)?.to_string(),
            head: m.req_text(3)?.to_string(),
        },
        _ => Op::Unknown {
            code,
            raw: v.clone(),
        },
    };
    m.finish()?;
    Ok(op)
}

#[cfg(test)]
#[path = "ops_test.rs"]
mod ops_test;

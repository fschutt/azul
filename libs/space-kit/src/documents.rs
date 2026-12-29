//! A document that several people write: its key, its log, its snapshots, and who has it open.
//!
//! It is a folder of its space, `s/<space>/d/<document>/`:
//!
//! | file | what |
//! |---|---|
//! | `k/<number>-<hash>.json` | a key of the document, sealed for the space and for each link |
//! | `k/<number>-<link>.box` | the same key for a link that was made later |
//! | `l/<number>.rec` | a line of the log: sealed, signed, naming the line before it |
//! | `n/<lines>-<digest>` | a snapshot of the document after so many lines, sealed |
//! | `h/<device>` | "I have it open and can be reached here": signed, sealed, for some minutes |
//!
//! # Who may
//!
//! There is one list: the signed chain of the space. A member has its role there. A **permission link** is an
//! entry of the same chain (`link`): a public key, this one document, and a right: read, comment or edit. Who
//! has the secret of the link reads the document's key and signs with the link's key. A link counts as long as
//! its maker shares in the space without a break, and until a `link_end` says that it is over. Its end date is
//! kept by the programs that are open and by the next one that opens the document as somebody who shares:
//! it writes the `link_end`. (A date alone closes nothing, because the clock of a guest says what the guest wants.)
//!
//! # Lines
//!
//! A line is signed by the **device of a member** or by the **key of a link**, and the signature says which of the
//! two. It names the state of the two logs of the space its writer knew: how many entries they had, and the
//! hash of both ends, so nobody names a state that is not there. Whoever reads the log looks up what
//! the writer might do in that state ([`Said::right`]). A line of somebody who may not even comment, one that does
//! not hold, and bytes that are no line are **passed over**: they have a number and say nothing. Every reader comes
//! to the same answer, wherever and whenever they begin. That is why a line that names a state that is not
//! there is not judged at all: it could be there tomorrow. A member's device takes the place of what it names, and
//! from then on it is passed over by everybody. The state that lines name must not go back along a log, or somebody who
//! was put out could go on in the name of yesterday: the merge above this keeps that rule (`State::chain` is its
//! number of the rights), and whoever puts somebody out adds a line at once.
//!
//! All guests of one link sign with one key. A line says which of them wrote it, and another guest of the
//! same link could write that name too. A guest is never taken for a member.
//!
//! # Keys
//!
//! When somebody's right to read ends (a link is stopped, a member goes, the space gets a new key), the document
//! gets a new key before the next line is written. A member's device makes it; a guest waits for that. What
//! somebody has read stays read.
//!
//! The chain of the space holds an entry for each key, with its number and its hash. The device that makes a key writes the
//! file of the key first, then the entry, then its line. So a reader can tell two cases apart:
//!
//! - Ben's line is under key 5, and the state of the chain that it names has an entry for key 5. The file of the key is on
//!   its way to this drive.
//! - The line names a key 5 that has no entry in that state. Nobody made such a key, and everybody passes the line over.
//!
//! Nobody else has a say in it. A member who signs that key 5 "never was" changes the answer for no reader.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::{Duration, Instant},
};

use azlin_seams::{hash32, DeviceId, Domain, Hash32, MemberId, SpaceId};
use azlin_spaces::SpaceRole;
use azul_crypto::{hash::blake3_256, kdf::blake3_derive_key};
use azul_storage::{crypto::DriveKey, meta::Certainty, ops::list_all, Drive, DriveError, Limit};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    chain::{shares, Chain, ChainOp, DocumentKey, LOOKS, LOOK_AGAIN},
    keys::{id16, SecretKeys},
    names::Named,
    older::{not_arrived, KeyOf, Older},
    people::{People, PeopleOp},
    places::{Kept, LOOKED_AT_MAX},
    service::Inner,
    space::{Ready, Space},
    util::{b64, conflict, corrupt, create, denied, hex, invalid, key32, now, random, read, seal, unb64, unseal, Result},
};

/// The longest text of a line, in bytes.
pub const DOCUMENT_LINE_MAX: usize = 64 * 1024;
/// The largest file of a line: the text sealed and written as letters, the names around it, the signature.
pub const LINE_FILE_MAX: u64 = 96 * 1024;
/// The largest snapshot.
pub const SNAPSHOT_MAX: u64 = 64 << 20;
/// The longest word of a device that has the document open.
pub const WORD_MAX: usize = 1024;
/// The largest file of such a word.
pub const NOTE_FILE_MAX: u64 = 8 * 1024;
/// A word that was written so long ago (seconds) is over, whatever it says.
const WORD_OVER_SECS: u64 = 3 * 3600;
/// The most such words that are read.
pub const NOTES_MAX: usize = 256;
/// The longest name of a document.
pub const DOCUMENT_NAME_MAX: usize = 1024;
/// The most links of a space that are open at a time.
pub const DOCUMENT_LINKS_MAX: usize = 1_000;

const LINE_LIMIT: Limit = Limit::new("a line of a document", LINE_FILE_MAX);
const KEY_LIMIT: Limit = Limit::new("a key of a document", 4 << 20);
const BOX_LIMIT: Limit = Limit::new("a key of a document for a link", 16 * 1024);
const SNAPSHOT_LIMIT: Limit = Limit::new("a snapshot of a document", SNAPSHOT_MAX);
const NOTE_LIMIT: Limit = Limit::new("the word of a device", NOTE_FILE_MAX);

const LINE_DOMAIN: Domain = Domain::new("azlin-space-kit-document-line-v1");
const NOTE_DOMAIN: Domain = Domain::new("azlin-space-kit-document-here-v1");
const PROOF_DOMAIN: Domain = Domain::new("azlin-space-kit-document-proof-v1");
const FILE_HASH: &str = "azlin-space-kit document file v1";
const STATE_HASH: &str = "azlin-space-kit document state v1";
const COMMITMENT: &str = "azlin-space-kit document key: commitment v1";
const SPACE_BOX: &str = "azlin-space-kit space key: document keys v1";
const LINES_KEY: &str = "azlin-space-kit document key: lines v1";
const SNAPSHOTS_KEY: &str = "azlin-space-kit document key: snapshots v1";
const NOTES_KEY: &str = "azlin-space-kit document key: here v1";
const FRAMES_KEY: &str = "azlin-space-kit document key: frames v1";
const OLDER_KEY: &str = "azlin-space-kit document key: older key v1";
/// How many files are fetched at once when a reader is behind.
const TOGETHER: u64 = 8;
/// How long what was read of the lists is good for one more line.
const FRESH: Duration = Duration::from_secs(4);

/// What somebody may do in a document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Right {
    Read,
    /// Reads and comments.
    Comment,
    /// Writes.
    Edit,
    /// Writes, and says who else may.
    Manage,
}

impl Right {
    fn word(self) -> Option<&'static str> {
        match self {
            Right::Read => Some("read"),
            Right::Comment => Some("comment"),
            Right::Edit => Some("edit"),
            Right::Manage => None,
        }
    }

    /// The right a link says; there is none that manages.
    pub(crate) fn of_word(word: &str) -> Option<Right> {
        [Right::Read, Right::Comment, Right::Edit].into_iter().find(|r| r.word() == Some(word))
    }

    fn of_role(role: SpaceRole) -> Option<Right> {
        match role {
            SpaceRole::Manager => Some(Right::Manage),
            SpaceRole::Editor => Some(Right::Edit),
            SpaceRole::Viewer => Some(Right::Read),
            SpaceRole::Uploader => None,
        }
    }
}

/// Who wrote a line. The kind is part of what is signed: the id of a link is never taken for one of a device.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Writer {
    /// A device, by its id.
    Device([u8; 16]),
    /// Somebody with a link: its id, and which of its guests (a number the guest's program drew).
    Link { link: [u8; 16], guest: [u8; 16] },
}

/// How many entries the people log and the chain of the space had.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub people: u64,
    pub chain: u64,
}

/// The two signed lists as somebody read them: how many entries, and the newest one of each. A device keeps it beside what it made of
/// the document's lines, to see the next time whether the lists are still those.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lists {
    state: State,
    people: Hash32,
    chain: Hash32,
}

impl Lists {
    pub const LEN: usize = 80;

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let numbers = [self.state.people.to_le_bytes(), self.state.chain.to_le_bytes()];
        [numbers.as_flattened(), self.people.as_bytes(), self.chain.as_bytes()].concat()
    }

    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Lists> {
        let (people, rest) = bytes.split_first_chunk::<8>()?;
        let (chain, rest) = rest.split_first_chunk::<8>()?;
        let (people_head, rest) = rest.split_first_chunk::<32>()?;
        let state = State { people: u64::from_le_bytes(*people), chain: u64::from_le_bytes(*chain) };
        Some(Lists { state, people: Hash32::from_bytes(*people_head), chain: Hash32::from_bytes(<[u8; 32]>::try_from(rest).ok()?) })
    }
}

/// A line, as it counts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentLine {
    /// Its number, from 1.
    pub number: u64,
    /// When it was written, in milliseconds since 1970, by its writer's clock.
    pub at: u64,
    /// `None`: the line is passed over.
    pub said: Option<Said>,
}

/// What a line that counts says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    pub by: Writer,
    /// The member of the device, or the guest: the same for all their devices, sessions and lines.
    pub person: [u8; 16],
    /// The state of the space it names, which is what its writer's right is looked up in.
    pub state: State,
    pub right: Right,
    pub text: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LineBody {
    v: u32,
    space: String,
    doc: String,
    number: u64,
    prev: String,
    at: u64,
    by: Writer,
    state: State,
    /// The hash of the ends of the two logs in that state.
    ends: String,
    epoch: u32,
    text: String,
}

/// The file of a key. It has no signature: the signed entry of the chain holds the hash of the key, and a key from this file counts when it has that hash.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyBody {
    v: u32,
    space: String,
    doc: String,
    number: u32,
    /// Keys from before, by their numbers, sealed under this one: all that no other key opens. A guest whose link was made late opens the newest key, and with
    /// it the others.
    older: BTreeMap<u32, String>,
    /// The epoch of the space key it is sealed under, and the box.
    space_epoch: u32,
    space_box: String,
    links: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct NoteBody {
    v: u32,
    space: String,
    doc: String,
    by: Writer,
    until: u64,
    word: String,
}

/// What a device says to another one over a connection: these are the two ends of it.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProofBody {
    v: u32,
    space: String,
    doc: String,
    by: Writer,
    from: String,
    to: String,
}

/// A device that has the document open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Here {
    pub by: Writer,
    pub person: [u8; 16],
    pub right: Right,
    /// Where it can be reached, as its program wrote it.
    pub word: String,
}

/// A permission link, for whoever hands it out.
#[derive(Clone, Debug)]
pub struct DocumentLink {
    /// Its id, for [`Document::stop_link`].
    pub id: String,
    pub right: Right,
    /// Until when, in seconds since 1970; 0: no end.
    pub until: u64,
    /// What opens it. It goes behind the `#` of an address, which no server is told.
    pub secret: Zeroizing<String>,
}

/// A permission link, for the list of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentLinkInfo {
    pub id: String,
    pub right: Right,
    pub until: u64,
}

/// What a line names and is not there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Missing {
    People,
    Chain,
    Key,
}

enum Judged {
    Line(DocumentLine),
    /// It cannot be said yet.
    Ahead(Missing),
}

/// One key of a document. The keys for each use are made of it.
#[derive(Clone)]
struct DocKey {
    bytes: Zeroizing<[u8; 32]>,
    /// The numbers of the keys that its file opens.
    opens: BTreeSet<u32>,
}

impl DocKey {
    fn commitment(&self) -> [u8; 32] {
        *blake3_derive_key(COMMITMENT, &*self.bytes)
    }

    fn of(&self, what: &str) -> Zeroizing<[u8; 32]> {
        blake3_derive_key(what, &*self.bytes)
    }
}

/// The keys of what the devices that have the document open send each other. A copy for another thread.
#[derive(Clone, Default)]
pub struct FrameKeys {
    newest: u32,
    keys: BTreeMap<u32, Zeroizing<[u8; 32]>>,
    doc: [u8; 16],
}

impl std::fmt::Debug for FrameKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FrameKeys({})", self.newest)
    }
}

impl FrameKeys {
    /// The document they are for ([`Document::id`]).
    #[must_use]
    pub fn document(&self) -> [u8; 16] {
        self.doc
    }

    /// The number of the newest key.
    #[must_use]
    pub fn newest(&self) -> u32 {
        self.newest
    }

    fn context(&self, epoch: u32, from: &[u8; 32]) -> Vec<u8> {
        [&self.doc[..], &epoch.to_le_bytes(), from].concat()
    }

    /// `bytes` for everybody who has the document open, from the device whose connection is `from`.
    ///
    /// # Errors
    ///
    /// There is no key yet.
    pub fn seal(&self, from: &[u8; 32], bytes: &[u8]) -> Result<Vec<u8>> {
        let key = self.keys.get(&self.newest).ok_or_else(|| denied("the document has no key here yet"))?;
        let sealed = seal("a frame", key, &self.context(self.newest, from), bytes)?;
        Ok([&self.newest.to_le_bytes()[..], &sealed].concat())
    }

    /// What `from` sealed. Only the newest key and the one before count: a frame on its way while the key
    /// changed is heard, somebody who was put out is not.
    ///
    /// # Errors
    ///
    /// The key is not known here (yet), or it is not what was sent.
    pub fn open(&self, from: &[u8; 32], bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        let (epoch, sealed) = bytes.split_first_chunk::<4>().ok_or_else(|| corrupt("a frame", "it is too short"))?;
        let epoch = u32::from_le_bytes(*epoch);
        if epoch.saturating_add(1) < self.newest {
            return Err(denied("a frame under a key that is over"));
        }
        let key = self.keys.get(&epoch).ok_or_else(|| denied("a frame under a key that is not known here"))?;
        unseal("a frame", key, &self.context(epoch, from), sealed)
    }
}

/// Who opened it.
enum Me {
    Member(Arc<Inner>, SpaceKeys),
    Guest { keys: SecretKeys, link: [u8; 16], guest: [u8; 16] },
}

impl Me {
    fn writer(&self) -> Writer {
        match self {
            Me::Member(svc, _) => Writer::Device(*svc.me.keys.id.as_bytes()),
            Me::Guest { link, guest, .. } => Writer::Link { link: *link, guest: *guest },
        }
    }

    fn keys(&self) -> &SecretKeys {
        match self {
            Me::Member(svc, _) => &svc.me.keys,
            Me::Guest { keys, .. } => keys,
        }
    }
}

/// A document that several people write.
pub struct Document {
    /// The drive of the account.
    drive: Arc<dyn Drive>,
    space: SpaceId,
    /// The name of its folder.
    folder: [u8; 16],
    me: Me,
    people: People,
    chain: Chain,
    keys: BTreeMap<u32, DocKey>,
    /// The keys that the chain names and whose files were not there at the last look.
    missing_keys: BTreeSet<u32>,
    /// The links that have a box of their own for a key.
    boxed: BTreeSet<(u32, String)>,
    /// When the lists and the keys were read last.
    refreshed: Option<Instant>,
    /// This call has waited for a state to appear.
    waited: bool,
    /// The log was looked at for a hole.
    whole: bool,
    /// The last [`Document::read`] ended before a line that waits.
    cut_short: bool,
    /// The ends of the two logs in the states that lines named.
    ends: BTreeMap<State, Hash32>,
    /// The number of the line that was judged last, and the state that the lines up to it have reached.
    reached: Option<(u64, State)>,
    /// The two logs have another history than when the keys were read.
    other_history: bool,
    /// How often that was so.
    histories: u64,
    /// The hashes of the last files of lines that were read.
    files: BTreeMap<u64, Hash32>,
    /// The line of this device that the drive gave no answer to, and its number. It may be there, or come while the request is
    /// still on its way.
    unclear: Option<(u64, Vec<u8>)>,
}

impl std::fmt::Debug for Document {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Document({}, {:?})", hex(&self.folder), self.me.writer())
    }
}

fn file_hash(bytes: &[u8]) -> Hash32 {
    hash32(FILE_HASH, &[bytes])
}

/// A signed file: the length of what is signed, that, and the signature.
fn signed(keys: &SecretKeys, domain: Domain, body: &impl Serialize) -> Result<Vec<u8>> {
    let raw = serde_json::to_vec(body).map_err(|e| corrupt("a signed file", e.to_string()))?;
    let len = u32::try_from(raw.len()).map_err(|_| invalid("a signed file is too long"))?;
    Ok([&len.to_le_bytes()[..], &raw, &keys.sign(domain, &raw)?].concat())
}

fn parts(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let (len, rest) = bytes.split_first_chunk::<4>()?;
    rest.split_at_checked(u32::from_le_bytes(*len) as usize)
}

/// The name of the file with the key `number` that has the hash `hash`. Two devices that make a key at the same moment write two files, and the first entry in the
/// chain says which of them counts.
fn key_name(number: u32, hash: &str) -> String {
    format!("k/{number:08}-{}.json", hash.get(..32).unwrap_or(hash))
}

/// The number of a guest and the link as one: the person a guest is for all others.
fn guest_person(link: &[u8; 16], guest: &[u8; 16]) -> [u8; 16] {
    let hash = hash32("azlin-space-kit document guest v1", &[link, guest]);
    let mut out = [0u8; 16];
    out.copy_from_slice(hash.as_bytes().get(..16).unwrap_or(&[0; 16]));
    out
}

/// The file at `key`; `Some(Err(()))` when something is there that is larger than any such file. (Said only
/// when it is certain: an answer that got lost is an error, or two readers would come to different documents.)
fn read_or_big(drive: &dyn Drive, key: &str, limit: Limit) -> Result<Option<std::result::Result<Vec<u8>, ()>>> {
    match read(drive, key, limit) {
        Ok(bytes) => Ok(bytes.map(Ok)),
        Err(e) => match drive.head(key) {
            Ok(info) if info.size > limit.max => Ok(Some(Err(()))),
            _ => Err(e),
        },
    }
}

impl Space {
    /// Opens the document `name` of this space for writing together. It begins with its first line.
    ///
    /// # Errors
    ///
    /// `Denied` for a member that does not read, `InvalidConfig` for a name that is none.
    pub fn document(&self, name: &str) -> Result<Document> {
        if name.is_empty() || name.len() > DOCUMENT_NAME_MAX {
            return Err(invalid(format!("a document has a name of 1 to {DOCUMENT_NAME_MAX} bytes")));
        }
        let ready = self.ready()?;
        let folder = ready.names.folder(Named::Document, name)?;
        let me = Me::Member(Arc::clone(&self.svc), SpaceKeys::of(&ready));
        let mut doc = Document::over(Arc::clone(&self.svc.host.drive), self.id, folder, me)?;
        doc.refresh()?;
        Ok(doc)
    }

    fn document_keys(&self) -> Result<SpaceKeys> {
        Ok(SpaceKeys::of(&self.ready()?))
    }
}

/// The keys of the space, as a document needs them: its own keys are sealed under them.
struct SpaceKeys {
    epoch: u32,
    key: DriveKey,
    older: Older,
}

impl SpaceKeys {
    fn of(ready: &Ready) -> SpaceKeys {
        SpaceKeys { epoch: ready.epoch, key: ready.key.clone(), older: ready.older.clone() }
    }

    fn key_of(&self, epoch: u32) -> KeyOf<'_> {
        self.older.key_of((self.epoch, &self.key), epoch)
    }
}

impl Document {
    /// Opens the document of a permission link. `drive` is where the document's folder and the two logs of the
    /// space can be read: the drive itself, or the device that serves them. `guest` is a number the
    /// program drew for this person and keeps for the link.
    ///
    /// # Errors
    ///
    /// `Denied` for a link that is over or never was one.
    pub fn open_link(drive: Arc<dyn Drive>, secret: &str, guest: [u8; 16]) -> Result<Document> {
        let ticket = Ticket::read(secret)?;
        let keys = SecretKeys::of_secret(&ticket.secret)?;
        let me = Me::Guest { keys, link: ticket.link, guest };
        let mut doc = Document::over(drive, SpaceId::from_bytes(ticket.space), ticket.folder, me)?;
        if *doc.people.account.as_bytes() != ticket.account {
            return Err(corrupt("a link", "the place it leads to holds another account"));
        }
        // (The two lists were read just now.)
        doc.read_keys()?;
        doc.refreshed = Some(Instant::now());
        Ok(doc)
    }

    fn over(drive: Arc<dyn Drive>, space: SpaceId, folder: [u8; 16], me: Me) -> Result<Document> {
        let gone = || denied("the document is not there");
        let mut people = People::load(drive.as_ref(), Kept::default())?.ok_or_else(gone)?;
        let first = people.spaces.get(&space).map(|record| record.first).ok_or_else(gone)?;
        let chain = Chain::load(drive.as_ref(), &mut people, space, &first)?.ok_or_else(gone)?;
        Ok(Document {
            drive,
            space,
            folder,
            me,
            people,
            chain,
            keys: BTreeMap::new(),
            missing_keys: BTreeSet::new(),
            boxed: BTreeSet::new(),
            refreshed: None,
            waited: false,
            whole: false,
            cut_short: false,
            ends: BTreeMap::new(),
            reached: None,
            other_history: false,
            histories: 0,
            files: BTreeMap::new(),
            unclear: None,
        })
    }

    // ==== names ====

    /// The name of its folder: the same for everybody who opened it, and it tells nothing.
    #[must_use]
    pub fn id(&self) -> [u8; 16] {
        self.folder
    }

    #[must_use]
    pub fn writer(&self) -> Writer {
        self.me.writer()
    }

    /// Who this is for the others, on every device.
    #[must_use]
    pub fn person(&self) -> [u8; 16] {
        self.person_of(&self.me.writer()).unwrap_or_default()
    }

    fn person_of(&self, by: &Writer) -> Option<[u8; 16]> {
        match by {
            Writer::Device(id) => self.people.devices.get(&DeviceId::from_bytes(*id)).map(|d| *d.member.as_bytes()),
            Writer::Link { link, guest } => Some(guest_person(link, guest)),
        }
    }

    fn at(&self, name: &str) -> String {
        format!("s/{}/d/{}/{name}", hex(self.space.as_bytes()), hex(&self.folder))
    }

    fn context(&self, what: &str, number: u64) -> Vec<u8> {
        format!("space/{}/document/{}/{what}/{number}", hex(self.space.as_bytes()), hex(&self.folder)).into_bytes()
    }

    // ==== who may ====

    /// The two lists as they are now.
    #[must_use]
    pub fn lists(&self) -> Option<Lists> {
        let state = self.state();
        Some(Lists { state, people: self.people.head_as_of(state.people)?, chain: self.chain.head_as_of(state.chain)? })
    }

    /// Whether the lists are those of `lists`, with what was added since. `false`: one of them was exchanged for another history, and the
    /// numbers in what was read then mean something else.
    #[must_use]
    pub fn goes_on_from(&self, lists: &Lists) -> bool {
        self.people.head_as_of(lists.state.people) == Some(lists.people) && self.chain.head_as_of(lists.state.chain) == Some(lists.chain)
    }

    /// How often one of the lists was exchanged for another history while the document was open.
    #[must_use]
    pub fn histories(&self) -> u64 {
        self.histories
    }

    /// How many entries the two logs have, as far as they were read.
    #[must_use]
    pub fn state(&self) -> State {
        State { people: self.people.next, chain: self.chain.next }
    }

    /// What `by` might do in this document in `state`.
    #[must_use]
    pub fn right_of(&self, by: &Writer, state: State) -> Option<Right> {
        if state.people > self.people.next || state.chain > self.chain.next {
            return None;
        }
        match by {
            Writer::Device(id) => {
                let id = DeviceId::from_bytes(*id);
                let member = self.people.devices.get(&id)?.member;
                let active = self.people.is_active(&id, state.people);
                self.chain.role_as_of(&member, state.chain).filter(|_| active).and_then(Right::of_role)
            }
            Writer::Link { link, .. } => {
                let door = self.chain.doors.get(&hex(link)).filter(|door| door.doc == hex(&self.folder))?;
                let stands = door.seq < state.chain
                    && self.chain.shared_all_along(&door.by, door.seq, state.chain)
                    && !self.chain.door_ended(&hex(link), state.chain)
                    && self.people.is_member(&door.by, state.people);
                Right::of_word(&door.right).filter(|_| stands)
            }
        }
    }

    /// What `by` may do now. A link whose end date is over by this device's clock may nothing.
    #[must_use]
    pub fn right_now(&self, by: &Writer) -> Option<Right> {
        if let Writer::Link { link, .. } = by {
            let over = |until: u64| until > 0 && now() > until;
            if self.chain.doors.get(&hex(link)).is_none_or(|door| over(door.until)) {
                return None;
            }
        }
        self.right_of(by, self.state())
    }

    /// What this device may do now.
    #[must_use]
    pub fn my_right(&self) -> Option<Right> {
        self.right_now(&self.me.writer())
    }

    fn verify(&self, by: &Writer, domain: Domain, raw: &[u8], sig: &[u8]) -> bool {
        let what = "a signature";
        match by {
            Writer::Device(id) => {
                self.people.devices.get(&DeviceId::from_bytes(*id)).is_some_and(|d| d.keys.verify(what, domain, raw, sig).is_ok())
            }
            Writer::Link { link, .. } => {
                self.chain.doors.get(&hex(link)).is_some_and(|door| door.keys.verify(what, domain, raw, sig).is_ok())
            }
        }
    }

    /// The hash of the ends of the two logs when they had so many entries. `None` when they have not, and for the
    /// chain of today with the people of yesterday: who went was put out with an entry of both.
    fn ends(&mut self, state: State) -> Option<Hash32> {
        if state.people == 0 || state.chain == 0 || state.people > self.people.next || state.chain > self.chain.next {
            return None;
        }
        if let Some(hash) = self.ends.get(&state) {
            return Some(*hash);
        }
        let (Some(people), Some(chain)) = (self.people.head_as_of(state.people), self.chain.head_as_of(state.chain)) else {
            return None;
        };
        if self.chain.done_before(state.chain).last().is_none_or(|done| done.people > state.people) {
            return None;
        }
        let hash = hash32(STATE_HASH, &[people.as_bytes(), chain.as_bytes()]);
        self.ends.insert(state, hash);
        Some(hash)
    }

    /// Reads what came to the two logs, and the newest key. Makes a new key when somebody's right to read
    /// ended, on a member's device that writes. `true` when the state or the key is another one.
    ///
    /// # Errors
    ///
    /// The drive cannot be read, or a log does not hold.
    pub fn refresh(&mut self) -> Result<bool> {
        if matches!(self.me, Me::Guest { .. }) && self.is_all_read()? {
            self.refreshed = Some(Instant::now());
            return Ok(false);
        }
        let before = (self.state(), self.newest_key());
        self.read_lists()?;
        self.read_keys()?;
        if self.key_due() && matches!(self.me, Me::Member(..)) && self.my_right() >= Some(Right::Edit) {
            self.end_dated_links()?;
            self.make_key()?;
        }
        if matches!(self.me, Me::Member(..)) && self.my_right() >= Some(Right::Edit) {
            self.box_missing()?;
        }
        self.refreshed = Some(Instant::now());
        Ok(before != (self.state(), self.newest_key()))
    }

    /// Whether the entries that were read are still the last ones, and the oldest key that is missing is still missing: all these questions at once, and not
    /// one after the other. (For a guest, each goes to somebody's device and back.)
    fn is_all_read(&self) -> Result<bool> {
        let (Some(people), Some(chain)) = (self.people.next_key(), self.chain.next_key()) else { return Ok(false) };
        if self.keys.is_empty() {
            return Ok(false);
        }
        let mut next = vec![people, chain];
        next.extend(self.missing_keys.first().and_then(|number| Some(self.at(&key_name(*number, &self.note_of(*number)?.key)))));
        let is_missing = |key: &str| match self.drive.head(key) {
            Ok(_) => Ok(false),
            Err(DriveError::NotFound { .. }) => Ok(true),
            Err(e) => Err(e),
        };
        std::thread::scope(|scope| {
            let all: Vec<_> = next.iter().map(|key| scope.spawn(|| is_missing(key))).collect();
            let stopped = |_| Err(DriveError::Io("a reader stopped".into()));
            let answers: Vec<Result<bool>> = all.into_iter().map(|t| t.join().unwrap_or_else(stopped)).collect();
            answers.into_iter().try_fold(true, |all, one| Ok(all && one?))
        })
    }

    fn end_dated_links(&mut self) -> Result<()> {
        let now = now();
        let dated: Vec<String> = self.links().into_iter().filter(|l| l.until > 0 && l.until < now).map(|l| l.id).collect();
        for link in dated {
            self.append(&ChainOp::LinkEnd { link, boxes: BTreeMap::new() })?;
        }
        Ok(())
    }

    /// Reads the two logs until they reach the state `state` that somebody named: a file server can answer from a
    /// moment ago. A state that is still not there was never signed by anybody who may.
    fn reach(&mut self, state: State) -> Result<()> {
        for look in 0..=LOOKS {
            if !self.is_ahead(state) || (look > 0 && self.waited) {
                break;
            }
            if look > 0 {
                std::thread::sleep(LOOK_AGAIN);
            }
            self.read_lists()?;
        }
        // Once for each call from outside, however many such lines there are.
        self.waited = true;
        Ok(())
    }

    fn append(&mut self, what: &ChainOp) -> Result<()> {
        self.append_if(|_| Some(what.clone()))
    }

    /// Adds what `make` says of the chain as it is at that moment; `None` adds no entry.
    fn append_if(&mut self, make: impl Fn(&Chain) -> Option<ChainOp>) -> Result<()> {
        let Me::Member(svc, _) = &self.me else { return Err(denied("a guest changes nobody's rights")) };
        let svc = Arc::clone(svc);
        self.with_lists(|doc| doc.chain.append(doc.drive.as_ref(), &mut doc.people, &svc.me.keys, |chain, _| Ok(make(chain))))
    }

    /// Reads what came to the two logs.
    fn read_lists(&mut self) -> Result<()> {
        self.with_lists(|doc| {
            doc.people.refresh(doc.drive.as_ref())?;
            doc.chain.refresh(doc.drive.as_ref(), &mut doc.people).map(|_| ())
        })
    }

    /// Does something that may read the two logs. When one of them has another history then than before (`places`), what was
    /// known by the old one is looked at anew.
    fn with_lists(&mut self, act: impl FnOnce(&mut Document) -> Result<()>) -> Result<()> {
        let before = self.state();
        let heads = |doc: &Document| (doc.people.head_as_of(before.people), doc.chain.head_as_of(before.chain));
        let were = heads(self);
        let done = act(self);
        if heads(self) != were {
            self.ends.clear();
            self.reached = None;
            self.other_history = true;
            self.histories += 1;
        }
        done
    }

    // ==== links ====

    /// The links of this document that stand.
    #[must_use]
    pub fn links(&self) -> Vec<DocumentLinkInfo> {
        let state = self.state();
        self.chain
            .doors
            .iter()
            .filter_map(|(id, door)| {
                let link = id16("a link", id).ok()?;
                let right = self.right_of(&Writer::Link { link, guest: [0; 16] }, state)?;
                Some(DocumentLinkInfo { id: id.clone(), right, until: door.until })
            })
            .collect()
    }

    /// Makes a permission link: whoever has it may do `right` in this document, until `until` (seconds since
    /// 1970; 0: until it is stopped).
    ///
    /// # Errors
    ///
    /// `Denied` for somebody who does not share here, `InvalidConfig` for a right no link has.
    pub fn make_link(&mut self, right: Right, until: u64) -> Result<DocumentLink> {
        let word = right.word().ok_or_else(|| invalid("a link does not manage a document"))?;
        self.refresh()?;
        if self.keys.is_empty() {
            self.make_key()?;
        }
        let secret = Zeroizing::new(random::<32>()?);
        let keys = SecretKeys::of_secret(&secret)?;
        let link = random::<16>()?;
        // The key first: a link that is in the list opens the document.
        let newest = self.newest_key();
        let key = self.keys.get(&newest).ok_or_else(|| denied("the document has no key yet"))?;
        let sealed = keys.public.seal("a key of a document", &self.context("link", u64::from(newest)), &*key.bytes)?;
        self.drive.put(&self.at(&format!("k/{newest:08}-{}.box", hex(&link))), &sealed)?;
        self.append(&ChainOp::Link {
            link: hex(&link),
            doc: hex(&self.folder),
            keys: keys.public.clone(),
            right: word.to_string(),
            until,
        })?;
        // The key was changed in between, before the link was in the list.
        self.read_keys()?;
        if self.newest_key() != newest {
            self.box_for(&hex(&link))?;
        }
        let ticket = Ticket {
            account: *self.people.account.as_bytes(),
            space: *self.space.as_bytes(),
            folder: self.folder,
            link,
            secret,
        };
        Ok(DocumentLink { id: hex(&link), right, until, secret: ticket.text() })
    }

    /// Seals the newest key for links that were made after it, or at the same moment on another device: whoever made
    /// the key did not know of them. Every device that writes looks, each link and key once.
    fn box_missing(&mut self) -> Result<()> {
        let newest = self.newest_key();
        let links: Vec<String> = self.links().into_iter().map(|l| l.id).collect();
        for number in self.unopened_keys() {
            // The maker of this key sealed it for the links that he knew.
            let knew = self.note_of(number).map_or(0, |note| note.knew);
            let after = |id: &&String| self.chain.doors.get(*id).is_some_and(|door| door.seq >= knew);
            let late: Vec<String> = links.iter().filter(after).cloned().collect();
            for link in late {
                if self.boxed.contains(&(number, link.clone())) {
                    continue;
                }
                match self.drive.head(&self.at(&format!("k/{number:08}-{link}.box"))) {
                    Ok(_) => {}
                    Err(DriveError::NotFound { .. }) => self.box_for(number, &link)?,
                    Err(e) => return Err(e),
                }
                self.boxed.insert((number, link));
            }
        }
        Ok(())
    }

    fn box_for(&self, number: u32, link: &str) -> Result<()> {
        let key = self.keys.get(&number).ok_or_else(|| denied("the document has no key yet"))?;
        let door = self.chain.doors.get(link).ok_or_else(|| denied("there is no such link"))?;
        let sealed = door.keys.seal("a key of a document", &self.context("link", u64::from(number)), &*key.bytes)?;
        self.drive.put(&self.at(&format!("k/{number:08}-{link}.box")), &sealed)
    }

    /// The keys here that no other key opens: the newest one, and one that came later than the key after it.
    fn unopened_keys(&self) -> Vec<u32> {
        self.keys.keys().copied().filter(|number| !self.keys.values().any(|key| key.opens.contains(number))).collect()
    }

    /// Ends a link: from now on it writes nothing, and what is written from now on it does not read.
    ///
    /// # Errors
    ///
    /// `Denied` for somebody who does not share here.
    pub fn stop_link(&mut self, link: &str) -> Result<()> {
        self.append(&ChainOp::LinkEnd { link: link.to_string(), boxes: BTreeMap::new() })?;
        self.refresh().map(|_| ())
    }

    // ==== keys ====

    /// The number of the newest key; 0: none yet.
    #[must_use]
    pub fn newest_key(&self) -> u32 {
        self.keys.last_key_value().map_or(0, |(n, _)| *n)
    }

    /// The keys of the frames, for the thread that sends them.
    #[must_use]
    pub fn frame_keys(&self) -> FrameKeys {
        let keys = self.keys.iter().rev().take(2).map(|(n, key)| (*n, key.of(FRAMES_KEY))).collect();
        FrameKeys { newest: self.newest_key(), keys, doc: self.folder }
    }

    /// Whether somebody could read before who must not any more, since the newest key was made.
    fn key_due(&self) -> bool {
        if self.keys.is_empty() {
            return true;
        }
        let from = self.note_of(self.newest_key()).map_or(0, |note| note.knew);
        let taken = self.chain.done.iter().filter(|done| done.seq >= from).any(|done| match &done.what {
            ChainOp::LinkEnd { link, .. } => self.chain.doors.get(link).is_some_and(|door| door.doc == hex(&self.folder)),
            ChainOp::Revoke { .. } | ChainOp::Rekey { .. } | ChainOp::Seen => true,
            // Somebody who shared here shares no more: the links they made are over, too.
            ChainOp::Grant { member, role } => {
                role == SpaceRole::Uploader.as_str()
                    || (!role.parse().is_ok_and(shares)
                        && self.chain.doors.values().any(|door| door.doc == hex(&self.folder) && hex(door.by.as_bytes()) == *member))
            }
            _ => false,
        });
        taken || self.links_over()
    }

    fn links_over(&self) -> bool {
        let now = now();
        self.links().iter().any(|l| l.until > 0 && l.until < now)
    }

    /// What the chain says of the key `number`.
    fn note_of(&self, number: u32) -> Option<&DocumentKey> {
        let place = usize::try_from(number.checked_sub(1)?).ok()?;
        self.chain.document_keys(&hex(&self.folder)).get(place)
    }

    /// The name of the file with the key `number` in the folder of the document; `None` when the chain names no such key.
    pub(crate) fn key_file(&mut self, number: u32) -> Result<Option<String>> {
        if self.note_of(number).is_none() {
            self.read_lists()?;
        }
        Ok(self.note_of(number).map(|note| key_name(number, &note.key)))
    }

    /// Opens the keys that the chain names and this device has not opened yet. One whose file is not there is noted as missing, and looked for again with the
    /// next call. A file whose key has another hash than the chain says is damaged, and its key is missing, too.
    fn read_keys(&mut self) -> Result<()> {
        if std::mem::take(&mut self.other_history) {
            self.keys.clear();
        }
        let notes = self.chain.document_keys(&hex(&self.folder)).iter().cloned();
        let notes: Vec<(u32, DocumentKey)> = (1..).zip(notes).filter(|(number, _)| !self.keys.contains_key(number)).collect();
        // The newest one first: it opens those before it.
        let mut sealed: BTreeMap<u32, (DocKey, String)> = BTreeMap::new();
        let mut opened: BTreeMap<u32, DocKey> = BTreeMap::new();
        let mut missing: BTreeSet<u32> = BTreeSet::new();
        for (number, note) in notes.into_iter().rev() {
            let what = format!("the key {number} of a document");
            let file = read_or_big(self.drive.as_ref(), &self.at(&key_name(number, &note.key)), KEY_LIMIT)?;
            let is_ours = |body: &KeyBody| body.v == 1 && body.space == hex(self.space.as_bytes()) && body.doc == hex(&self.folder) && body.number == number;
            let body = file.and_then(std::result::Result::ok).and_then(|bytes| serde_json::from_slice::<KeyBody>(&bytes).ok()).filter(is_ours);
            let from_a_newer_one = sealed.get(&number).and_then(|(key, sealed)| {
                unb64(&what, sealed).and_then(|sealed| unseal(&what, &key.of(OLDER_KEY), &self.context("older", u64::from(number)), &sealed)).ok()
            });
            let bytes = match (from_a_newer_one, &body) {
                (Some(bytes), _) => Some(bytes),
                (None, Some(body)) => self.open_box(body)?,
                (None, None) => None,
            };
            let older = body.as_ref().map(|body| body.older.clone()).unwrap_or_default();
            let key = bytes.and_then(|bytes| key32(&what, &bytes).ok()).map(|bytes| DocKey { bytes, opens: older.keys().copied().collect() });
            match (key.filter(|key| hex(&key.commitment()) == note.key), &self.me, body) {
                (Some(key), _, _) => {
                    sealed.extend(older.into_iter().map(|(before, sealed)| (before, (key.clone(), sealed))));
                    opened.insert(number, key);
                }
                // The box for a link comes a moment later than the link.
                (None, Me::Guest { .. }, Some(_)) => return Err(denied("the document's key is not for this device")),
                (None, Me::Guest { .. } | Me::Member(..), _) => {
                    missing.insert(number);
                }
            }
        }
        self.keys.append(&mut opened);
        self.missing_keys = missing;
        Ok(())
    }

    /// Asked before the first key is made: a new document has no lines. A line of somebody who writes here is from a key that the chain does not name.
    ///
    /// # Errors
    ///
    /// `NotArrived` when the line knows more entries of the chain than this device: the entry of its key is one of them. `Denied` for a document from before the
    /// chain named the keys.
    fn has_no_lines(&self) -> Result<()> {
        let Some(Ok(bytes)) = read_or_big(self.drive.as_ref(), &self.line_at(1), LINE_LIMIT)? else { return Ok(()) };
        if !self.is_signed_line(1, &bytes) {
            return Ok(());
        }
        let body = parts(&bytes).and_then(|(raw, _)| serde_json::from_slice::<LineBody>(raw).ok());
        if body.is_some_and(|body| self.is_ahead(body.state)) {
            return Err(DriveError::NotArrived { key: self.chain.next_key().unwrap_or_default(), what: "the newest entries of this space" });
        }
        Err(denied("this document was made by an older version. Make a new one and copy the text there"))
    }

    fn missing(&self, state: State) -> Missing {
        if state.people > self.people.next { Missing::People } else { Missing::Chain }
    }

    /// Says for everybody that what these files name never was.
    fn say_never(&mut self, missing: Missing, files: Vec<String>) -> Result<()> {
        let Me::Member(svc, _) = &self.me else { return Err(denied("a guest settles nothing")) };
        let svc = Arc::clone(svc);
        if missing == Missing::People {
            svc.append(&PeopleOp::Never { files }, None)?;
        } else {
            self.append(&ChainOp::Never { files })?;
        }
        self.read_lists()
    }

    /// The keys of the space, read again: it gets a new one when somebody goes.
    fn space_keys(&mut self) -> Result<()> {
        let Me::Member(svc, _) = &self.me else { return Ok(()) };
        let svc = Arc::clone(svc);
        // (Somebody who has no role in the space any more has no newer keys.)
        if let Some(space) = Space::open_id(&crate::Service { inner: Arc::clone(&svc) }, self.space)? {
            self.me = Me::Member(svc, space.document_keys()?);
        }
        Ok(())
    }

    fn open_box(&mut self, body: &KeyBody) -> Result<Option<Zeroizing<Vec<u8>>>> {
        let what = "a key of a document";
        let number = u64::from(body.number);
        if matches!(&self.me, Me::Member(_, keys) if !matches!(keys.key_of(body.space_epoch), KeyOf::Is(_))) {
            self.space_keys()?;
        }
        match &self.me {
            Me::Member(_, keys) => {
                let key = match keys.key_of(body.space_epoch) {
                    KeyOf::Is(key) => blake3_derive_key(SPACE_BOX, key.as_bytes()),
                    KeyOf::NotArrived { file } => return Err(not_arrived(file)),
                    KeyOf::Unknown => return Ok(None),
                };
                Ok(unseal(what, &key, &self.context("key", number), &unb64(what, &body.space_box)?).ok())
            }
            Me::Guest { keys, link, .. } => {
                let sealed = match body.links.get(&hex(link)) {
                    Some(text) => Some(unb64(what, text)?),
                    None => {
                        let at = self.at(&format!("k/{:08}-{}.box", body.number, hex(link)));
                        read(self.drive.as_ref(), &at, BOX_LIMIT)?
                    }
                };
                Ok(sealed.and_then(|sealed| keys.open(what, &self.context("link", number), &sealed).ok()))
            }
        }
    }

    /// Makes the next key, for the members as they are now and the links that stand, if one is due.
    fn make_key(&mut self) -> Result<()> {
        for _ in 0..8 {
            let Me::Member(svc, _) = &self.me else { return Err(denied("the document waits for a member to give it a new key")) };
            let svc = Arc::clone(svc);
            // The key of the space as it is now: it was changed if a member went.
            let space = Space::open_id(&crate::Service { inner: Arc::clone(&svc) }, self.space)?
                .ok_or_else(|| denied("the space is not there any more"))?;
            space.ready_to_write("a viewer makes no key")?;
            let mine = space.document_keys()?;
            let (space_epoch, space_key) = (mine.epoch, mine.key.clone());
            self.me = Me::Member(Arc::clone(&svc), mine);
            self.read_lists()?;
            self.read_keys()?;
            if !self.key_due() {
                // Another device has made it meanwhile.
                return Ok(());
            }
            if self.chain.log_begun(&hex(&self.folder)).is_none() {
                // The document begins: the space has it in its list.
                self.append(&ChainOp::Logs { folders: vec![hex(&self.folder)] })?;
            }
            let doc = hex(&self.folder);
            if self.chain.document_keys(&doc).is_empty() {
                self.has_no_lines()?;
            }
            let number = u32::try_from(self.chain.document_keys(&doc).len() + 1).map_err(|_| invalid("the document has too many keys"))?;
            let n = u64::from(number);
            let knew = self.chain.next;
            let what = "a new key of a document";
            let mut older = BTreeMap::new();
            let mut key = DocKey { bytes: Zeroizing::new(random::<32>()?), opens: BTreeSet::new() };
            for before in self.unopened_keys() {
                let Some(old) = self.keys.get(&before) else { continue };
                older.insert(before, b64(&seal(what, &key.of(OLDER_KEY), &self.context("older", u64::from(before)), &*old.bytes)?));
                key.opens.insert(before);
            }
            let sealed = seal(what, &blake3_derive_key(SPACE_BOX, space_key.as_bytes()), &self.context("key", n), &*key.bytes)?;
            let mut links = BTreeMap::new();
            for link in self.links() {
                if let Some(door) = self.chain.doors.get(&link.id) {
                    links.insert(link.id, b64(&door.keys.seal(what, &self.context("link", n), &*key.bytes)?));
                }
            }
            let body = KeyBody {
                v: 1,
                space: hex(self.space.as_bytes()),
                doc: doc.clone(),
                number,
                older,
                space_epoch,
                space_box: b64(&sealed),
                links,
            };
            let bytes = serde_json::to_vec(&body).map_err(|e| corrupt(what, e.to_string()))?;
            let hash = hex(&key.commitment());
            let at = self.at(&key_name(number, &hash));
            create(self.drive.as_ref(), &at, &bytes)?;
            let entry = ChainOp::DocumentKey { doc: doc.clone(), number, key: hash.clone(), knew };
            self.append_if(|chain| chain.is_next_document_key(&doc, number).then(|| entry.clone()))?;
            if self.note_of(number).is_some_and(|note| note.key == hash) {
                self.keys.insert(number, key);
            } else {
                // drop: the entry of another device was first, so the chain names its key and no reader looks for this file
                let _ = self.drive.delete(&at);
            }
            // (Its own key is enough unless somebody went since. The key of another device is read with the next round.)
            if self.keys.contains_key(&number) && !self.key_due() {
                return Ok(());
            }
        }
        Err(conflict("the key of the document (it kept changing)"))
    }

    // ==== the log ====

    /// What the file of the line `number` says, the same for everybody; `prev` is the hash of the file before it.
    ///
    /// Everybody has to come to the same answer whenever they read. So a line that names a state that is not there is
    /// neither taken nor passed over: it could be there tomorrow. The log ends before it until
    /// that is settled ([`Document::settle`]).
    ///
    /// A line that names a state of a history that was lost since is judged by what the lines before it have reached, as in
    /// the logs of a space. It counts no more than one that names an older state, and no less.
    fn judge(&mut self, number: u64, prev: Hash32, bytes: &std::result::Result<Vec<u8>, ()>) -> Result<Judged> {
        let before = self.reached.filter(|(last, _)| last + 1 == number).map(|(_, state)| state);
        let judged = self.judge_after(before, number, prev, bytes)?;
        if matches!(judged, Judged::Line(_)) && self.reached.is_none_or(|(last, _)| last != number) {
            self.reached = before.map(|state| (number, state));
        }
        Ok(judged)
    }

    /// The state in which the document was begun.
    fn begun(&self) -> State {
        self.chain.log_begun(&hex(&self.folder)).map_or(State { people: 0, chain: 0 }, |at| State { people: at.people, chain: at.chain })
    }

    /// The state that the lines before `number` have reached: that of the last one that names one of these histories.
    fn reached_before(&mut self, number: u64) -> Result<State> {
        for number in (1..number).rev() {
            let Some(Ok(bytes)) = read_or_big(self.drive.as_ref(), &self.line_at(number), LINE_LIMIT)? else { continue };
            let Some((raw, sig)) = parts(&bytes) else { continue };
            let Ok(body) = serde_json::from_slice::<LineBody>(raw) else { continue };
            let ours = body.v == 1 && body.space == hex(self.space.as_bytes()) && body.doc == hex(&self.folder) && body.number == number;
            let named = self.ends(body.state).is_some_and(|ends| hex(ends.as_bytes()) == body.ends);
            if ours && named && self.verify(&body.by, LINE_DOMAIN, raw, sig) {
                return Ok(body.state);
            }
        }
        Ok(self.begun())
    }

    fn judge_after(&mut self, before: Option<State>, number: u64, prev: Hash32, bytes: &std::result::Result<Vec<u8>, ()>) -> Result<Judged> {
        let mut line = DocumentLine { number, at: 0, said: None };
        let over = |line: DocumentLine| Ok(Judged::Line(line));
        let Ok(bytes) = bytes else { return over(line) };
        let Some((raw, sig)) = parts(bytes) else { return over(line) };
        let Ok(body) = serde_json::from_slice::<LineBody>(raw) else { return over(line) };
        line.at = body.at;
        if body.v != 1
            || body.space != hex(self.space.as_bytes())
            || body.doc != hex(&self.folder)
            || body.number != number
            || body.prev != hex(prev.as_bytes())
        {
            return over(line);
        }
        let state = body.state;
        // The signature first: nobody waits for something anybody can write.
        let is_known = |doc: &Document| match body.by {
            Writer::Device(id) => doc.people.devices.contains_key(&DeviceId::from_bytes(id)),
            Writer::Link { link, .. } => doc.chain.doors.contains_key(&hex(&link)),
        };
        if is_known(self) && !self.verify(&body.by, LINE_DOMAIN, raw, sig) {
            return over(line);
        }
        if self.is_ahead(state) {
            self.reach(state)?;
        }
        if self.people.never_was(bytes, state.people) || self.chain.never_was(bytes, state.chain) {
            return over(line);
        }
        if self.is_ahead(state) {
            return Ok(Judged::Ahead(self.missing(state)));
        }
        if !is_known(self) || !self.verify(&body.by, LINE_DOMAIN, raw, sig) {
            return over(line);
        }
        // A line of a history that was lost names entries that have other numbers now: its key counts when the chain has it at all.
        let (state, known) = if self.ends(state).is_some_and(|ends| hex(ends.as_bytes()) == body.ends) {
            (state, state.chain)
        } else {
            match before {
                Some(before) => (before, u64::MAX),
                None => (self.reached_before(number)?, u64::MAX),
            }
        };
        self.reached = Some((number, state));
        let right = self.right_of(&body.by, state).filter(|right| *right >= Right::Comment);
        let (Some(right), Some(person)) = (right, self.person_of(&body.by)) else { return over(line) };
        if self.note_of(body.epoch).is_none_or(|note| note.seq >= known) {
            // Whoever writes under a key has read its entry. So this key was never made.
            return over(line);
        }
        if !self.keys.contains_key(&body.epoch) && !self.missing_keys.contains(&body.epoch) {
            self.read_keys()?;
        }
        let Some(key) = self.keys.get(&body.epoch) else { return Ok(Judged::Ahead(Missing::Key)) };
        let key = key.of(LINES_KEY);
        let what = "a line of a document";
        let text = unb64(what, &body.text).and_then(|sealed| unseal(what, &key, &self.context("line", number), &sealed));
        let Ok(text) = text else { return over(line) };
        line.said = Some(Said { by: body.by, person, state, right, text: text.to_vec() });
        over(line)
    }

    fn is_ahead(&self, state: State) -> bool {
        state.people > self.people.next || state.chain > self.chain.next
    }

    /// Takes the place of the state that the line `number` names and that is not there: then it never was, and the line says nothing,
    /// today and for whoever comes later. Somebody who shares in the space does it; everybody else waits. For a line whose key is
    /// missing, everybody waits: the chain says that the key was made.
    fn settle(&mut self, number: u64, missing: Missing) -> Result<()> {
        // (No refusal: this device is as welcome as before.)
        let waits = || conflict("the document (it waits for a member: a line in it names what is not there)");
        if missing == Missing::Key || !matches!(self.me, Me::Member(..)) || self.my_right() < Some(Right::Edit) {
            return Err(waits());
        }
        let mut files = Vec::new();
        while files.len() < LOOKED_AT_MAX {
            let at = self.line_at(number + files.len() as u64);
            let Some(Ok(bytes)) = read_or_big(self.drive.as_ref(), &at, LINE_LIMIT)? else { break };
            files.push(crate::places::file_hash(&bytes));
        }
        self.say_never(missing, files)
    }

    /// [`Document::judge`], and what cannot be judged yet is settled if this device may.
    fn judge_for_good(&mut self, number: u64, prev: Hash32, bytes: &std::result::Result<Vec<u8>, ()>) -> Result<DocumentLine> {
        for _ in 0..4 {
            match self.judge(number, prev, bytes)? {
                Judged::Line(line) => return Ok(line),
                Judged::Ahead(missing) => self.settle(number, missing)?,
            }
        }
        Err(conflict("the document (what a line names kept changing)"))
    }

    fn line_at(&self, number: u64) -> String {
        self.at(&format!("l/{number:012}.rec"))
    }

    /// The hash of the file of the line `number`; `None` when there is no such line.
    fn hash_of_line(&mut self, number: u64) -> Result<Option<Hash32>> {
        if number == 0 {
            return Ok(Some(Hash32::ZERO));
        }
        if let Some(hash) = self.files.get(&number) {
            return Ok(Some(*hash));
        }
        let bytes = read_or_big(self.drive.as_ref(), &self.line_at(number), LINE_LIMIT)?;
        Ok(bytes.map(|bytes| self.note_file(number, &bytes)))
    }

    fn note_file(&mut self, number: u64, bytes: &std::result::Result<Vec<u8>, ()>) -> Hash32 {
        let hash = bytes.as_ref().map_or(Hash32::ZERO, |b| file_hash(b));
        self.files.insert(number, hash);
        while self.files.len() > 1_000 {
            self.files.pop_first();
        }
        hash
    }

    /// The lines from the number `from` on, at most `most`. Fewer than `most`: these are all.
    ///
    /// # Errors
    ///
    /// The drive cannot be read; there is no line before `from`; a line is missing in the middle; and `Denied` while
    /// the next line waits for a member ([`Document::settle`]).
    pub fn read(&mut self, from: u64, most: usize) -> Result<Vec<DocumentLine>> {
        let from = from.max(1);
        (self.waited, self.cut_short) = (false, false);
        self.clear_up()?;
        let Some(mut prev) = self.hash_of_line(from - 1)? else {
            return Err(corrupt("a document", format!("it has no line {}", from - 1)));
        };
        let mut out: Vec<DocumentLine> = Vec::new();
        let mut at_once = 2.min(most as u64);
        while out.len() < most {
            let files = self.fetch(from + out.len() as u64, at_once)?;
            let whole = files.len() as u64 == at_once;
            for bytes in files {
                let number = from + out.len() as u64;
                match self.judge_for_good(number, prev, &bytes) {
                    Ok(line) => out.push(line),
                    // What was read counts; the rest says why the next time.
                    Err(_) if !out.is_empty() => {
                        self.cut_short = true;
                        return Ok(out);
                    }
                    Err(e) => return Err(e),
                }
                prev = self.note_file(number, &bytes);
            }
            if !whole {
                if !self.whole {
                    self.check_end(from + out.len() as u64)?;
                    self.whole = true;
                }
                break;
            }
            let many = if matches!(self.me, Me::Guest { .. }) { TOGETHER * 3 } else { TOGETHER };
            at_once = (at_once * 2).min(many).min((most - out.len().min(most)) as u64);
        }
        Ok(out)
    }

    /// Whether the last [`Document::read`] ended before a line that cannot be judged yet, and not at the end.
    #[must_use]
    pub fn is_cut_short(&self) -> bool {
        self.cut_short
    }

    /// The line `number` is not there. If one lies behind it the log has a hole, and whoever wrote into it would be
    /// heard by some and not by others.
    fn check_end(&self, number: u64) -> Result<()> {
        let behind = read_or_big(self.drive.as_ref(), &self.line_at(number + 1), LINE_LIMIT)?;
        self.check_hole(number, behind.into_iter().map(|bytes| (number + 1, bytes)))
    }

    /// The same for files that were read behind it. (Only a line that somebody signed who may write is one: anybody
    /// who can store a file could else end the document for all.)
    fn check_hole(&self, number: u64, behind: impl Iterator<Item = (u64, std::result::Result<Vec<u8>, ()>)>) -> Result<()> {
        let mut signed = behind.filter(|(at, bytes)| bytes.as_ref().is_ok_and(|bytes| self.is_signed_line(*at, bytes)));
        if signed.next().is_none() {
            return Ok(());
        }
        match self.drive.head(&self.line_at(number)) {
            // (Two lines came since: the first of them is there now.)
            Ok(_) => Ok(()),
            Err(DriveError::NotFound { .. }) => Err(corrupt("a document", format!("its line {number} is missing, and there are later ones"))),
            Err(e) => Err(e),
        }
    }

    /// Whether somebody who may write here signed these bytes as the line `number`.
    fn is_signed_line(&self, number: u64, bytes: &[u8]) -> bool {
        let Some((raw, sig)) = parts(bytes) else { return false };
        let Ok(body) = serde_json::from_slice::<LineBody>(raw) else { return false };
        let ours = body.v == 1 && body.space == hex(self.space.as_bytes()) && body.doc == hex(&self.folder) && body.number == number;
        ours && self.right_now(&body.by) >= Some(Right::Comment) && self.verify(&body.by, LINE_DOMAIN, raw, sig)
    }

    /// The files of the lines from `from` on, until one is missing, `count` at once. A hole among them is an error.
    fn fetch(&self, from: u64, count: u64) -> Result<Vec<std::result::Result<Vec<u8>, ()>>> {
        let get = |number: u64| read_or_big(self.drive.as_ref(), &self.line_at(number), LINE_LIMIT);
        let answers: Vec<Result<Option<std::result::Result<Vec<u8>, ()>>>> = if count <= 1 {
            vec![get(from)]
        } else {
            std::thread::scope(|scope| {
                let all: Vec<_> = (from..from + count).map(|n| scope.spawn(move || get(n))).collect();
                all.into_iter().map(|t| t.join().unwrap_or_else(|_| Err(DriveError::Io("a reader stopped".into())))).collect()
            })
        };
        let mut out = Vec::new();
        let mut answers = (from..).zip(answers);
        for (_, answer) in answers.by_ref() {
            match answer? {
                Some(bytes) => out.push(bytes),
                None => break,
            }
        }
        self.check_hole(from + out.len() as u64, answers.filter_map(|(at, answer)| Some((at, answer.ok()??))))?;
        Ok(out)
    }

    /// A line that got no answer from the drive is written again, at the same place, until there is one. Then it is there or
    /// somebody else's is, and the request of before comes to nothing whenever it arrives. Without that the line could
    /// appear after its author read the log, found it missing, and wrote the same words into another one.
    fn clear_up(&mut self) -> Result<()> {
        let Some((number, bytes)) = &self.unclear else { return Ok(()) };
        if let Err(e) = create(self.drive.as_ref(), &self.line_at(*number), bytes) {
            match e.certainty() {
                Certainty::Unknown | Certainty::NotAttempted => return Err(e),
                // (Whoever is not allowed to write it now was not a moment ago, either.)
                Certainty::Refused => {}
            }
        }
        self.unclear = None;
        Ok(())
    }

    /// Adds a line behind the last one and answers its number. `known` is the last number the caller read.
    ///
    /// # Errors
    ///
    /// `Denied` for somebody who may not comment, and while the document waits for a new key; what the drive
    /// says. A line whose answer was lost may be there all the same: the next [`Document::read`] knows.
    pub fn add(&mut self, known: u64, text: &[u8]) -> Result<u64> {
        if text.len() > DOCUMENT_LINE_MAX {
            return Err(invalid(format!("a line has at most {DOCUMENT_LINE_MAX} bytes, this one has {}", text.len())));
        }
        self.clear_up()?;
        // (Everything up to the last file that was looked at here was judged.)
        let mut known = known.max(self.files.last_key_value().map_or(0, |(n, _)| *n));
        self.waited = false;
        for n in 0..64 {
            // Read again now and then: a key or a right that ended is not used for one more line. (Where that is a
            // moment late the line names the state of before, and nobody takes it.)
            if n % 4 == 3 || self.refreshed.is_none_or(|at| at.elapsed() > FRESH) {
                self.refresh()?;
            }
            if self.my_right() < Some(Right::Comment) {
                return Err(denied("this document can only be read here"));
            }
            if self.key_due() {
                return Err(denied("the document waits for a member to give it a new key"));
            }
            let mut prev = self.hash_of_line(known)?.ok_or_else(|| corrupt("a document", "its last lines are gone"))?;
            // (Two at once: that also shows a hole. While many write, the one who asks least often gets the place.)
            loop {
                let files = self.fetch(known + 1, 2)?;
                let more = files.len() == 2;
                for bytes in files {
                    // A line that waits is settled first: what stands behind it must not depend on what it turns out to be.
                    self.judge_for_good(known + 1, prev, &bytes)?;
                    prev = self.note_file(known + 1, &bytes);
                    known += 1;
                }
                if !more {
                    break;
                }
            }
            let number = known + 1;
            let bytes = self.line_file(number, prev, text)?;
            match create(self.drive.as_ref(), &self.line_at(number), &bytes) {
                Ok(true) => {
                    self.note_file(number, &Ok(bytes));
                    return Ok(number);
                }
                Ok(false) => {
                    // (The request may have been sent twice on its way, and the first one was heard: then it is this very line.)
                    if read_or_big(self.drive.as_ref(), &self.line_at(number), LINE_LIMIT)?.is_some_and(|there| there.as_ref() == Ok(&bytes)) {
                        self.note_file(number, &Ok(bytes));
                        return Ok(number);
                    }
                }
                Err(e) => {
                    match e.certainty() {
                        Certainty::Unknown => self.unclear = Some((number, bytes)),
                        Certainty::Refused | Certainty::NotAttempted => {}
                    }
                    return Err(e);
                }
            }
        }
        Err(conflict("the document (too many write it at once)"))
    }

    fn line_file(&mut self, number: u64, prev: Hash32, text: &[u8]) -> Result<Vec<u8>> {
        let (epoch, key) = self.keys.last_key_value().ok_or_else(|| denied("the document has no key yet"))?;
        let (epoch, key) = (*epoch, key.of(LINES_KEY));
        let sealed = seal("a line of a document", &key, &self.context("line", number), text)?;
        let state = self.state();
        let ends = self.ends(state).ok_or_else(|| corrupt("a space", "its logs have no end"))?;
        let body = LineBody {
            v: 1,
            space: hex(self.space.as_bytes()),
            doc: hex(&self.folder),
            number,
            prev: hex(prev.as_bytes()),
            at: now().saturating_mul(1000),
            by: self.me.writer(),
            state,
            ends: hex(ends.as_bytes()),
            epoch,
            text: b64(&sealed),
        };
        signed(self.me.keys(), LINE_DOMAIN, &body)
    }

    /// Whether the line `number` was read here or lies in the folder.
    pub(crate) fn has_line(&self, number: u64) -> bool {
        self.files.contains_key(&number) || self.drive.head(&self.line_at(number)).is_ok()
    }

    /// Whether `bytes` is the next line of `by` behind the last one here: for a device that serves the folder
    /// and lets nothing else in.
    pub(crate) fn is_next_line(&mut self, number: u64, bytes: &[u8], by: &Writer) -> Result<bool> {
        if number == 0 || bytes.len() as u64 > LINE_FILE_MAX || self.right_now(by) < Some(Right::Comment) {
            return Ok(false);
        }
        // Nobody lets this device wait: its lists were read a moment ago.
        self.waited = true;
        let Some(prev) = self.hash_of_line(number - 1)? else { return Ok(false) };
        let Judged::Line(line) = self.judge(number, prev, &Ok(bytes.to_vec()))? else { return Ok(false) };
        Ok(line.said.is_some_and(|said| said.by == *by))
    }

    // ==== snapshots ====

    /// The names of the snapshots.
    ///
    /// # Errors
    ///
    /// The drive cannot be read.
    pub fn snapshots(&mut self) -> Result<Vec<String>> {
        let folder = self.at("n/");
        let all = list_all(self.drive.as_ref(), &folder)?;
        let mut names: Vec<String> =
            all.iter().filter_map(|o| o.key.strip_prefix(&folder)).filter(|n| is_snapshot_name(n)).map(str::to_string).collect();
        names.sort_unstable();
        // Whoever reads the document can put a file here. One that names lines nobody wrote is none.
        let mut out = Vec::new();
        for name in names.into_iter().rev().take(64) {
            let covers = name.split('-').next().and_then(|n| n.parse::<u64>().ok()).unwrap_or(u64::MAX);
            if self.hash_of_line(covers.saturating_add(1))?.is_some() {
                out.push(name);
            }
        }
        Ok(out)
    }

    /// The snapshot `name`; `None` when it is not there or not one of this document.
    ///
    /// # Errors
    ///
    /// The drive cannot be read.
    pub fn snapshot(&self, name: &str) -> Result<Option<Vec<u8>>> {
        if !is_snapshot_name(name) {
            return Ok(None);
        }
        let Some(Ok(bytes)) = read_or_big(self.drive.as_ref(), &self.at(&format!("n/{name}")), SNAPSHOT_LIMIT)? else {
            return Ok(None);
        };
        let Some((epoch, sealed)) = bytes.split_first_chunk::<4>() else { return Ok(None) };
        let Some(key) = self.keys.get(&u32::from_le_bytes(*epoch)) else { return Ok(None) };
        let context = [&self.context("snapshot", 0)[..], name.as_bytes()].concat();
        Ok(unseal("a snapshot", &key.of(SNAPSHOTS_KEY), &context, sealed).ok().map(|bytes| bytes.to_vec()))
    }

    /// Stores a snapshot.
    ///
    /// # Errors
    ///
    /// It is not stored.
    pub fn put_snapshot(&self, name: &str, bytes: &[u8]) -> Result<()> {
        if !is_snapshot_name(name) || bytes.len() as u64 + 1024 > SNAPSHOT_MAX {
            return Err(invalid("a snapshot of another name or size than snapshots have"));
        }
        let (epoch, key) = self.keys.last_key_value().ok_or_else(|| denied("the document has no key yet"))?;
        let context = [&self.context("snapshot", 0)[..], name.as_bytes()].concat();
        let sealed = seal("a snapshot", &key.of(SNAPSHOTS_KEY), &context, bytes)?;
        self.drive.put(&self.at(&format!("n/{name}")), &[&epoch.to_le_bytes()[..], &sealed].concat())
    }

    /// Lets a snapshot go.
    ///
    /// # Errors
    ///
    /// It is still there.
    pub fn remove_snapshot(&self, name: &str) -> Result<()> {
        if !is_snapshot_name(name) {
            return Ok(());
        }
        self.drive.delete(&self.at(&format!("n/{name}")))
    }

    // ==== who has it open ====

    /// Says that this device has the document open and can be reached at `word`, for `secs` seconds. `device` is
    /// what its connections prove: a device has one such file.
    ///
    /// # Errors
    ///
    /// It is not said.
    pub fn say_here(&self, device: &[u8; 32], word: &str, secs: u64) -> Result<()> {
        if word.len() > WORD_MAX {
            return Err(invalid("the word of a device is too long"));
        }
        let body = NoteBody {
            v: 1,
            space: hex(self.space.as_bytes()),
            doc: hex(&self.folder),
            by: self.me.writer(),
            until: now().saturating_add(secs),
            word: word.to_string(),
        };
        let bytes = signed(self.me.keys(), NOTE_DOMAIN, &body)?;
        let (epoch, key) = self.keys.last_key_value().ok_or_else(|| denied("the document has no key yet"))?;
        let name = note_name(device);
        let sealed = seal("the word of a device", &key.of(NOTES_KEY), &self.context(&name, 0), &bytes)?;
        self.drive.put(&self.at(&format!("h/{name}")), &[&epoch.to_le_bytes()[..], &sealed].concat())
    }

    /// Takes the word of this device back.
    ///
    /// # Errors
    ///
    /// It is still there. It ends by itself.
    pub fn say_gone(&self, device: &[u8; 32]) -> Result<()> {
        self.drive.delete(&self.at(&format!("h/{}", note_name(device))))
    }

    /// The other devices that have the document open, as they say. What does not hold is left out.
    ///
    /// # Errors
    ///
    /// The drive cannot be read.
    pub fn here(&self, device: &[u8; 32]) -> Result<Vec<Here>> {
        let folder = self.at("h/");
        let own = note_name(device);
        let all = list_all(self.drive.as_ref(), &folder)?;
        // The newest first: a heap of old ones hides nobody.
        let mut words: Vec<(u64, &str)> = all.iter().filter_map(|o| Some((o.modified.unwrap_or(0), o.key.strip_prefix(&folder)?))).collect();
        words.sort_unstable_by(|a, b| b.cmp(a));
        let cleans = matches!(self.me, Me::Member(..)) && self.my_right() >= Some(Right::Edit);
        for (_, name) in words.iter().filter(|(at, _)| cleans && *at > 0 && at.saturating_add(WORD_OVER_SECS) < now()).take(TOGETHER as usize) {
            // drop: an old word counts for nobody, and whoever looks next takes it away
            let _ = self.drive.delete(&format!("{folder}{name}"));
        }
        let names: Vec<&str> = words.into_iter().map(|w| w.1).filter(|n| *n != own).take(NOTES_MAX).collect();
        let mut out = Vec::new();
        for some in names.chunks(TOGETHER as usize) {
            let files = std::thread::scope(|scope| {
                let get = |name: &str| read_or_big(self.drive.as_ref(), &format!("{folder}{name}"), NOTE_LIMIT);
                let all: Vec<_> = some.iter().map(|name| scope.spawn(move || get(name))).collect();
                all.into_iter().map(|t| t.join().unwrap_or_else(|_| Err(DriveError::Io("a reader stopped".into())))).collect::<Vec<_>>()
            });
            for (name, bytes) in some.iter().zip(files) {
                if let Some(Ok(bytes)) = bytes? {
                    out.extend(self.open_note(name, &bytes));
                }
            }
        }
        Ok(out)
    }

    fn open_note(&self, name: &str, bytes: &[u8]) -> Option<Here> {
        let (epoch, sealed) = bytes.split_first_chunk::<4>()?;
        let key = self.keys.get(&u32::from_le_bytes(*epoch))?;
        let bytes = unseal("the word of a device", &key.of(NOTES_KEY), &self.context(name, 0), sealed).ok()?;
        let (raw, sig) = parts(&bytes)?;
        let body: NoteBody = serde_json::from_slice(raw).ok()?;
        let ours = body.v == 1 && body.space == hex(self.space.as_bytes()) && body.doc == hex(&self.folder);
        // (An hour at the most, whatever it says: a clock that is far ahead does not make it stay.)
        let stands = body.until >= now() && body.until <= now().saturating_add(3600) && body.word.len() <= WORD_MAX;
        let right = self.right_now(&body.by)?;
        if !ours || !stands || !self.verify(&body.by, NOTE_DOMAIN, raw, sig) {
            return None;
        }
        Some(Here { by: body.by, person: self.person_of(&body.by)?, right, word: body.word })
    }

    // ==== connections ====

    /// What this device says first over a connection from `from` to `to` (the keys the connection proves): who
    /// it is in this document. It is signed, and it is worth nothing on another connection.
    ///
    /// # Errors
    ///
    /// No signature could be made.
    pub fn prove(&self, from: &[u8; 32], to: &[u8; 32]) -> Result<Vec<u8>> {
        let body = ProofBody {
            v: 1,
            space: hex(self.space.as_bytes()),
            doc: hex(&self.folder),
            by: self.me.writer(),
            from: hex(from),
            to: hex(to),
        };
        signed(self.me.keys(), PROOF_DOMAIN, &body)
    }

    /// [`Document::prove`] for somebody with a permission link who has not opened the document yet: the device it
    /// lies on hears this before it gives anything out.
    ///
    /// # Errors
    ///
    /// It is no such link.
    pub fn prove_link(secret: &str, guest: [u8; 16], from: &[u8; 32], to: &[u8; 32]) -> Result<Vec<u8>> {
        let ticket = Ticket::read(secret)?;
        let keys = SecretKeys::of_secret(&ticket.secret)?;
        let body = ProofBody {
            v: 1,
            space: hex(&ticket.space),
            doc: hex(&ticket.folder),
            by: Writer::Link { link: ticket.link, guest },
            from: hex(from),
            to: hex(to),
        };
        signed(&keys, PROOF_DOMAIN, &body)
    }

    /// The document a permission link is for ([`Document::id`]).
    ///
    /// # Errors
    ///
    /// It is no such link.
    pub fn id_of_link(secret: &str) -> Result<[u8; 16]> {
        Ok(Ticket::read(secret)?.folder)
    }

    /// The number of a permission link: each link to a document has its own.
    ///
    /// # Errors
    ///
    /// It is no such link.
    pub fn number_of_link(secret: &str) -> Result<[u8; 16]> {
        Ok(Ticket::read(secret)?.link)
    }

    /// Every device of the account and what it may do now.
    #[must_use]
    pub fn devices(&self) -> Vec<(Writer, [u8; 16], Right)> {
        let all = self.people.devices.iter().map(|(id, d)| (Writer::Device(*id.as_bytes()), *d.member.as_bytes()));
        all.filter_map(|(by, person)| Some((by, person, self.right_now(&by)?))).collect()
    }

    /// Who a guest is for all others.
    #[must_use]
    pub fn person_behind(&self, by: &Writer) -> Option<[u8; 16]> {
        self.person_of(by)
    }

    /// Who is at the other end of a connection from `from` to `to`, by what they said first.
    #[must_use]
    pub fn check_proof(&self, bytes: &[u8], from: &[u8; 32], to: &[u8; 32]) -> Option<(Writer, [u8; 16], Right)> {
        let (raw, sig) = parts(bytes)?;
        let body: ProofBody = serde_json::from_slice(raw).ok()?;
        let ours = body.v == 1
            && body.space == hex(self.space.as_bytes())
            && body.doc == hex(&self.folder)
            && body.from == hex(from)
            && body.to == hex(to);
        let right = self.right_now(&body.by)?;
        (ours && self.verify(&body.by, PROOF_DOMAIN, raw, sig)).then_some(())?;
        Some((body.by, self.person_of(&body.by)?, right))
    }

    /// The name a member has in the space, for other members. A guest does not read it, and a guest has none.
    #[must_use]
    pub fn name_of(&self, by: &Writer) -> Option<String> {
        let (Me::Member(svc, _), Writer::Device(id)) = (&self.me, by) else { return None };
        let member: MemberId = self.people.devices.get(&DeviceId::from_bytes(*id))?.member;
        svc.name_of(&self.people, &member).ok()
    }

    pub(crate) fn space_id(&self) -> &SpaceId {
        &self.space
    }

    pub(crate) fn drive(&self) -> &Arc<dyn Drive> {
        &self.drive
    }
}

/// `<lines>-<algorithm>-<digest>`, as azlin-doc-sync names them: digits and hex, so it is no path.
pub(crate) fn is_snapshot_name(name: &str) -> bool {
    let mut parts = name.split('-');
    let number = |text: Option<&str>| text.is_some_and(|t| (1..=20).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit()));
    let digest = |text: Option<&str>| {
        text.is_some_and(|t| (32..=128).contains(&t.len()) && t.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
    };
    number(parts.next()) && number(parts.next()) && digest(parts.next()) && parts.next().is_none()
}

/// The name of the file a device says "here" with: nobody reads from it which device it is.
pub(crate) fn note_name(device: &[u8; 32]) -> String {
    hex(blake3_256(&[&b"azlin-space-kit document here v1\0"[..], device].concat()).get(..16).unwrap_or_default())
}

/// What the secret part of a permission link holds.
pub(crate) struct Ticket {
    pub(crate) account: [u8; 16],
    pub(crate) space: [u8; 16],
    pub(crate) folder: [u8; 16],
    pub(crate) link: [u8; 16],
    pub(crate) secret: Zeroizing<[u8; 32]>,
}

impl Ticket {
    fn text(&self) -> Zeroizing<String> {
        let all = Zeroizing::new([&self.account[..], &self.space, &self.folder, &self.link, &*self.secret].concat());
        Zeroizing::new(hex(&all))
    }

    pub(crate) fn read(text: &str) -> Result<Ticket> {
        let all = Zeroizing::new(crate::util::unhex::<96>("a link", text.trim())?);
        let part = |at: usize| -> Result<[u8; 16]> {
            all.get(at..at + 16).and_then(|b| b.try_into().ok()).ok_or_else(|| invalid("a link is cut off"))
        };
        let secret = all.get(64..96).and_then(|b| <[u8; 32]>::try_from(b).ok()).ok_or_else(|| invalid("a link is cut off"))?;
        Ok(Ticket { account: part(0)?, space: part(16)?, folder: part(32)?, link: part(48)?, secret: Zeroizing::new(secret) })
    }
}

#[cfg(test)]
#[path = "documents_test.rs"]
mod documents_test;

//! A document that several people write: its key, its log, its snapshots, and who has it open.
//!
//! It is a folder of its space, `s/<space>/d/<document>/`:
//!
//! | file | what |
//! |---|---|
//! | `k/<key>.json` | a key of the document for the guests: signed by a member's device, sealed for each link, with the older keys behind it |
//! | `k/<key>-<link>.box` | the same key for a link that was made later |
//! | `l/<number>.rec` | a line of the log: sealed, signed, naming the line before it |
//! | `n/<lines>-<digest>` | a snapshot of the document after so many lines, sealed |
//! | `h/<device>` | "I have it open and can be reached here": signed, sealed, for some minutes |
//!
//! # Who may
//!
//! There is one list: the signed chain of the space. A member has its role there. A **permission link** is an
//! entry of the same chain (`link`): a public key, this one document, and a right: read, comment or edit. Who
//! has the secret of the link reads the document's key and signs with the link's key. A link counts as long as
//! its maker shares in the space without a break, while a device that signed it is one of the maker's (whoever stole it could have made links on
//! it), and until a `link_end` says that it is over. Its end date is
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
//! to the same answer, wherever and whenever they begin. That is why a line that names a state that is not there is not
//! judged at all: it could be there tomorrow. A member's device takes the place of what it names, and
//! from then on it is passed over by everybody. The state that lines name must not go back along a log, or somebody who
//! was put out could go on in the name of yesterday: the merge above this keeps that rule (`State::chain` is its
//! number of the rights), and whoever puts somebody out adds a line at once.
//!
//! All guests of one link sign with one key. A line says which of them wrote it, and another guest of the
//! same link could write that name too. A guest is never taken for a member.
//!
//! # Keys
//!
//! The key of a document is **worked out, and it is in no entry**: from the key of the space, the folder of the document, and the entry with which the last
//! link to it ended ([`KeyName`]). Every device that has the key of the space comes to the same one by itself. A line names what its key was worked out
//! from, and that has to be what the list says of the state that the line names. So nobody can write under a key that somebody has who was put out, and there
//! is nothing about a key that one member says and another one has to believe.
//!
//! When somebody's right to read ends, what comes after is under another key:
//!
//! - A member goes. The space gets a new key ([`Space`]), and with it each document. Whoever went cannot work it out, because they never had the new key of
//!   the space. Until a manager's device has made that key nobody adds a line.
//! - A link is stopped, or its maker shares here no more. The entry that says so changes the key of this one document. The guest has the key of before, and
//!   does not come from there to the new one.
//!
//! What somebody has read stays read. Whoever joins later reads what was written before: they get the older keys of the space.
//!
//! A **guest** has no key of the space, so a member's device puts the key of the document into a file for them, sealed for each link. The file is named after the
//! key: when two devices make it at the same time, both write the same key under the same name. A device that shares here looks once whether the file
//! says what it has worked out itself, and puts the right one there if it does not.
//!
//! Two histories of the list can meet, and one gives way ([`Space::strays`]). Example: Anna and Ben each put somebody out without a network, and each wrote a
//! line. The line of the history that gave way names a key of the space that the list does not know. It is read all the same when that key is found, and until
//! then the device looks for it again and again ([`Lists`] keeps what is still looked for).

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use azlin_seams::{hash48, DeviceId, Domain, Hash48, MemberId, SpaceId};
use azlin_spaces::SpaceRole;
use azul_crypto::{
    hash::blake3_256,
    kdf::{blake3_derive_key, blake3_keyed},
};
use azul_storage::{crypto::DriveKey, meta::Certainty, ops::list_all, Drive, DriveError, Limit};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    chain::{Chain, ChainOp, Outside, LOOKS, LOOK_AGAIN},
    desk::{Entries, FarFolder},
    guest_lists::{Served, Source},
    keys::{id16, PublicKeys, SecretKeys},
    names::Named,
    older::not_arrived,
    people::{People, PeopleOp},
    places::{numbers, Kept, BLOCK, LOOKED_AT_MAX},
    service::Inner,
    space::{commitment, Ready, Space},
    util::{b64, conflict, corrupt, create, denied, hex, invalid, key32, now, random, read, seal, unb64, unhex, unseal, Result},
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
const GUESTS_LIMIT: Limit = Limit::new("a key of a document for guests", 4 << 20);
const BOX_LIMIT: Limit = Limit::new("a key of a document for a link", 16 * 1024);
const SNAPSHOT_LIMIT: Limit = Limit::new("a snapshot of a document", SNAPSHOT_MAX);
const NOTE_LIMIT: Limit = Limit::new("the word of a device", NOTE_FILE_MAX);

const LINE_DOMAIN: Domain = Domain::new("azlin-space-kit-document-line-v1");
const GUESTS_DOMAIN: Domain = Domain::new("azlin-space-kit-document-guests-v1");
const NOTE_DOMAIN: Domain = Domain::new("azlin-space-kit-document-here-v1");
const PROOF_DOMAIN: Domain = Domain::new("azlin-space-kit-document-proof-v1");
const FILE_HASH: &str = "azlin-space-kit document file v1";
const STATE_HASH: &str = "azlin-space-kit document state v1";
const COMMITMENT: &str = "azlin-space-kit document key: commitment v1";
const KEY_ID: &str = "azlin-space-kit document key: id v1";
const DOCUMENT_KEYS: &str = "azlin-space-kit space key: the keys of its documents v1";
const LINES_KEY: &str = "azlin-space-kit document key: lines v1";
const SNAPSHOTS_KEY: &str = "azlin-space-kit document key: snapshots v1";
const NOTES_KEY: &str = "azlin-space-kit document key: here v1";
const FRAMES_KEY: &str = "azlin-space-kit document key: frames v1";
const OLDER_KEY: &str = "azlin-space-kit document key: older keys v1";
/// The version of the lines, and of the file for guests.
const FORMAT: u32 = 2;
/// The most keys of a history that gave way which are looked for, and how long between two looks.
const LACKS_MAX: usize = 16;
const SEARCH_AGAIN: Duration = Duration::from_secs(60);
/// How many files are fetched at once when a reader is behind.
const TOGETHER: u64 = 8;
/// How long what was read of the lists is good for one more line.
const FRESH: Duration = Duration::from_secs(4);
/// How many lines a device remembers the files of, and how often it looks whether these files are still the same.
const FILES_MAX: usize = 1_000;
const LOOK_OVER: Duration = Duration::from_secs(60);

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

/// The number of a key of a document: a hash of what the key is worked out from. Two devices that work out the same key come to the same number.
pub type KeyId = [u8; 16];

/// What a key of a document is worked out from. Everybody may read it: without the key of the space it leads nowhere.
///
/// Example: Anna stops a link to "letter". From that entry on `ended` is the hash of this entry, and "letter" has another key. Ben's device reads the same
/// entry and comes to the same key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "KeyText", into = "KeyText")]
pub(crate) struct KeyName {
    /// What the signed entry of the space's key says of that key.
    pub(crate) space_key: [u8; 32],
    /// The hash of the entry with which the last link to the document ended; zeros before the first one has.
    pub(crate) ended: [u8; 48],
}

/// The same in a file.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyText {
    space_key: String,
    ended: String,
}

impl From<KeyName> for KeyText {
    fn from(name: KeyName) -> KeyText {
        KeyText { space_key: hex(&name.space_key), ended: hex(&name.ended) }
    }
}

impl TryFrom<KeyText> for KeyName {
    type Error = DriveError;

    fn try_from(text: KeyText) -> Result<KeyName> {
        let what = "the name of a key";
        Ok(KeyName { space_key: unhex(what, &text.space_key)?, ended: unhex(what, &text.ended)? })
    }
}

impl KeyName {
    const LEN: usize = 32 + 48;

    fn bytes(&self) -> Vec<u8> {
        [&self.space_key[..], &self.ended].concat()
    }

    fn of_bytes(bytes: &[u8]) -> Option<KeyName> {
        let (space_key, ended) = bytes.split_first_chunk::<32>()?;
        Some(KeyName { space_key: *space_key, ended: ended.try_into().ok()? })
    }

    /// The number of this key for the document in the folder `folder` of `space`.
    fn id(&self, space: &[u8; 16], folder: &[u8; 16]) -> KeyId {
        let hash = hash48(KEY_ID, &[space, folder, &self.space_key, &self.ended]);
        hash.as_bytes().first_chunk::<16>().copied().unwrap_or_default()
    }
}

/// The number of the key in a file for guests of the document in the folder `folder` of `space`.
pub(crate) fn key_in(space: &[u8; 16], folder: &[u8; 16], file: &[u8]) -> Option<KeyId> {
    let (raw, _) = parts(file)?;
    Some(serde_json::from_slice::<GuestsBody>(raw).ok()?.key.id(space, folder))
}

/// The file of a line, as this device has read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LineFile {
    hash: Hash48,
    /// A hash of the tag that the drive gave this file. `None`: it is not known, and the next look over the files reads this one.
    tag: Option<[u8; 8]>,
}

impl LineFile {
    const LEN: usize = 8 + 48 + 8;

    /// The hash of what lies at the place of a line; zeros for something that is larger than any line.
    fn hash_of(bytes: &std::result::Result<Vec<u8>, ()>) -> Hash48 {
        bytes.as_ref().map_or(Hash48::ZERO, |b| file_hash(b))
    }

    fn encode(&self, number: u64) -> Vec<u8> {
        // (No tag is eight zeros: a tag with that hash is read once more, and nothing else.)
        [&number.to_le_bytes()[..], self.hash.as_bytes(), &self.tag.unwrap_or_default()].concat()
    }

    fn decode(bytes: &[u8]) -> Option<(u64, LineFile)> {
        let (number, rest) = bytes.split_first_chunk::<8>()?;
        let (hash, tag) = rest.split_first_chunk::<48>()?;
        let tag: [u8; 8] = tag.try_into().ok()?;
        Some((u64::from_le_bytes(*number), LineFile { hash: Hash48::from_bytes(*hash), tag: Some(tag).filter(|tag| *tag != [0; 8]) }))
    }
}

/// What a device has read a document with: how many entries the two signed lists had, the newest one of each, and the files of the last lines. The device
/// keeps it beside what it made of the lines, to see the next time whether all of it is still there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lists {
    state: State,
    people: Hash48,
    chain: Hash48,
    /// The keys that lines name and that were not found: these lines are read again when their key comes.
    lacks: BTreeSet<KeyName>,
    files: BTreeMap<u64, LineFile>,
}

impl Lists {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let numbers = [self.state.people.to_le_bytes(), self.state.chain.to_le_bytes()];
        let mut out = [numbers.as_flattened(), self.people.as_bytes(), self.chain.as_bytes()].concat();
        out.push(u8::try_from(self.lacks.len()).unwrap_or(u8::MAX));
        out.extend(self.lacks.iter().take(usize::from(u8::MAX)).flat_map(KeyName::bytes));
        out.extend(u16::try_from(self.files.len()).unwrap_or(u16::MAX).to_le_bytes());
        out.extend(self.files.iter().take(usize::from(u16::MAX)).flat_map(|(number, file)| file.encode(*number)));
        out
    }

    /// The lists at the beginning of `bytes`, and what comes behind them.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<(Lists, &[u8])> {
        let (people, rest) = bytes.split_first_chunk::<8>()?;
        let (chain, rest) = rest.split_first_chunk::<8>()?;
        let (people_head, rest) = rest.split_first_chunk::<48>()?;
        let (chain_head, rest) = rest.split_first_chunk::<48>()?;
        let (count, rest) = rest.split_first()?;
        let (names, rest) = rest.split_at_checked(usize::from(*count) * KeyName::LEN)?;
        let state = State { people: u64::from_le_bytes(*people), chain: u64::from_le_bytes(*chain) };
        let lacks = names.chunks(KeyName::LEN).map(KeyName::of_bytes).collect::<Option<_>>()?;
        let (count, rest) = rest.split_first_chunk::<2>()?;
        let (files, rest) = rest.split_at_checked(usize::from(u16::from_le_bytes(*count)) * LineFile::LEN)?;
        let files = files.chunks(LineFile::LEN).map(LineFile::decode).collect::<Option<_>>()?;
        Some((Lists { state, people: Hash48::from_bytes(*people_head), chain: Hash48::from_bytes(*chain_head), lacks, files }, rest))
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
    key: KeyName,
    text: String,
}

/// The version of a line, whatever else is in it.
#[derive(Deserialize)]
struct Version {
    v: u32,
    by: Writer,
}

/// The file with a key for the guests.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GuestsBody {
    v: u32,
    space: String,
    doc: String,
    by: Writer,
    /// The state its maker signed it in, as in a line. The key is the one of that state.
    state: State,
    ends: String,
    key: KeyName,
    /// What the key is, without telling it.
    hash: String,
    /// The keys before, each with its name, sealed under this one.
    older: String,
    /// The key, sealed for each link.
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

/// What lies behind a line that was read here.
enum Behind {
    /// These files.
    Files(Vec<std::result::Result<Vec<u8>, ()>>),
    /// The line itself is another one now ([`Document::exchanges`]).
    Exchanged,
}

/// What a line names and is not there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Missing {
    People,
    Chain,
}

enum Judged {
    Line(DocumentLine),
    /// It cannot be said yet.
    Ahead(Missing),
}

/// What became of the look for the key that a line names.
enum Found {
    Here(DocKey),
    /// The list does not know such a key, and it is not in any box for this device. It is looked for again.
    Nowhere,
}

/// One key of a document. The keys for each use are made of it.
#[derive(Clone)]
struct DocKey {
    bytes: Zeroizing<[u8; 32]>,
}

impl DocKey {
    /// The key of the document in the folder `folder` of `space`, for whoever has the key `under` of the space.
    fn work_out(under: &DriveKey, space: &SpaceId, folder: &[u8; 16], name: &KeyName) -> DocKey {
        let from = [&space.as_bytes()[..], folder, &name.ended].concat();
        DocKey { bytes: Zeroizing::new(blake3_keyed(&blake3_derive_key(DOCUMENT_KEYS, under.as_bytes()), &from)) }
    }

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
    /// `None`: this device has no key yet.
    newest: Option<KeyId>,
    keys: BTreeMap<KeyId, Zeroizing<[u8; 32]>>,
    doc: [u8; 16],
}

impl std::fmt::Debug for FrameKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FrameKeys({})", self.newest.map(|id| hex(&id)).unwrap_or_default())
    }
}

impl FrameKeys {
    /// The document they are for ([`Document::id`]).
    #[must_use]
    pub fn document(&self) -> [u8; 16] {
        self.doc
    }

    /// The number of the newest key; `None`: this device has no key yet.
    #[must_use]
    pub fn newest(&self) -> Option<KeyId> {
        self.newest
    }

    fn context(&self, id: &KeyId, from: &[u8; 32]) -> Vec<u8> {
        [&self.doc[..], id, from].concat()
    }

    /// `bytes` for everybody who has the document open, from the device whose connection is `from`.
    ///
    /// # Errors
    ///
    /// There is no key yet.
    pub fn seal(&self, from: &[u8; 32], bytes: &[u8]) -> Result<Vec<u8>> {
        let newest = self.newest.and_then(|id| Some((id, self.keys.get(&id)?)));
        let (id, key) = newest.ok_or_else(|| denied("the document has no key here yet"))?;
        let sealed = seal("a frame", key, &self.context(&id, from), bytes)?;
        Ok([&id[..], &sealed].concat())
    }

    /// What `from` sealed. Only the newest key and the one before are here: a frame on its way while the key
    /// changed is heard, somebody who was put out is not.
    ///
    /// # Errors
    ///
    /// The key is not known here (yet), or it is not what was sent.
    pub fn open(&self, from: &[u8; 32], bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        let (id, sealed) = bytes.split_first_chunk::<16>().ok_or_else(|| corrupt("a frame", "it is too short"))?;
        let key = self.keys.get(id).ok_or_else(|| denied("a frame under a key that is not known here"))?;
        unseal("a frame", key, &self.context(id, from), sealed)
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
    /// The same, when it is the device of somebody else that serves this one document. It shows only some entries of the two lists (`guest_lists`).
    far: Option<Arc<FarFolder>>,
    /// Somebody signed something here whom the lists do not know: that device is asked about them.
    has_met_stranger: AtomicBool,
    /// How often the two lists were read anew because more of their entries are shown.
    loads: u64,
    space: SpaceId,
    /// The name of its folder.
    folder: [u8; 16],
    me: Me,
    people: People,
    chain: Chain,
    /// What the key is worked out from, by the entries of the chain ([`Chain::keys_of_document`]). The last one is the newest.
    names: Vec<(u64, KeyName)>,
    /// The keys that are here.
    keys: BTreeMap<KeyId, (KeyName, DocKey)>,
    /// The keys that lines name and that were not found, and when they were looked for last.
    lacks: BTreeSet<KeyName>,
    searched: Option<Instant>,
    /// What the file for guests was compared with last.
    handed: Option<Handed>,
    /// When the lists and the keys were read last.
    refreshed: Option<Instant>,
    /// This call has waited for a state to appear.
    waited: bool,
    /// The log was looked at for a hole.
    whole: bool,
    /// The last [`Document::read`] ended before a line that waits.
    cut_short: bool,
    /// The ends of the two logs in the states that lines named.
    ends: BTreeMap<State, Hash48>,
    /// The number of the line that was judged last, and the state that the lines up to it have reached.
    reached: Option<(u64, State)>,
    /// How often what was read by the lists of before is to be read again ([`Document::histories`]).
    histories: u64,
    /// How often that was because of a line ([`Document::exchanges`]).
    exchanges: u64,
    /// The last files of lines that were read.
    files: BTreeMap<u64, LineFile>,
    /// The tags of the files of lines at the last look over them, and when that was.
    tags: BTreeMap<u64, [u8; 8]>,
    looked_over: Option<Instant>,
    /// The line of this device that the drive gave no answer to, and its number. It may be there, or come while the request is
    /// still on its way.
    unclear: Option<(u64, Vec<u8>)>,
}

impl std::fmt::Debug for Document {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Document({}, {:?})", hex(&self.folder), self.me.writer())
    }
}

fn file_hash(bytes: &[u8]) -> Hash48 {
    hash48(FILE_HASH, &[bytes])
}

fn short_hash(text: &str) -> [u8; 8] {
    blake3_256(text.as_bytes()).first_chunk::<8>().copied().unwrap_or_default()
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

/// Who signed a line or a key file, as the file says it.
pub(crate) fn writer_in(file: &[u8]) -> Option<Writer> {
    Some(serde_json::from_slice::<Version>(parts(file)?.0).ok()?.by)
}

/// The two signed lists, the one of the people and the one of `space`.
fn read_both(drive: &dyn Drive, source: Source, space: SpaceId) -> Result<(People, Chain)> {
    let gone = || denied("the document is not there");
    let people = match source {
        Source::Drive => People::load(drive, Kept::default())?,
        Source::Desk => People::load_shown(drive)?,
    };
    let mut people = people.ok_or_else(gone)?;
    let first = people.spaces.get(&space).map(|record| record.first).ok_or_else(gone)?;
    let chain = match source {
        Source::Drive => Chain::load(drive, &mut people, space, &first)?,
        Source::Desk => Chain::load_shown(drive, &mut people, space, &first)?,
    };
    Ok((people, chain.ok_or_else(gone)?))
}

/// The same as the device shows them that serves the document. When an entry does not hold without one that was hidden, that device is asked again: it shows
/// more as soon as somebody else is needed. At last all entries are asked for anew.
fn read_both_there(far: &FarFolder, space: SpaceId) -> Result<(People, Chain)> {
    for _ in 1..LOOKS {
        match read_both(far, Source::Desk, space) {
            Err(DriveError::NotArrived { .. }) => match far.look_again()? {
                Entries::Others => {}
                Entries::Same => far.forget_lists(),
            },
            done => return done,
        }
    }
    read_both(far, Source::Desk, space)
}

/// What the file for guests has to hold: the newest key, how many keys are here, and the links that stand.
#[derive(PartialEq, Eq)]
struct Handed {
    key: KeyId,
    keys: usize,
    links: BTreeSet<String>,
}

/// `done`, without the errors that say that a key or a right is not there yet: it can still come, and what does not need it goes on.
fn unless_waiting(done: Result<()>) -> Result<()> {
    match done {
        Err(DriveError::NotArrived { .. } | DriveError::Locked { .. } | DriveError::Denied { .. } | DriveError::Conflict { .. }) => Ok(()),
        done => done,
    }
}

/// The number of a guest and the link as one: the person a guest is for all others.
fn guest_person(link: &[u8; 16], guest: &[u8; 16]) -> [u8; 16] {
    let hash = hash48("azlin-space-kit document guest v1", &[link, guest]);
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
        let drive = Arc::clone(&self.svc.host.drive);
        let lists = read_both(drive.as_ref(), Source::Drive, self.id)?;
        let mut doc = Document::over(drive, lists, self.id, folder, me);
        doc.refresh()?;
        Ok(doc)
    }
}

/// The keys of the space that this device has, each by what a signed entry says of it ([`KeyName::space_key`]).
struct SpaceKeys {
    all: BTreeMap<[u8; 32], DriveKey>,
    /// The file with the older ones, while it is still on its way.
    late: Option<String>,
}

impl SpaceKeys {
    fn of(ready: &Ready) -> SpaceKeys {
        let all = std::iter::once(&ready.key).chain(ready.older.known()).map(|key| (commitment(key), key.clone())).collect();
        SpaceKeys { all, late: ready.older.missing_file().map(String::from) }
    }
}

impl Document {
    /// Opens the document of a permission link. `drive` is where the document's folder and the two logs of the
    /// space can be read. `guest` is a number the program drew for this person and keeps for the link.
    ///
    /// # Errors
    ///
    /// `Denied` for a link that is over or never was one.
    pub fn open_link(drive: Arc<dyn Drive>, secret: &str, guest: [u8; 16]) -> Result<Document> {
        let ticket = Ticket::read(secret)?;
        let lists = read_both(drive.as_ref(), Source::Drive, SpaceId::from_bytes(ticket.space))?;
        Document::of_ticket(drive, None, lists, &ticket, guest)
    }

    /// The same, for somebody who cannot read the folder: `far` is the device of the person whose link it is. It shows the entries of the two lists that are
    /// about whoever writes this document, and says of each other one only that it is hidden.
    ///
    /// # Errors
    ///
    /// As [`Document::open_link`]; and that device cannot be reached.
    pub fn open_far(far: Arc<FarFolder>, secret: &str, guest: [u8; 16]) -> Result<Document> {
        let ticket = Ticket::read(secret)?;
        let lists = read_both_there(&far, SpaceId::from_bytes(ticket.space))?;
        let drive: Arc<dyn Drive> = Arc::clone(&far) as Arc<dyn Drive>;
        Document::of_ticket(drive, Some(far), lists, &ticket, guest)
    }

    fn of_ticket(drive: Arc<dyn Drive>, far: Option<Arc<FarFolder>>, lists: (People, Chain), ticket: &Ticket, guest: [u8; 16]) -> Result<Document> {
        let keys = SecretKeys::of_secret(&ticket.secret)?;
        let me = Me::Guest { keys, link: ticket.link, guest };
        let mut doc = Document { far, ..Document::over(drive, lists, SpaceId::from_bytes(ticket.space), ticket.folder, me) };
        if *doc.people.account.as_bytes() != ticket.account {
            return Err(corrupt("a link", "the place it leads to holds another account"));
        }
        doc.check_right()?;
        // (The two lists were read just now.)
        doc.read_guests_file()?;
        doc.refreshed = Some(Instant::now());
        Ok(doc)
    }

    fn over(drive: Arc<dyn Drive>, (people, chain): (People, Chain), space: SpaceId, folder: [u8; 16], me: Me) -> Document {
        let names = chain.keys_of_document(&hex(&folder));
        Document {
            drive,
            far: None,
            has_met_stranger: AtomicBool::new(false),
            loads: 0,
            space,
            folder,
            me,
            people,
            chain,
            names,
            keys: BTreeMap::new(),
            lacks: BTreeSet::new(),
            searched: None,
            handed: None,
            refreshed: None,
            waited: false,
            whole: false,
            cut_short: false,
            ends: BTreeMap::new(),
            reached: None,
            histories: 0,
            exchanges: 0,
            files: BTreeMap::new(),
            tags: BTreeMap::new(),
            looked_over: None,
            unclear: None,
        }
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

    fn id_of(&self, name: &KeyName) -> KeyId {
        name.id(self.space.as_bytes(), &self.folder)
    }

    fn context(&self, what: &str, number: u64) -> Vec<u8> {
        format!("space/{}/document/{}/{what}/{number}", hex(self.space.as_bytes()), hex(&self.folder)).into_bytes()
    }

    // ==== who may ====

    /// The two lists as they are now.
    #[must_use]
    pub fn lists(&self) -> Option<Lists> {
        let state = self.state();
        let (people, chain) = (self.people.head_as_of(state.people)?, self.chain.head_as_of(state.chain)?);
        Some(Lists { state, people, chain, lacks: self.lacks.clone(), files: self.files.clone() })
    }

    /// Whether the lists are those of `lists`, with what was added since: then the keys that were looked for are looked for on, and the next
    /// [`Document::refresh`] looks whether the lines are still those. `false`: one of the lists was exchanged for another history, and the numbers in what
    /// was read then mean something else.
    #[must_use]
    pub fn goes_on_from(&mut self, lists: &Lists) -> bool {
        let goes_on = self.people.head_as_of(lists.state.people) == Some(lists.people) && self.chain.head_as_of(lists.state.chain) == Some(lists.chain);
        if goes_on {
            self.lacks.extend(&lists.lacks);
            self.files.extend(&lists.files);
            self.looked_over = None;
        }
        goes_on
    }

    /// Another number than before: the lines are to be read again from the first one. One of the lists was exchanged for another history, or a line for
    /// another one, or the key of lines that had been passed over is here now.
    #[must_use]
    pub fn histories(&self) -> u64 {
        self.histories
    }

    /// Another number than before: the lines are to be read again because another file lies at the place of a line that was read here.
    ///
    /// Example: Anna and Ben share a folder that a program copies between their computers. Both type without a network, and both write the line 5. When
    /// the folders come together one of the two files stays, say Ben's. Anna's computer has read its own line 5. The line 6 names the file of Ben, so
    /// without this Anna's computer would pass over the line 6 and all that follow it, and nobody would ever see what Anna typed.
    #[must_use]
    pub fn exchanges(&self) -> u64 {
        self.exchanges
    }

    /// Another number than before: more entries of the two lists are shown to this guest, so more devices are known ([`Document::devices`]).
    #[must_use]
    pub fn loads(&self) -> u64 {
        self.loads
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
                let stands = door.is_vouched(&self.people, (state.people, state.chain))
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
    fn ends(&mut self, state: State) -> Option<Hash48> {
        if state.people == 0 || state.chain == 0 || state.people > self.people.next || state.chain > self.chain.next {
            return None;
        }
        if let Some(hash) = self.ends.get(&state) {
            return Some(*hash);
        }
        let (Some(people), Some(chain)) = (self.people.head_as_of(state.people), self.chain.head_as_of(state.chain)) else {
            return None;
        };
        if self.chain.people_named_before(state.chain).is_none_or(|people| people > state.people) {
            return None;
        }
        let hash = hash48(STATE_HASH, &[people.as_bytes(), chain.as_bytes()]);
        self.ends.insert(state, hash);
        Some(hash)
    }

    /// Whether this is the device of a member who writes: it does what the document needs from somebody who shares it.
    fn is_sharing(&self) -> bool {
        matches!(self.me, Me::Member(..)) && self.my_right() >= Some(Right::Edit)
    }

    fn check_right(&self) -> Result<()> {
        match self.right_of(&self.me.writer(), self.state()) {
            Some(_) => Ok(()),
            None => Err(denied("the document is not open to this device any more")),
        }
    }

    /// Reads what came to the two logs, and the keys. When somebody's right to read has ended, a member's device that writes sees to the new key.
    /// `true` when the state or the key is another one.
    ///
    /// # Errors
    ///
    /// The drive cannot be read, or a log does not hold. `Denied` when the document is not open to this device any more.
    pub fn refresh(&mut self) -> Result<bool> {
        let searches = !self.lacks.is_empty() && self.is_search_due();
        let has_met_stranger = self.has_met_stranger.swap(false, Ordering::Relaxed);
        if matches!(self.me, Me::Guest { .. }) && !searches && !has_met_stranger && self.is_all_read()? {
            self.refreshed = Some(Instant::now());
            return Ok(false);
        }
        let before = (self.state(), self.newest_key(), self.histories, self.loads);
        self.read_lists()?;
        if self.is_sharing() && self.is_new_key_due() {
            // Reading goes on without it. Whoever writes hears what it waits for.
            unless_waiting(self.renew())?;
        }
        self.check_right()?;
        // The same: a line whose key is on its way says so when it is read.
        unless_waiting(self.read_keys())?;
        if searches || (!self.lacks.is_empty() && self.state() != before.0) {
            self.histories += u64::from(!self.search()?.is_empty());
        }
        if self.is_sharing() && !self.links().is_empty() {
            unless_waiting(self.hand_out())?;
        }
        self.look_over()?;
        self.refreshed = Some(Instant::now());
        Ok(before != (self.state(), self.newest_key(), self.histories, self.loads))
    }

    /// Whether nothing stands behind the last entries that were read: two questions at once, and not
    /// one after the other. (For a guest, each goes to somebody's device and back.)
    fn is_all_read(&self) -> Result<bool> {
        let (Some(people), Some(chain)) = (self.people.next_key(), self.chain.next_key()) else { return Ok(false) };
        if self.newest_key().is_none() {
            return Ok(false);
        }
        let next = [people, chain];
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
        let Me::Member(svc, _) = &self.me else { return Err(denied("a guest changes nobody's rights")) };
        let svc = Arc::clone(svc);
        self.with_lists(|doc| doc.chain.append(doc.drive.as_ref(), &mut doc.people, &svc.me.keys, |_, _| Ok(Some(what.clone()))))
    }

    /// Reads what came to the two logs.
    pub(crate) fn read_lists(&mut self) -> Result<()> {
        let Some(far) = self.far.clone() else { return self.with_lists(Document::read_on) };
        let entries = far.look_again()?;
        self.with_lists(|doc| {
            match entries {
                Entries::Same => match doc.read_on() {
                    Err(DriveError::NotArrived { .. }) => {}
                    done => return done,
                },
                Entries::Others => {}
            }
            // An entry that was hidden is shown now, and what was read behind it does not know of it.
            let (people, chain) = read_both_there(&far, doc.space)?;
            if people.account != doc.people.account {
                return Err(corrupt("the lists", "the device that serves the document has another account now"));
            }
            (doc.people, doc.chain) = (people, chain);
            doc.loads += 1;
            Ok(())
        })
    }

    fn read_on(&mut self) -> Result<()> {
        self.people.refresh(self.drive.as_ref())?;
        self.chain.refresh(self.drive.as_ref(), &mut self.people).map(|_| ())
    }

    /// Whether the lists here know the key of `by`.
    fn knows(&self, by: &Writer) -> bool {
        match by {
            Writer::Device(device) => self.people.devices.contains_key(&DeviceId::from_bytes(*device)),
            Writer::Link { link, .. } => self.chain.doors.contains_key(&hex(link)),
        }
    }

    /// Asks the device that serves the document about `by`, whom the lists here do not know. The entries about somebody are hidden until they have written
    /// something. (In a folder that is read directly nothing is hidden, and there an unknown device is none of the account.)
    fn get_to_know(&mut self, by: &Writer) -> Result<()> {
        if self.far.is_some() && !self.knows(by) {
            self.read_lists()?;
        }
        Ok(())
    }

    /// The same with the next [`Document::refresh`].
    fn note_stranger(&self, by: &Writer) {
        if self.far.is_some() && !self.knows(by) {
            self.has_met_stranger.store(true, Ordering::Relaxed);
        }
    }

    /// Does something that may read the two logs. When one of them has another history then than before (`places`), what was
    /// known by the old one is looked at anew. (The keys stay: each is named by what it was worked out from.)
    fn with_lists(&mut self, act: impl FnOnce(&mut Document) -> Result<()>) -> Result<()> {
        let (before, loads) = (self.state(), self.loads);
        let heads = |doc: &Document| (doc.people.head_as_of(before.people), doc.chain.head_as_of(before.chain));
        let were = heads(self);
        let done = act(self);
        let is_other = heads(self) != were;
        if is_other {
            self.ends.clear();
            self.reached = None;
            self.histories += 1;
        }
        if is_other || self.state() != before || self.loads != loads {
            self.names = self.chain.keys_of_document(&hex(&self.folder));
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
        if !self.is_sharing() {
            return Err(denied("only a member who writes here makes a link"));
        }
        self.begin()?;
        let secret = Zeroizing::new(random::<32>()?);
        let keys = SecretKeys::of_secret(&secret)?;
        let link = random::<16>()?;
        // The key first: a link that is in the list opens the document.
        let (name, key) = self.key_to_write()?;
        self.hand_out()?;
        self.put_box(&self.id_of(&name), &key, &hex(&link), &keys.public)?;
        self.append(&ChainOp::Link {
            link: hex(&link),
            doc: hex(&self.folder),
            keys: keys.public.clone(),
            right: word.to_string(),
            until,
        })?;
        // The key was changed in between, before the link was in the list.
        let (now, key) = self.key_to_write()?;
        if now != name {
            self.hand_out()?;
            self.put_box(&self.id_of(&now), &key, &hex(&link), &keys.public)?;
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

    /// The number of the key that is written under now; `None`: it is not here yet.
    #[must_use]
    pub fn newest_key(&self) -> Option<KeyId> {
        let id = self.id_of(&self.names.last()?.1);
        self.keys.contains_key(&id).then_some(id)
    }

    /// This key, and what it was worked out from.
    fn newest(&self) -> Result<(KeyName, &DocKey)> {
        let newest = self.names.last().and_then(|(_, name)| Some((*name, &self.keys.get(&self.id_of(name))?.1)));
        newest.ok_or_else(|| self.on_its_way())
    }

    /// The keys of the frames, for the thread that sends them.
    #[must_use]
    pub fn frame_keys(&self) -> FrameKeys {
        let two = self.names.iter().rev().take(2).map(|(_, name)| self.id_of(name));
        let keys = two.filter_map(|id| Some((id, self.keys.get(&id)?.1.of(FRAMES_KEY)))).collect();
        FrameKeys { newest: self.newest_key(), keys, doc: self.folder }
    }

    /// What the key is worked out from in a state with so many entries of the chain.
    fn name_at(&self, chain: u64) -> Option<KeyName> {
        self.names.iter().rev().find(|(from, _)| *from <= chain).map(|(_, name)| *name)
    }

    /// Whether somebody has the newest key who must not read any more.
    pub(crate) fn is_new_key_due(&self) -> bool {
        self.is_somebody_gone() || self.links_over()
    }

    /// Whether a member or a device is gone that has the key of the space. (A join code that nobody used, or a recovery code that was replaced, keeps nobody
    /// from writing: a manager's device changes the key when it opens the space the next time.)
    fn is_somebody_gone(&self) -> bool {
        match self.chain.known_outside(&self.people) {
            Some(Outside::Gone) => true,
            Some(Outside::UnusedCode | Outside::OldCode) | None => false,
        }
    }

    fn links_over(&self) -> bool {
        let now = now();
        self.links().iter().any(|l| l.until > 0 && l.until < now)
    }

    /// Sees to the new key that is due: ends the links whose date is over, and lets the space get a new key when somebody is gone. A manager's device makes
    /// that one here. Anybody else hears that the space waits for a manager.
    fn renew(&mut self) -> Result<()> {
        let svc = match &self.me {
            Me::Member(svc, _) if self.is_sharing() => Arc::clone(svc),
            Me::Member(..) | Me::Guest { .. } => return Err(denied("the document waits for a member to give it a new key")),
        };
        self.end_dated_links()?;
        if self.is_somebody_gone() {
            let space = Space::open_id(&crate::Service { inner: svc }, self.space)?.ok_or_else(|| denied("the space is not there any more"))?;
            let ready = space.ready_to_write("a viewer makes no key")?;
            self.take_space_keys(SpaceKeys::of(&ready));
            self.read_lists()?;
        }
        if self.is_new_key_due() {
            return Err(conflict("the document (who may read it kept changing)"));
        }
        Ok(())
    }

    /// The space has the document in its list from its first line or its first link on.
    fn begin(&mut self) -> Result<()> {
        let folder = hex(&self.folder);
        let Me::Member(svc, _) = &self.me else { return Ok(()) };
        if self.chain.log_begun(&folder).is_some() {
            return Ok(());
        }
        let svc = Arc::clone(svc);
        self.with_lists(|doc| {
            doc.chain.append(doc.drive.as_ref(), &mut doc.people, &svc.me.keys, |chain, _| {
                Ok(chain.log_begun(&folder).is_none().then(|| ChainOp::Logs { folders: vec![folder.clone()] }))
            })
        })
    }

    fn take_space_keys(&mut self, new: SpaceKeys) {
        if let Me::Member(_, keys) = &mut self.me {
            let old = std::mem::replace(keys, new);
            keys.all.extend(old.all);
        }
    }

    /// Works the key `name` out, when the key of the space is here. Answers whether it is here now.
    fn work_out(&mut self, name: &KeyName) -> bool {
        let id = self.id_of(name);
        if let (Me::Member(_, keys), false) = (&self.me, self.keys.contains_key(&id)) {
            let key = keys.all.get(&name.space_key).map(|under| DocKey::work_out(under, &self.space, &self.folder, name));
            self.keys.extend(key.map(|key| (id, (*name, key))));
        }
        self.keys.contains_key(&id)
    }

    /// Gets the keys that the list names. A member's device works them out, a guest reads them in the file.
    fn read_keys(&mut self) -> Result<()> {
        let svc = match &self.me {
            Me::Guest { .. } => return self.read_guests_file(),
            Me::Member(svc, _) => Arc::clone(svc),
        };
        let names: Vec<KeyName> = self.names.iter().map(|(_, name)| *name).collect();
        let lacking = |doc: &mut Document| names.iter().filter(|name| !doc.work_out(name)).count();
        if lacking(self) > 0 {
            // The space got a new key, or the file with the older ones was still on its way.
            if let Some(space) = Space::open_id(&crate::Service { inner: svc }, self.space)? {
                self.take_space_keys(SpaceKeys::of(&space.ready()?));
                lacking(self);
            }
        }
        Ok(())
    }

    /// What somebody hears for whom a key has not come yet.
    fn on_its_way(&self) -> DriveError {
        let key = match &self.me {
            Me::Member(_, SpaceKeys { late: Some(file), .. }) => return not_arrived(file),
            Me::Member(..) => self.at(""),
            Me::Guest { .. } => self.names.last().map(|(_, name)| self.guests_at(&self.id_of(name))).unwrap_or_default(),
        };
        DriveError::NotArrived { key, what: "the key of this document" }
    }

    /// The key that a line names.
    ///
    /// Example: Anna's computer has read that the space has a new key, and the file with the older ones is still on its way. A line under the first key is not
    /// passed over then. The log ends before it, for now, and [`Document::read`] says what is missing.
    fn key_of_line(&mut self, name: &KeyName) -> Result<Found> {
        let is_listed = match &self.me {
            Me::Member(..) => self.names.iter().any(|(_, listed)| listed.space_key == name.space_key),
            Me::Guest { .. } => self.names.iter().any(|(_, listed)| listed == name),
        };
        if !self.work_out(name) && is_listed {
            self.read_keys()?;
            if !self.work_out(name) {
                return Err(self.on_its_way());
            }
        }
        if !self.work_out(name) {
            let was_passed_over = self.lacks.contains(name);
            if self.lacks.len() < LACKS_MAX {
                self.lacks.insert(*name);
            }
            if self.is_search_due() {
                let found = self.search()?;
                let is_for_others = was_passed_over || found.iter().any(|other| other != name);
                self.histories += u64::from(is_for_others && !found.is_empty());
            }
        }
        Ok(self.keys.get(&self.id_of(name)).map_or(Found::Nowhere, |(_, key)| Found::Here(key.clone())))
    }

    fn is_search_due(&self) -> bool {
        self.searched.is_none_or(|at| at.elapsed() >= SEARCH_AGAIN)
    }

    /// Looks for the keys of a history that gave way ([`Space::strays`]). Answers those that lines have named and that are here now.
    fn search(&mut self) -> Result<Vec<KeyName>> {
        self.searched = Some(Instant::now());
        let absent: Vec<KeyName> = self.lacks.iter().copied().filter(|name| !self.keys.contains_key(&self.id_of(name))).collect();
        unless_waiting(match &self.me {
            Me::Guest { .. } => self.read_guests_file(),
            Me::Member(svc, _) => {
                let service = crate::Service { inner: Arc::clone(svc) };
                self.look_for_strays(&service, &absent)
            }
        })?;
        let found: Vec<KeyName> = absent.into_iter().filter(|name| self.work_out(name)).collect();
        for name in &found {
            self.lacks.remove(name);
        }
        Ok(found)
    }

    fn look_for_strays(&mut self, service: &crate::Service, names: &[KeyName]) -> Result<()> {
        let Some(space) = Space::open_id(service, self.space)? else { return Ok(()) };
        let strays: BTreeMap<[u8; 32], DriveKey> = space.strays()?.into_iter().map(|key| (commitment(&key), key)).collect();
        for key in names.iter().filter_map(|name| strays.get(&name.space_key)) {
            // drop: a drive can take no file from a viewer, and then the device of somebody who writes does it
            let _ = space.share_stray(key);
        }
        if let Me::Member(_, keys) = &mut self.me {
            keys.all.extend(strays);
        }
        Ok(())
    }

    /// The key for what is written now.
    fn key_to_write(&mut self) -> Result<(KeyName, DocKey)> {
        if self.is_new_key_due() {
            self.renew()?;
        }
        if self.newest_key().is_none() {
            self.read_keys()?;
        }
        self.newest().map(|(name, key)| (name, key.clone()))
    }

    // ==== the file for guests ====

    fn guests_at(&self, id: &KeyId) -> String {
        self.at(&format!("k/{}.json", hex(id)))
    }

    fn box_at(&self, id: &KeyId, link: &str) -> String {
        self.at(&format!("k/{}-{link}.box", hex(id)))
    }

    fn key_context(&self, what: &str, id: &KeyId) -> Vec<u8> {
        self.context(&format!("{what}/{}", hex(id)), 0)
    }

    fn put_box(&self, id: &KeyId, key: &DocKey, link: &str, to: &PublicKeys) -> Result<()> {
        let sealed = to.seal("a key of a document", &self.key_context("link", id), &*key.bytes)?;
        self.drive.put(&self.box_at(id, link), &sealed)
    }

    /// The file with the key `id` for guests, when somebody signed it who might write in the state that it names, and that is the key of that state.
    /// `None`: it is not there, or it is another one, and a member's device puts the right one there.
    fn guests_file(&mut self, id: &KeyId) -> Result<Option<GuestsBody>> {
        let Some(Ok(bytes)) = read_or_big(self.drive.as_ref(), &self.guests_at(id), GUESTS_LIMIT)? else { return Ok(None) };
        let Some((raw, sig)) = parts(&bytes) else { return Ok(None) };
        let Ok(body) = serde_json::from_slice::<GuestsBody>(raw) else { return Ok(None) };
        let ours = body.v == FORMAT && body.space == hex(self.space.as_bytes()) && body.doc == hex(&self.folder) && self.id_of(&body.key) == *id;
        // A guest makes no key.
        if !ours || matches!(body.by, Writer::Link { .. }) {
            return Ok(None);
        }
        self.get_to_know(&body.by)?;
        // (As with a line: the signature first, and nobody waits for what anybody can write.)
        if self.knows(&body.by) && !self.verify(&body.by, GUESTS_DOMAIN, raw, sig) {
            return Ok(None);
        }
        if self.is_ahead(body.state) {
            self.reach(body.state)?;
        }
        let is_named = self.ends(body.state).is_some_and(|ends| hex(ends.as_bytes()) == body.ends) && self.name_at(body.state.chain) == Some(body.key);
        let holds = self.knows(&body.by) && is_named && self.right_of(&body.by, body.state) >= Some(Right::Edit) && self.verify(&body.by, GUESTS_DOMAIN, raw, sig);
        Ok(holds.then_some(body))
    }

    /// The keys in the box `sealed` that lies under `key`.
    fn open_older(&self, id: &KeyId, key: &DocKey, sealed: &str) -> Option<BTreeMap<KeyName, DocKey>> {
        let what = "the older keys of a document";
        let plain = unseal(what, &key.of(OLDER_KEY), &self.key_context("older", id), &unb64(what, sealed).ok()?).ok()?;
        let one = |bytes: &[u8]| {
            let (name, key) = bytes.split_at_checked(KeyName::LEN)?;
            Some((KeyName::of_bytes(name)?, DocKey { bytes: key32(what, key).ok()? }))
        };
        plain.chunks(KeyName::LEN + 32).map(one).collect()
    }

    /// Reads the newest key in the file for guests, and the older ones behind it.
    ///
    /// A guest believes whoever signed this file, and cannot work the keys out to compare. Example: Ben's program puts a false key into it. The guest does
    /// not read Anna's lines with that key, and they are passed over. Anna's computer finds that the file does not say what it has worked out, and puts the
    /// right one there. With that the guest reads the lines once more, from the first one on.
    fn read_guests_file(&mut self) -> Result<()> {
        let Some(name) = self.names.last().map(|(_, name)| *name) else { return Err(self.on_its_way()) };
        let id = self.id_of(&name);
        let Some(body) = self.guests_file(&id)? else { return Err(self.on_its_way()) };
        let Me::Guest { keys, link, .. } = &self.me else { return Ok(()) };
        let what = "a key of a document";
        let sealed = match body.links.get(&hex(link)) {
            Some(text) => unb64(what, text).ok(),
            None => read(self.drive.as_ref(), &self.box_at(&id, &hex(link)), BOX_LIMIT)?,
        };
        let key = sealed.and_then(|sealed| keys.open(what, &self.key_context("link", &id), &sealed).ok());
        let key = key.and_then(|key| key32(what, &key).ok()).map(|bytes| DocKey { bytes });
        let Some(key) = key.filter(|key| hex(&key.commitment()) == body.hash) else { return Err(self.on_its_way()) };
        let mut all = self.open_older(&id, &key, &body.older).unwrap_or_default();
        all.insert(name, key);
        let mut has_other_keys = false;
        for (name, key) in all {
            let bytes = key.bytes.clone();
            if self.keys.insert(self.id_of(&name), (name, key)).is_some_and(|(_, before)| before.bytes != bytes) {
                self.lacks.remove(&name);
                has_other_keys = true;
            }
        }
        self.histories += u64::from(has_other_keys);
        Ok(())
    }

    /// Sees to the file for guests, once for each key, link and older key: it has to say what this device has worked out. Otherwise the right one is
    /// put there.
    ///
    /// Example: Ben makes a link on his phone while Anna's computer puts Cleo out. Ben has sealed the key of before for the guest. Anna's computer finds the
    /// link in the list and seals the new key for it.
    fn hand_out(&mut self) -> Result<()> {
        let Ok((name, key)) = self.newest().map(|(name, key)| (name, key.clone())) else { return Ok(()) };
        let id = self.id_of(&name);
        let links: BTreeSet<String> = self.links().into_iter().map(|link| link.id).collect();
        let now = Handed { key: id, keys: self.keys.len(), links };
        if self.handed.as_ref() == Some(&now) {
            return Ok(());
        }
        let mut older: BTreeMap<KeyName, DocKey> = self.keys.values().filter(|(older, _)| *older != name).cloned().collect();
        let mine = older.len();
        let there = self.guests_file(&id)?.filter(|body| body.hash == hex(&key.commitment()));
        let there = there.and_then(|body| Some((self.open_older(&id, &key, &body.older)?, body.links)));
        let is_right = there.as_ref().is_some_and(|(keys, _)| older.iter().all(|(name, key)| keys.get(name).is_some_and(|there| there.bytes == key.bytes)));
        match there {
            Some((_, in_file)) if is_right => {
                for link in now.links.iter().filter(|link| !in_file.contains_key(*link)) {
                    match self.drive.head(&self.box_at(&id, link)) {
                        Ok(_) => {}
                        Err(DriveError::NotFound { .. }) => {
                            let door = self.chain.doors.get(link).ok_or_else(|| denied("there is no such link"))?;
                            self.put_box(&id, &key, link, &door.keys)?;
                        }
                        Err(e) => return Err(e),
                    }
                }
            }
            Some((others, _)) => {
                // Another device had some keys that are not here: they stay in the file.
                for (name, key) in others.into_iter().take(mine + LACKS_MAX) {
                    older.entry(name).or_insert(key);
                }
                self.put_guests_file((name, &key), &older, &now.links)?;
            }
            None => self.put_guests_file((name, &key), &older, &now.links)?,
        }
        self.handed = Some(now);
        Ok(())
    }

    fn put_guests_file(&mut self, (name, key): (KeyName, &DocKey), older: &BTreeMap<KeyName, DocKey>, links: &BTreeSet<String>) -> Result<()> {
        let (what, id) = ("a key of a document", self.id_of(&name));
        let mut plain = Zeroizing::new(Vec::with_capacity(older.len() * (KeyName::LEN + 32)));
        for (name, key) in older {
            plain.extend_from_slice(&name.bytes());
            plain.extend_from_slice(&*key.bytes);
        }
        let mut boxes = BTreeMap::new();
        for link in links {
            if let Some(door) = self.chain.doors.get(link) {
                boxes.insert(link.clone(), b64(&door.keys.seal(what, &self.key_context("link", &id), &*key.bytes)?));
            }
        }
        let state = self.state();
        let ends = self.ends(state).ok_or_else(|| corrupt("a space", "its logs have no end"))?;
        let body = GuestsBody {
            v: FORMAT,
            space: hex(self.space.as_bytes()),
            doc: hex(&self.folder),
            by: self.me.writer(),
            state,
            ends: hex(ends.as_bytes()),
            key: name,
            hash: hex(&key.commitment()),
            older: b64(&seal(what, &key.of(OLDER_KEY), &self.key_context("older", &id), &plain)?),
            links: boxes,
        };
        let bytes = signed(self.me.keys(), GUESTS_DOMAIN, &body)?;
        self.drive.put(&self.guests_at(&id), &bytes)
    }

    /// Which of the two logs does not reach `state`.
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

    // ==== the log ====

    /// What the file of the line `number` says, the same for everybody; `prev` is the hash of the file before it.
    ///
    /// Everybody has to come to the same answer whenever they read. So a line that names a state that is
    /// not there is neither taken nor passed over: it could be there tomorrow. The log ends before it until
    /// that is settled ([`Document::settle`]).
    ///
    /// A line that names a state of a history that was lost since is judged by what the lines before it have reached, as in
    /// the logs of a space. It counts no more than one that names an older state, and no less. Its key is one of that history.
    fn judge(&mut self, number: u64, prev: Hash48, bytes: &std::result::Result<Vec<u8>, ()>) -> Result<Judged> {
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
            let ours = body.v == FORMAT && body.space == hex(self.space.as_bytes()) && body.doc == hex(&self.folder) && body.number == number;
            if ours {
                self.get_to_know(&body.by)?;
            }
            let named = self.ends(body.state).is_some_and(|ends| hex(ends.as_bytes()) == body.ends);
            if ours && named && self.verify(&body.by, LINE_DOMAIN, raw, sig) {
                return Ok(body.state);
            }
        }
        Ok(self.begun())
    }

    /// Whether the document begins with a line that an older version of the program wrote.
    fn is_of_an_older_version(&self, number: u64, raw: &[u8], sig: &[u8]) -> bool {
        let line = serde_json::from_slice::<Version>(raw).ok();
        number == 1 && line.is_some_and(|line| line.v < FORMAT && self.verify(&line.by, LINE_DOMAIN, raw, sig))
    }

    fn judge_after(&mut self, before: Option<State>, number: u64, prev: Hash48, bytes: &std::result::Result<Vec<u8>, ()>) -> Result<Judged> {
        let mut line = DocumentLine { number, at: 0, said: None };
        let over = |line: DocumentLine| Ok(Judged::Line(line));
        let Ok(bytes) = bytes else { return over(line) };
        let Some((raw, sig)) = parts(bytes) else { return over(line) };
        if self.is_of_an_older_version(number, raw, sig) {
            return Err(denied("this document was made by an older version of the program and does not open here: make a new one and copy the text there"));
        }
        let Ok(body) = serde_json::from_slice::<LineBody>(raw) else { return over(line) };
        line.at = body.at;
        if body.v != FORMAT
            || body.space != hex(self.space.as_bytes())
            || body.doc != hex(&self.folder)
            || body.number != number
            || body.prev != hex(prev.as_bytes())
        {
            return over(line);
        }
        let state = body.state;
        self.get_to_know(&body.by)?;
        // The signature first: nobody waits for something anybody can write.
        if self.knows(&body.by) && !self.verify(&body.by, LINE_DOMAIN, raw, sig) {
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
        if !self.knows(&body.by) || !self.verify(&body.by, LINE_DOMAIN, raw, sig) {
            return over(line);
        }
        let is_of_this_history = self.ends(state).is_some_and(|ends| hex(ends.as_bytes()) == body.ends);
        if is_of_this_history && self.name_at(state.chain) != Some(body.key) {
            return over(line);
        }
        let state = if is_of_this_history {
            state
        } else {
            match before {
                Some(before) => before,
                None => self.reached_before(number)?,
            }
        };
        self.reached = Some((number, state));
        let right = self.right_of(&body.by, state).filter(|right| *right >= Right::Comment);
        let (Some(right), Some(person)) = (right, self.person_of(&body.by)) else { return over(line) };
        let Found::Here(key) = self.key_of_line(&body.key)? else { return over(line) };
        let what = "a line of a document";
        let text = unb64(what, &body.text).and_then(|sealed| unseal(what, &key.of(LINES_KEY), &self.context("line", number), &sealed));
        let Ok(text) = text else {
            if matches!(self.me, Me::Guest { .. }) && self.lacks.len() < LACKS_MAX {
                // The file for guests can hold a false key: it is read again now and then.
                self.lacks.insert(body.key);
            }
            return over(line);
        };
        line.said = Some(Said { by: body.by, person, state, right, text: text.to_vec() });
        over(line)
    }

    fn is_ahead(&self, state: State) -> bool {
        state.people > self.people.next || state.chain > self.chain.next
    }

    /// Takes the place of what the line `number` names and is not there: then it never was, and the line says nothing,
    /// today and for whoever comes later. Somebody who shares in the space does it; everybody else waits.
    fn settle(&mut self, number: u64, missing: Missing) -> Result<()> {
        // (No refusal: this device is as welcome as before.)
        let waits = || conflict("the document (it waits for a member: a line in it names what is not there)");
        if !matches!(self.me, Me::Member(..)) || self.my_right() < Some(Right::Edit) {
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
    fn judge_for_good(&mut self, number: u64, prev: Hash48, bytes: &std::result::Result<Vec<u8>, ()>) -> Result<DocumentLine> {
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
    fn hash_of_line(&mut self, number: u64) -> Result<Option<Hash48>> {
        if number == 0 {
            return Ok(Some(Hash48::ZERO));
        }
        if let Some(file) = self.files.get(&number) {
            return Ok(Some(file.hash));
        }
        let bytes = read_or_big(self.drive.as_ref(), &self.line_at(number), LINE_LIMIT)?;
        Ok(bytes.map(|bytes| self.note_file(number, &bytes)))
    }

    fn note_file(&mut self, number: u64, bytes: &std::result::Result<Vec<u8>, ()>) -> Hash48 {
        let hash = LineFile::hash_of(bytes);
        // The tag is from before these bytes were read. When the file was exchanged in between, the next look sees another tag and reads it again.
        self.files.insert(number, LineFile { hash, tag: self.tags.get(&number).copied() });
        while self.files.len() > FILES_MAX {
            self.files.pop_first();
        }
        hash
    }

    /// Another file lies at the place of a line than this device has read there: everything is read again.
    fn note_exchange(&mut self) {
        self.files.clear();
        self.tags.clear();
        (self.reached, self.whole, self.looked_over) = (None, false, None);
        self.histories += 1;
        self.exchanges += 1;
    }

    /// A line that was read here is not there any more. That is an error and no shorter document: what this device has read is newer than what lies there,
    /// and nothing is written behind a hole. A program that copies the folder can also take a file away for a moment.
    fn missing_line(&self, number: u64) -> DriveError {
        corrupt("a document", format!("its line {number} was read here before and is missing now"))
    }

    /// Looks now and then whether the files of the lines that were read here are still the same ([`Document::exchanges`]). (The program of a guest does not:
    /// the folder is on another device. It asks for the last line only.)
    fn look_over(&mut self) -> Result<()> {
        if matches!(self.me, Me::Guest { .. }) || self.looked_over.is_some_and(|at| at.elapsed() < LOOK_OVER) {
            return Ok(());
        }
        let folder = self.at("l/");
        let blocks = match (self.files.first_key_value(), self.files.last_key_value()) {
            (Some((first, _)), Some((last, _))) => (first / BLOCK..=last / BLOCK + 1).map(|block| format!("{folder}{block:09}")).collect(),
            _ => vec![folder.clone()],
        };
        let mut tags = BTreeMap::new();
        for prefix in blocks {
            let there = numbers(self.drive.as_ref(), &folder, &prefix, 1, |number| self.line_at(number))?;
            tags.extend(there.into_iter().filter_map(|there| Some((there.number, short_hash(&there.tag?)))));
        }
        let is_known = |(number, file): &(&u64, &LineFile)| file.tag.is_some() && file.tag.as_ref() == tags.get(*number);
        let others: Vec<u64> = self.files.iter().filter(|one| !is_known(one)).map(|(number, _)| *number).collect();
        for some in others.chunks(TOGETHER as usize) {
            for (number, bytes) in some.iter().zip(self.fetch_all(some)) {
                let bytes = bytes?.ok_or_else(|| self.missing_line(*number))?;
                match self.files.get_mut(number) {
                    Some(file) if file.hash == LineFile::hash_of(&bytes) => file.tag = tags.get(number).copied(),
                    _ => {
                        self.note_exchange();
                        return Ok(());
                    }
                }
            }
        }
        (self.tags, self.looked_over) = (tags, Some(Instant::now()));
        Ok(())
    }

    /// These files, all at once.
    fn fetch_all(&self, numbers: &[u64]) -> Vec<Result<Option<std::result::Result<Vec<u8>, ()>>>> {
        let get = |number: u64| read_or_big(self.drive.as_ref(), &self.line_at(number), LINE_LIMIT);
        if let [one] = numbers {
            return vec![get(*one)];
        }
        std::thread::scope(|scope| {
            let all: Vec<_> = numbers.iter().map(|n| scope.spawn(move || get(*n))).collect();
            all.into_iter().map(|t| t.join().unwrap_or_else(|_| Err(DriveError::Io("a reader stopped".into())))).collect()
        })
    }

    /// The lines from the number `from` on, at most `most`. Fewer than `most`: these are all.
    ///
    /// # Errors
    ///
    /// The drive cannot be read; there is no line before `from`; a line is missing in the middle; `Conflict` while
    /// the next line waits for a member ([`Document::settle`]); `NotArrived` while its key is still on its way.
    ///
    /// No lines, and [`Document::is_cut_short`]: another line lies there now than was read here before `from`. [`Document::histories`] says that everything
    /// is to be read again.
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
            let files = if out.is_empty() { self.fetch_behind(from, at_once)? } else { Behind::Files(self.fetch(from + out.len() as u64, at_once)?) };
            let Behind::Files(files) = files else {
                self.cut_short = true;
                return Ok(Vec::new());
            };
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

    /// Whether the last [`Document::read`] ended before a line that cannot be judged yet, or because the lines before are other ones now, and not at the end.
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
        let ours = body.v == FORMAT && body.space == hex(self.space.as_bytes()) && body.doc == hex(&self.folder) && body.number == number;
        self.note_stranger(&body.by);
        ours && self.right_now(&body.by) >= Some(Right::Comment) && self.verify(&body.by, LINE_DOMAIN, raw, sig)
    }

    /// [`Document::fetch`], and at the same time the line before them: it has to be the one that was read here.
    fn fetch_behind(&mut self, from: u64, count: u64) -> Result<Behind> {
        let Some((last, seen)) = from.checked_sub(1).and_then(|last| Some((last, self.files.get(&last)?.hash))) else {
            return self.fetch(from, count).map(Behind::Files);
        };
        let (there, files) = std::thread::scope(|scope| {
            let there = scope.spawn(|| read_or_big(self.drive.as_ref(), &self.line_at(last), LINE_LIMIT));
            let files = self.fetch(from, count);
            (there.join().unwrap_or_else(|_| Err(DriveError::Io("a reader stopped".into()))), files)
        });
        if LineFile::hash_of(&there?.ok_or_else(|| self.missing_line(last))?) == seen {
            return files.map(Behind::Files);
        }
        self.note_exchange();
        Ok(Behind::Exchanged)
    }

    /// The files of the lines from `from` on, until one is missing, `count` at once. A hole among them is an error.
    fn fetch(&self, from: u64, count: u64) -> Result<Vec<std::result::Result<Vec<u8>, ()>>> {
        let answers = self.fetch_all(&(from..from + count.max(1)).collect::<Vec<_>>());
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
    /// `Denied` for somebody who may not comment, and while the document waits for a new key; `NotArrived` while that key is still on its way; what the
    /// drive says. A line whose answer was lost may be there all the same: the next [`Document::read`] knows. `Conflict` when another line lies there now
    /// than was read here ([`Document::exchanges`]): `text` was written behind that one, and is written anew when everything was read again.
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
            self.begin()?;
            // A new key that is due comes first.
            self.key_to_write()?;
            let mut prev = self.hash_of_line(known)?.ok_or_else(|| corrupt("a document", "its last lines are gone"))?;
            // (Two at once: that also shows a hole. While many write, the one who asks least often gets the place.)
            loop {
                let Behind::Files(files) = self.fetch_behind(known + 1, 2)? else {
                    return Err(conflict("the document (another line lies there now than was read here, so it is read again)"));
                };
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
            if self.is_new_key_due() || self.newest_key().is_none() {
                // The lists were read on for one of these lines, and somebody went in between.
                continue;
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

    fn line_file(&mut self, number: u64, prev: Hash48, text: &[u8]) -> Result<Vec<u8>> {
        let (name, key) = self.newest()?;
        let sealed = seal("a line of a document", &key.of(LINES_KEY), &self.context("line", number), text)?;
        let state = self.state();
        let ends = self.ends(state).ok_or_else(|| corrupt("a space", "its logs have no end"))?;
        let body = LineBody {
            v: FORMAT,
            space: hex(self.space.as_bytes()),
            doc: hex(&self.folder),
            number,
            prev: hex(prev.as_bytes()),
            at: now().saturating_mul(1000),
            by: self.me.writer(),
            state,
            ends: hex(ends.as_bytes()),
            key: name,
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
        // The files of now count, and not what was read here once: the guest has read the line before this one a moment ago.
        match self.fetch_behind(number, 1)? {
            Behind::Files(_) | Behind::Exchanged => {}
        }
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
        let Some((id, sealed)) = bytes.split_first_chunk::<16>() else { return Ok(None) };
        let Some((_, key)) = self.keys.get(id) else { return Ok(None) };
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
        let (from, key) = self.newest()?;
        let context = [&self.context("snapshot", 0)[..], name.as_bytes()].concat();
        let sealed = seal("a snapshot", &key.of(SNAPSHOTS_KEY), &context, bytes)?;
        self.drive.put(&self.at(&format!("n/{name}")), &[&self.id_of(&from)[..], &sealed].concat())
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
        let (from, key) = self.newest()?;
        let name = note_name(device);
        let sealed = seal("the word of a device", &key.of(NOTES_KEY), &self.context(&name, 0), &bytes)?;
        self.drive.put(&self.at(&format!("h/{name}")), &[&self.id_of(&from)[..], &sealed].concat())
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
        let (id, sealed) = bytes.split_first_chunk::<16>()?;
        let (_, key) = self.keys.get(id)?;
        let bytes = unseal("the word of a device", &key.of(NOTES_KEY), &self.context(name, 0), sealed).ok()?;
        let (raw, sig) = parts(&bytes)?;
        let body: NoteBody = serde_json::from_slice(raw).ok()?;
        let ours = body.v == 1 && body.space == hex(self.space.as_bytes()) && body.doc == hex(&self.folder);
        // (An hour at the most, whatever it says: a clock that is far ahead does not make it stay.)
        let stands = body.until >= now() && body.until <= now().saturating_add(3600) && body.word.len() <= WORD_MAX;
        self.note_stranger(&body.by);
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
        self.note_stranger(&body.by);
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

    /// The member whose device `by` is; `None` for somebody with a link, and for a device that the lists do not know.
    pub(crate) fn member_of(&self, by: &Writer) -> Option<MemberId> {
        match by {
            Writer::Device(device) => self.people.devices.get(&DeviceId::from_bytes(*device)).map(|device| device.member),
            Writer::Link { .. } => None,
        }
    }

    /// What this device has read of the lists, for the guests that it serves the document `folder` to: its own folder, in hex.
    pub(crate) fn served<'a>(&'a self, folder: &'a str) -> Served<'a> {
        Served { people: &self.people, chain: &self.chain, folder, histories: self.histories }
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

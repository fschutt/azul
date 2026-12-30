//! Links: a part of a space for somebody who has a URL.
//!
//! `links/<id>.json` on the account's drive is a link: its terms (what it names, for whom, until when),
//! the sealed key of its content, the signature of the device that made it, and beside them its counters.
//! Two things hold the terms. The desk asks for the signature: a link opens only while its maker may
//! share in the space. And the key of the content is sealed for exactly these terms: a record with other
//! terms, whoever signs it, does not open with the URL. So a visitor, who knows nobody of the account,
//! gets what the maker of the URL decided or nothing. The rules of the options (who, when, how often) are azlin-links. The URL and the
//! keys are azlin-linkkit, the password is azlin-linkpass. The content of a link is a share of
//! azlin-storage: a sealed list of files with a key for each, at `.azlin/shares/` of the space.
//!
//! The two halves are apart, so that a server can run the first one:
//!
//! - [`LinkDesk`] is what a server does: it checks the options, counts, and hands out sealed bytes.
//!   It never sees the key of a link.
//! - [`SharedLink`] is what the visitor's device does: it opens those bytes.
//!
//! On a folder that stands in for the service both run in the visitor's program.
//!
//! # Who enforces what
//!
//! | option | by |
//! |---|---|
//! | password, named people, approved people | the key: without it the bytes do not open |
//! | signed in, members of the space, dates, counts, devices, revoking | the desk: it hands nothing out. In a folder that a visitor can read past the desk, these do not hold |
//! | preview only, no resharing, the watermark | the program of the visitor |

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, PoisonError},
};

use azlin_links::{
    apply_policy,
    counters::{count_bytes_served, count_download_complete, count_open, Completed, OpenRefusal},
    new_id,
    resolve::{resolve, Asked, Caller, ResolveCtx, ResolveRefusal},
    revoke, validate, Actor, Audience as Who, Counters, DeviceToken, Facts, Grant, Grants, LinkKind, LinkOptions,
    LinkRecord, LinkRow, Notify as NotifyRule, ObjectRef, OpaqueRecord, Pauses, PublicLinkId, RequestId, Rights, Sealed,
    Wrap,
};
use azlin_linkkit::{open_key, LinkUrl};
use azlin_linkpass::{
    answer,
    guesses::{GUESSES_OF_ALL, GUESSES_OF_ONE},
    register, Challenge, PassError, Record, COST_PHONE,
};
use azlin_policy::LinkPolicy;
use azlin_seams::{hash48, ByteCount, DeviceId, Domain, KeyId, MemberId, OsEntropy, SpaceId, Span, UnixTime};
use azul_crypto::{kdf::blake3_derive_key, rng::OsRng};
use azul_storage::{
    crypto::{
        share::{manifest_key, ShareEntry, ShareManifest},
        KeyId as ShareId, ObjectId, ShareKey,
    },
    limits::named::SHARE_MANIFEST,
    ops::list_all,
    sharing::{open_shared_entry, revoke_share, share, NewShare},
    Drive, DriveError, Limit, ScopedDrive,
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    chain::{AsOf, Chain, ChainOp, Noted, Whose, NOTED_MAX},
    held::Why,
    keys::{id16, policy, PublicKeys},
    older::{not_arrived, KeyOf},
    people::People,
    places::Kept,
    service::{Inner, Service},
    space::{Ready, Role, Space},
    uploads::{boxes, hashes, late_boxes, leave, link_proof, take_back, Sender, Standing, BOXES},
    util::{b64, conflict, corrupt, create, denied, hex, invalid, key32, missing, now, of_the_drive, random, read, seal, unb64, unhex, unseal, update, Result},
};

const LINK_LIMIT: Limit = Limit::new("a link", 8 << 20);
const LINK_DOMAIN: Domain = Domain::new("azlin-space-kit-link-v1");
const CALLER_DOMAIN: Domain = Domain::new("azlin-space-kit-link-caller-v1");
const NOTE_KEY: &str = "azlin-space-kit space key: link notes v1";
const UPLOAD_KEY: &str = "azlin-space-kit link: upload proof v1";
/// What a member that only reads hears.
const NO_LINKS: &str = "a viewer makes no links";
/// The most spaces a desk remembers the chain of.
const CHAINS_KNOWN_MAX: usize = 1_000;
/// The most opens and asks a link remembers.
const EVENTS_MAX: usize = 1_000;
/// How long a visit that used a one-time link up may fetch the rest of its files.
const VISIT_SECS: u64 = 15 * 60;
/// The most visits under way that a link remembers: more would make its record too long to read.
const VISITS_MAX: usize = 10_000;
/// The most waiting uploads that are noted when a link ends.
const ARRIVED_MAX: usize = 10_000;
/// How old a signed caller may be.
const CALLER_SECS: u64 = 5 * 60;
/// The longest title and message, in bytes.
pub const TITLE_MAX: usize = 400;
/// See [`TITLE_MAX`].
pub const MESSAGE_MAX: usize = 4_000;
/// How many bytes visitors may add with one link when its maker says no other number.
pub const LINK_UPLOAD_BYTES: u64 = 10 << 30;
/// How many files visitors may add with one link.
pub const LINK_UPLOADS: u64 = 10_000;
const HOUR: u64 = 3_600;

/// Who may open a link.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Audience {
    /// Anyone who has the URL.
    #[default]
    Anyone,
    /// Anyone who is signed in to the service.
    SignedIn,
    /// The members of the space.
    SpaceMembers,
    /// The members named here. The URL alone opens nothing.
    People(Vec<String>),
    /// Whoever asks and is approved ([`Space::approve`]). The URL alone opens nothing.
    Approval,
}

/// When the sharer is told of an open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Notify {
    /// Never.
    #[default]
    Never,
    /// The first time.
    FirstOpen,
    /// Every time.
    EveryOpen,
}

/// The options of a new link. The default is a link for anyone, without an end.
#[derive(Clone, Default)]
pub struct LinkSettings {
    /// Who may open it.
    pub audience: Audience,
    /// The password.
    pub password: Option<Zeroizing<String>>,
    /// Whether visitors add files: to a folder, or a new version of a file.
    pub write: bool,
    /// When it begins, in seconds since 1970.
    pub not_before: Option<u64>,
    /// When it ends.
    pub expires_at: Option<u64>,
    /// How many seconds after the first open it ends.
    pub expires_after_open: Option<u64>,
    /// After how many seconds without an open it ends.
    pub idle_expiry: Option<u64>,
    /// Whether the first complete download ends it.
    pub one_time: bool,
    /// How many downloads it serves.
    pub max_downloads: Option<u32>,
    /// How many bytes it serves.
    pub max_bytes: Option<u64>,
    /// On how many devices it opens.
    pub max_devices: Option<u16>,
    /// How many bytes visitors may add with it, all files together. [`LINK_UPLOAD_BYTES`] when it is not set.
    pub max_upload_bytes: Option<u64>,
    /// Shown in the app, not saved.
    pub preview_only: bool,
    /// Whether the app offers to pass it on.
    pub allow_reshare: bool,
    /// Whether previews carry the name of the visitor.
    pub watermark: bool,
    /// When the sharer is told.
    pub notify: Notify,
    /// Whether the sharer sees who opened it. Not for `Anyone`. Visitors are told first.
    pub open_log: bool,
    /// A title, sealed under the key of the link.
    pub title: Option<String>,
    /// A message, sealed under the key of the link.
    pub message: Option<String>,
}

impl std::fmt::Debug for LinkSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "LinkSettings({:?}, password: {})", self.audience, self.password.is_some())
    }
}

/// One open of a link, or one person who asks for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkEvent {
    /// When, in seconds since 1970.
    pub at: u64,
    /// Who, when the link keeps an open log.
    pub who: Option<String>,
}

/// A link, as the space lists it.
#[derive(Clone)]
pub struct LinkInfo {
    /// The id.
    pub id: String,
    /// The whole URL. A secret. Empty when the space has lost the key it was kept under.
    pub url: Zeroizing<String>,
    /// The name of the member who made it.
    pub by: String,
    /// Whether visitors add files. A link does not take them any more when somebody else took the device
    /// that made it out of the account.
    pub write: bool,
    /// When it was made.
    pub created: u64,
    /// When it ends, when a date was set.
    pub expires_at: Option<u64>,
    /// The complete downloads.
    pub downloads: u64,
    /// The opens the sharer asked to be told of.
    pub opens: Vec<LinkEvent>,
    /// Who waits for an approval, by name.
    pub waiting: Vec<String>,
}

impl std::fmt::Debug for LinkInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "LinkInfo({}, {} downloads)", self.id, self.downloads)
    }
}

// ==== The stored form ====

/// A key sealed for one member: under a random key, which is sealed to each device of the member.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PersonWrap {
    sealed: String,
    boxes: BTreeMap<String, String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Event {
    at: u64,
    who: Option<String>,
}

/// The terms of a link: what its maker decides. Nobody changes them afterwards.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Made {
    id: String,
    account: String,
    space: String,
    /// The member.
    by: String,
    created: u64,
    audience: String,
    people: Vec<String>,
    folder: bool,
    write: bool,
    not_before: Option<u64>,
    expires_at: Option<u64>,
    expires_after_open: Option<u64>,
    idle_expiry: Option<u64>,
    one_time: bool,
    max_downloads: Option<u32>,
    max_bytes: Option<u64>,
    max_devices: Option<u16>,
    max_upload_bytes: u64,
    preview_only: bool,
    allow_reshare: bool,
    watermark: bool,
    notify: String,
    open_log: bool,
    title: Option<String>,
    message: Option<String>,
    password: Option<String>,
    share: String,
    objects: Vec<String>,
    /// What the space's members read: the key of the URL, the key of the content, the path.
    note: String,
    note_epoch: u32,
    /// How many entries the chain of the space had: when the role of the maker ends after that, the link is over,
    /// also when the maker gets a role again.
    chain: u64,
}

/// The wrong passwords of one hour.
#[derive(Clone, Copy, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Guesses {
    /// When the hour began, in seconds since 1970.
    from: u64,
    wrong: u32,
}

impl Guesses {
    /// The guesses of the hour that `now` is in. One that begins later than now is of a clock that was set back, and counts for nothing.
    fn at(self, now: u64) -> Guesses {
        if now >= self.from && now < self.from.saturating_add(HOUR) {
            self
        } else {
            Guesses { from: now, wrong: 0 }
        }
    }

    fn one_more(self) -> Guesses {
        Guesses { wrong: self.wrong.saturating_add(1), ..self }
    }

    /// How many seconds a visitor waits before the next try, when `most` wrong ones were made.
    fn wait(self, most: u32, now: u64) -> Option<u64> {
        (self.wrong >= most).then(|| self.from.saturating_add(HOUR).saturating_sub(now).max(1))
    }
}

/// What the desk and the sharers write on a link: counters, requests, the end.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Marks {
    /// The wrong passwords of all visitors.
    guesses: Guesses,
    /// Those of each visitor, by the hash of the number that its device keeps.
    guesses_of: BTreeMap<String, Guesses>,
    wraps: BTreeMap<String, PersonWrap>,
    waiting: Vec<String>,
    downloads: u64,
    bytes: u64,
    /// The files that visitors sent, and their bytes.
    uploads: u64,
    upload_bytes: u64,
    devices: Vec<String>,
    first_open: Option<u64>,
    last_open: Option<u64>,
    revoked: Option<u64>,
    /// The uploads that waited when the link ended and that whoever ended it could not take in. They
    /// were sent in time.
    arrived: Vec<String>,
    /// The entry of the chain that ended the role of its maker, when the link ended with that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    with_maker: Option<u64>,
    visits: BTreeMap<String, u64>,
    opens: Vec<Event>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    v: u32,
    terms: String,
    sealed: String,
    device: String,
    sig: String,
    marks: Marks,
}

/// A link as it is stored.
#[derive(Clone)]
struct Doc {
    made: Made,
    /// The bytes of `made`, as they were signed.
    terms: Vec<u8>,
    /// The key of the content, sealed under the key that opens the link, for these terms.
    sealed: Vec<u8>,
    /// The device that signs for the maker, and its signature.
    device: String,
    sig: Vec<u8>,
    marks: Marks,
}

/// What the key of the content is bound to.
fn binding(terms: &[u8]) -> [u8; 48] {
    *hash48("azlin-space-kit link terms v1", &[terms]).as_bytes()
}

/// What the device of the maker signs.
fn signed(terms: &[u8], sealed: &[u8]) -> [u8; 48] {
    *hash48("azlin-space-kit link signed v1", &[terms, sealed]).as_bytes()
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Note {
    url_key: String,
    share: String,
    person: Option<String>,
    path: String,
}

fn at_of(id: &PublicLinkId) -> String {
    format!("links/{id}.json")
}

fn parse_id(text: &str) -> Result<PublicLinkId> {
    text.parse().map_err(|_| missing(format!("the link {text}")))
}

fn parse_doc(id: &PublicLinkId, bytes: &[u8]) -> Result<Doc> {
    let at = at_of(id);
    let bad = |e: serde_json::Error| corrupt(&at, e.to_string());
    let stored: Stored = serde_json::from_slice(bytes).map_err(bad)?;
    if stored.v != 1 {
        return Err(corrupt(&at, "it is of a newer version: update this program"));
    }
    let terms = unb64(&at, &stored.terms)?;
    let made: Made = serde_json::from_slice(&terms).map_err(bad)?;
    if made.id != id.to_string() {
        return Err(corrupt(&at, "it is the record of another link"));
    }
    let (sealed, sig) = (unb64(&at, &stored.sealed)?, unb64(&at, &stored.sig)?);
    Ok(Doc { made, terms, sealed, device: stored.device, sig, marks: stored.marks })
}

fn to_bytes(doc: &Doc) -> Result<Vec<u8>> {
    let stored = Stored {
        v: 1,
        terms: b64(&doc.terms),
        sealed: b64(&doc.sealed),
        device: doc.device.clone(),
        sig: b64(&doc.sig),
        marks: doc.marks.clone(),
    };
    serde_json::to_vec(&stored).map_err(|e| corrupt("a link", e.to_string()))
}

fn stamp(secs: u64) -> UnixTime {
    UnixTime::from_secs(secs)
}

/// The request id of a link that takes files or asks: the rules only want to know it is there.
fn request_of(id: &PublicLinkId) -> RequestId {
    let hash = hash48("azlin-space-kit link request v1", &[id.as_bytes()]);
    let mut out = [0u8; 16];
    out.copy_from_slice(hash.as_bytes().get(..16).unwrap_or(&[0; 16]));
    RequestId::from_bytes(out)
}

impl Doc {
    /// The device that made the link and its member, when the signature is that of the device.
    fn maker(&self, people: &People) -> Result<(DeviceId, MemberId)> {
        let what = "a link";
        let device = DeviceId::from_bytes(id16(what, &self.device)?);
        let known = people.devices.get(&device).ok_or_else(|| corrupt(what, "an unknown device made it"))?;
        known.keys.verify(what, LINK_DOMAIN, &signed(&self.terms, &self.sealed), &self.sig)?;
        if hex(known.member.as_bytes()) != self.made.by {
            return Err(corrupt(what, "it names another member than the one whose device made it"));
        }
        Ok((device, known.member))
    }

    /// Checks that a member who may share in the space now made the link, and that nobody ended it with an entry
    /// of the chain. A link does not outlive the role of its maker, whatever its record says. Answers the device
    /// that made it.
    fn vouched(&self, people: &People, chain: &Chain) -> Result<DeviceId> {
        self.vouched_as_of(people, chain, chain.now(people))
    }

    /// [`Doc::vouched`] when the logs were at `as_of`.
    fn vouched_as_of(&self, people: &People, chain: &Chain, as_of: AsOf) -> Result<DeviceId> {
        let (device, member) = self.maker(people)?;
        let shares = chain.shared_all_along(&member, self.made.chain, as_of.chain) && people.is_member(&member, as_of.people);
        if self.made.space != hex(chain.space.as_bytes()) || !shares {
            Err(denied("whoever made this link does not share in its space any more"))
        } else if chain.link_ended(&self.made.id, &member, as_of.chain) {
            Err(refusal(&ResolveRefusal::Revoked))
        } else {
            Ok(device)
        }
    }

    fn sealed_option(what: &str, text: &Option<String>) -> Result<Option<Sealed>> {
        text.as_deref()
            .map(|text| Sealed::new(unb64(what, text)?).map_err(|e| corrupt(what, e.to_string())))
            .transpose()
    }

    /// The options and parts in the words of azlin-links.
    fn options(&self) -> Result<LinkOptions> {
        let what = "a link";
        let audience = match self.made.audience.as_str() {
            "anyone" => Who::Anyone,
            "signed_in" => Who::SignedIn,
            "members" => Who::Members,
            "people" => Who::People {
                people: self.made.people.iter().map(|p| id16(what, p).map(MemberId::from_bytes)).collect::<Result<_>>()?,
            },
            "approval" => Who::Approval,
            other => return Err(corrupt(what, format!("\"{other}\" is no audience"))),
        };
        let kind = if self.made.folder { LinkKind::FolderSnapshot } else { LinkKind::File };
        let mut o = LinkOptions::new(audience, kind);
        o.password = self.made.password.is_some();
        o.subfolders = self.made.folder;
        o.not_before = self.made.not_before.map(stamp);
        o.expires_at = self.made.expires_at.map(stamp);
        o.expires_after_open = self.made.expires_after_open.map(Span::secs);
        o.idle_expiry = self.made.idle_expiry.map(Span::secs);
        o.one_time = self.made.one_time;
        o.max_downloads = self.made.max_downloads;
        o.bytes_cap = self.made.max_bytes.map(ByteCount::new);
        o.max_devices = self.made.max_devices;
        o.rights = if self.made.preview_only { Rights::PreviewOnly } else { Rights::Download };
        o.allow_upload = self.made.write;
        o.allow_reshare = self.made.allow_reshare;
        o.watermark = self.made.watermark;
        o.notify = self.made.notify.parse::<NotifyRule>().map_err(|_| corrupt(what, "its notices"))?;
        o.open_log = self.made.open_log;
        o.title = Doc::sealed_option(what, &self.made.title)?;
        o.message = Doc::sealed_option(what, &self.made.message)?;
        Ok(o)
    }

    fn grants(&self) -> Result<Grants> {
        let grants = self
            .made
            .objects
            .iter()
            .map(|o| ObjectId::from_hex(o).ok_or_else(|| corrupt("a link", "an object id")).map(|id| name_in_link("azlin-space-kit shared object v1", &id.0)))
            .map(|object| object.and_then(|object| Ok(Grant { object: object?, range: None })))
            .collect::<Result<Vec<_>>>()?;
        Grants::new(grants).map_err(|e| invalid(e.to_string()))
    }

    fn record(&self, id: PublicLinkId) -> Result<LinkRecord> {
        let what = "a link";
        let mut wraps = BTreeMap::new();
        for (member, wrap) in &self.marks.wraps {
            let member = MemberId::from_bytes(id16(what, member)?);
            let sealed = Sealed::new(unb64(what, &wrap.sealed)?).map_err(|e| corrupt(what, e.to_string()))?;
            let key = person_key_id(&member);
            wraps.insert(member, Wrap::new(member, key, sealed).map_err(|e| corrupt(what, e.to_string()))?);
        }
        let password = self
            .made
            .password
            .as_deref()
            .map(|p| OpaqueRecord::new(unb64(what, p)?).map_err(|e| corrupt(what, e.to_string())))
            .transpose()?;
        let asks = self.made.write || self.made.audience == "approval";
        let row = LinkRow {
            id,
            space: SpaceId::from_bytes(id16(what, &self.made.space)?),
            created_by: MemberId::from_bytes(id16(what, &self.made.by)?),
            options: self.options()?,
            manifest_object: name_in_link("azlin-space-kit share v1", self.made.share.as_bytes())?,
            grants: self.grants()?,
            opaque_record: password,
            wraps,
            request_id: asks.then(|| request_of(&id)),
            comment_log: None,
            counters: Counters {
                downloads: self.marks.downloads,
                bytes_served: ByteCount::new(self.marks.bytes),
                devices_seen: Default::default(),
                first_open_at: self.marks.first_open.map(stamp),
                last_open_at: self.marks.last_open.map(stamp),
            },
            pauses: Pauses::NONE,
            revoked_at: self.marks.revoked.map(stamp),
            created_at: stamp(self.made.created),
            keyed_at: stamp(self.made.created),
        };
        LinkRecord::from_row(row).map_err(|e| corrupt(what, e.to_string()))
    }

    /// Takes the counters of `record` over.
    fn keep(&mut self, record: &LinkRecord) {
        let c = record.counters();
        self.marks.downloads = c.downloads;
        self.marks.bytes = c.bytes_served.get();
        self.marks.first_open = c.first_open_at.map(|t| t.as_secs());
        self.marks.last_open = c.last_open_at.map(|t| t.as_secs());
        self.marks.revoked = record.revoked_at().map(|t| t.as_secs());
    }

    fn event(&mut self, at: u64, who: Option<String>) {
        if self.marks.opens.len() >= EVENTS_MAX {
            self.marks.opens.remove(0);
        }
        self.marks.opens.push(Event { at, who });
    }
}

/// The number of the key that a wrap for `member` is sealed to: the front of a SHA-384.
fn person_key_id(member: &MemberId) -> KeyId {
    let mut id = [0; KeyId::LEN];
    id.copy_from_slice(hash48("azlin-space-kit person of a link v1", &[member.as_bytes()]).as_bytes().get(..KeyId::LEN).unwrap_or(&[0; KeyId::LEN]));
    KeyId::from_bytes(id)
}

/// What azlin-links calls an object of a link: it only compares the names.
fn name_in_link(domain: &'static str, object: &[u8]) -> Result<ObjectRef> {
    ObjectRef::new(hash48(domain, &[object]).as_bytes().to_vec()).map_err(|e| corrupt("a link", e.to_string()))
}

/// A refusal in the words a visitor reads.
fn refusal(why: &ResolveRefusal) -> DriveError {
    match why {
        ResolveRefusal::NotFound => missing("the link"),
        why => denied(why.to_string()),
    }
}

// ==== The server's half ====

/// Who asks, proven by the signature of its device.
#[derive(Clone)]
pub struct CallerProof {
    device: String,
    at: u64,
    sig: Vec<u8>,
}

/// One visit: what a request of the visitor carries.
#[derive(Clone)]
pub struct Visit {
    proof: Option<Zeroizing<[u8; 32]>>,
    caller: Option<CallerProof>,
    /// A random token this device keeps: what `max_devices` counts.
    device: [u8; 16],
    /// A random number of this visit.
    visit: [u8; 16],
    /// The visitor was told that its name is kept, and went on.
    log_ok: bool,
}

/// What the desk hands out for an open link: the terms as they were signed, and sealed bytes.
#[derive(Clone)]
pub struct LinkAnswer {
    terms: Vec<u8>,
    sealed: Vec<u8>,
    wrap: Option<PersonWrap>,
}

/// What a server does for a link. It holds the account's drive and no key.
pub struct LinkDesk {
    drive: Arc<dyn Drive>,
    known: Mutex<Known>,
}

/// The logs the desk has read: the next look reads only what came since.
#[derive(Default)]
struct Known {
    people: Option<People>,
    chains: BTreeMap<SpaceId, Chain>,
}

impl LinkDesk {
    /// The desk of the account on `drive`, which is one that writes conditionally ([`crate::Host::drive`]).
    #[must_use]
    pub fn new(drive: Arc<dyn Drive>) -> LinkDesk {
        LinkDesk { drive, known: Mutex::default() }
    }

    fn doc(&self, id: &PublicLinkId) -> Result<Doc> {
        read(self.drive.as_ref(), &at_of(id), LINK_LIMIT)?.ok_or_else(|| missing("the link")).and_then(|bytes| parse_doc(id, &bytes))
    }

    /// Runs `f` with the people and the chain of a space of the account as they are now.
    fn with_space<T>(&self, space: &str, f: impl FnOnce(&People, &Chain) -> Result<T>) -> Result<T> {
        let gone = || missing("the space of the link");
        let id = SpaceId::from_bytes(id16("a link", space)?);
        let drive = self.drive.as_ref();
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let Known { people, chains } = &mut *known;
        if people.is_none() {
            *people = People::load(drive, Kept::default())?;
        }
        let people = people.as_mut().ok_or_else(|| missing("the account"))?;
        people.refresh(drive)?;
        let first = people.spaces.get(&id).ok_or_else(gone)?.first;
        let mut chain = match chains.remove(&id) {
            Some(chain) => chain,
            None => Chain::load(drive, people, id, &first)?.ok_or_else(gone)?,
        };
        chain.refresh(drive, people)?;
        let answer = f(people, &chain);
        if chains.len() >= CHAINS_KNOWN_MAX {
            chains.clear();
        }
        chains.insert(id, chain);
        answer
    }

    /// What the password hash of a link needs; `None` for a link without a password.
    ///
    /// # Errors
    ///
    /// `NotFound` for an id that is no link.
    pub fn challenge(&self, id: &PublicLinkId) -> Result<Option<Challenge>> {
        self.doc(id)?
            .made
            .password
            .map(|p| Record::from_bytes(&unb64("a link", &p)?).map(|r| r.challenge()).map_err(|e| corrupt("a link", e.to_string())))
            .transpose()
    }

    /// Who the caller is, from its signature. A link nobody vouches for opens for nobody.
    fn caller(&self, id: &PublicLinkId, doc: &Doc, proof: Option<&CallerProof>, now: u64) -> Result<(Caller, Option<MemberId>)> {
        self.with_space(&doc.made.space, |people, chain| {
            doc.vouched(people, chain)?;
            let Some(proof) = proof else { return Ok((Caller::Anonymous, None)) };
            if proof.at.abs_diff(now) > CALLER_SECS {
                return Err(denied("the clock of this device is wrong"));
            }
            let device = DeviceId::from_bytes(id16("a device", &proof.device)?);
            let known = people
                .devices
                .get(&device)
                .filter(|_| people.is_active(&device, people.next))
                .ok_or_else(|| denied("this device is not one of the account"))?;
            known.keys.verify("a caller", CALLER_DOMAIN, &caller_bytes(id, proof.at), &proof.sig)?;
            let (account, member) = (people.account, known.member);
            // "Members" are those of the space the link is of. Anybody else is only signed in.
            let caller = if chain.role(&member).is_some() {
                Caller::Member { account, member, groups: Default::default() }
            } else {
                Caller::SignedIn { account, member }
            };
            Ok((caller, Some(member)))
        })
    }

    /// One counted step on a link: loads it, asks the rules, runs `step`, and writes the counters.
    /// A refusal that has to be remembered (a wrong password) is written too.
    fn step<T>(
        &self,
        id: &PublicLinkId,
        visit: &Visit,
        mut step: impl FnMut(&mut Doc, &mut LinkRecord, &ResolveCtx<'_>, Option<MemberId>) -> std::result::Result<T, DriveError>,
    ) -> Result<T> {
        let at = at_of(id);
        let now = now();
        let checked = self.doc(id)?;
        let (caller, member) = self.caller(id, &checked, visit.caller.as_ref(), now)?;
        let answer = update(self.drive.as_ref(), &at, LINK_LIMIT, |bytes| {
            let mut doc = parse_doc(id, bytes)?;
            if doc.terms != checked.terms || doc.sealed != checked.sealed {
                return Err(conflict("the link (it was exchanged just now)"));
            }
            let mut password_verified = false;
            if let (Some(record), Some(proof)) = (&doc.made.password, &visit.proof) {
                let record = Record::from_bytes(&unb64("a link", record)?).map_err(|e| corrupt(&at, e.to_string()))?;
                // Each visitor has a few tries, and all of them together have many: five wrong passwords of a stranger do not shut out the one who knows it,
                // and somebody who comes with a new number each time does not guess for ever.
                let visitor = hex(DeviceToken::from_bytes(visit.device).seen_by(id).as_bytes());
                let of_all = doc.marks.guesses.at(now);
                let of_one = doc.marks.guesses_of.get(&visitor).copied().unwrap_or_default().at(now);
                if let Some(wait) = of_one.wait(GUESSES_OF_ONE, now).max(of_all.wait(GUESSES_OF_ALL, now)) {
                    return Err(denied(format!("too many wrong passwords: try again in {} minutes", wait.div_ceil(60))));
                }
                password_verified = record.verify(proof);
                if !password_verified {
                    doc.marks.guesses = of_all.one_more();
                    // (No more than `GUESSES_OF_ALL` visitors can have a wrong one in this hour.)
                    doc.marks.guesses_of.retain(|_, guesses| guesses.at(now).wrong > 0);
                    doc.marks.guesses_of.insert(visitor, of_one.one_more());
                    return Ok((to_bytes(&doc)?, Err(denied("the password is wrong"))));
                }
            }
            let mut record = doc.record(*id)?;
            let blocks = std::collections::BTreeSet::new();
            let token = DeviceToken::from_bytes(visit.device);
            let ctx = ResolveCtx {
                asked: Asked::Id(*id),
                now: stamp(now.max(doc.made.created)),
                caller: caller.clone(),
                device: Some(token),
                blocks: &blocks,
                links_disabled: false,
                served_today: ByteCount::ZERO,
                daily_cap: ByteCount::MAX,
                password_verified,
                human_step: true,
            };
            // The rules count devices they can compare; the record in the drive keeps their hashes.
            let seen = hex(token.seen_by(id).as_bytes());
            if let Some(max) = doc.made.max_devices {
                if !doc.marks.devices.contains(&seen) {
                    if doc.marks.devices.len() >= usize::from(max) {
                        return Err(refusal(&ResolveRefusal::DeviceLimit));
                    }
                    doc.marks.devices.push(seen);
                }
            }
            let out = step(&mut doc, &mut record, &ctx, member)?;
            doc.keep(&record);
            Ok((to_bytes(&doc)?, Ok(out)))
        })?;
        answer
    }

    /// Opens a link for a visitor: checks every option, counts the open, and answers with the sealed
    /// key of the content.
    ///
    /// # Errors
    ///
    /// `NotFound` for an id that is no link, `Denied` with the reason for everything the options
    /// refuse.
    pub fn open(&self, id: &PublicLinkId, visit: &Visit) -> Result<LinkAnswer> {
        let (doc, member) = self.step(id, visit, |doc, record, ctx, member| {
            resolve(record, ctx).map_err(|why| refusal(&why))?;
            let opened = count_open(record, ctx, visit.log_ok).map_err(|why| match why {
                OpenRefusal::OpenLogNotAcknowledged => {
                    denied("the sharer sees who opens this link: open it again and agree to that")
                }
                OpenRefusal::Link(why) => refusal(&why),
                OpenRefusal::NotTheHumanStep => denied("this link opens only when somebody asks for it"),
            })?;
            if opened.log_entry.is_some() || opened.notify.is_some() {
                let who = opened.log_entry.and(member).map(|m| hex(m.as_bytes()));
                doc.event(ctx.now.as_secs(), who);
            }
            Ok((doc.clone(), member))
        })?;
        let wrap = member.and_then(|m| doc.marks.wraps.get(&hex(m.as_bytes())).cloned());
        Ok(LinkAnswer { terms: doc.terms, sealed: doc.sealed, wrap })
    }

    /// Whether the link takes a file of `size` bytes from this visit now. The file counts from here on, also when its way ends before it is there: somebody
    /// who breaks off a thousand times has sent a thousand files. Refused where nobody would take
    /// the file in: the device that made the link is gone, or the space waits for a new key.
    fn check_upload(&self, id: &PublicLinkId, visit: &Visit, size: u64) -> Result<()> {
        let doc = self.step(id, visit, |doc, record, ctx, _| {
            resolve(record, ctx).map_err(|why| refusal(&why))?;
            if !doc.made.write {
                return Err(denied("this link takes no files"));
            }
            let bytes = doc.marks.upload_bytes.saturating_add(size);
            if doc.marks.uploads >= LINK_UPLOADS || bytes > doc.made.max_upload_bytes {
                return Err(denied("this link takes no more files: ask whoever made it for a new one"));
            }
            (doc.marks.uploads, doc.marks.upload_bytes) = (doc.marks.uploads + 1, bytes);
            Ok(doc.clone())
        })?;
        self.with_space(&doc.made.space, |people, chain| {
            if !people.is_active(&doc.vouched(people, chain)?, people.next) {
                return Err(denied("this link takes no files any more: the device that made it is gone"));
            }
            // Somebody who is gone would open what is sealed now.
            match chain.known_outside(people) {
                Some(_) => Err(denied("this link takes files again when a manager of its space has looked")),
                None => Ok(()),
            }
        })
    }

    fn bucket(&self, space: &str) -> Result<ScopedDrive<Arc<dyn Drive>>> {
        id16("a space", space)?;
        ScopedDrive::new(Arc::clone(&self.drive), &format!("s/{space}/"), true)
    }

    /// The sealed list of the files of a link.
    fn manifest(&self, made: &Made) -> Result<Vec<u8>> {
        let id = ShareId::from_hex(&made.share).ok_or_else(|| corrupt("a link", "its share"))?;
        self.bucket(&made.space)?.get_limited(&manifest_key(&id), SHARE_MANIFEST)
    }

    /// The sealed bytes of one file of a link. Every option is asked again. The first file of a visit
    /// counts as a download; a visit that used the link up may fetch its other files for a while.
    ///
    /// # Errors
    ///
    /// As [`LinkDesk::open`], and `NotFound` for an object the link does not hold.
    pub fn object(&self, id: &PublicLinkId, visit: &Visit, object: &str) -> Result<Vec<u8>> {
        let doc = self.doc(id)?;
        if !doc.made.objects.iter().any(|o| o == object) {
            return Err(missing("the file of the link"));
        }
        let object_id = ObjectId::from_hex(object).ok_or_else(|| corrupt("a link", "an object id"))?;
        let bucket = self.bucket(&doc.made.space)?;
        let key = object_id.bucket_key();
        let size = bucket.head(&key)?.size;
        let used_up = self.step(id, visit, |doc, record, ctx, _| {
            let now = ctx.now.as_secs();
            doc.marks.visits.retain(|_, from| now.saturating_sub(*from) < VISIT_SECS);
            let this = hex(hash48("azlin-space-kit visit of a link v1", &[&visit.visit]).as_bytes());
            let goes_on = doc.marks.visits.contains_key(&this);
            match resolve(record, ctx) {
                Ok(_) => {}
                // Revoking a link ends its visits too, so a visit that is known goes on.
                Err(ResolveRefusal::OneTimeUsed | ResolveRefusal::Revoked | ResolveRefusal::DownloadsExhausted)
                    if goes_on => {}
                Err(why) => return Err(refusal(&why)),
            }
            let bytes = ByteCount::new(size);
            if doc.made.max_bytes.is_some_and(|max| record.counters().bytes_served.saturating_add(bytes).get() > max) {
                return Err(refusal(&ResolveRefusal::BytesCapExhausted));
            }
            if goes_on {
                count_bytes_served(record, bytes);
                return Ok(false);
            }
            match count_download_complete(record, bytes, ctx.now) {
                Completed::Counted { .. } => {
                    if doc.marks.visits.len() >= VISITS_MAX {
                        let oldest = doc.marks.visits.iter().min_by_key(|(_, from)| **from).map(|(visit, _)| visit.clone());
                        oldest.map(|visit| doc.marks.visits.remove(&visit));
                    }
                    doc.marks.visits.insert(this, now);
                    let used_up = record.revoked_at().is_some() && doc.made.write;
                    if used_up {
                        // This download used the link up. What visitors sent through it before is still taken.
                        let waiting = list_all(&bucket, BOXES)?;
                        doc.marks.arrived = waiting.into_iter().map(|o| o.key).take(ARRIVED_MAX).collect();
                    }
                    Ok(used_up)
                }
                Completed::Refused(why) => Err(refusal(&why)),
            }
        })?;
        if used_up {
            note_arrived(self.drive.as_ref(), &bucket, id)?;
        }
        bucket.get_limited(&key, Limit::new("a shared file", size))
    }

    /// Leaves word that the caller asks for a link that is opened by approval.
    ///
    /// # Errors
    ///
    /// `Denied` for a caller who is not signed in, `Conflict` for a link that is not of this kind.
    pub fn ask(&self, id: &PublicLinkId, caller: &CallerProof) -> Result<()> {
        let doc = self.doc(id)?;
        let (_, member) = self.caller(id, &doc, Some(caller), now())?;
        let member = member.map(|m| hex(m.as_bytes())).ok_or_else(|| denied("sign in to ask for this link"))?;
        let at = at_of(id);
        update(self.drive.as_ref(), &at, LINK_LIMIT, |bytes| {
            let mut doc = parse_doc(id, bytes)?;
            if doc.made.audience != "approval" || doc.marks.revoked.is_some() {
                return Err(conflict("the link (nobody approves it)"));
            }
            if !doc.marks.waiting.contains(&member) && !doc.marks.wraps.contains_key(&member) && doc.marks.waiting.len() < EVENTS_MAX {
                doc.marks.waiting.push(member.clone());
            }
            Ok((to_bytes(&doc)?, ()))
        })
    }
}

fn caller_bytes(id: &PublicLinkId, at: u64) -> Vec<u8> {
    format!("{id}\n{at}").into_bytes()
}

fn caller_proof(inner: &Inner, id: &PublicLinkId) -> Result<CallerProof> {
    let at = now();
    let sig = inner.me.keys.sign(CALLER_DOMAIN, &caller_bytes(id, at))?;
    Ok(CallerProof { device: hex(inner.me.keys.id.as_bytes()), at, sig })
}

// ==== The sharer's half ====

fn note_key(ready: &Ready, epoch: u32) -> Result<Zeroizing<[u8; 32]>> {
    match ready.key_of(epoch) {
        KeyOf::Is(key) => Ok(blake3_derive_key(NOTE_KEY, key.as_bytes())),
        KeyOf::NotArrived { file } => Err(not_arrived(file)),
        KeyOf::Unknown => Err(corrupt("a link", "it names a key that the space does not have")),
    }
}

fn open_note(ready: &Ready, id: &PublicLinkId, doc: &Doc) -> Result<Note> {
    let what = "a link";
    let plain = unseal(what, &*note_key(ready, doc.made.note_epoch)?, id.as_bytes(), &unb64(what, &doc.made.note)?)?;
    serde_json::from_slice(&plain).map_err(|e| corrupt(what, e.to_string()))
}

fn share_key(text: &str) -> Result<ShareKey> {
    Ok(ShareKey::from_bytes(unhex::<32>("the key of a link", text)?))
}

/// `person` sealed for `member`: under a random key that each of its devices opens.
fn wrap_for(id: &PublicLinkId, member: &MemberId, devices: &[(DeviceId, PublicKeys)], person: &[u8; 32]) -> Result<PersonWrap> {
    let what = "a link";
    let key = Zeroizing::new(random::<32>()?);
    let boxes = devices
        .iter()
        .map(|(device, keys)| {
            let device = hex(device.as_bytes());
            Ok((device.clone(), b64(&keys.seal(what, &person_context(id, &device), key.as_slice())?)))
        })
        .collect::<Result<_>>()?;
    let mut ad = id.as_bytes().to_vec();
    ad.extend_from_slice(member.as_bytes());
    Ok(PersonWrap { sealed: b64(&seal(what, &key, &ad, person)?), boxes })
}

fn person_context(id: &PublicLinkId, device: &str) -> Vec<u8> {
    format!("link/{id}/for/{device}").into_bytes()
}

fn pass(e: PassError) -> DriveError {
    invalid(e.to_string())
}

impl Space {
    /// The share of a file or folder (`path` ending in `/`), for a link.
    fn share_of(&self, ready: &Ready, path: &str) -> Result<NewShare> {
        if path.trim_matches('/').is_empty() {
            return Err(invalid("a link is for a file or a folder of the space, not for the whole space"));
        }
        if !path.ends_with('/') {
            ready.files.entry(path)?;
        }
        share(ready.files.as_ref(), &[path], None, None, None)
    }

    /// Makes a link to the file or the folder (ending in `/`) `path`. A link to a folder has the files
    /// that are in it now.
    ///
    /// # Errors
    ///
    /// `NotFound` for a path that is not there, `Denied` for a member that does not write here,
    /// `InvalidConfig` naming what does not go together in `settings`.
    pub fn create_link(&self, path: &str, settings: &LinkSettings) -> Result<LinkInfo> {
        let ready = self.ready_to_write(NO_LINKS)?;
        let what = "a link";
        let id = new_id(&mut OsEntropy).map_err(|e| DriveError::Io(e.to_string()))?;
        let url_key = Zeroizing::new(random::<32>()?);
        let created = now();

        let named = match &settings.audience {
            Audience::People(names) => {
                names.iter().map(|name| self.svc.member_named(name)).collect::<Result<std::collections::BTreeSet<_>>>()?
            }
            _ => Default::default(),
        };
        let made_at = self.with_chain(|chain, _| Ok(chain.next))?;
        let needs_person = matches!(settings.audience, Audience::People(_) | Audience::Approval);
        let person = needs_person.then(random::<32>).transpose()?.map(Zeroizing::new);
        let mut wraps = BTreeMap::new();
        if let Some(person) = &person {
            let people = self.svc.people()?;
            for member in &named {
                let devices = people.active_devices(member);
                wraps.insert(hex(member.as_bytes()), wrap_for(&id, member, &devices, person)?);
            }
        }
        let password = settings
            .password
            .as_ref()
            .map(|p| register(&policy(), p, &url_key, COST_PHONE, &mut OsRng).map_err(pass))
            .transpose()?;

        for (text, max, name) in [(&settings.title, TITLE_MAX, "title"), (&settings.message, MESSAGE_MAX, "message")] {
            if text.as_ref().is_some_and(|t| t.len() > max) {
                return Err(invalid(format!("the {name} of a link has at most {max} bytes")));
            }
        }
        let shared = self.share_of(&ready, path)?;
        let sealed_text = |name: &str, text: &Option<String>| -> Result<Option<String>> {
            text.as_deref()
                .map(|text| seal(what, shared.key.as_bytes(), &text_context(&id, name), text.as_bytes()).map(|s| b64(&s)))
                .transpose()
        };
        let opens = open_key(&url_key, password.as_ref().map(|(_, a)| &*a.open_key), person.as_deref())
            .map_err(|e| corrupt(what, e.to_string()))?;
        let note = Note {
            url_key: hex(url_key.as_slice()),
            share: hex(shared.key.as_bytes()),
            person: person.as_ref().map(|p| hex(p.as_slice())),
            path: path.to_string(),
        };
        let note = serde_json::to_vec(&note).map(Zeroizing::new).map_err(|e| corrupt(what, e.to_string()))?;
        let made = Made {
            id: id.to_string(),
            account: hex(self.svc.me.account.as_bytes()),
            space: hex(self.id.as_bytes()),
            by: hex(self.svc.me.member.as_bytes()),
            created,
            audience: match settings.audience {
                Audience::Anyone => "anyone",
                Audience::SignedIn => "signed_in",
                Audience::SpaceMembers => "members",
                Audience::People(_) => "people",
                Audience::Approval => "approval",
            }
            .to_string(),
            people: named.iter().map(|m| hex(m.as_bytes())).collect(),
            folder: path.ends_with('/'),
            write: settings.write,
            not_before: settings.not_before,
            expires_at: settings.expires_at,
            expires_after_open: settings.expires_after_open,
            idle_expiry: settings.idle_expiry,
            one_time: settings.one_time,
            max_downloads: settings.max_downloads,
            max_bytes: settings.max_bytes,
            max_devices: settings.max_devices,
            max_upload_bytes: settings.max_upload_bytes.unwrap_or(LINK_UPLOAD_BYTES),
            preview_only: settings.preview_only,
            allow_reshare: settings.allow_reshare,
            watermark: settings.watermark,
            notify: match settings.notify {
                Notify::Never => NotifyRule::Never,
                Notify::FirstOpen => NotifyRule::FirstOpen,
                Notify::EveryOpen => NotifyRule::EveryOpen,
            }
            .as_str()
            .to_string(),
            open_log: settings.open_log,
            title: sealed_text("title", &settings.title)?,
            message: sealed_text("message", &settings.message)?,
            password: password.as_ref().map(|(record, _)| b64(&record.to_bytes())),
            share: shared.id.to_hex(),
            objects: shared.manifest.entries.iter().map(|e| e.object.to_hex()).collect(),
            note: b64(&seal(what, &*note_key(&ready, ready.epoch)?, id.as_bytes(), &note)?),
            note_epoch: ready.epoch,
            chain: made_at,
        };
        let terms = serde_json::to_vec(&made).map_err(|e| corrupt(what, e.to_string()))?;
        let sealed = seal(what, &opens, &binding(&terms), shared.key.as_bytes())?;
        let sig = self.svc.me.keys.sign(LINK_DOMAIN, &signed(&terms, &sealed))?;
        let device = hex(self.svc.device_id().as_bytes());
        let doc = Doc { made, terms, sealed, device, sig, marks: Marks { wraps, ..Marks::default() } };
        if let Err(e) = check_new(&doc, &id, created).and_then(|()| self.store_new(&id, &doc)) {
            // The refusal is what matters; a share without a link opens for nobody.
            let _ = revoke_share(self.bucket.as_ref(), &shared.id);
            return Err(e);
        }
        self.info_of(&ready, &id, &doc)
    }

    fn store_new(&self, id: &PublicLinkId, doc: &Doc) -> Result<()> {
        if create(self.svc.host.drive.as_ref(), &at_of(id), &to_bytes(doc)?)? {
            Ok(())
        } else {
            Err(conflict("the link id"))
        }
    }

    fn info_of(&self, ready: &Ready, id: &PublicLinkId, doc: &Doc) -> Result<LinkInfo> {
        let url = match open_note(ready, id, doc) {
            Ok(note) => LinkUrl::new(&self.svc.host.link_base, *id, unhex::<32>("a link", &note.url_key)?)
                .map_err(|e| invalid(e.to_string()))?
                .to_text(),
            Err(e) if of_the_drive(&e) => return Err(e),
            // Its key is still on its way, or the note is damaged. The link is in the list without its address, and can be ended.
            Err(_) => Zeroizing::new(String::new()),
        };
        let people = self.svc.people()?;
        // The counters are not signed: an id in them that is nobody's names nobody.
        let name = |text: &str| {
            let id = id16("a link", text).map(MemberId::from_bytes).ok()?;
            self.svc.name_of(&people, &id).ok()
        };
        let maker = DeviceId::from_bytes(id16("a link", &doc.device)?);
        Ok(LinkInfo {
            id: id.to_string(),
            url,
            by: name(&doc.made.by).ok_or_else(|| missing("the member"))?,
            write: doc.made.write && !people.is_removed(&maker),
            created: doc.made.created,
            expires_at: doc.made.expires_at,
            downloads: doc.marks.downloads,
            opens: doc.marks.opens.iter().map(|e| LinkEvent { at: e.at, who: e.who.as_deref().and_then(name) }).collect(),
            waiting: doc.marks.waiting.iter().filter_map(|m| name(m)).collect(),
        })
    }

    /// The links of this space that are not revoked and have not passed their end date.
    ///
    /// # Errors
    ///
    /// `Denied` for a member that does not write here.
    pub fn links(&self) -> Result<Vec<LinkInfo>> {
        let ready = self.ready()?;
        if !matches!(ready.role, Role::Manager | Role::Editor) {
            return Err(denied(NO_LINKS));
        }
        let now = now();
        let mut out = Vec::new();
        // A record that nobody vouches for opens for nobody.
        let mut all = links_of(self)?;
        self.with_chain(|chain, people| Ok(all.retain(|(_, doc)| doc.vouched(people, chain).is_ok())))?;
        for (id, doc) in all {
            if doc.marks.revoked.is_none() && doc.made.expires_at.is_none_or(|end| end > now) {
                match self.info_of(&ready, &id, &doc) {
                    Ok(info) => out.push(info),
                    Err(e) if of_the_drive(&e) => return Err(e),
                    Err(_) => {}
                }
            }
        }
        out.sort_by(|a, b| (a.created, &a.id).cmp(&(b.created, &b.id)));
        Ok(out)
    }

    /// Ends the link `id` at once: it is refused, and its list of files is gone.
    ///
    /// # Errors
    ///
    /// `NotFound` for an id that is no link of this space, `Denied` for a member that is neither its
    /// maker nor a manager.
    pub fn revoke_link(&self, id: &str) -> Result<()> {
        let role = self.role()?;
        let id = parse_id(id)?;
        let doc = LinkDesk::new(Arc::clone(&self.svc.host.drive)).doc(&id)?;
        // Its record is not signed: that a link which takes files has ended is only what the chain says.
        let signed = self.with_chain(|chain, people| {
            Ok(!doc.made.write || chain.link_ended(&id.to_string(), &doc.maker(people)?.1, chain.next))
        });
        if doc.made.space != hex(self.id.as_bytes()) || (doc.marks.revoked.is_some() && signed?) {
            return Err(missing(format!("the link {id}")));
        }
        let actor = Actor::Member {
            member: self.svc.me.member,
            write: matches!(role, Role::Manager | Role::Editor),
            manage: role == Role::Manager,
        };
        if !doc.made.write {
            return end(self, &id, &actor, None);
        }
        // Who may not end it hears so before anything is written.
        revoke(&mut doc.record(id)?, &actor, stamp(now().max(doc.made.created))).map_err(|e| denied(e.to_string()))?;
        // Its visitors were told that these had arrived. What cannot be taken in now is noted with the end.
        self.take_in_uploads()?;
        let (text, me) = (id.to_string(), self.svc.me.member);
        let goes_on = self.with_chain(|chain, _| Ok(chain.link_ended(&text, &me, chain.next)))?;
        let noted = if goes_on { Ok(()) } else { self.sign_link_end(&text)? };
        end(self, &id, &actor, None)?;
        // What came in the last moment is noted, so another device takes it in when this one does not.
        let _ = self.take_in_uploads();
        noted
    }

    /// Ends the link `id` in the chain, where nobody takes the end back. A visitor hears that its file arrived
    /// only when it finds the link alive after the file is there: so the file is there before the end is, and in
    /// the list that is made right after it. The error inside `Ok` is that of the list: the link has ended.
    fn sign_link_end(&self, id: &str) -> Result<Result<()>> {
        let had = boxes(self)?;
        // Also what this device could not take in: another one may.
        let waiting: Vec<String> = had.iter().filter(|key| !self.is_left_for_good(key)).cloned().collect();
        if waiting.len() > ARRIVED_MAX {
            return Err(denied("too many files wait in the space: open it on a device that has its key first"));
        }
        let sign = |some: &[String]| {
            let boxes = hashes(self, some)?;
            self.sign(&ChainOp::LinkEnd { link: id.to_string(), boxes }).map(|_| ())
        };
        let mut some = waiting.chunks(NOTED_MAX);
        sign(some.next().unwrap_or_default())?;
        let mut rest = || {
            some.try_for_each(sign)?;
            late_boxes(self, &had)?.chunks(NOTED_MAX).try_for_each(sign)
        };
        Ok(rest())
    }

    /// Lets the member called `name` open the link `id`, which it asked for.
    ///
    /// # Errors
    ///
    /// `NotFound` for a name that does not wait, `Denied` for a member that does not write here.
    pub fn approve(&self, id: &str, name: &str) -> Result<()> {
        let ready = self.ready_to_write(NO_LINKS)?;
        let id = parse_id(id)?;
        let member = self.svc.member_named(name)?;
        let devices = self.svc.people()?.active_devices(&member);
        let text = hex(member.as_bytes());
        let at = at_of(&id);
        update(self.svc.host.drive.as_ref(), &at, LINK_LIMIT, |bytes| {
            let mut doc = parse_doc(&id, bytes)?;
            if doc.made.space != hex(self.id.as_bytes()) || doc.marks.revoked.is_some() || !doc.marks.waiting.contains(&text) {
                return Err(missing(format!("a request of {name} for this link")));
            }
            let note = open_note(&ready, &id, &doc)?;
            let person = note.person.ok_or_else(|| corrupt("a link", "it has no key for people"))?;
            let wrap = wrap_for(&id, &member, &devices, &unhex::<32>("a link", &person)?)?;
            doc.marks.waiting.retain(|m| *m != text);
            doc.marks.wraps.insert(text.clone(), wrap);
            doc.record(id)?;
            Ok((to_bytes(&doc)?, ()))
        })
    }
}

fn text_context(id: &PublicLinkId, name: &str) -> Vec<u8> {
    format!("link/{id}/{name}").into_bytes()
}

/// The rules of azlin-links for a new link.
fn check_new(doc: &Doc, id: &PublicLinkId, now: u64) -> Result<()> {
    let facts = Facts {
        paired_request: doc.made.write || doc.made.audience == "approval",
        comment_log: false,
        opaque_record: doc.made.password.is_some(),
        wraps: doc.marks.wraps.len(),
        grants: doc.made.objects.len(),
        now: stamp(now),
    };
    let validated = validate(&doc.options()?, &facts).map_err(|errors| {
        let all: Vec<String> = errors.iter().map(ToString::to_string).collect();
        invalid(all.join("; "))
    })?;
    apply_policy(validated, &LinkPolicy::allow_all(), stamp(now)).map_err(|_| denied("the account allows no such link"))?;
    doc.record(*id).map(|_| ())
}

fn links_of(space: &Space) -> Result<Vec<(PublicLinkId, Doc)>> {
    let drive = space.svc.host.drive.as_ref();
    let own = hex(space.id.as_bytes());
    let mut out = Vec::new();
    for object in list_all(drive, "links/")? {
        let id = object.key.strip_prefix("links/").and_then(|k| k.strip_suffix(".json")).and_then(|k| k.parse().ok());
        let Some(id) = id else { continue };
        // A record that cannot be read opens for nobody: the desk refuses it too. It must not keep a
        // member from being removed.
        match read(drive, &object.key, LINK_LIMIT) {
            Ok(Some(bytes)) => match parse_doc(&id, &bytes) {
                Ok(doc) if doc.made.space == own => out.push((id, doc)),
                _ => {}
            },
            Err(e) if of_the_drive(&e) => return Err(e),
            Ok(None) | Err(_) => {}
        }
    }
    Ok(out)
}

/// Notes the uploads that are there once a link has ended: they are still taken. Called after the end is
/// written, because a list from before misses a file that lands in between. A visitor hears that its file
/// arrived only when it finds the link alive after the file is there: so the file is there before the end
/// is, and in this list.
fn note_arrived(drive: &dyn Drive, bucket: &dyn Drive, id: &PublicLinkId) -> Result<()> {
    let at = at_of(id);
    let there: Vec<String> = list_all(bucket, BOXES)?.into_iter().map(|object| object.key).collect();
    let Some(bytes) = read(drive, &at, LINK_LIMIT)? else { return Ok(()) };
    let marks = parse_doc(id, &bytes)?.marks;
    let known: BTreeSet<&String> = marks.arrived.iter().collect();
    if marks.revoked.is_none() || there.iter().all(|key| known.contains(key)) {
        return Ok(());
    }
    update(drive, &at, LINK_LIMIT, |bytes| {
        let mut doc = parse_doc(id, bytes)?;
        let known: BTreeSet<String> = doc.marks.arrived.iter().cloned().collect();
        let room = ARRIVED_MAX.saturating_sub(known.len());
        doc.marks.arrived.extend(there.iter().filter(|key| !known.contains(*key)).take(room).cloned());
        Ok((to_bytes(&doc)?, ()))
    })
}

/// Writes the end of a link into its record. `with_maker`: the entry that ended the role of its maker, when that is
/// why. A link that has ended stays as it is.
fn end(space: &Space, id: &PublicLinkId, actor: &Actor, with_maker: Option<u64>) -> Result<()> {
    let at = at_of(id);
    let share = update(space.svc.host.drive.as_ref(), &at, LINK_LIMIT, |bytes| {
        let mut doc = parse_doc(id, bytes)?;
        if doc.marks.revoked.is_none() {
            let mut record = doc.record(*id)?;
            revoke(&mut record, actor, stamp(now().max(doc.made.created))).map_err(|e| denied(e.to_string()))?;
            doc.keep(&record);
            doc.marks.visits.clear();
            doc.marks.with_maker = with_maker;
        }
        Ok((to_bytes(&doc)?, doc.made.share.clone()))
    })?;
    match ShareId::from_hex(&share) {
        Some(share) => revoke_share(space.bucket.as_ref(), &share),
        None => Ok(()),
    }
}

/// Ends the links a member made in the space: it holds their keys. A record that is not signed by a
/// device of the member, or that the rules cannot read, opens for nobody and is passed over.
///
/// `ended` is the entry of the chain that ended the role of the member.
pub(crate) fn end_links_of(space: &Space, member: &MemberId, ended: Option<u64>) -> Result<()> {
    let by = hex(member.as_bytes());
    let actor = Actor::Member { member: *member, write: true, manage: true };
    for (id, doc) in links_of(space)? {
        if doc.made.by != by || doc.marks.revoked.is_some() || doc.maker(&*space.svc.people()?).is_err() {
            continue;
        }
        match end(space, &id, &actor, ended) {
            Err(e) if of_the_drive(&e) => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

/// What the audit says of a link: also of one that ended, and of one whose maker is gone.
pub(crate) struct LinkHistory {
    pub(crate) id: PublicLinkId,
    pub(crate) by: String,
    pub(crate) created: u64,
    /// When it was opened, and by whom when it keeps an open log.
    pub(crate) opens: Vec<(u64, String)>,
    pub(crate) ended: Option<u64>,
}

/// Every link that was made in the space and whose record is there, signed by the device of its maker.
pub(crate) fn history_of(space: &Space) -> Result<Vec<LinkHistory>> {
    let all = links_of(space)?;
    let people = space.svc.people()?;
    let name = |text: &str| {
        let id = id16("a link", text).map(MemberId::from_bytes).ok()?;
        space.svc.name_of(&people, &id).ok()
    };
    Ok(all
        .into_iter()
        .filter(|(_, doc)| doc.maker(&people).is_ok())
        .map(|(id, doc)| LinkHistory {
            id,
            by: name(&doc.made.by).unwrap_or_default(),
            created: doc.made.created,
            opens: doc.marks.opens.iter().map(|e| (e.at, e.who.as_deref().and_then(name).unwrap_or_default())).collect(),
            ended: doc.marks.revoked,
        })
        .collect())
}

/// The links of the space that take files, made by this member on `device`: what each one signed. Asked
/// before the device is removed. Afterwards whoever has it can sign more.
pub(crate) fn links_made_on(space: &Space, device: &DeviceId) -> Result<Vec<(PublicLinkId, [u8; 48])>> {
    let (device, me) = (hex(device.as_bytes()), hex(space.svc.me.member.as_bytes()));
    let all = links_of(space)?;
    let people = space.svc.people()?;
    Ok(all
        .into_iter()
        .filter(|(_, doc)| doc.device == device && doc.made.by == me && doc.made.write && doc.marks.revoked.is_none())
        .filter(|(_, doc)| doc.maker(&people).is_ok())
        .map(|(id, doc)| (id, signed(&doc.terms, &doc.sealed)))
        .collect())
}

/// Signs these links with this device in place of the one that is gone, so that they go on taking files.
pub(crate) fn take_over_links(space: &Space, links: &[(PublicLinkId, [u8; 48])]) -> Result<()> {
    let mine = hex(space.svc.device_id().as_bytes());
    for (id, known) in links {
        let sig = space.svc.me.keys.sign(LINK_DOMAIN, known)?;
        update(space.svc.host.drive.as_ref(), &at_of(id), LINK_LIMIT, |bytes| {
            let mut doc = parse_doc(id, bytes)?;
            // Not a record that somebody put in its place since.
            if signed(&doc.terms, &doc.sealed) == *known {
                doc.device.clone_from(&mine);
                doc.sig.clone_from(&sig);
            }
            Ok((to_bytes(&doc)?, ()))
        })?;
    }
    Ok(())
}

/// What the logs say of an upload through a link.
struct Verdict {
    /// Who made the link.
    by: MemberId,
    /// Whether the link takes the file.
    takes: bool,
    /// Why it does not take one, for the manager who decides then.
    why: Why,
}

/// The link takes files while it lives, and while the device that made it may act: one that was removed could make
/// a link for any path it knew the key of.
///
/// `at` is where the upload lies: one that was there before the link ended is still taken. So is one with one of the
/// `notes` from when this link ended, or when the right of the maker, and of nobody else, ended: judged as of then. Then
/// the link may have ended with that very end, right after it, and not in any other way.
fn judge(doc: &Doc, people: &People, chain: &Chain, at: &str, notes: &[Noted]) -> Result<Verdict> {
    let (_, by) = doc.maker(people)?;
    let acts = |as_of: AsOf| {
        doc.vouched_as_of(people, chain, as_of).is_ok_and(|device| people.is_active(&device, as_of.people))
    };
    let marks = &doc.marks;
    let in_time = marks.revoked.is_none() || marks.arrived.iter().any(|there| there == at);
    let with_maker = marks.with_maker.is_some() && marks.with_maker == chain.end_of(&by);
    let of_this = |noted: &&Noted| match &noted.whose {
        Whose::Member(member) => *member == by && (in_time || with_maker),
        Whose::Link(link) => *link == doc.made.id,
    };
    let good: Vec<&Noted> = notes.iter().filter(of_this).filter(|noted| acts(noted.as_of)).collect();
    let noted = good.iter().any(|noted| chain.note_counts(people, noted, Some(&by)));
    let takes = doc.made.write && ((in_time && acts(chain.now(people))) || noted);
    // The end that somebody signed. It is the reason when the link took files until then, and when it was written to its end: else a file that landed in
    // that moment may be named nowhere.
    let told = match chain.link_end(&doc.made.id, &by) {
        Some(end) => acts(end) && marks.revoked.is_some(),
        None => !in_time && marks.with_maker.is_none(),
    };
    Ok(Verdict { by, takes, why: if good.is_empty() && told { Why::LinkHadEnded } else { Why::SenderMayNotSend } })
}

/// The link of an upload.
pub(crate) struct Through {
    /// The key that proves the upload.
    pub(crate) key: Zeroizing<[u8; 32]>,
    /// Where the file goes.
    pub(crate) path: String,
    /// Who made the link.
    pub(crate) by: MemberId,
    /// Whether the link takes the file, or a manager decides.
    pub(crate) standing: Standing,
}

/// The link `id` as the way of the file `name`, which lies at `at`, into the space.
pub(crate) fn upload_through(
    space: &Space,
    ready: &Ready,
    id: &str,
    at: &str,
    notes: &[Noted],
    name: &str,
) -> Result<Through> {
    let id = parse_id(id)?;
    let doc = LinkDesk::new(Arc::clone(&space.svc.host.drive)).doc(&id)?;
    if !doc.made.write || doc.made.space != hex(space.id.as_bytes()) {
        return Err(denied("this link takes no files"));
    }
    let Verdict { by, takes, why } = space.with_chain(|chain, people| judge(&doc, people, chain, at, notes))?;
    let note = open_note(ready, &id, &doc)?;
    let path = if doc.made.folder { format!("{}{name}", note.path) } else { note.path.clone() };
    azul_storage::key::check_key(&path)?;
    let key = blake3_derive_key(UPLOAD_KEY, share_key(&note.share)?.as_bytes());
    Ok(Through { key, path, by, standing: if takes { Standing::Counts } else { Standing::Waits(why) } })
}

// ==== The visitor's half ====

/// A file of a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedFile {
    /// Its name; in a folder, with the folder in front.
    pub name: String,
    /// Its size.
    pub size: u64,
}

/// A link that a visitor opened.
pub struct SharedLink {
    desk: LinkDesk,
    id: PublicLinkId,
    visit: Visit,
    made: Made,
    key: ShareKey,
    manifest: ShareManifest,
    title: Option<String>,
    message: Option<String>,
    who: Option<String>,
    /// Who visits, to say so again: a proof is good for some minutes and a visit takes longer.
    service: Option<Service>,
}

/// How a visitor opens a link.
#[derive(Default)]
pub struct Visitor<'a> {
    /// The account of the visitor, for a link that is not for anyone.
    pub service: Option<&'a Service>,
    /// The password.
    pub password: Option<&'a str>,
    /// The random token this device keeps for links ([`SharedLink::new_device_token`]).
    pub device: [u8; 16],
    /// The visitor knows that the sharer sees its name.
    pub log_ok: bool,
}

impl SharedLink {
    /// A token for this device. The caller keeps it and gives it to every open.
    ///
    /// # Errors
    ///
    /// Without random bytes.
    pub fn new_device_token() -> Result<[u8; 16]> {
        random::<16>()
    }

    /// Opens the link `url` at `desk`.
    ///
    /// # Errors
    ///
    /// `InvalidConfig` for a text that is no link, `NotFound` for a link that is not there,
    /// `Denied` with the reason for one that does not open for this visitor.
    pub fn open(desk: LinkDesk, url: &str, visitor: &Visitor<'_>) -> Result<SharedLink> {
        let what = "a link";
        let url = LinkUrl::parse(url).map_err(|e| invalid(e.to_string()))?;
        let id = url.id().ok_or_else(|| invalid("a link with a readable name opens at its storage only"))?;
        let pass_answer = match desk.challenge(&id)? {
            None => None,
            Some(challenge) => {
                let password = visitor.password.ok_or_else(|| denied("this link needs its password"))?;
                Some(answer(&policy(), password, url.key(), &challenge).map_err(pass)?)
            }
        };
        let caller = visitor.service.map(|s| caller_proof(&s.inner, &id)).transpose()?;
        let visit = Visit {
            proof: pass_answer.as_ref().map(|a| a.proof.clone()),
            caller,
            device: visitor.device,
            visit: random::<16>()?,
            log_ok: visitor.log_ok,
        };
        let answer = desk.open(&id, &visit)?;
        let person = match (&answer.wrap, visitor.service) {
            (Some(wrap), Some(service)) => Some(open_wrap(&id, wrap, &service.inner)?),
            _ => None,
        };
        let opens = open_key(url.key(), pass_answer.as_ref().map(|a| &*a.open_key), person.as_deref())
            .map_err(|e| corrupt(what, e.to_string()))?;
        // It opens for the terms it was sealed for, and for no others: from here on they are the maker's.
        let key = unseal(what, &opens, &binding(&answer.terms), &answer.sealed)
            .map_err(|_| denied("the key of this link does not open it: copy the whole link"))?;
        let key = ShareKey::from_bytes(*key32(what, &key)?);
        let made: Made = serde_json::from_slice(&answer.terms).map_err(|e| corrupt(what, e.to_string()))?;
        if made.id != id.to_string() {
            return Err(corrupt(what, "it is the record of another link"));
        }
        let manifest = ShareManifest::open(&desk.manifest(&made)?, &key).map_err(|e| corrupt(what, e.to_string()))?;
        let text = |name: &str, sealed: &Option<String>| -> Result<Option<String>> {
            sealed
                .as_deref()
                .map(|s| {
                    let plain = unseal(what, key.as_bytes(), &text_context(&id, name), &unb64(what, s)?)?;
                    String::from_utf8(plain.to_vec()).map_err(|_| corrupt(what, "its text"))
                })
                .transpose()
        };
        let (title, message) = (text("title", &made.title)?, text("message", &made.message)?);
        let who = visitor.service.map(|s| s.info().map(|i| i.member)).transpose()?;
        let service = visitor.service.cloned();
        Ok(SharedLink { desk, id, visit, made, key, manifest, title, message, who, service })
    }

    /// The visit with a fresh proof of who asks.
    fn visit_now(&self) -> Result<Visit> {
        let caller = self.service.as_ref().map(|s| caller_proof(&s.inner, &self.id)).transpose()?;
        Ok(Visit { caller, ..self.visit.clone() })
    }

    /// The title.
    #[must_use]
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// The message.
    #[must_use]
    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    /// The files.
    #[must_use]
    pub fn files(&self) -> Vec<SharedFile> {
        self.manifest.entries.iter().map(|e| SharedFile { name: e.name.clone(), size: e.size }).collect()
    }

    /// Whether the program shows the files and does not save them.
    #[must_use]
    pub fn preview_only(&self) -> bool {
        self.made.preview_only
    }

    /// Whether the program offers to pass the link on.
    #[must_use]
    pub fn allow_reshare(&self) -> bool {
        self.made.allow_reshare
    }

    /// Whether the visitor may add files.
    #[must_use]
    pub fn takes_files(&self) -> bool {
        self.made.write
    }

    /// The text previews carry, when the link asks for one: the name of the visitor, else the id of
    /// the link and the day.
    #[must_use]
    pub fn watermark(&self) -> Option<String> {
        self.made.watermark.then(|| match &self.who {
            Some(name) => name.clone(),
            None => {
                let day = day_of(now());
                format!("link {} · {day}", self.id)
            }
        })
    }

    fn entry(&self, name: &str) -> Result<&ShareEntry> {
        self.manifest.entries.iter().find(|e| e.name == name).ok_or_else(|| missing(name))
    }

    /// The bytes of a file, to show. The options are asked again.
    ///
    /// # Errors
    ///
    /// `NotFound` for a name that is not in the link, `Denied` when the link ended meanwhile.
    pub fn read(&self, name: &str) -> Result<Vec<u8>> {
        let entry = self.entry(name)?;
        let sealed = self.desk.object(&self.id, &self.visit_now()?, &entry.object.to_hex())?;
        open_shared_entry(&sealed, entry, &self.key)
    }

    /// The bytes of a file, to keep.
    ///
    /// # Errors
    ///
    /// As [`SharedLink::read`], and `Denied` for a link that is only shown.
    pub fn download(&self, name: &str) -> Result<Vec<u8>> {
        if self.preview_only() {
            return Err(denied("the sharer allows a preview only"));
        }
        self.read(name)
    }

    /// Adds a file: under `name` in the folder of the link, or as the new version of its one file
    /// (`name` is not used then). The space has it when one of its devices has looked.
    ///
    /// # Errors
    ///
    /// `Denied` for a link that takes no files, has ended, or got as many as it takes ([`LinkSettings::max_upload_bytes`], [`LINK_UPLOADS`]).
    pub fn upload(&self, name: &str, data: &[u8]) -> Result<()> {
        // The device that takes the file in knows where the link is in the space; the visitor does not.
        let name = if self.made.folder { name } else { "file" };
        if name.is_empty() || name.split('/').any(|part| matches!(part, "" | "." | "..")) {
            return Err(invalid("a file needs a name"));
        }
        self.desk.check_upload(&self.id, &self.visit_now()?, data.len() as u64)?;
        // Whose key a file is sealed to is not the word of the desk: it is in the signed chain of the space,
        // in the account the terms name, whose id is the hash of its first entry.
        let (epoch, to) = self.desk.with_space(&self.made.space, |people, chain| {
            if hex(people.account.as_bytes()) != self.made.account {
                return Err(corrupt("a link", "the service shows another account than the one of the link"));
            }
            chain.uploads_key().ok_or_else(|| missing("the space of the link"))
        })?;
        let space = SpaceId::from_bytes(id16("a link", &self.made.space)?);
        let key = blake3_derive_key(UPLOAD_KEY, self.key.as_bytes());
        let bucket = self.desk.bucket(&self.made.space)?;
        let from = Sender::Link { id: self.id.to_string() };
        let at = leave(&bucket, &space, (epoch, &to), name, data, from, |raw| Ok(link_proof(&key, raw)))?;
        // The link, or its maker, may have ended while the file was on its way: then nobody takes it, and it is
        // not said to have arrived. Asked after the file is there: whoever ends a link lists what is there
        // after the end.
        let doc = self.desk.doc(&self.id)?;
        let taken =
            self.desk.with_space(&self.made.space, |people, chain| Ok(judge(&doc, people, chain, &at, chain.notes_of(&at))?.takes))?;
        if taken {
            Ok(())
        } else {
            take_back(&bucket, &at, "the link ended while the file was sent")
        }
    }

    /// Asks the sharer for a link that opens by approval.
    ///
    /// # Errors
    ///
    /// `InvalidConfig` for a text that is no link, `Conflict` for a link of another kind.
    pub fn ask(desk: &LinkDesk, url: &str, service: &Service) -> Result<()> {
        let url = LinkUrl::parse(url).map_err(|e| invalid(e.to_string()))?;
        let id = url.id().ok_or_else(|| invalid("a link with a readable name opens at its storage only"))?;
        desk.ask(&id, &caller_proof(&service.inner, &id)?)
    }
}

fn open_wrap(id: &PublicLinkId, wrap: &PersonWrap, inner: &Inner) -> Result<Zeroizing<[u8; 32]>> {
    let what = "a link";
    let device = hex(inner.me.keys.id.as_bytes());
    let sealed = wrap
        .boxes
        .get(&device)
        .ok_or_else(|| denied("this link was made before this device joined: open it on another device of yours"))?;
    let key = key32(what, &inner.me.keys.open(what, &person_context(id, &device), &unb64(what, sealed)?)?)?;
    let mut ad = id.as_bytes().to_vec();
    ad.extend_from_slice(inner.me.member.as_bytes());
    key32(what, &unseal(what, &key, &ad, &unb64(what, &wrap.sealed)?)?)
}

/// The day of a time, as `2026-12-21`.
fn day_of(secs: u64) -> String {
    let text = azcloud_kit::rfc3339(i64::try_from(secs).unwrap_or(i64::MAX));
    text.get(..10).unwrap_or(&text).to_string()
}

#[cfg(test)]
#[path = "links_test.rs"]
pub(crate) mod links_test;

//! Files from someone who does not read the space: a member with the role uploader, or a visitor of
//! a link that takes files.
//!
//! `d/<epoch>-<random>.box` is one file, sealed to the uploads key of the epoch (the public half is
//! in the signed chain, the secret half comes from the space key). The next device that reads and
//! writes takes it into the space ([`adopt`]) and deletes the box.
//!
//! - A member signs what it uploads. A box is taken only while that member has a role that writes.
//! - A visitor proves the link with a MAC under a key that only the link opens. A box is taken only
//!   while the link lives, or when it was there before the link ended; only under the path of the link;
//!   and only when a device that may act now signed the link and its member writes here.
//! - An uploader never replaces a file: a taken name gets a number. A visitor of a link that takes
//!   files makes a new version, and the version before it stays in the history.
//! - A box that is not taken is put aside for a manager (`held`), who sees why. One that nobody of the account and no link sent stays where it is.
//! - A box is taken once. Whoever takes it in says so in the chain before the box is deleted. Example: the drive keeps a copy of a box with an offer, a member
//!   replaces the offer by a corrected one, and the drive puts the copy back. The corrected offer stays.
//! - A link that takes files ends with an entry of the chain, and what landed before it is named there.
//!
//! # When somebody goes
//!
//! What was sent before a member, a device or a role goes is kept, and what is sent after is not taken. The
//! order makes that so: the end is written first, and then whoever wrote it lists what has landed since it
//! took the waiting files in ([`late_boxes`]). A sender hears that its file arrived only when it finds itself
//! still here after the file is there. So the file is there before the end is, and in that list.
//!
//! Somebody who is gone may still write to the folder. So the list is an entry of the signed chain, with the
//! hash of each box ([`note`]) and the member whose end it was: nobody adds one later or puts another file in
//! its place. What this member sent, or what came through a link it made, is judged as of just before the end:
//! the signature of its sender, its role then. A file of anybody else that landed in the same moment is judged
//! as of now, like every other. When a manager's device has looked at a box it says so in the chain, and its notes
//! are used up: a box that is put there later, or put back, is judged as of then. A note counts only while whoever
//! signed it may still write one: else somebody could name files before it goes and leave them afterwards.
//!
//! Where nobody makes that list the file is not taken, and not lost either: it is held for a manager (`held`).

use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    sync::Arc,
};

use azlin_seams::{hash48, DeviceId, Domain, MemberId, SpaceId};
use azlin_spaces::role_caps;
use azul_crypto::{ct::ct_eq, hash::blake3_256, kdf::blake3_keyed};
use azul_storage::{
    key::check_key, names::Protected, ops::list_all, ByteRange, Drive, DriveError, Limit, ListPage, ListRequest, ObjectInfo, Precondition,
};
use serde::{Deserialize, Serialize};

use crate::{
    chain::{AsOf, Noted, Whose, NOTED_MAX},
    held::{self, Why},
    keys::{id16, PublicKeys, SecretKeys},
    older::{not_arrived, KeyOf},
    space::{uploads_keys, waiting, Bucket, Ended, Files, Gate, Ready, Role, Space, Waits},
    util::{b64, conflict, corrupt, create, denied, hex, invalid, now, of_the_drive, random, unb64, unhex, Result},
};

const UPLOAD_DOMAIN: Domain = Domain::new("azlin-space-kit-upload-v1");
/// The largest file of one upload: it is sealed in memory.
pub const UPLOAD_MAX: usize = 255 << 20;
const BOX_LIMIT: Limit = Limit::new("an uploaded file", 257 << 20);
/// The largest description in front of the bytes.
const NOTE_MAX: usize = 64 * 1024;
/// The folder of the boxes.
pub(crate) const BOXES: &str = "d/";
/// The most boxes one look takes in.
const ADOPT_MAX: usize = 1_000;
/// How many numbers a taken name tries.
const NAMES_MAX: usize = 1_000;

/// Who uploads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Sender {
    Member { device: String },
    Link { id: String },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Note {
    v: u32,
    space: String,
    path: String,
    pub(crate) size: u64,
    hash: String,
    pub(crate) at: u64,
    from: Sender,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Proved {
    note: String,
    proof: String,
}

/// What the note of an upload calls the bytes of the file.
fn data_hash(data: &[u8]) -> String {
    hex(hash48("azlin-space-kit uploaded file v1", &[data]).as_bytes())
}

/// What a signed entry calls the sealed bytes of an upload.
pub(crate) fn box_hash(sealed: &[u8]) -> String {
    hex(hash48("azlin-space-kit box of an upload v1", &[sealed]).as_bytes())
}

fn context(space: &SpaceId, name: &str) -> Vec<u8> {
    format!("space/{}/upload/{name}", hex(space.as_bytes())).into_bytes()
}

/// Seals `data` for the space and leaves it in its box folder. Answers where.
pub(crate) fn leave(
    bucket: &dyn Drive,
    space: &SpaceId,
    (epoch, to): (u32, &PublicKeys),
    path: &str,
    data: &[u8],
    from: Sender,
    prove: impl FnOnce(&[u8]) -> Result<Vec<u8>>,
) -> Result<String> {
    check_key(path)?;
    if Protected::in_bookkeeping(path) {
        return Err(denied(format!("\"{path}\" is a name of the synchronisation")));
    }
    if data.len() > UPLOAD_MAX {
        return Err(invalid(format!("an upload has at most {UPLOAD_MAX} bytes, this one has {}", data.len())));
    }
    let note = Note {
        v: 1,
        space: hex(space.as_bytes()),
        path: path.to_string(),
        size: data.len() as u64,
        hash: data_hash(data),
        at: now(),
        from,
    };
    let what = "an upload";
    let raw = serde_json::to_vec(&note).map_err(|e| corrupt(what, e.to_string()))?;
    let proved = Proved { note: b64(&raw), proof: b64(&prove(&raw)?) };
    let head = serde_json::to_vec(&proved).map_err(|e| corrupt(what, e.to_string()))?;
    let len = u32::try_from(head.len()).map_err(|_| invalid("the path is too long"))?;
    let mut plain = Vec::with_capacity(4 + head.len() + data.len());
    plain.extend_from_slice(&len.to_be_bytes());
    plain.extend_from_slice(&head);
    plain.extend_from_slice(data);
    let name = format!("{epoch:08}-{}", hex(&random::<16>()?));
    let sealed = to.seal(what, &context(space, &name), &plain)?;
    let at = format!("{BOXES}{name}.box");
    if create(bucket, &at, &sealed)? {
        Ok(at)
    } else {
        Err(conflict("an upload"))
    }
}

/// An opened box.
pub(crate) struct Opened {
    pub(crate) note: Note,
    raw: Vec<u8>,
    proof: Vec<u8>,
    data: Vec<u8>,
}

/// Opens the box called `name`, wherever it lies.
pub(crate) fn open(space: &Space, ready: &Ready, name: &str, sealed: &[u8]) -> Result<Opened> {
    let what = "an upload";
    let bad = |why: &str| corrupt(what, why);
    let epoch: u32 = name.split('-').next().and_then(|e| e.parse().ok()).ok_or_else(|| bad("its name has no epoch"))?;
    let key = match ready.key_of(epoch) {
        KeyOf::Is(key) => key,
        KeyOf::NotArrived { file } => return Err(not_arrived(file)),
        // This device lacks the key: another one may have it.
        KeyOf::Unknown => return Err(DriveError::Locked { drive: format!("the upload {name}") }),
    };
    let plain = uploads_keys(key)?.open(what, &context(&space.id, name), sealed)?;
    let (len, rest) = plain.split_at_checked(4).ok_or_else(|| bad("it is cut"))?;
    let len = u32::from_be_bytes(len.try_into().map_err(|_| bad("it is cut"))?) as usize;
    if len > NOTE_MAX {
        return Err(bad("its description is too long"));
    }
    let (head, data) = rest.split_at_checked(len).ok_or_else(|| bad("it is cut"))?;
    let proved: Proved = serde_json::from_slice(head).map_err(|e| bad(&e.to_string()))?;
    let raw = unb64(what, &proved.note)?;
    let note: Note = serde_json::from_slice(&raw).map_err(|e| bad(&e.to_string()))?;
    if note.v != 1
        || note.space != hex(space.id.as_bytes())
        || note.size != data.len() as u64
        || note.hash != data_hash(data)
    {
        return Err(bad("its bytes are not the ones it describes"));
    }
    check_key(&note.path)?;
    Ok(Opened { proof: unb64(what, &proved.proof)?, raw, data: data.to_vec(), note })
}

/// An upload whose sender is who it says.
pub(crate) struct Sent {
    /// The member that sent it, or made the link it came through.
    pub(crate) by: MemberId,
    /// The link it came through.
    pub(crate) link: Option<String>,
    /// Where the file goes.
    pub(crate) path: String,
    /// Whether it may replace a file.
    replace: bool,
    /// What becomes of it.
    pub(crate) standing: Standing,
}

/// What becomes of an upload whose sender is who it says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Standing {
    /// It goes into the space.
    Counts,
    /// A manager decides.
    Waits(Why),
    /// Somebody of the account left it who never could send files here.
    OfNobody,
}

/// Who sent an upload, and whether it may. `notes` are those of this very box: what the member has sent that one of
/// them names is judged as of then. A path in the record that a synced folder keeps inside itself is refused.
pub(crate) fn sent(space: &Space, ready: &Ready, at: &str, notes: &[Noted], opened: &Opened) -> Result<Sent> {
    let sent = match &opened.note.from {
        Sender::Member { device } => {
            let device = DeviceId::from_bytes(id16("an upload", device)?);
            space.with_chain(|chain, people| {
                let known =
                    people.devices.get(&device).ok_or_else(|| denied("the device of this upload is not one of the account"))?;
                known.keys.verify("an upload", UPLOAD_DOMAIN, &opened.raw, &opened.proof)?;
                let sends = |as_of: AsOf| {
                    let role = chain.role_as_of(&known.member, as_of.chain);
                    people.is_active(&device, as_of.people) && role.is_some_and(|role| role_caps(role).can_send_files())
                };
                let ended = notes.iter().filter(|noted| noted.whose == Whose::Member(known.member));
                let mut ended = ended.filter(|noted| chain.note_counts(people, noted, None));
                let may = sends(chain.now(people)) || ended.any(|noted| sends(noted.as_of));
                let standing = match (may, chain.ever_sent(&known.member)) {
                    (true, _) => Standing::Counts,
                    (false, true) => Standing::Waits(Why::SenderMayNotSend),
                    (false, false) => Standing::OfNobody,
                };
                Ok(Sent { by: known.member, link: None, path: opened.note.path.clone(), replace: false, standing })
            })?
        }
        Sender::Link { id } => {
            let link = crate::links::upload_through(space, ready, id, at, notes, &opened.note.path)?;
            if !ct_eq(&blake3_keyed(&link.key, &opened.raw), &opened.proof) {
                return Err(denied("this upload is not of the link it names"));
            }
            Sent { by: link.by, link: Some(id.clone()), path: link.path, replace: true, standing: link.standing }
        }
    };
    if Protected::in_bookkeeping(&sent.path) {
        return Err(denied("this name belongs to the synchronisation"));
    }
    Ok(sent)
}

/// `name.ext`, then `name (2).ext`, `name (3).ext` ...
fn numbered(path: &str, n: usize) -> String {
    if n < 2 {
        return path.to_string();
    }
    let (folder, name) = path.rsplit_once('/').map_or(("", path), |(f, n)| (f, n));
    let (stem, dot, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, ".", ext),
        _ => (name, "", ""),
    };
    let slash = if folder.is_empty() { "" } else { "/" };
    format!("{folder}{slash}{stem} ({n}){dot}{ext}")
}

fn holds(files: &Files, path: &str, hash: &[u8; 32]) -> Result<bool> {
    match files.entry(path) {
        Ok(entry) => Ok(entry.object.is_some_and(|object| object.blake3 == *hash)),
        Err(DriveError::NotFound { .. }) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Adds the file of an upload, and answers the name it got.
pub(crate) fn put(files: &Files, opened: &Opened, path: &str, replace: bool) -> Result<String> {
    // The index of the space calls the bytes of a file so.
    let hash = blake3_256(&opened.data);
    if replace {
        // The same file again: a box whose delete failed.
        if !holds(files, path, &hash)? {
            files.put(path, &opened.data)?;
        }
        return Ok(path.to_string());
    }
    for n in 1..=NAMES_MAX {
        let path = numbered(path, n);
        match files.put_if(&path, &opened.data, &Precondition::Absent) {
            Ok(_) => return Ok(path),
            Err(DriveError::Conflict { .. }) => {
                if holds(files, &path, &hash)? {
                    return Ok(path);
                }
            }
            Err(e) => return Err(e),
        }
    }
    Err(conflict(path))
}

/// Takes the uploads that wait into the space. A box that cannot be opened, that its sender may not
/// leave or whose path cannot be a file here stays, and stops neither the others nor the caller. It is
/// not read again until the log of the people or of the space changes: whoever leaves such boxes costs one
/// read each. A manager's device puts aside those that a manager decides about (`held`).
pub(crate) fn adopt(space: &Space, ready: &Ready) -> Result<()> {
    adopt_some(space, ready, ADOPT_MAX)
}

/// [`adopt`] for all of them, before somebody who left some goes.
pub(crate) fn adopt_all(space: &Space, ready: &Ready) -> Result<()> {
    adopt_some(space, ready, usize::MAX)
}

/// During a lockdown nobody but one device may act, and nothing is judged: the uploads wait until it is over.
fn adopt_some(space: &Space, ready: &Ready, max: usize) -> Result<()> {
    if space.with_chain(|_, people| Ok(people.locked_by().is_some()))? {
        return Ok(());
    }
    adopt_noted(space, ready)?;
    adopt_these(space, ready, waiting_boxes(space)?.into_iter().take(max))
}

/// Takes in what was noted when somebody went. A manager's device then says which notes are used up: those of each
/// box that is in the space now, is held, is not there, or may not come in. Not of one that this device could not
/// take in for a reason of its own (it has no key of that epoch, the name cannot be a file here): such a box and its
/// notes stay for another device, or for later.
fn adopt_noted(space: &Space, ready: &Ready) -> Result<()> {
    let noted = space.with_chain(|chain, _| Ok(chain.noted()))?;
    let (mut looked, mut came) = (Vec::new(), Came { space, boxes: Vec::new() });
    let all = noted.into_iter().try_for_each(|(key, notes)| -> Result<()> {
        // Looked at since the logs changed last, and it stays.
        let done = if space.is_left(&key) {
            space.is_left_for_good(&key)
        } else {
            match adopt_one(space, ready, &key)? {
                Adopted::In => {
                    came.add(key.clone())?;
                    true
                }
                Adopted::Done => true,
                Adopted::Stays { for_good } => {
                    space.leave(key.clone(), for_good);
                    for_good
                }
            }
        };
        if done {
            looked.push((key, notes));
        }
        Ok(())
    });
    let ended = came.finish();
    all.and(ended)?;
    space.sign_taken(&looked)
}

/// How many files are taken in before the chain says so.
const TOGETHER: usize = 16;

/// Files that are in the space now, and whose boxes are still there.
struct Came<'a> {
    space: &'a Space,
    boxes: Vec<String>,
}

impl Came<'_> {
    fn add(&mut self, key: String) -> Result<()> {
        self.boxes.push(key);
        if self.boxes.len() < TOGETHER {
            return Ok(());
        }
        self.finish()
    }

    /// Says in the chain that they were taken in, and deletes the boxes after that: one that is gone and named nowhere could be put back.
    fn finish(&mut self) -> Result<()> {
        let boxes = std::mem::take(&mut self.boxes);
        match self.space.sign_taken_in(&boxes) {
            Ok(()) => boxes.iter().try_for_each(|key| remove(self.space, key)),
            Err(e) if of_the_drive(&e) => Err(e),
            // The chain takes no entry of this device now. The boxes stay, and the next look finds each file in its place.
            Err(_) => {
                boxes.into_iter().for_each(|key| self.space.leave(key, false));
                Ok(())
            }
        }
    }
}

/// What became of a box.
enum Adopted {
    /// Its file is in the space, and the box is still there.
    In,
    /// It is held, or gone, or was taken in before.
    Done,
    /// It stays where it is. `for_good`: it is no upload, or it may not come in. Else this device could not take it
    /// in: it lacks the key, or the file has no place now.
    Stays { for_good: bool },
}

/// The name of the box that lies at `key` in `folder`: `<epoch>-<random>` in hex digits, as [`leave`] makes it.
pub(crate) fn name_of<'a>(folder: &str, key: &'a str) -> Option<&'a str> {
    let name = key.strip_prefix(folder)?.strip_suffix(".box")?;
    let (epoch, random) = name.split_once('-')?;
    let digits = |text: &str, n: usize, hex: bool| {
        text.len() == n && text.bytes().all(|b| b.is_ascii_digit() || (hex && matches!(b, b'a'..=b'f')))
    };
    (digits(epoch, 8, false) && digits(random, 32, true)).then_some(name)
}

/// The boxes in `folder`. What has no name of a box is none.
pub(crate) fn boxes_in(space: &Space, folder: &str) -> Result<BTreeSet<String>> {
    let there = list_all(space.bucket.as_ref(), folder)?.into_iter().map(|object| object.key);
    Ok(there.filter(|key| name_of(folder, key).is_some()).collect())
}

/// Every upload that lies in the space.
pub(crate) fn boxes(space: &Space) -> Result<BTreeSet<String>> {
    boxes_in(space, BOXES)
}

/// The uploads that landed since `had` was listed. Asked right after the end of somebody is written.
pub(crate) fn late_boxes(space: &Space, had: &BTreeSet<String>) -> Result<Vec<String>> {
    Ok(boxes(space)?.into_iter().filter(|key| !had.contains(key)).take(ADOPT_MAX).collect())
}

/// The boxes `some` that are there, each with the hash of its bytes.
pub(crate) fn hashes(space: &Space, some: &[String]) -> Result<BTreeMap<String, String>> {
    let mut boxes = BTreeMap::new();
    for at in some {
        match space.bucket.get_limited(at, BOX_LIMIT) {
            Ok(sealed) => drop(boxes.insert(at.clone(), box_hash(&sealed))),
            Err(e) if of_the_drive(&e) => return Err(e),
            // Its sender took it back, somebody took it in, or it is no upload.
            Err(_) => {}
        }
    }
    Ok(boxes)
}

/// Notes the uploads `late` in the chain: they landed when the right of somebody ended, and are judged as of
/// just before. Does nothing on the device of somebody who does not manage the space.
pub(crate) fn note(space: &Space, late: &[String], ended: &Ended) -> Result<()> {
    match space.role() {
        Ok(Role::Manager) => {}
        Err(e) if of_the_drive(&e) => return Err(e),
        // Only a manager's note counts: these are held.
        _ => return Ok(()),
    }
    for some in late.chunks(NOTED_MAX) {
        let boxes = hashes(space, some)?;
        if !boxes.is_empty() {
            space.sign_arrived(&boxes, ended)?;
        }
    }
    Ok(())
}

/// After a file was sent and its sender found that it may not send any more: takes the file back and says so.
/// When it is not there any more somebody has taken it in, or a manager has it before him: then it goes there, too.
pub(crate) fn take_back(bucket: &dyn Drive, at: &str, why: &str) -> Result<()> {
    let there = |at: &str| !matches!(bucket.head(at), Err(DriveError::NotFound { .. }));
    let held = held::place_of(at);
    if !there(at) && !held.as_deref().is_some_and(there) {
        return Ok(());
    }
    // What matters is the refusal. A box that stays is one nobody takes in.
    for at in [Some(at), held.as_deref()].into_iter().flatten() {
        let _ = bucket.delete(at);
    }
    Err(denied(why))
}

/// The uploads nobody has looked at, or that nobody could take in then.
pub(crate) fn waiting_boxes(space: &Space) -> Result<Vec<String>> {
    Ok(boxes(space)?.into_iter().filter(|key| !space.is_left(key)).collect())
}

fn adopt_these(space: &Space, ready: &Ready, mut boxes: impl Iterator<Item = String>) -> Result<()> {
    let mut came = Came { space, boxes: Vec::new() };
    let all = boxes.try_for_each(|key| -> Result<()> {
        match adopt_one(space, ready, &key)? {
            Adopted::In => came.add(key)?,
            Adopted::Done => {}
            Adopted::Stays { for_good } => space.leave(key, for_good),
        }
        Ok(())
    });
    // Also when the drive failed at one of them: those before it are in the space.
    let ended = came.finish();
    all.and(ended)
}

/// The sealed bytes of the box `key`. `None` when it is not there any more.
pub(crate) fn read_box(space: &Space, key: &str) -> Result<Option<Vec<u8>>> {
    match space.bucket.get_limited(key, BOX_LIMIT) {
        Ok(sealed) => Ok(Some(sealed)),
        Err(DriveError::NotFound { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Takes the box `key` in, or puts it aside for a manager. The error is one of the drive.
fn adopt_one(space: &Space, ready: &Ready, key: &str) -> Result<Adopted> {
    // Another device took it in, or nobody ever left it.
    let sealed = match read_box(space, key) {
        Ok(Some(sealed)) => sealed,
        Ok(None) => return Ok(Adopted::Done),
        Err(e) if of_the_drive(&e) => return Err(e),
        Err(_) => return Ok(Adopted::Stays { for_good: true }),
    };
    let (name, opened, sent) = match look_at(space, ready, key, &sealed) {
        Ok(Found::New(name, opened, sent)) => (name, opened, sent),
        // Somebody put it back, or its delete failed.
        Ok(Found::TakenInBefore) => return remove(space, key).map(|()| Adopted::Done),
        Err(e) if of_the_drive(&e) => return Err(e),
        // This device lacks the key, or the key is still on its way.
        Err(DriveError::Locked { .. } | DriveError::NotArrived { .. }) => return Ok(Adopted::Stays { for_good: false }),
        Err(_) => return Ok(Adopted::Stays { for_good: true }),
    };
    let moved = match sent.standing {
        Standing::Counts => put(&ready.files, &opened, &sent.path, sent.replace).map(|_| Adopted::In),
        Standing::Waits(_) if ready.role == Role::Manager => {
            held::hold(space, name, &sealed).and_then(|()| remove(space, key)).map(|()| Adopted::Done)
        }
        Standing::Waits(_) | Standing::OfNobody => return Ok(Adopted::Stays { for_good: true }),
    };
    match moved {
        Ok(adopted) => Ok(adopted),
        Err(e) if of_the_drive(&e) => Err(e),
        Err(_) => Ok(Adopted::Stays { for_good: false }),
    }
}

/// What a box is.
enum Found<'a> {
    /// An upload: its name, what is in it and who sent it.
    New(&'a str, Opened, Sent),
    /// One that was taken in or refused before.
    TakenInBefore,
}

/// Opens the box that lies at `key` and looks who sent it, with the notes about these very bytes.
fn look_at<'a>(space: &Space, ready: &Ready, key: &'a str, sealed: &[u8]) -> Result<Found<'a>> {
    let name = name_of(BOXES, key).ok_or_else(|| corrupt(key, "it is no upload"))?;
    let hash = box_hash(sealed);
    let (is_taken_in, notes): (bool, Vec<Noted>) = space.with_chain(|chain, _| {
        Ok((chain.is_taken_in(key), chain.notes_of(key).iter().filter(|noted| noted.hash == hash).cloned().collect()))
    })?;
    if is_taken_in {
        return Ok(Found::TakenInBefore);
    }
    let opened = open(space, ready, name, sealed)?;
    let sent = sent(space, ready, key, &notes, &opened)?;
    Ok(Found::New(name, opened, sent))
}

pub(crate) fn remove(space: &Space, key: &str) -> Result<()> {
    match space.bucket.delete(key) {
        Ok(()) | Err(DriveError::NotFound { .. }) => Ok(()),
        Err(e) => Err(e),
    }
}

/// The proof of a visitor's upload.
pub(crate) fn link_proof(key: &[u8; 32], raw: &[u8]) -> Vec<u8> {
    blake3_keyed(key, raw).to_vec()
}

/// The space as an uploader sees it: files go in, nothing comes out.
pub(crate) struct UploadDrive {
    bucket: Bucket,
    space: SpaceId,
    epoch: u32,
    to: PublicKeys,
    keys: Arc<crate::service::Inner>,
    gate: Gate,
}

impl UploadDrive {
    /// `Denied` while the space waits for a manager: somebody who is gone opens what is sealed now.
    pub(crate) fn of_member(space: &Space) -> Result<UploadDrive> {
        // First the gate, then the key it stands for: a change in between closes the gate.
        let gate = Gate::of(space)?;
        let (epoch, to) = space.with_chain(|chain, people| {
            if let Some(why) = chain.known_outside(people) {
                return Err(waiting(space.name(), &Waits::Outside(why)));
            }
            chain.uploads_key().ok_or_else(|| corrupt("the space", "it has no uploads key"))
        })?;
        let (bucket, keys) = (Arc::clone(&space.bucket), Arc::clone(&space.svc));
        Ok(UploadDrive { bucket, space: space.id, epoch, to, keys, gate })
    }

    fn keys(&self) -> &SecretKeys {
        &self.keys.me.keys
    }

    fn refuse<T>(&self) -> Result<T> {
        Err(denied("this member adds files to the space and reads none"))
    }
}

impl Drive for UploadDrive {
    fn list(&self, _request: &ListRequest) -> Result<ListPage> {
        self.refuse()
    }

    fn get(&self, _key: &str) -> Result<Vec<u8>> {
        self.refuse()
    }

    fn get_range(&self, _key: &str, _range: ByteRange) -> Result<Vec<u8>> {
        self.refuse()
    }

    fn head(&self, _key: &str) -> Result<ObjectInfo> {
        self.refuse()
    }

    fn delete(&self, _key: &str) -> Result<()> {
        self.refuse()
    }

    fn put(&self, key: &str, bytes: &[u8]) -> Result<()> {
        // Somebody who is gone would open what is sealed to the old key.
        self.gate.ask()?;
        let from = Sender::Member { device: hex(self.keys().id.as_bytes()) };
        let at = leave(self.bucket.as_ref(), &self.space, (self.epoch, &self.to), key, bytes, from, |raw| {
            self.keys().sign(UPLOAD_DOMAIN, raw)
        })?;
        // Asked again after the file is there: see "When somebody goes" above.
        if self.gate.still_sends(&at)? {
            Ok(())
        } else {
            take_back(self.bucket.as_ref(), &at, "this member may not send files here any more: this one was not taken")
        }
    }

    fn put_from(&self, key: &str, body: &mut dyn Read) -> Result<u64> {
        let mut bytes = Vec::new();
        body.take(UPLOAD_MAX as u64 + 1).read_to_end(&mut bytes)?;
        self.put(key, &bytes)?;
        Ok(bytes.len() as u64)
    }

    fn conditional_writes(&self) -> bool {
        true
    }

    /// An uploader's file never replaces one, so "only when it is new" always holds.
    fn put_if(&self, key: &str, bytes: &[u8], condition: &Precondition) -> Result<Option<String>> {
        match condition {
            Precondition::Absent => self.put(key, bytes).map(|()| None),
            Precondition::Matches(_) => self.refuse(),
        }
    }
}

#[cfg(test)]
#[path = "uploads_test.rs"]
pub(crate) mod uploads_test;

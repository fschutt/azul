//! `azdrive backup dir <path>`: a folder, one way, sealed on this computer to the public key.
//!
//! A run writes, in this order,
//!
//! 1. packs `<set>/data/<UTC>-<number>-<random>.azb`: the content of the files that are new or changed,
//! 2. `<set>/<UTC>.dir.<mark>.<whole|part>.refs`: the names of the packs the backup needs, for a prune that
//!    holds no secret. Its own name says whether something could not be read, and the mark (a hash) tells
//!    the computer and the folder from others,
//! 3. `<set>/<UTC>.dir.azb`: the sealed list of every file, folder and link (see [`super::dir_list`]).
//!
//! Only the last object makes it a backup, so a run that stops half way leaves no backup and spoils
//! none. This computer cannot read what it sealed. It knows what is on the drive from an index in its
//! state folder, and it asks the drive for the names of the packs before it relies on them. Without
//! the index, or with a credential that may not list, every file goes up again.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use azlin_drop::{handover::to_hex, stream::StreamMeta, DropPublic};
use azul_storage::{
    ops,
    verbs::{
        get::get_bytes,
        put::{put_bytes, PutOptions},
        retention::{self, parse_name, PruneReport},
        Failure as RemoveFailure, OpsError, OpsErrorKind,
    },
    Drive, DriveError,
};
use serde_json::{json, Value};

use super::{
    around::{self, After, Around, Stored},
    backup::{self, Common},
    dir_list::{self, Commands, Entry, Head, Kind, ListParser, ListText, Listing, Name, Pack},
    dir_pack::{hash_file, pack_key, settled, unchanged, PackSource, PACK_BYTES},
    dir_scan::{self, path_name, path_of, Pattern, PATTERNS_MAX},
    exit::{self, from_drive, from_ops, Failure},
    keys, perm,
    server::Server,
    session,
    status::RunRecord,
    timefmt, Ctx,
};

/// The kind of the object that makes a folder backup, and the engine in its record.
pub static KIND: &str = "dir";
/// The kind in the record of a pack.
pub static PACK_KIND: &str = "dirdata";
/// A pack that no backup needs is removed when it is older than this: a younger one can belong to a
/// run that is still going on another computer.
pub const PACK_GRACE_SECONDS: u64 = 7 * 86_400;
/// How often a run tries another second when somebody else takes the one it chose.
const TRIES: u32 = 5;
/// How often a run looks at the folder at most, when something was moved or deleted under it.
const LOOKS: u32 = 3;
/// Packs get bigger when a file would have more pieces than this, or a backup more packs than
/// [`PACKS_WANTED`]. Both are far below what a list takes.
const PIECES_WANTED: u64 = 50_000;
const PACKS_WANTED: u64 = 500_000;
/// The most names of files a message holds.
const NAMES_MAX: usize = 20;
/// A pack is given up, and the files in it that are left go up again, when less than one part in this
/// many of it is still needed.
const LIVE_PART: u64 = 4;
/// A pack smaller than this is never given up.
const SMALL_PACK: u64 = 1024 * 1024;

static WHAT: &str = "backup dir";

/// The code of a set that another run works on.
pub(super) static BUSY: &str = "busy";

/// One run per set at a time on this computer. The lock goes with the process.
///
/// # Errors
///
/// 75 (`busy`) while another run holds it.
pub(super) fn lock(state_dir: &Path, set: &str) -> Result<File, Failure> {
    let dir = state_dir.join("dirs");
    perm::make_private_dir(&dir)?;
    let path = dir.join(format!("{set}.lock"));
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|e| Failure::io(&path.display().to_string(), &e))?;
    match file.try_lock() {
        Err(fs::TryLockError::WouldBlock) => Err(Failure::new(
            exit::TRY_LATER,
            BUSY,
            format!("another run is working on the set {set}. Try again when it is done"),
        )),
        // A disk without locks: two runs at once make two whole backups, and more upload than needed.
        Ok(()) | Err(fs::TryLockError::Error(_)) => Ok(file),
    }
}

/// What is in the folder of a set beside the backups.
#[derive(Default)]
struct Look {
    packs: HashSet<String>,
    refs: Vec<Refs>,
    /// The seconds that a backup or a list of packs has, whoever made it.
    taken: HashSet<u64>,
}

/// One `.refs` object, by its name.
struct Refs {
    key: String,
    created: u64,
}

fn refs_of(key: &str, file: &str) -> Option<Refs> {
    let mut parts = file.split('.');
    let (stamp, kind, _mark, state, end) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    if kind != KIND || end != "refs" || parts.next().is_some() || !matches!(state, "whole" | "part") {
        return None;
    }
    Some(Refs {
        key: key.to_string(),
        created: timefmt::parse_stamp(stamp)?,
    })
}

fn refs_key(base: &str, created: u64, mark: &str, whole: bool) -> String {
    format!("{base}/{}.{KIND}.{mark}.{}.refs", timefmt::stamp(created), if whole { "whole" } else { "part" })
}

fn look(drive: &dyn Drive, base: &str) -> Result<Look, DriveError> {
    let folder = format!("{base}/");
    let mut found = Look::default();
    for info in ops::list_all(drive, &folder)? {
        let Some(name) = info.key.strip_prefix(&folder) else { continue };
        if let Some(pack) = name.strip_prefix("data/").and_then(|n| n.strip_suffix(".azb")) {
            found.packs.insert(pack.to_string());
        } else if let Some(refs) = refs_of(&info.key, name) {
            found.taken.insert(refs.created);
            found.refs.push(refs);
        } else if let Some(name) = parse_name(&info.key).filter(|name| name.kind == KIND) {
            found.taken.insert(name.created);
        }
    }
    Ok(found)
}

/// [`look`], or `None` when the credential may not list.
fn look_if_allowed(drive: &dyn Drive, base: &str) -> Result<Option<Look>, Failure> {
    match look(drive, base) {
        Ok(found) => Ok(Some(found)),
        Err(error) => {
            let failure = from_drive(&error, WHAT);
            if failure.exit == exit::DENIED && failure.code != "credentials-expired" {
                Ok(None)
            } else {
                Err(failure)
            }
        }
    }
}

/// What this computer knows from its last run.
#[derive(Default)]
struct Index {
    packs: Vec<Pack>,
    files: HashMap<Name, Entry>,
}

fn index_path(state_dir: &Path, set: &str) -> PathBuf {
    state_dir.join("dirs").join(format!("{set}.index"))
}

/// The index of the last run, as far as the drive still has the packs. An index of another folder,
/// another key or another place on the drive, and one that is damaged, is no index.
fn load_index(path: &Path, head: &Head, there: &HashSet<String>) -> Index {
    let mut parser = ListParser::default();
    let read = File::open(path).and_then(|mut file| io::copy(&mut file, &mut parser));
    let Some(list) = read.ok().and_then(|_| parser.finish().ok()).filter(|list| list.head.same_place(head)) else {
        return Index::default();
    };
    let mut index = Index::default();
    let mut places: Vec<Option<u32>> = Vec::with_capacity(list.packs.len());
    for pack in list.packs {
        places.push(if there.contains(&pack.name) { u32::try_from(index.packs.len()).ok() } else { None });
        if there.contains(&pack.name) {
            index.packs.push(pack);
        }
    }
    'files: for mut entry in list.entries {
        for piece in &mut entry.pieces {
            match places.get(piece.0 as usize).copied().flatten() {
                Some(place) => piece.0 = place,
                None => continue 'files,
            }
        }
        index.files.insert(entry.path.clone(), entry);
    }
    index
}

impl Index {
    /// What a first look at the folder stored, for the second. A file whose times are too young to
    /// show a change is compared by its content.
    fn of(list: &mut Listing) -> Index {
        let packs = std::mem::take(&mut list.packs);
        let files = std::mem::take(&mut list.entries)
            .into_iter()
            .filter(|e| e.kind == Kind::File && !e.sha256.is_empty())
            .map(|mut e| {
                if !e.settled {
                    e.inode = 0;
                }
                (e.path.clone(), e)
            })
            .collect();
        Index { packs, files }
    }
}

fn save_index(path: &Path, list: &Listing) -> Result<(), Failure> {
    let mut file = perm::PartFile::create(path, 0o600, true)?;
    let mut out = io::BufWriter::new(file.writer());
    io::copy(&mut ListText::index(list), &mut out)
        .and_then(|_| io::Write::flush(&mut out))
        .map_err(|e| Failure::io(&path.display().to_string(), &e))?;
    drop(out);
    file.commit()
}

fn known_of<'i>(index: &'i Index, entries: &[Entry], at: usize) -> Option<&'i Entry> {
    entries.get(at).and_then(|e| index.files.get(&e.path))
}

fn take_over(entry: &mut Entry, known: &Entry) {
    entry.sha256.clone_from(&known.sha256);
    entry.pieces.clone_from(&known.pieces);
    entry.size = known.size;
}

/// Gives every file the index knows its old content, and returns the ones that have to be read.
fn plan(root: &Path, entries: &mut [Entry], index: &Index) -> VecDeque<usize> {
    let mut old: Vec<usize> = Vec::new();
    let mut queue = Vec::new();
    for (at, entry) in entries.iter_mut().enumerate().filter(|(_, e)| e.kind == Kind::File) {
        let Some(known) = index.files.get(&entry.path) else {
            queue.push(at);
            continue;
        };
        if unchanged(entry, known) {
            entry.settled = true;
            old.push(at);
        } else if known.size == entry.size && !known.sha256.is_empty() {
            // New times and the same size: a copy or a change of the mode leaves the content as it was.
            // The times are looked at before the file is read, as for a file that goes up.
            entry.settled = settled(entry);
            if hash_file(&path_of(root, &entry.path), entry).as_ref() == Some(&known.sha256) {
                old.push(at);
            } else {
                entry.settled = false;
                queue.push(at);
            }
        } else {
            queue.push(at);
        }
    }
    let mut live = vec![0u64; index.packs.len()];
    for at in &old {
        for (pack, _, length) in known_of(index, entries, *at).map(|k| k.pieces.as_slice()).unwrap_or(&[]) {
            if let Some(sum) = live.get_mut(*pack as usize) {
                *sum += length;
            }
        }
    }
    let given_up = |pack: u32| {
        let at = pack as usize;
        let bytes = index.packs.get(at).map_or(0, |p| p.bytes);
        bytes > SMALL_PACK && live.get(at).copied().unwrap_or(0) < bytes / LIVE_PART
    };
    for at in old {
        let Some(known) = known_of(index, entries, at) else { continue };
        let again = known.pieces.iter().any(|(pack, _, _)| given_up(*pack));
        if let Some(entry) = entries.get_mut(at) {
            if again {
                entry.settled = false;
                queue.push(at);
            } else {
                take_over(entry, known);
            }
        }
    }
    queue.sort_unstable();
    queue.into()
}

/// The list as it goes on the drive: what went away is left out, a second name of a file that could
/// not be read could not be read either, and only the packs that are needed are named.
fn tidy(list: &mut Listing) {
    let unread: HashSet<Name> = list.entries.iter().filter(|e| e.kind == Kind::Unread).map(|e| e.path.clone()).collect();
    for entry in list.entries.iter_mut().filter(|e| e.kind == Kind::Same) {
        if let Some(first) = entry.link.clone().filter(|first| unread.contains(first)) {
            *entry = Entry::unread(entry.path.clone(), &io::Error::other(format!("it is the file {}, and that could not be read", first.shown())));
        }
    }
    list.entries.retain(|e| e.kind != Kind::Unread || !e.error.is_empty());
    let mut used = vec![false; list.packs.len()];
    for (pack, _, _) in list.entries.iter().flat_map(|e| e.pieces.iter()) {
        if let Some(slot) = used.get_mut(*pack as usize) {
            *slot = true;
        }
    }
    let mut next = 0u32;
    let places: Vec<u32> = used
        .iter()
        .map(|u| {
            let place = next;
            next += u32::from(*u);
            place
        })
        .collect();
    for piece in list.entries.iter_mut().flat_map(|e| e.pieces.iter_mut()) {
        piece.0 = places.get(piece.0 as usize).copied().unwrap_or(u32::MAX);
    }
    let mut keep = used.into_iter();
    list.packs.retain(|_| keep.next().unwrap_or(false));
}

fn is_dir_backup(key: &str) -> bool {
    parse_name(key).is_some_and(|name| name.kind == KIND)
}

/// What a prune of the packs did.
#[derive(Debug, Default)]
pub(super) struct PackPrune {
    pub removed: u64,
    pub failed: Vec<RemoveFailure>,
}

/// The packs a backup needs. Every list of packs of its second counts: when two computers made a
/// backup of one set at one time, the name does not say whose list is the one of the backup.
fn packs_named_by(drive: &dyn Drive, snapshot: &str, refs: &[Refs]) -> Result<Vec<String>, OpsError> {
    let stays = |why: &str| OpsError::new(OpsErrorKind::Integrity, format!("the list of the packs of {snapshot} {why}, so every pack stays"));
    let created = parse_name(snapshot).map(|n| n.created);
    let mut packs: Vec<String> = Vec::new();
    let mut found = false;
    for refs in refs.iter().filter(|r| Some(r.created) == created) {
        let bytes = get_bytes(drive, &refs.key, None).map_err(|mut e| {
            e.message = format!("the list of the packs of {snapshot} cannot be read, so every pack stays: {}", e.message);
            e
        })?;
        let named: Option<Vec<String>> = serde_json::from_slice::<Value>(&bytes)
            .ok()
            .as_ref()
            .and_then(|v| v.get("packs")?.as_array()?.iter().map(|p| p.as_str().map(str::to_string)).collect());
        packs.extend(named.ok_or_else(|| stays("is not usable"))?);
        found = true;
    }
    if found {
        Ok(packs)
    } else {
        Err(stays("is not there"))
    }
}

/// Removes the packs that no backup of `kept` needs. When one list of packs cannot be read, all
/// packs stay.
///
/// # Errors
///
/// What the drive answers.
pub(super) fn prune_packs(drive: &dyn Drive, base: &str, kept: &[String], now: u64, dry: bool) -> Result<PackPrune, OpsError> {
    let mut done = PackPrune::default();
    let kept: HashSet<&str> = kept.iter().map(String::as_str).filter(|key| is_dir_backup(key)).collect();
    if kept.is_empty() {
        return Ok(done);
    }
    let found = look(drive, base)?;
    let mut needed: HashSet<String> = HashSet::new();
    let mut times: HashSet<u64> = HashSet::new();
    for snapshot in &kept {
        needed.extend(packs_named_by(drive, snapshot, &found.refs)?);
        times.extend(parse_name(snapshot).map(|n| n.created));
    }
    let old = |at: u64| at.saturating_add(PACK_GRACE_SECONDS) < now;
    let packs = found
        .packs
        .iter()
        .filter(|name| dir_list::good_pack(name) && !needed.contains(*name))
        .filter(|name| name.get(..16).and_then(timefmt::parse_stamp).is_some_and(old))
        .map(|name| pack_key(base, name));
    let refs = found.refs.iter().filter(|r| !times.contains(&r.created) && old(r.created)).map(|r| r.key.clone());
    let doomed: Vec<String> = packs.chain(refs).collect();
    for key in doomed {
        if dry {
            done.removed += 1;
            continue;
        }
        match drive.delete(&key) {
            Ok(()) => done.removed += 1,
            Err(error) => done.failed.push(RemoveFailure {
                path: key,
                message: error.to_string(),
            }),
        }
    }
    Ok(done)
}

/// The backups a prune left: what it kept, what it would not touch, what the rules did not look at (other
/// servers', other kinds) and what it could not remove. All of them need their packs.
#[must_use]
pub(super) fn left_by(report: &PruneReport) -> Vec<String> {
    report
        .kept
        .iter()
        .map(|d| d.key.clone())
        .chain(report.skipped_not_ours.iter().cloned())
        .chain(report.left_alone.iter().cloned())
        .chain(report.failed.iter().map(|f| f.path.clone()))
        .collect()
}

/// What a run made.
#[derive(Default)]
struct Done {
    key: String,
    key_id: Option<String>,
    sha256: String,
    /// The bytes of all files of the backup.
    bytes: u64,
    /// The bytes that were read and went up, before and after sealing.
    read: u64,
    stored: u64,
    files: u64,
    folders: u64,
    links: u64,
    read_files: u64,
    special: u64,
    excluded: u64,
    unread: Vec<(String, String)>,
    changed: Vec<String>,
    /// Went away while the run went on, also at the last look.
    gone: Vec<String>,
    /// Files were moved also during the last look.
    moving: bool,
    pruned: u64,
    kept: u64,
    prune_error: Option<String>,
    /// `--pre` and `--post` were refused, or `--post` failed: the stable word and the sentence.
    command_fault: Option<(&'static str, String)>,
}

struct Input {
    root: PathBuf,
    options: dir_scan::Options,
    pack_bytes: u64,
}

/// Saves the index now and then: a run that is stopped goes on from its last whole pack. It costs at
/// most a twentieth of the time.
struct Saver {
    path: PathBuf,
    last: Option<(Instant, Duration)>,
}

impl Saver {
    fn save(&mut self, list: &Listing) -> Result<(), Failure> {
        let from = Instant::now();
        let result = save_index(&self.path, list);
        self.last = Some((Instant::now(), from.elapsed()));
        result
    }

    fn due(&self) -> bool {
        self.last.is_none_or(|(at, took)| at.elapsed() >= took * 20)
    }
}

fn warn(cx: &mut Ctx<'_, '_>, text: &str) {
    let _ = writeln!(cx.io.stderr, "azdrive: warning: {text}");
}

/// Where the packs of a run go, and what they are called.
struct Upload<'a> {
    drive: &'a dyn Drive,
    base: &'a str,
    public: &'a DropPublic,
    meta: StreamMeta,
    stamp: String,
    number: u32,
    pack_bytes: u64,
}

impl Upload<'_> {
    /// Reads the files of the queue into packs and uploads them. Whether a name led to another file
    /// than before.
    fn run(&mut self, cx: &mut Ctx<'_, '_>, root: &Path, list: &mut Listing, queue: VecDeque<usize>, saver: &mut Saver, done: &mut Done) -> Result<bool, Failure> {
        // The reader has the entries, and lends them out between two packs, for the index.
        let mut source = PackSource::new(root, std::mem::take(&mut list.entries), queue, self.pack_bytes);
        loop {
            let place = u32::try_from(list.packs.len()).map_err(|_| Failure::new(exit::FAILED, "too-many-packs", "backup dir: too many packs"))?;
            if !source.start_pack(place) {
                break;
            }
            self.number += 1;
            let mut random = [0u8; 4];
            cx.parts
                .entropy
                .fill(&mut random)
                .map_err(|_| Failure::new(exit::FAILED, "entropy", "backup dir: the random source of this computer did not answer"))?;
            let name = format!("{}-{:06}-{}", self.stamp, self.number, to_hex(&random));
            let key = pack_key(self.base, &name);
            let result = backup::put_sealed(self.drive, &mut source, &key, self.public, self.meta.clone(), &mut *cx.parts.entropy);
            match result {
                Ok(report) => {
                    done.read += report.bytes;
                    done.stored += report.stored;
                    list.packs.push(Pack {
                        name,
                        bytes: report.bytes,
                    });
                    if saver.due() {
                        list.entries = source.swap_entries(Vec::new());
                        let saved = saver.save(list);
                        source.swap_entries(std::mem::take(&mut list.entries));
                        if let Err(failure) = saved {
                            warn(cx, &format!("the index was not written: {}", failure.message));
                        }
                    }
                }
                Err(error) => {
                    list.entries = source.swap_entries(Vec::new());
                    let _ = saver.save(list);
                    return Err(from_ops(&error, WHAT));
                }
            }
        }
        done.read_files += source.read_files;
        list.entries = source.swap_entries(Vec::new());
        Ok(source.replaced)
    }
}

/// The size of the packs: what was asked for, or more when a very big file or folder would need more
/// pieces than a list takes.
fn pack_bytes_for(asked: u64, entries: &[Entry]) -> u64 {
    let total = entries.iter().fold(0u64, |sum, e| sum.saturating_add(e.size));
    let biggest = entries.iter().map(|e| e.size).max().unwrap_or(0);
    asked.max(biggest / PIECES_WANTED).max(total / PACKS_WANTED)
}

/// Says of what went away whether its folder is there. A file that is gone from a folder was deleted
/// or moved, and the second look found where to. When the folder is gone too, more may be missing
/// than is known: that is no whole backup.
fn judge_gone(root: &Path, list: &mut Listing, done: &mut Done) {
    let mut there: HashMap<Vec<u8>, bool> = HashMap::new();
    for entry in list.entries.iter_mut().filter(|e| e.is_gone()) {
        let parent = entry.path.parent().unwrap_or(&[]).to_vec();
        let known = *there
            .entry(parent)
            .or_insert_with_key(|parent| fs::symlink_metadata(path_of(root, &Name(parent.clone()))).is_ok_and(|m| m.is_dir()));
        if entry.was_folder {
            // Nobody knows what was in it.
            entry.error = "this folder went away while the backup ran".to_string();
        } else if known {
            done.gone.push(entry.path.shown());
        } else {
            entry.error = "its folder went away while the backup ran".to_string();
        }
    }
}

/// The names behind the numbers of the owners and the groups of a list, from the files of this
/// computer.
fn name_owners(cx: &Ctx<'_, '_>, list: &mut Listing) {
    let read = |file: &str| dir_scan::accounts(&cx.parts.platform.physical(Path::new(file)));
    let (users, groups) = (read("/etc/passwd"), read("/etc/group"));
    for entry in &list.entries {
        if let Some(name) = users.get(&entry.uid) {
            list.head.users.entry(entry.uid).or_insert_with(|| name.clone());
        }
        if let Some(name) = groups.get(&entry.gid) {
            list.head.groups.entry(entry.gid).or_insert_with(|| name.clone());
        }
    }
}

/// Takes a backup back that lacks a pack. A credential that may not delete cannot, so the backup gets a
/// second list of packs that says it is not whole: no whole one gives way to it.
fn take_back(drive: &dyn Drive, base: &str, created: u64, mark: &str, key: &str, refs: &[u8], mut failure: Failure) -> Failure {
    if drive.delete(key).is_ok() {
        return failure;
    }
    let said = put_bytes(drive, &refs_key(base, created, mark, false), refs, &PutOptions::default()).is_ok();
    failure.message = format!(
        "{}. The object {key} could not be removed: it is no whole backup{}",
        failure.message,
        if said { ", and it is marked so" } else { ". Remove it by hand" }
    );
    failure
}

fn pack_gone(list: &Listing, there: &HashSet<String>) -> Result<(), Failure> {
    match list.packs.iter().find(|p| !there.contains(&p.name)) {
        None => Ok(()),
        Some(gone) => Err(Failure::new(
            exit::TRY_LATER,
            "pack-gone",
            format!("backup dir: the pack {} was removed from the drive while this ran, so there is no backup of this run. Run it again: its files go up again", gone.name),
        )),
    }
}

fn pipeline(cx: &mut Ctx<'_, '_>, common: &Common, server: Option<&Server>, input: &Input, started: u64) -> Result<Done, Failure> {
    common.files.clone()?;
    around::before(cx, common)?;
    let (_, public) = keys::recipient(cx.settings)?;
    let session = session::open(cx.settings, cx.parts)?;
    let drive = session.handle.drive();
    let base = backup::set_base(cx.settings, &common.folder, &common.set)?;
    let _lock = lock(&cx.settings.state_dir, &common.set)?;
    let there = look_if_allowed(drive, &base)?;
    let head = Head {
        v: dir_list::LIST_VERSION,
        root: path_name(&input.root),
        key_id: public.key_id_hex(),
        base: base.clone(),
        commands: match common.around {
            Around::NoneGiven | Around::Allowed { .. } => Commands::Done,
            Around::Refused(_) => Commands::Refused,
        },
        ..Head::default()
    };
    // Without an id nobody can say later whose backup it is, and no run removes it.
    let mark = server.map_or_else(|| retention::NOBODY.to_string(), Server::mark);
    let mut saver = Saver {
        path: index_path(&cx.settings.state_dir, &common.set),
        last: None,
    };
    let mut known = match &there {
        Some(there) => {
            load_index(&saver.path, &head, &there.packs)
        }
        None => {
            warn(cx, "the credential may not list the drive, so every file goes up again");
            Index::default()
        }
    };
    let meta = |kind: &str| {
        let tool = format!("azdrive {}", env!("CARGO_PKG_VERSION"));
        StreamMeta::new(&common.set, started, KIND, kind, &tool, &cx.parts.host)
    };
    let (pack_meta, list_meta) = (meta(PACK_KIND), meta(KIND));
    let mut upload = Upload {
        drive,
        base: &base,
        public: &public,
        meta: pack_meta,
        stamp: timefmt::stamp(started),
        number: 0,
        pack_bytes: input.pack_bytes,
    };
    let mut done = Done::default();
    let mut list = Listing {
        head,
        ..Listing::default()
    };
    for look in 1..=LOOKS {
        let found = dir_scan::scan(&input.root, &input.options)?;
        let unsteady = dir_scan::changed_since(&input.root, &found);
        (done.special, done.excluded) = (found.special, found.excluded);
        list.entries = found.entries;
        upload.pack_bytes = pack_bytes_for(input.pack_bytes, &list.entries);
        let queue = plan(&input.root, &mut list.entries, &known);
        list.packs = std::mem::take(&mut known.packs);
        let replaced = upload.run(cx, &input.root, &mut list, queue, &mut saver, &mut done)?;
        // Something was moved or deleted meanwhile. Another look finds what was moved under its new
        // name, and reads only what the ones before did not.
        done.moving = unsteady || replaced || list.entries.iter().any(Entry::is_gone);
        if look == LOOKS || !done.moving {
            break;
        }
        known = Index::of(&mut list);
    }
    judge_gone(&input.root, &mut list, &mut done);
    tidy(&mut list);
    name_owners(cx, &mut list);
    // The same check a restore makes: a backup that it would refuse is none.
    dir_list::check(&list).map_err(|why| Failure::new(exit::FAILED, "list-bad", format!("{WHAT}: no backup was made, its list would not be usable: {why}")))?;
    count(&mut done, &list);
    let mut taken = HashSet::new();
    if there.is_some() {
        // A prune on another computer can have taken a pack since the first look.
        let now_there = look_if_allowed(drive, &base)?.unwrap_or_default();
        pack_gone(&list, &now_there.packs)?;
        taken = now_there.taken;
    }
    let refs = json!({ "v": 1, "packs": list.packs.iter().map(|p| p.name.as_str()).collect::<Vec<_>>() }).to_string();
    let create = PutOptions {
        create_only: true,
        ..PutOptions::default()
    };
    let mut created = backup::free_second(cx, drive, &base, &common.set, started, KIND, server);
    let mut tries = 0;
    let (key, report) = loop {
        // Another server that shares the set can have a backup of this second, or be about to: its list
        // of packs is there first. Then it is one later, so that no backup has the lists of two.
        while taken.contains(&created) {
            created += 1;
        }
        tries += 1;
        let key = retention::object_key(&base, created, KIND);
        // without its `--pre` a backup can lack what that command writes, so no other one gives way to it
        let whole = done.unread.is_empty() && list.head.commands == Commands::Done;
        let refs_at = refs_key(&base, created, &mark, whole);
        put_bytes(drive, &refs_at, refs.as_bytes(), &create).map_err(|e| from_ops(&e, WHAT))?;
        let mut meta = list_meta.clone();
        meta.created = created;
        match backup::put_sealed(drive, &mut ListText::new(&list), &key, &public, meta, &mut *cx.parts.entropy) {
            Ok(report) => break (key, report),
            Err(e) if e.kind == OpsErrorKind::Conflict && tries < TRIES => {
                // Somebody else has this second. The list of packs would say the backup is ours too. A
                // credential that may not delete leaves it, and the keep rules know such backups.
                let _ = drive.delete(&refs_at);
                taken.insert(created);
            }
            Err(e) => return Err(from_ops(&e, WHAT)),
        }
    };
    if there.is_some() {
        // From here on a prune sees that this backup needs its packs. One that read the lists before
        // that can still have removed one: then this is no backup.
        if let Err(failure) = pack_gone(&list, &look_if_allowed(drive, &base)?.unwrap_or_default().packs) {
            return Err(take_back(drive, &base, created, &mark, &key, refs.as_bytes(), failure));
        }
    }
    done.stored += report.stored;
    done.key = key;
    done.key_id = report.key_id;
    done.sha256 = report.sha256;
    if let Err(failure) = saver.save(&list) {
        warn(cx, &format!("the index was not written, so the next run uploads every file: {}", failure.message));
    }
    // The keep rules look at no backup whose name this computer does not have.
    backup::remember(cx, &common.set, &done.key, server);
    let stored = if done.unread.is_empty() { Stored::Whole } else { Stored::NotWhole };
    let after = around::after(cx, common, stored, &done.key);
    done.command_fault = after.fault();
    if let (Some(server), After::Worked(all)) = (server, &after) {
        if !common.keep.is_empty() {
            let (report, error) = backup::keep_rules(cx, common, drive, server, KIND, &done.key, all);
            done.prune_error = error;
            if let Some(report) = report {
                prune_after(&mut done, drive, &base, started, &report);
            }
        }
    }
    Ok(done)
}

fn count(done: &mut Done, list: &Listing) {
    for entry in &list.entries {
        match entry.kind {
            Kind::Folder => done.folders += 1,
            Kind::File => {
                done.files += 1;
                done.bytes = done.bytes.saturating_add(entry.size);
            }
            Kind::Same => done.files += 1,
            Kind::Link => done.links += 1,
            Kind::Unread => {}
        }
        if !entry.error.is_empty() {
            done.unread.push((entry.path.shown(), entry.error.clone()));
        }
        if entry.changed {
            done.changed.push(entry.path.shown());
        }
    }
}

/// After the keep rules: the packs that no backup needs.
/// The backup is stored: what goes wrong here is said beside it and makes no failed backup of it.
fn prune_after(done: &mut Done, drive: &dyn Drive, base: &str, now: u64, report: &PruneReport) {
    done.pruned = report.pruned.len() as u64;
    done.kept = report.kept.len() as u64;
    match prune_packs(drive, base, &left_by(report), now, false) {
        Ok(packs) if packs.failed.is_empty() => {}
        Ok(packs) => done.prune_error = Some(format!("{} old object(s) could not be removed", packs.failed.len())),
        Err(e) => done.prune_error = Some(e.message),
    }
}

/// The names of a list for a message: the first ones, and how many more there are.
fn first_names(names: impl ExactSizeIterator<Item = String>) -> String {
    let more = names.len().saturating_sub(NAMES_MAX);
    let mut text = names.take(NAMES_MAX).collect::<Vec<_>>().join(", ");
    if more > 0 {
        text.push_str(&format!(" and {more} more"));
    }
    text
}

/// What went wrong in a run that made a backup: its code and its sentence.
fn shortfall(done: &Done) -> Option<(i32, &'static str, String)> {
    if !done.unread.is_empty() {
        let names = first_names(done.unread.iter().map(|(name, why)| format!("{name} ({why})")));
        return Some((
            exit::INCOMPLETE,
            "incomplete",
            format!("the backup is stored, and {} thing(s) in the folder could not be read: {names}", done.unread.len()),
        ));
    }
    if let Some((word, why)) = &done.command_fault {
        return Some((exit::FAILED, *word, format!("the backup is stored, and no older one was removed. {why}")));
    }
    done.prune_error.as_ref().map(|text| (exit::FAILED, "retention-failed", format!("the backup is stored, and the retention failed: {text}")))
}

fn record_of(common: &Common, started: u64, finished: u64, result: &Result<Done, Failure>) -> RunRecord {
    let mut record = RunRecord {
        set: common.set.clone(),
        engine: KIND.to_string(),
        kind: KIND.to_string(),
        tool: format!("azdrive {}", env!("CARGO_PKG_VERSION")),
        started,
        finished,
        ..RunRecord::default()
    };
    match result {
        Ok(done) => {
            let short = shortfall(done);
            record.ok = short.is_none();
            // The status file is readable by every user of this computer: it says how many, not which.
            let public = format!("the backup is stored, and {} thing(s) in the folder could not be read", done.unread.len());
            record.key = Some(done.key.clone());
            record.bytes = done.bytes;
            record.stored = done.stored;
            record.sha256 = Some(done.sha256.clone());
            record.key_id = done.key_id.clone();
            record.pruned = done.pruned;
            record.kept = done.kept;
            if let Some((_, code, text)) = short {
                record.code = Some(code.to_string());
                record.error = Some(if done.unread.is_empty() { text } else { public });
            }
        }
        Err(failure) => {
            record.code = Some(failure.code.clone());
            record.error = Some(failure.message.clone());
        }
    }
    record
}

fn report(cx: &mut Ctx<'_, '_>, common: &Common, record: &RunRecord, done: &Done) -> Result<(), Failure> {
    let short = shortfall(done);
    if cx.settings.json {
        cx.print_json(&json!({
            "ok": record.ok,
            "command": WHAT,
            "set": common.set,
            "key": done.key,
            "key_id": done.key_id,
            "files": done.files,
            "folders": done.folders,
            "links": done.links,
            "bytes": done.bytes,
            "read_files": done.read_files,
            "read": done.read,
            "stored": done.stored,
            "excluded": done.excluded,
            "special": done.special,
            "unread": done.unread.iter().map(|(name, why)| json!({ "path": name, "error": why })).collect::<Vec<_>>(),
            "changed_while_read": done.changed,
            "went_away": done.gone,
            "moving": done.moving,
            "started": record.started,
            "finished": record.finished,
            "pruned": done.pruned,
            "kept": done.kept,
            "warning": record.warning,
            "code": record.code,
            "message": short.as_ref().map(|(_, _, text)| text),
        }))?;
        return match short {
            None => Ok(()),
            Some((code, _, _)) => Err(Failure::new(code, exit::REPORTED, "")),
        };
    }
    let id = done.key_id.as_deref().unwrap_or("");
    cx.note(&format!(
        "backup dir {}: {}  {} files, {}; {} read, {}, {} stored, sealed to key {}, {}",
        common.set,
        session::shown(cx.settings, &done.key),
        done.files,
        timefmt::size(done.bytes),
        done.read_files,
        timefmt::size(done.read),
        timefmt::size(done.stored),
        id.get(..8).unwrap_or(id),
        timefmt::duration(record.finished.saturating_sub(record.started) as f64),
    ));
    if done.special > 0 {
        cx.note(&format!("left out: {} socket(s), pipe(s) or device(s)", done.special));
    }
    if done.kept > 0 {
        cx.note(&format!("retention: kept {}, removed {}", done.kept, done.pruned));
    }
    if !done.changed.is_empty() {
        let names = first_names(done.changed.iter().cloned());
        warn(cx, &format!("{} file(s) changed while they were read and are kept as they were read: {names}", done.changed.len()));
    }
    if done.moving && done.gone.is_empty() {
        warn(cx, "files were moved in the folder all the time. One that got a new name at the last moment can be missing: for such a folder back up a snapshot of the file system");
    }
    if !done.gone.is_empty() {
        let names = first_names(done.gone.iter().cloned());
        warn(cx, &format!("{} file(s) went away while the backup ran and are not in it: {names}", done.gone.len()));
    }
    match short {
        None => Ok(()),
        Some((code, word, text)) => Err(Failure::new(code, word, format!("backup dir: {text}"))),
    }
}

/// `dir-www` for `/srv/www`: the set of the folder, before the name of the server is put in front.
fn set_of(root: &Path) -> String {
    format!("dir-{}", root.file_name().map_or_else(|| "root".to_string(), |n| n.to_string_lossy().to_string()))
}

fn input_of(cx: &Ctx<'_, '_>) -> Result<Input, Failure> {
    let [path] = cx.parsed.positionals.as_slice() else {
        return Err(Failure::usage("backup dir: name one folder, for example: azdrive backup dir /srv/www"));
    };
    let root = fs::canonicalize(path).map_err(|e| perm::unreadable(Path::new(path), &e))?;
    if !root.is_dir() {
        return Err(Failure::usage(format!("backup dir: {path} is a file. Name a folder")));
    }
    let patterns = cx.parsed.values("exclude");
    if patterns.len() > PATTERNS_MAX {
        return Err(Failure::usage(format!("backup dir: at most {PATTERNS_MAX} --exclude")));
    }
    let pack_mib = match cx.parsed.value("pack-mib") {
        None => PACK_BYTES >> 20,
        Some(text) => text
            .parse::<u64>()
            .ok()
            .filter(|n| (1..=4096).contains(n))
            .ok_or_else(|| Failure::usage("--pack-mib takes a whole number from 1 to 4096"))?,
    };
    Ok(Input {
        root,
        options: dir_scan::Options {
            exclude: patterns.into_iter().map(Pattern::parse).collect::<Result<_, _>>()?,
            one_file_system: cx.parsed.has("one-file-system"),
            // The index and the lock of this run change while it runs.
            skip: fs::canonicalize(&cx.settings.state_dir).into_iter().collect(),
        },
        pack_bytes: pack_mib << 20,
    })
}

/// `azdrive backup dir <path>`
///
/// # Errors
///
/// A failure with the exit status of its cause; 3 for a backup that is stored and lacks something
/// that could not be read.
pub fn dir(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    let input = input_of(cx)?;
    let set = backup::set_for(cx, &set_of(&input.root), false)?;
    let mut common = backup::common(cx, "backup dir", set)?;
    common.source = Some(input.root.display().to_string());
    common.set_is_default = cx.parsed.value("set").is_none();
    let started = cx.parts.clock.now();
    let ping = backup::start_ping(cx);
    backup::refuse_other_source(cx, &common, ping.as_deref())?;
    if let Some(other) = backup::source_before(cx, &common) {
        warn(cx, &format!("the set {} held the backups of {other} until now. The keep rules count both folders as one. Give each folder a set of its own", common.set));
    }
    let mut track = backup::Track::default();
    let server = backup::known_server(cx, &common, &mut track);
    let result = pipeline(cx, &common, server.as_ref(), &input, started);
    let finished = cx.parts.clock.now();
    let mut record = record_of(&common, started, finished, &result);
    record.source.clone_from(&common.source);
    record.place = Some(common.place.clone());
    record.warning = track.warning;
    if result.is_err() {
        backup::after_nothing(cx, &common);
    }
    backup::finish(cx, &record, ping.as_deref());
    report(cx, &common, &record, &result?)
}

#[cfg(all(test, unix))]
#[path = "dir_backup_test.rs"]
mod dir_backup_test;

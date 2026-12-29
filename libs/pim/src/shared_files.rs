//! Files in a folder other devices write into too (a synced drive folder, a second computer on one
//! share): how an app notices what changed outside, and how it saves without writing over it.
//!
//! An app keeps [`Known`]: every file as it last read or wrote it. A save ([`save`]) looks at the file
//! first. Unchanged since: the new bytes go in. Changed: the app's [`MergeFn`] makes one file of the app's
//! version, the other one, and the BASE both were made from. The files say themselves what they were made
//! from ([`crate::lineage`]), so the base is right also for a file a sync tool put back, moved or kept as a
//! copy; the versions a device saw in this run are kept for it ([`Past`]). The write holds only for the
//! version that was looked at ([`Precondition`]), so a change that lands between the look and the write
//! starts the save over. A file that was changed outside is not deleted either. [`scan`] finds what changed
//! since, for the app to take into its window ([`Known::take`]).
//!
//! A sync tool's copy of a file ([`is_copy_name`]) is deleted only once the file itself says that it was
//! made from it ([`Known::finished_copies`]).
//!
//! A file that cannot be read (a sync tool is still writing it) is waited for. Only when its bytes stay
//! the same for [`PATIENCE`] is it put aside under a name of its own, and the app's version saved.
//!
//! Everything but [`Known`] blocks: the apps call it on an azul `Thread`. One batch or one scan at a
//! time: an app does not scan while a batch is on its way, nor the other way round.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};

use azul_storage::{
    ids::random_seed, ops, sigv4::sha256_hex, time::now_unix, BatchDelete, Drive, DriveError, ListRequest, ObjectInfo,
    Precondition,
};

use crate::{
    lineage::{self, Chain, Line, Relation, Version},
    write_queue::{Write, WriteQueue},
};

/// How often a save starts over because the file changed under it.
const ROUNDS: usize = 16;
/// How often and how long one save waits for a file that is still being written.
const LOOKS: usize = 4;
const LOOK_WAIT: Duration = Duration::from_millis(100);
/// A file that holds the same unreadable bytes for so long is damaged, not on its way.
pub const PATIENCE: Duration = Duration::from_secs(60);
/// A file written this close to the look may change again without a new date (dates are in seconds).
const FRESH_SECS: u64 = 3;
/// The most versions, and bytes of them, a device keeps for the bases of later merges.
const PAST_VERSIONS: usize = 4096;
const PAST_BYTES: usize = 16 * 1024 * 1024;

/// What two versions of a file become.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Merged {
    /// One file that holds both.
    One(Vec<u8>),
    /// A field was changed on both sides: this file, and the version that lost as a file of its own.
    Two {
        bytes: Vec<u8>,
        other_key: String,
        other: Vec<u8>,
    },
    /// The other version cannot be read (half written, damaged).
    Unreadable,
    /// The other version must not be written over (a newer app's file); why.
    Refused(String),
}

/// Merges the versions of the file `key`: `(key, base, mine, theirs)`. Without a base neither side is
/// known to be older. Two devices that merge the same versions write the same file, so it looks at nothing
/// else, or at the clock only for a date that is still to come ([`crate::ahead`]).
pub type MergeFn = fn(&str, Option<&[u8]>, &[u8], &[u8]) -> Merged;

/// What a listing says of a file: enough to see that it was written again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stamp {
    size: u64,
    modified: Option<u64>,
    etag: Option<String>,
    /// It was written just before the look: the next scan reads it again whatever the date says.
    fresh: bool,
}

impl Stamp {
    fn of(info: &ObjectInfo, now: u64) -> Stamp {
        Stamp {
            size: info.size,
            modified: info.modified,
            etag: info.etag.clone(),
            fresh: info.etag.is_none() && info.modified.is_none_or(|at| at.saturating_add(FRESH_SECS) >= now),
        }
    }

    /// Whether the listing `now` is the version of this stamp for sure.
    fn is_still(&self, now: &ObjectInfo) -> bool {
        !self.fresh && self.size == now.size && self.modified == now.modified && (self.etag.is_none() || self.etag == now.etag)
    }
}

/// A file as the app last read or wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    bytes: Vec<u8>,
    stamp: Stamp,
    version: Version,
}

impl Seen {
    fn new(bytes: Vec<u8>, stamp: Stamp) -> Seen {
        let version = lineage::version_of(&bytes);
        Seen { bytes, stamp, version }
    }
}

/// The files of a folder as the app last read or wrote them, by key.
type Files = BTreeMap<String, Seen>;

/// The versions a device saw in this run and that are no file any more.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Past {
    versions: VecDeque<(Version, Vec<u8>)>,
    size: usize,
}

impl Past {
    fn push(&mut self, version: Version, bytes: Vec<u8>) {
        self.size += bytes.len();
        self.versions.push_back((version, bytes));
        while self.versions.len() > PAST_VERSIONS || self.size > PAST_BYTES {
            let Some((_, old)) = self.versions.pop_front() else {
                return;
            };
            self.size -= old.len();
        }
    }

    /// The newest version that fits, of these and of the files `seen`.
    fn newest<'a>(&'a self, seen: &'a Files, fits: impl Fn(&Version) -> bool) -> Option<&'a [u8]> {
        self.versions
            .iter()
            .map(|(version, bytes)| (version, bytes))
            .chain(seen.values().map(|file| (&file.version, &file.bytes)))
            .filter(|(v, _)| fits(v))
            .max_by_key(|(v, _)| (v.at(), &v.id))
            .map(|(_, bytes)| bytes.as_slice())
    }

    /// The newest version `theirs` was made from that is in what the app shows, `own`.
    fn common<'a>(&'a self, seen: &'a Files, theirs: &Version, own: &Own<'a>) -> Option<&'a [u8]> {
        self.newest(seen, |v| v.is_named_by(theirs) && own.line.holds(&v.line))
            .or_else(|| self.newest(seen, |v| v.is_before(theirs) && v.is_before(own.version)))
    }

    /// The newest version `v` was made from.
    fn before<'a>(&'a self, seen: &'a Files, v: &Version) -> Option<&'a [u8]> {
        self.newest(seen, |past| past.is_before(v))
    }
}

/// What an app shows of a record: the file it was last, and the line of all versions that are in it.
struct Own<'a> {
    version: &'a Version,
    bytes: &'a [u8],
    line: Line,
}

impl<'a> Own<'a> {
    /// `also`: the versions that were merged into it since.
    fn of(version: &'a Version, bytes: &'a [u8], also: Option<&Line>) -> Own<'a> {
        let line = also.map_or_else(|| version.line.clone(), |also| version.line.join(also));
        Own { version, bytes, line }
    }

    /// `theirs` has the text of the app's file, and was made from nothing that was merged into the record since: else
    /// somebody may have taken away what came with that.
    fn has_text_of(&self, theirs: &Version) -> bool {
        theirs.text == self.version.text && self.version.line.holds_all_of_both(&self.line, &theirs.line)
    }
}

/// The line of `mine`, edits of versions with the line `made_of`, as if it were a file; `None`: it has no place for one.
fn line_of_edits(mine: &[u8], made_of: &Line) -> Option<Line> {
    let version = lineage::version_of(&lineage::made_from(mine, made_of));
    version.says.then_some(version.line)
}

/// What a version is merged against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Against {
    /// Nothing: it is in the app's version already.
    Nothing,
    /// The version both were made from.
    Base(Vec<u8>),
    /// This device does not have that one: an older one, or none. What one side took away may be back then, so the
    /// app says that there were two versions.
    Unsure(Option<Vec<u8>>),
}

impl Against {
    #[must_use]
    pub fn base(&self) -> Option<&[u8]> {
        match self {
            Against::Nothing | Against::Unsure(None) => None,
            Against::Base(base) | Against::Unsure(Some(base)) => Some(base),
        }
    }

    #[must_use]
    pub fn is_unsure(&self) -> bool {
        matches!(self, Against::Unsure(_))
    }
}

/// Whether the version `known` of the app gives way to `theirs`, which is merged against it (`met`) although nothing
/// says that it was made from it: one of the two has no line, or a line that was cut. What is made of both does not
/// name `known` then, so that a sync tool's copy of it that arrives later is merged and not deleted.
fn gives_way(theirs: &Version, known: &Version, bytes: &[u8], met: &Against) -> bool {
    matches!(met, Against::Base(base) if base == bytes) && theirs.text != known.text && !known.is_before(theirs)
}

/// Where a version is that the app meets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// Where the app's own file was: who wrote it there had that one, as far as anybody knows.
    Over,
    /// In another file of the record.
    Beside,
    /// A sync tool kept one of the two as a copy: neither was made from the other.
    Copied,
}

/// What `theirs` is merged against in an app that shows `own`; `past` and `seen` hold the other versions it has.
fn against(theirs: &Version, own: Option<&Own<'_>>, past: &Past, seen: &Files, place: Place) -> Against {
    let Some(own) = own else {
        return Against::Unsure(None);
    };
    if own.has_text_of(theirs) {
        return Against::Base(own.bytes.to_vec());
    }
    if theirs.is_twin_of(own.version) {
        // Every device takes the same one of the two: else each goes on with its own, and with its own list.
        return if theirs.id > own.version.id { Against::Unsure(Some(own.bytes.to_vec())) } else { Against::Nothing };
    }
    let relation = lineage::relate(theirs, own.version);
    match relation {
        Relation::Older => return Against::Nothing,
        Relation::Unsaid if place != Place::Over => return Against::Unsure(past.before(seen, own.version).map(<[u8]>::to_vec)),
        Relation::Unsaid => return Against::Base(own.bytes.to_vec()),
        // The app's version has no line, so none can name it (an app that reads a task and writes it later):
        // what is there was made from it, as far as anybody knows.
        Relation::Beside if !own.version.says && place == Place::Over => return Against::Base(own.bytes.to_vec()),
        _ if own.line.holds(&theirs.line) => return Against::Nothing,
        Relation::Same | Relation::Newer | Relation::Beside => {}
    }
    let mut base = past.common(seen, theirs, own);
    if relation == Relation::Newer && base.is_none_or(|b| lineage::version_of(b).at() < own.version.at()) {
        base = Some(own.bytes);
    }
    match base {
        Some(base) if lineage::version_of(base).line.holds_all_of_both(&own.line, &theirs.line) => {
            Against::Base(base.to_vec())
        }
        // The line was cut, and what the app knows is older than all it still names (the device slept for long).
        // The file was written over, and no copy was made of the app's version: it is in there.
        _ if relation == Relation::Beside && place == Place::Over && theirs.line.says(&own.version.line) => {
            Against::Base(own.bytes.to_vec())
        }
        base => Against::Unsure(base.map(<[u8]>::to_vec)),
    }
}

/// What a sync tool's copy is merged against in an app that shows `own` of its file.
fn against_copy(copy: &Version, own: &Own<'_>, past: &Past, seen: &Files) -> Against {
    if own.has_text_of(copy) || copy.says && own.line.holds(&copy.line) {
        Against::Nothing
    } else if copy.says {
        against(copy, Some(own), past, seen, Place::Copied)
    } else {
        // It does not say what it was made from, and it lost its place: from what is unknown.
        Against::Unsure(None)
    }
}

/// What a write replaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Base {
    /// A file nobody merges (an export, an attachment): written as it is.
    Untracked,
    /// The app knows of no file there.
    Absent,
    /// The file as the app last saw it.
    Bytes(Vec<u8>),
}

/// The file that stays when another one goes.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Holder {
    key: String,
    /// It has to be newer, not just hold the same: another device may do it the other way round, and then two
    /// deletes would leave no file. An edited file comes back from any of them.
    newer: bool,
    /// The version this app has written, by the id of the one it holds ([`Known::absorbed`]).
    absorbed: Option<(String, Version)>,
}

impl Holder {
    fn holds(&self, drive: &dyn Drive, version: &Version) -> Result<bool, DriveError> {
        Ok(look(drive, &self.key)?.is_some_and(|(bytes, _)| {
            let stays = lineage::version_of(&bytes);
            let is_absorbed = |(id, by): &(String, Version)| *id == version.id && by.goes_on_in(&stays);
            self.absorbed.as_ref().is_some_and(is_absorbed)
                || if self.newer { version.is_named_by(&stays) } else { version.is_held_by(&stays) }
        }))
    }
}

/// A write with what [`save`] checks before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    pub write: Write,
    pub base: Base,
    /// The writes that have to land first: of the file a moved one has now, or of the record another version became.
    after: Vec<String>,
    /// One of them is not in this batch: it failed before, or came after. This one waits.
    waits: bool,
    /// The file that stays in its place: a delete that nobody asked for goes only when this one, as it is on the
    /// drive then, says that it holds the deleted one.
    holder: Option<Holder>,
    /// The other files of the record, which this write takes the place of: it was made from them, the file has to
    /// say that it came after each, and one of them may be what the version on the drive was made from.
    sources: Files,
    /// The unreadable bytes that are there for good: they are put aside.
    damaged: Option<Vec<u8>>,
    /// The versions that were merged into this one in the window.
    also: Line,
    /// It is a version of its own, even with the text of the file that is there ([`Known::shows`]).
    changed: bool,
    /// What this window wrote of the file last.
    chain: Chain,
    /// A sync tool keeps the base as a copy.
    aside: bool,
    /// Other files are known in the folder: an empty one is a disk that is not there.
    company: bool,
    past: Arc<Past>,
}

impl Checked {
    /// A write of an app that keeps no [`Known`]: `base` is the file as it read it.
    #[must_use]
    pub fn alone(write: Write, base: Base) -> Checked {
        Checked {
            write,
            base,
            after: Vec::new(),
            waits: false,
            holder: None,
            sources: Files::new(),
            damaged: None,
            also: Line::default(),
            changed: false,
            chain: Chain::default(),
            aside: false,
            company: false,
            past: Arc::default(),
        }
    }
}

/// What became of a write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Landed {
    pub key: String,
    /// The bytes of the write (`None`: a delete).
    pub sent: Option<Vec<u8>>,
    /// The file now (`None`: it is gone).
    pub now: Option<Vec<u8>>,
    /// It is not what was sent: another version was merged in, or was kept from the delete.
    pub other: bool,
    stamp: Stamp,
    tracked: bool,
    /// The app knew a file, and it was gone: the write made it again.
    made_again: bool,
    /// What this window has written of the file now, when it wrote.
    chain: Option<Chain>,
    /// Another version was merged in without the one both were made from.
    unsure: bool,
    /// The versions that were there and went into this one.
    met: Vec<Vec<u8>>,
    /// The app's version gave way to the one that was there: the file does not name it.
    gave_way: bool,
    /// The versions that are in this one.
    also: Line,
}

/// What a batch did.
#[derive(Debug, Clone, Default)]
pub struct Saved {
    pub landed: Vec<Landed>,
    /// The writes that did not land, with why.
    pub failed: Vec<(Write, String)>,
    /// The unreadable files that were waited for, by key.
    unsettled: Vec<(String, Vec<u8>)>,
    /// The files put beside the ones they lost to, or put aside.
    pub copies: Vec<String>,
}

/// A file whose text is not the one the app knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub key: String,
    /// The version the app's own one is merged against; `None`: unknown.
    pub base: Option<Vec<u8>>,
    /// The file now; `None`: it is gone.
    pub now: Option<Vec<u8>>,
    /// The app's version was made from it (an old file that was put back, a copy that is merged
    /// already): it has nothing to add, and the app's version is written again.
    pub old: bool,
    /// The file is a sync tool's copy of this one.
    pub copy_of: Option<String>,
    /// This device does not have the version both were made from (`base` is an older one, or none): when the two
    /// differ, the app says that there were two.
    pub unsure: bool,
    /// A save found the other version and has merged it already.
    pub saved: bool,
}

impl Change {
    pub(crate) fn of(key: &str, now: &[u8], against: Against, copy_of: Option<String>) -> Change {
        Change {
            key: key.to_string(),
            now: Some(now.to_vec()),
            old: against == Against::Nothing,
            unsure: against.is_unsure(),
            saved: false,
            base: match against {
                Against::Nothing => None,
                Against::Base(base) => Some(base),
                Against::Unsure(base) => base,
            },
            copy_of,
        }
    }

    /// What it is merged against.
    #[must_use]
    pub fn against(&self) -> Against {
        match &self.base {
            _ if self.old => Against::Nothing,
            Some(base) if !self.unsure => Against::Base(base.clone()),
            base => Against::Unsure(base.clone()),
        }
    }

    /// Whether the app has to say that there were two versions; `differ`: the one it shows and the other one do.
    #[must_use]
    pub fn is_told(&self, differ: bool) -> bool {
        self.unsure && (self.saved || differ)
    }
}

/// What a file is to the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    File,
    /// A sync tool's copy of the file with this key.
    CopyOf(String),
    /// It does not read (half written, damaged, a newer app's).
    Unreadable,
}

/// A file a scan read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub key: String,
    pub bytes: Vec<u8>,
    stamp: Stamp,
}

/// What a folder holds that the app does not know yet.
#[derive(Debug, Clone, Default)]
pub struct Scan {
    /// The files that are new or were written since.
    pub files: Vec<Found>,
    /// The known files that are not there.
    pub gone: Vec<String>,
    /// The files the app does not read (attachments): key and size.
    pub others: Vec<(String, u64)>,
    /// The files that could not be read, with why.
    pub errors: Vec<(String, String)>,
}

impl Scan {
    /// Nothing changed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.gone.is_empty() && self.errors.is_empty()
    }
}

/// The number of a window (one run of an app): a random one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WindowNumber(u64);

impl Default for WindowNumber {
    fn default() -> WindowNumber {
        WindowNumber(random_seed())
    }
}

/// Every file of the app as it last read or wrote it.
#[derive(Debug, Clone, Default)]
pub struct Known {
    window: WindowNumber,
    seen: Files,
    past: Arc<Past>,
    /// A delete that waits for the write of another key.
    after: BTreeMap<String, String>,
    /// A write that waits for those of other keys: records made of a version that this one says it holds.
    first: BTreeMap<String, BTreeSet<String>>,
    /// The deletes nobody asked for: a file whose record has another one now (`None`: the one of `after`), or a
    /// sync tool's copy of the file named.
    held: BTreeMap<String, Option<String>>,
    /// Unreadable files: their bytes and when a save found them so first.
    stuck: HashMap<String, (Vec<u8>, Instant)>,
    /// Files the last scan did not find: gone when the next one does not find them either (a sync
    /// tool that replaces a file takes it away for a moment).
    missing: BTreeSet<String>,
    /// The files that were deleted elsewhere, as they were: what a version of the record that turns
    /// up under another name was made from.
    former: BTreeMap<String, Vec<u8>>,
    /// The files that somebody deleted here, as they were: "Undo" goes on from them.
    deleted: BTreeMap<String, Seen>,
    /// A sync tool's copies, and the file each is a copy of.
    copies: BTreeMap<String, String>,
    /// Versions that were merged in the window and that the next write of a file has to name.
    also: HashMap<String, Line>,
    /// The files that were not as the window after such a merge. The next write is a version of its own then, even
    /// when somebody has made the text of the file again by hand since: that is an edit of the merged ones.
    changed: BTreeSet<String>,
    /// What this window wrote of each file last.
    chains: HashMap<String, Chain>,
    /// The versions of copies that a write of their file was queued for, so that it names them: once each, until
    /// the file is another version.
    named: BTreeMap<String, BTreeSet<String>>,
    /// The files the last scan could not read, and the ones the last scan or batch found for the first time.
    unread: Vec<String>,
    new: BTreeSet<String>,
    /// The files the last scan found again after they were deleted elsewhere.
    back: BTreeSet<String>,
    /// The files of the last scan or batch that the app has not taken into its window yet: what each was before
    /// (`None`: nothing), which is what the window still shows of it.
    was: BTreeMap<String, Option<Seen>>,
    /// What a file holds and cannot say, since its line was cut: the id of that version (of a copy, or of another file of
    /// the record), and the one this window wrote with it.
    absorbed: BTreeMap<String, Version>,
    /// The ids of the app's versions that gave way ([`gives_way`]): nothing names them, and what comes of them as a copy
    /// may be older than what was done here since.
    given: BTreeSet<String>,
}

/// The most steps of a file that moved again and again before its first move was written.
const MOVES: usize = 16;

impl Known {
    #[must_use]
    pub fn new() -> Known {
        Known::default()
    }

    /// As [`Known::new`], in a window with a number of the test's own: a run at random can be repeated.
    #[cfg(test)]
    #[must_use]
    pub fn in_window(number: u64) -> Known {
        Known { window: WindowNumber(number), ..Known::default() }
    }

    /// The file `key` was read as `bytes` some other way than by a scan; the next scan reads it again.
    pub fn saw(&mut self, key: &str, bytes: Vec<u8>) {
        let stamp = Stamp {
            fresh: true,
            ..Stamp::default()
        };
        self.replace(key, Some(Seen::new(bytes, stamp)));
    }

    /// The file `key` is `new` now; what it was is a past version.
    fn replace(&mut self, key: &str, new: Option<Seen>) {
        let old = match new {
            Some(new) => self.seen.insert(key.to_string(), new),
            None => self.seen.remove(key),
        };
        if let Some(old) = old {
            if self.seen.get(key).is_none_or(|now| now.version != old.version) {
                self.named.remove(key);
                Arc::make_mut(&mut self.past).push(old.version, old.bytes);
            }
        }
    }

    /// The file `key` as the app last saw it.
    #[must_use]
    pub fn bytes(&self, key: &str) -> Option<&[u8]> {
        self.seen.get(key).map(|s| s.bytes.as_slice())
    }

    /// Whether the file `key`, as the app last saw it, holds `text` (without its lineage).
    #[must_use]
    pub fn holds(&self, key: &str, text: &[u8]) -> bool {
        self.seen.get(key).is_some_and(|s| lineage::version_of(text).text == s.version.text)
    }

    /// The known keys, in order.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.seen.keys().map(String::as_str)
    }

    /// The file `key` as it was before it was deleted elsewhere.
    #[must_use]
    pub fn former(&self, key: &str) -> Option<&[u8]> {
        self.former.get(key).map(Vec::as_slice)
    }

    /// The file a record had last, before it was deleted elsewhere: the newest of `keys`. The one of the list it is shown
    /// in now may be from days ago.
    #[must_use]
    pub fn former_of(&self, keys: &[String]) -> Option<&[u8]> {
        keys.iter().filter_map(|key| self.former(key)).max_by_key(|bytes| lineage::version_of(bytes).at())
    }

    /// The keys of the files that were deleted elsewhere.
    pub fn former_keys(&self) -> impl Iterator<Item = &str> {
        self.former.keys().map(String::as_str)
    }

    /// The keys of the files that somebody deleted here.
    pub fn deleted_keys(&self) -> impl Iterator<Item = &str> {
        self.deleted.keys().map(String::as_str)
    }

    /// The last scan did not find the file `key`.
    #[must_use]
    pub fn is_missing(&self, key: &str) -> bool {
        self.missing.contains(key)
    }

    /// The files the last scan could not read.
    #[must_use]
    pub fn unread(&self) -> &[String] {
        &self.unread
    }

    /// What a scan compares with.
    #[must_use]
    pub fn stamps(&self) -> HashMap<String, Stamp> {
        self.seen.iter().map(|(k, s)| (k.clone(), s.stamp.clone())).collect()
    }

    /// The write of `key` waits until that of `other` landed: `key` is going to say that it holds the version `other`
    /// was made of.
    pub fn write_first(&mut self, other: String, key: &str) {
        self.first.entry(key.to_string()).or_default().insert(other);
    }

    /// The file `old` goes because its record is in the file `new` now: only when that one says so, on the drive.
    pub fn delete_for(&mut self, old: String, new: String) {
        self.held.insert(old.clone(), None);
        self.after.insert(old, new);
    }

    /// The copy `key` goes because its file holds it: only when that one says so, on the drive.
    pub fn delete_copy(&mut self, key: &str) {
        self.held.insert(key.to_string(), Some(self.copies.get(key).cloned().unwrap_or_default()));
    }

    /// Somebody deletes the file `old`: that waits for nothing.
    pub fn delete_at_once(&mut self, old: &str) {
        self.after.remove(old);
        self.held.remove(old);
    }

    /// What the version `theirs` of a record is merged against, when the app's own one was last the file `key`, with
    /// the bytes `known`.
    #[must_use]
    pub fn against(&self, theirs: &[u8], key: &str, known: &[u8]) -> Against {
        let version = lineage::version_of(known);
        let own = Own::of(&version, known, self.also.get(key));
        against(&lineage::version_of(theirs), Some(&own), &self.past, &self.seen, Place::Beside)
    }

    /// What the version `theirs`, the file `key`, is merged against, of a record that may have several files, one a
    /// list. The app shows it as the one of the file `shown` (which may not be written yet), and `files` are all it has
    /// or had. `is_copy`: a sync tool's copy.
    #[must_use]
    pub fn against_record(&self, theirs: &[u8], key: &str, shown: &str, files: &[String], is_copy: bool) -> Against {
        let theirs = lineage::version_of(theirs);
        let own = self.own_record(shown, files);
        if is_copy {
            return self.against_copy(&theirs, own.as_ref());
        }
        let place = match self.was.get(key) {
            Some(Some(before)) if key == shown => self.place_of(key, &before.version),
            _ => Place::Beside,
        };
        against(&theirs, own.as_ref(), &self.past, &self.seen, place)
    }

    /// Where a version is that has the place of `before`, the app's file `key`.
    fn place_of(&self, key: &str, before: &Version) -> Place {
        if self.aside(key, before).is_empty() { Place::Over } else { Place::Copied }
    }

    /// What a sync tool's copy is merged against in an app that shows `own`.
    fn against_copy(&self, copy: &Version, own: Option<&Own<'_>>) -> Against {
        let Some(own) = own else {
            return Against::Unsure(None);
        };
        if self.is_in(copy, own.version) {
            return Against::Nothing;
        }
        match against_copy(copy, own, &self.past, &self.seen) {
            Against::Base(base) if self.given.contains(&copy.id) => Against::Unsure(Some(base)),
            against => against,
        }
    }

    /// What the app shows of a record with these files: every one of them is in it, a file that the app has not taken
    /// into its window yet as it was before.
    fn own_record(&self, shown: &str, files: &[String]) -> Option<Own<'_>> {
        let in_window = |key: &str| match self.was.get(key) {
            Some(was) => was.as_ref(),
            None => self.seen.get(key),
        };
        let all: Vec<&Seen> = files.iter().map(String::as_str).chain([shown]).filter_map(in_window).collect();
        let newest = || all.iter().copied().max_by_key(|file| (file.version.at(), &file.version.id));
        let own = in_window(shown).or_else(newest)?;
        let mut line = own.version.line.clone();
        for other in &all {
            line = line.join(&other.version.line);
        }
        for also in files.iter().map(String::as_str).chain([shown]).filter_map(|key| self.also.get(key)) {
            line = line.join(also);
        }
        Some(Own { version: &own.version, bytes: &own.bytes, line })
    }

    /// Whether the record in the window was made from a file that is there, or was at the last look.
    #[must_use]
    pub fn has_file(&self, shown: &str, files: &[String]) -> bool {
        self.own_record(shown, files).is_some()
    }

    /// The version a record in the window was made from, and the line of all that is in it; as in
    /// [`Known::against_record`].
    /// `None`: also when that version gave way.
    #[must_use]
    pub fn window_of(&self, shown: &str, files: &[String]) -> Option<(Vec<u8>, Line)> {
        let own = self.own_record(shown, files).filter(|own| !self.given.contains(&own.version.id));
        own.map(|own| (own.bytes.to_vec(), own.line))
    }

    /// `merged` is what the window shows of the file `key` now, after a merge.
    pub fn shows(&mut self, key: &str, merged: &[u8]) {
        if !self.holds(key, merged) {
            self.changed.insert(key.to_string());
        }
    }

    /// The window had edits in `mine` that are in no file yet, over versions with the line `made_of`, and `merged` is
    /// what it shows now. When the file `key` has that text already, no new version is written that would hold the
    /// edits, so the file has to name them: else somebody who has one of those versions takes it for the newer one.
    pub fn name_edits(&mut self, key: &str, made_of: &Line, mine: &[u8], merged: &[u8]) {
        if self.holds(key, merged) {
            if let Some(line) = line_of_edits(mine, made_of) {
                self.name(key, &line);
            }
        }
    }

    /// The app has taken the file `key` of the last scan or batch into its window.
    pub fn taken(&mut self, key: &str) {
        self.was.remove(key);
    }

    /// The app has not taken the file `key` of the last scan or batch into its window yet.
    #[must_use]
    pub fn is_open(&self, key: &str) -> bool {
        self.was.contains_key(key)
    }

    /// What the app shows of the file `key`.
    fn own(&self, key: &str) -> Option<Own<'_>> {
        self.seen.get(key).map(|file| Own::of(&file.version, &file.bytes, self.also.get(key)))
    }

    /// Whether the file `main` says that it was made from the file `other`.
    #[must_use]
    pub fn is_made_from(&self, main: &str, other: &str) -> bool {
        let version = |key: &str| self.seen.get(key).map(|s| &s.version);
        let is_absorbed = |other: &Version, main| self.absorbed.get(&other.id).is_some_and(|by| by.goes_on_in(main));
        matches!((version(main), version(other)), (Some(main), Some(other)) if other.is_before(main) || is_absorbed(other, main))
    }

    /// The copy `key` is one of a file that is somewhere else now, under `main`.
    pub fn follow(&mut self, key: &str, main: &str) {
        self.copies.insert(key.to_string(), main.to_string());
    }

    /// The record of the file `key` is not in the window any more: what was merged into it there, and is in no file
    /// yet, went with it.
    pub fn let_go(&mut self, key: &str) {
        self.also.remove(key);
        self.changed.remove(key);
        self.hand_out_again(key, true);
    }

    /// A version of a record that is not in the window arrived. What is shown from now on is not made of the file `key`,
    /// which the record had before it was deleted here or elsewhere.
    pub fn starts_anew(&mut self, key: &str) {
        self.let_go(key);
        self.deleted.remove(key);
        self.former.remove(key);
    }

    /// The version of the file `key` gave way. What only that one held is read again, as if it were new: the copies, and
    /// the other files of the record that were to go for it.
    fn give_way(&mut self, key: &str, version: &Version) {
        self.given.insert(version.id.clone());
        let file = self.seen.get(key).map(|file| &file.version);
        let also = self.also.get(key);
        let lost: Vec<String> = self
            .after
            .keys()
            .filter(|old| self.leads_to(old, key) && !self.is_open(old))
            .filter(|old| {
                self.seen.get(*old).is_some_and(|old| {
                    !file.is_some_and(|file| self.is_in(&old.version, file))
                        && !also.is_some_and(|line| line.holds(&old.version.line))
                })
            })
            .cloned()
            .collect();
        for old in lost {
            self.replace(&old, None);
        }
        self.hand_out_again(key, false);
    }

    /// The copies of the file `key` that it does not hold are read again by the next scan, as if they were new:
    /// what the app had merged of them is not in what it shows any more. `all`: also those it is still to name.
    fn hand_out_again(&mut self, key: &str, all: bool) {
        let file = self.seen.get(key).map(|file| &file.version);
        let also = self.also.get(key).filter(|_| !all);
        let lost: Vec<String> = self
            .copies
            .iter()
            // One of this very look is on its way to the window.
            .filter(|(copy, main)| *main == key && !self.is_open(copy))
            .filter(|(copy, _)| {
                self.seen.get(*copy).is_some_and(|copy| {
                    let copy = &copy.version;
                    !file.is_some_and(|file| copy.text == file.text || self.is_in(copy, file))
                        && !also.is_some_and(|line| line.holds(&copy.line))
                })
            })
            .map(|(copy, _)| copy.clone())
            .collect();
        for copy in lost {
            self.copies.remove(&copy);
            self.replace(&copy, None);
        }
    }

    /// The copies whose file is not there: each with the key that file had.
    #[must_use]
    pub fn lone_copies(&self) -> Vec<(String, String)> {
        let lone = |main: &String| !self.seen.contains_key(main) || self.missing.contains(main);
        self.copies.iter().filter(|(_, main)| lone(main)).map(|(copy, main)| (copy.clone(), main.clone())).collect()
    }

    /// The version `bytes` was merged into the record of the file `key` in the window: its next write
    /// says so.
    pub fn merged_in(&mut self, key: &str, bytes: &[u8]) {
        self.name(key, &lineage::version_of(bytes).line);
    }

    /// Whether the file `key` names every version that was merged into it here. If not it is written once more, with the
    /// same text: one of them may still come as a sync tool's copy, on another device too.
    #[must_use]
    pub fn says_all(&self, key: &str) -> bool {
        let file = self.seen.get(key).map(|file| &file.version.line);
        self.also.get(key).is_none_or(|also| file.is_some_and(|line| line.says(also)))
    }

    /// Whether the version `one` is in `file`.
    fn is_in(&self, one: &Version, file: &Version) -> bool {
        one.is_held_by(file) || self.absorbed.get(&one.id).is_some_and(|by| by.goes_on_in(file))
    }

    /// The record of the file `from` goes into the file `to`: what was merged into it in the window, and is in no
    /// file yet, goes along.
    pub fn pass_on(&mut self, from: &str, to: &str) {
        if from != to {
            if let Some(line) = self.also.remove(from) {
                self.name(to, &line);
            }
            if self.changed.remove(from) {
                self.changed.insert(to.to_string());
            }
        }
    }

    fn name(&mut self, key: &str, line: &Line) {
        let also = self.also.entry(key.to_string()).or_default();
        *also = also.join(line);
    }

    /// The file `key` was read for the first time by the last scan or batch: nothing was known of it before.
    #[must_use]
    pub fn is_new(&self, key: &str) -> bool {
        self.new.contains(key)
    }

    /// The last look found the file `key`, which it had not found before: it is new, or was deleted elsewhere
    /// and is back.
    #[must_use]
    pub fn turned_up(&self, key: &str) -> bool {
        self.new.contains(key) || self.back.contains(key)
    }

    /// The copies of the file `key` that hold nothing but what it holds, for whoever deletes it: a copy that is
    /// left says that somebody else may still write the file, which would come back.
    #[must_use]
    pub fn held_copies(&self, key: &str) -> Vec<String> {
        let Some(file) = self.seen.get(key) else {
            return Vec::new();
        };
        let held = |copy: &Seen| copy.version.text == file.version.text || self.is_in(&copy.version, &file.version);
        self.copies
            .iter()
            .filter(|(copy, main)| *main == key && self.seen.get(*copy).is_some_and(held))
            .map(|(copy, _)| copy.clone())
            .collect()
    }

    /// A sync tool's copy of the file `key` is there.
    #[must_use]
    pub fn has_copy(&self, key: &str) -> bool {
        self.copies.iter().any(|(copy, main)| main == key && self.seen.contains_key(copy) && !self.is_missing(copy))
    }

    /// The copies that can go: the file each is a copy of is there and says that it was made from it.
    #[must_use]
    pub fn finished_copies(&self) -> Vec<String> {
        self.copies
            .iter()
            .filter(|(copy, main)| {
                !self.is_missing(copy)
                    && !self.is_missing(main)
                    && match (self.seen.get(*copy), self.seen.get(*main)) {
                        (Some(copy), Some(main)) => self.is_in(&copy.version, &main.version),
                        _ => false,
                    }
            })
            .map(|(copy, _)| copy.clone())
            .collect()
    }

    /// The files that hold a copy without saying so (two devices merged the same versions, or the tool put
    /// a version in place that has the same text): each has to be written once more, as the app shows it,
    /// and the copy can go then. A copy is handed out once for each version of its file. `ours` says which files the
    /// caller writes.
    pub fn silent(&mut self, ours: impl Fn(&str) -> bool) -> Vec<String> {
        let mut out = Vec::new();
        for (copy, main) in &self.copies {
            let (Some(theirs), Some(own)) = (self.seen.get(copy), self.seen.get(main)) else {
                continue;
            };
            let there = !self.missing.contains(copy) && !self.missing.contains(main);
            // The same version: the other one, for which the tool made the copy, may still come.
            let open = theirs.version.id != own.version.id && !self.is_in(&theirs.version, &own.version);
            let in_window = theirs.version.text == own.version.text
                || self.also.get(main).is_some_and(|line| line.holds(&theirs.version.line));
            let named = self.named.get(main).is_some_and(|copies| copies.contains(&theirs.version.id));
            if there && open && in_window && !named && ours(main) {
                out.push((theirs.version.clone(), main.clone()));
            }
        }
        let mut files = Vec::new();
        for (version, main) in out {
            self.name(&main, &version.line);
            self.named.entry(main.clone()).or_default().insert(version.id);
            files.push(main);
        }
        files.sort();
        files.dedup();
        files
    }

    /// The copies of `key` that are its version `version`: the tool put that one aside. (A copy with the same text and
    /// another line is another version: somebody took an edit back.)
    fn aside(&self, key: &str, version: &Version) -> Vec<Version> {
        self.copies
            .iter()
            .filter(|(_, main)| *main == key)
            .filter_map(|(copy, _)| self.seen.get(copy))
            .filter(|copy| copy.version.id == version.id)
            .map(|copy| copy.version.clone())
            .collect()
    }

    /// Whether the file `old` moved to `new`, in however many steps.
    fn leads_to(&self, old: &str, new: &str) -> bool {
        let mut at = old;
        for _ in 0..MOVES {
            match self.after.get(at) {
                Some(next) if next == new => return true,
                Some(next) => at = next,
                None => return false,
            }
        }
        false
    }

    /// `batch`, just taken from `queue`, with what each write replaces; `tracked` says which keys are
    /// merged.
    #[must_use]
    pub fn checked(&self, batch: Vec<Write>, queue: &WriteQueue, tracked: fn(&str) -> bool) -> Vec<Checked> {
        let puts: BTreeSet<String> = batch
            .iter()
            .filter(|w| matches!(w, Write::Put { .. }))
            .map(|w| w.key().to_string())
            .collect();
        let waiting = |key: &str| matches!(queue.waiting(key), Some(Write::Put { .. }));
        // The write a delete follows: a file that moved twice before its first move was written is only
        // at its last place.
        let last = |old: &String| {
            let mut first = self.after.get(old)?;
            for _ in 0..MOVES {
                if puts.contains(first) || waiting(first) {
                    break;
                }
                match self.after.get(first) {
                    Some(next) if next != old => first = next,
                    _ => break,
                }
            }
            Some(first.clone())
        };
        batch
            .into_iter()
            .map(|write| {
                let key = write.key().to_string();
                let seen = self.seen.get(&key);
                let base = match (tracked(&key), seen) {
                    (false, _) => Base::Untracked,
                    (true, None) => Base::Absent,
                    (true, Some(seen)) => Base::Bytes(seen.bytes.clone()),
                };
                let mut also = self.also.get(&key).cloned().unwrap_or_default();
                let mut after = Vec::new();
                let mut holder = None;
                let mut sources = Files::new();
                match &write {
                    Write::Delete { key } => {
                        let stays = last(key);
                        let goes_for = self.held.get(key).and_then(|main| match main {
                            Some(main) => Some((main.clone(), false)),
                            None => stays.clone().map(|key| (key, true)),
                        });
                        let id = seen.map(|file| file.version.id.clone());
                        let absorbed = id.and_then(|id| Some((id.clone(), self.absorbed.get(&id)?.clone())));
                        holder = goes_for.map(|(key, newer)| Holder { key, newer, absorbed });
                        after.extend(stays);
                    }
                    Write::Put { .. } => {
                        let former = |key: &str| self.former.get(key).map(|f| Seen::new(f.clone(), Stamp::default()));
                        for old in self.after.keys().filter(|old| **old != key && self.leads_to(old, &key)) {
                            // Its file, or the one it was before somebody deleted it elsewhere.
                            if let Some(source) = self.seen.get(old).cloned().or_else(|| former(old)) {
                                also = also.join(&source.version.line);
                                sources.insert(old.clone(), source);
                            }
                        }
                        if seen.is_none() {
                            // Deleted here and taken back, or deleted elsewhere and edited here.
                            if let Some(before) = self.deleted.get(&key).cloned().or_else(|| former(&key)) {
                                also = also.join(&before.version.line);
                                sources.insert(key.clone(), before);
                            }
                        }
                        let first = self.first.get(&key).into_iter().flatten();
                        after.extend(first.filter(|other| puts.contains(*other) || waiting(other)).cloned());
                    }
                }
                let damaged = self
                    .stuck
                    .get(&key)
                    .filter(|(_, since)| since.elapsed() >= PATIENCE)
                    .map(|(bytes, _)| bytes.clone());
                let folder = folder_of(&key).unwrap_or_default().to_string();
                Checked {
                    // The content of the deleted file is on the drive nowhere else until then.
                    waits: after.iter().any(|first| !puts.contains(first) && waiting(first)),
                    aside: seen.is_some_and(|s| !self.aside(&key, &s.version).is_empty()),
                    company: !folder.is_empty()
                        && self
                            .seen
                            .range(folder.clone()..)
                            .take_while(|(k, _)| k.starts_with(&folder))
                            .any(|(k, _)| *k != key && !self.is_missing(k)),
                    write,
                    base,
                    after,
                    holder,
                    sources,
                    damaged,
                    changed: self.changed.contains(&key),
                    also,
                    chain: self.chains.get(&key).cloned().unwrap_or_default().of_window(self.window.0),
                    past: Arc::clone(&self.past),
                }
            })
            .collect()
    }

    /// Another scan or batch is taken in.
    fn start(&mut self) {
        self.new.clear();
        for key in std::mem::take(&mut self.back) {
            // Its file is there again.
            self.former.remove(&key);
        }
        self.was.clear();
    }

    /// Takes in what a batch did; the changes are the files that are not as the app sent them.
    pub fn landed(&mut self, saved: &Saved, kind: impl Fn(&str, &[u8]) -> Kind) -> Vec<Change> {
        let mut out = Vec::new();
        self.start();
        for l in &saved.landed {
            if !l.tracked {
                continue;
            }
            if l.sent.is_none() && l.now.is_some() && !self.seen.contains_key(&l.key) {
                // Kept from its delete, and read for the first time.
                self.new.insert(l.key.clone());
            }
            self.stuck.remove(&l.key);
            self.missing.remove(&l.key);
            for met in &l.met {
                Arc::make_mut(&mut self.past).push(lineage::version_of(met), met.clone());
            }
            // What the app shows, before the names go that are written now.
            let copy_of = match l.now.as_ref().map(|bytes| kind(&l.key, bytes)) {
                Some(Kind::CopyOf(main)) => {
                    self.copies.insert(l.key.clone(), main.clone());
                    Some(main)
                }
                _ => self.copies.get(&l.key).cloned(),
            };
            let mut deleted_by_somebody = false;
            if l.sent.is_some() {
                self.deleted.remove(&l.key);
                self.first.remove(&l.key);
                self.first.values_mut().for_each(|others| {
                    others.remove(&l.key);
                });
            } else {
                // Only now: a file that moved while an edit of it was written is still to go.
                self.after.remove(&l.key);
                deleted_by_somebody = self.held.remove(&l.key).is_none() && copy_of.is_none();
            }
            if let Some(chain) = &l.chain {
                self.chains.insert(l.key.clone(), chain.clone());
            }
            let known = l.now.as_ref().is_none_or(|bytes| kind(&l.key, bytes) != Kind::Unreadable);
            if (l.other || l.unsure) && known {
                let now = l.now.as_deref().unwrap_or_default();
                let version = lineage::version_of(now);
                let against = match (&l.sent, &copy_of) {
                    (Some(sent), _) if l.unsure => Against::Unsure(Some(sent.clone())),
                    (Some(sent), _) => Against::Base(sent.clone()),
                    // Kept from its delete: a copy is one of its file, not of itself.
                    (None, Some(main)) => self.against_copy(&version, self.own(main).as_ref()),
                    (None, None) => {
                        against(&version, self.own(&l.key).as_ref(), &self.past, &self.seen, Place::Over)
                    }
                };
                if l.now.is_some() {
                    self.was.insert(l.key.clone(), self.seen.get(&l.key).cloned());
                    out.push(Change { saved: l.sent.is_some(), ..Change::of(&l.key, now, against, copy_of) });
                }
            }
            if l.made_again {
                if let Some(seen) = self.seen.get(&l.key) {
                    self.former.insert(l.key.clone(), seen.bytes.clone());
                }
            }
            // What the app cannot read is not known to it: the next write meets it as a stranger's.
            let new = l.now.as_ref().filter(|_| known).map(|bytes| Seen::new(bytes.clone(), l.stamp.clone()));
            if new.is_none() {
                self.copies.remove(&l.key);
                if let Some(before) = self.seen.get(&l.key).filter(|_| deleted_by_somebody) {
                    self.deleted.insert(l.key.clone(), before.clone());
                }
            }
            let gave = self.seen.get(&l.key).filter(|_| l.gave_way).map(|file| file.version.clone());
            self.replace(&l.key, new);
            self.absorb(l);
            // What was named meanwhile (the record moved here while this was written) is named by the next write.
            if deleted_by_somebody || l.sent.is_some() && self.says_all(&l.key) {
                self.also.remove(&l.key);
                self.changed.remove(&l.key);
            }
            if let Some(gave) = gave {
                self.give_way(&l.key, &gave);
            } else if deleted_by_somebody || l.sent.is_some() {
                self.hand_out_again(&l.key, deleted_by_somebody);
            }
        }
        for (write, _) in &saved.failed {
            // It may be on the disk all the same: its event is never given to another text.
            self.chains.remove(write.key());
        }
        for (key, bytes) in &saved.unsettled {
            let entry = self.stuck.entry(key.clone()).or_insert_with(|| (bytes.clone(), Instant::now()));
            if entry.0 != *bytes {
                *entry = (bytes.clone(), Instant::now());
            }
        }
        // What a save merged already comes first: the others are merged against what it wrote.
        out.sort_by_key(|change| !change.saved);
        out
    }

    /// What the write `l` has put into its file, and the line there has left out.
    fn absorb(&mut self, l: &Landed) {
        let Some(file) = self.seen.get(&l.key).filter(|_| l.sent.is_some()).map(|file| file.version.clone()) else {
            return;
        };
        // Another file of the record goes only for a new version ([`Holder::newer`]).
        let others = self.after.keys().filter(|old| l.chain.is_some() && self.leads_to(old, &l.key));
        let copies = self.copies.iter().filter(|(_, main)| **main == l.key).map(|(copy, _)| copy);
        let absorbed: Vec<String> = copies
            .chain(others)
            .filter_map(|key| self.seen.get(key))
            .filter(|one| l.also.holds(&one.version.line) && !one.version.is_held_by(&file))
            .map(|one| one.version.id.clone())
            .collect();
        for id in absorbed {
            self.absorbed.insert(id, file.clone());
        }
        // The files that are gone need no writing of this one any more.
        let is_done = |old: &String| !self.seen.contains_key(old) && self.leads_to(old, &l.key);
        let done: Vec<String> = self.after.keys().filter(|old| is_done(old)).cloned().collect();
        for old in done {
            self.after.remove(&old);
        }
    }

    /// Takes in a scan: the files whose text changed, then a sync tool's copies, then the files that are
    /// gone for good. `kind` says what a file is to the app: one it cannot read is not known, so that a
    /// save still sees it.
    pub fn take(&mut self, scan: Scan, kind: impl Fn(&str, &[u8]) -> Kind) -> Vec<Change> {
        let mut out = Vec::new();
        self.unread.clear();
        self.start();
        let mut files = Vec::new();
        let mut copies = Vec::new();
        for file in scan.files {
            self.missing.remove(&file.key);
            match kind(&file.key, &file.bytes) {
                Kind::Unreadable => {
                    self.unread.push(file.key);
                    continue;
                }
                Kind::File => files.push(file),
                // Into the books first: a copy tells what the file in its place was not made from.
                Kind::CopyOf(main) => {
                    self.stuck.remove(&file.key);
                    let new = Seen::new(file.bytes, file.stamp);
                    if self.seen.get(&file.key).is_none_or(|old| old.version != new.version) {
                        copies.push((file.key.clone(), main.clone()));
                    }
                    self.copies.insert(file.key.clone(), main);
                    self.seen.insert(file.key, new);
                }
            }
        }
        for Found { key, bytes, stamp } in files {
            self.stuck.remove(&key);
            let new = Seen::new(bytes, stamp);
            let Some(before) = self.seen.get(&key).cloned() else {
                // Back after it was deleted elsewhere: the app's version was made from the one before.
                let base = match self.former.get(&key).cloned() {
                    Some(former) => {
                        self.back.insert(key.clone());
                        self.against(&new.bytes, &key, &former)
                    }
                    None => {
                        self.new.insert(key.clone());
                        Against::Unsure(None)
                    }
                };
                out.push(Change::of(&key, &new.bytes, base, None));
                self.was.insert(key.clone(), None);
                self.replace(&key, Some(new));
                continue;
            };
            let mut gave_way = false;
            if before.version.text != new.version.text || self.own(&key).is_some_and(|own| !own.has_text_of(&new.version)) {
                let aside = self.aside(&key, &before.version);
                let place = self.place_of(&key, &before.version);
                let base = against(&new.version, self.own(&key).as_ref(), &self.past, &self.seen, place);
                for copy in &aside {
                    self.name(&key, &copy.line);
                }
                gave_way = gives_way(&new.version, &before.version, &before.bytes, &base);
                self.was.insert(key.clone(), Some(before.clone()));
                out.push(Change::of(&key, &new.bytes, base, None));
            }
            // What the app shows was made from the version before too.
            if !gave_way && !before.version.is_before(&new.version) && before.version.id != new.version.id {
                self.name(&key, &before.version.line);
            }
            self.replace(&key, Some(new));
            if gave_way {
                self.give_way(&key, &before.version);
            }
        }
        // The app merges one after the other: what it shows holds the ones before, and an older copy comes before
        // the one that was made from it.
        copies.sort_by_key(|(key, _)| self.seen.get(key).map(|copy| (copy.version.at(), copy.version.id.clone())));
        let mut merged: BTreeMap<String, Line> = BTreeMap::new();
        for (key, main) in copies {
            let Some(copy) = self.seen.get(&key) else {
                continue;
            };
            let before = merged.entry(main.clone()).or_default();
            let base = match self.own(&main) {
                None => Against::Unsure(None),
                Some(mut own) => {
                    own.line = own.line.join(before);
                    self.against_copy(&copy.version, Some(&own))
                }
            };
            *before = before.join(&copy.version.line);
            out.push(Change::of(&key, &copy.bytes, base, Some(main)));
            self.was.insert(key, None);
        }
        let missing: BTreeSet<String> = scan.gone.into_iter().collect();
        for key in &missing {
            if !self.missing.contains(key) {
                continue;
            }
            out.extend(self.forget(key));
        }
        self.missing = missing.into_iter().filter(|key| self.seen.contains_key(key)).collect();
        out
    }

    /// The file `key` is gone for good; what that means for the app (nothing for a sync tool's copy).
    fn forget(&mut self, key: &str) -> Option<Change> {
        let bytes = self.bytes(key)?.to_vec();
        self.replace(key, None);
        if self.copies.remove(key).is_some() {
            return None;
        }
        self.former.insert(key.to_string(), bytes.clone());
        Some(Change {
            key: key.to_string(),
            base: Some(bytes),
            now: None,
            old: false,
            copy_of: None,
            unsure: false,
            saved: false,
        })
    }

    /// This program deleted the files `keys` itself, past the queue (the undo of an import): they are gone at once. A scan could not say
    /// so when the folder is empty now: it takes that for a disk that is not there, and every save after it is refused.
    pub fn removed(&mut self, keys: &[String]) -> Vec<Change> {
        keys.iter()
            .filter_map(|key| {
                self.missing.remove(key);
                self.forget(key)
            })
            .collect()
    }

    /// A file was not there at the last look: another scan says whether it is gone.
    #[must_use]
    pub fn look_again(&self) -> bool {
        !self.missing.is_empty()
    }
}

/// The folder at the top of `key`, with its slash.
fn folder_of(key: &str) -> Option<&str> {
    key.find('/').map(|at| &key[..=at])
}

/// Reads every file under `prefixes` that is not as `seen` says; `reads` says which files the app
/// reads, the others are only listed.
///
/// # Errors
///
/// The folder cannot be listed, or it is empty where files were (a disk that is not there): nothing is
/// taken for deleted then.
pub fn scan(
    drive: &dyn Drive,
    prefixes: &[&str],
    reads: fn(&str) -> bool,
    seen: &HashMap<String, Stamp>,
) -> Result<Scan, String> {
    let mut out = Scan::default();
    let mut there: BTreeSet<String> = BTreeSet::new();
    let mut any = false;
    for prefix in prefixes {
        for info in ops::list_all(drive, prefix).map_err(|e| e.to_string())? {
            any = true;
            if !reads(&info.key) {
                out.others.push((info.key, info.size));
                continue;
            }
            there.insert(info.key.clone());
            if seen.get(&info.key).is_some_and(|stamp| stamp.is_still(&info)) {
                continue;
            }
            // The stamp is the listing's, from before the read: a file written meanwhile differs again.
            let stamp = Stamp::of(&info, now_unix());
            match drive.get(&info.key) {
                Ok(bytes) => out.files.push(Found {
                    key: info.key,
                    bytes,
                    stamp,
                }),
                Err(DriveError::NotFound { .. }) => {
                    there.remove(&info.key);
                }
                Err(e) => out.errors.push((info.key, e.to_string())),
            }
        }
    }
    if !any && !seen.is_empty() {
        return Err(String::from(AWAY));
    }
    let listed = |key: &str| prefixes.iter().any(|p| key.starts_with(p));
    out.gone = seen.keys().filter(|key| listed(key) && !there.contains(*key)).cloned().collect();
    out.gone.sort();
    Ok(out)
}

/// What a write says when its folder is a disk that is not there.
const AWAY: &str = "the folder is empty or not there";

/// What a write did.
struct Done {
    now: Option<Vec<u8>>,
    other: bool,
    made_again: bool,
    /// What this window wrote, when it did.
    chain: Option<Chain>,
    unsure: bool,
    met: Vec<Vec<u8>>,
    gave_way: bool,
}

impl Done {
    /// The file is `now`, and nothing was written.
    fn left(now: Option<Vec<u8>>) -> Done {
        Done { other: now.is_some(), now, made_again: false, chain: None, unsure: false, met: Vec::new(), gave_way: false }
    }
}

/// Why a write did not land.
enum Stop {
    Failed(String),
    /// The file's bytes, which are no version of it.
    Unsettled(Vec<u8>),
}

impl From<DriveError> for Stop {
    fn from(e: DriveError) -> Stop {
        Stop::Failed(e.to_string())
    }
}

/// Runs a batch in order, each write against the file as it is now (see the module).
#[must_use]
pub fn save(drive: &dyn Drive, batch: Vec<Checked>, merge: MergeFn) -> Saved {
    let mut out = Saved::default();
    // An empty folder where files were is a disk that is not there (its mount point is): written to, it
    // would hold the edit and hide it when the disk is back.
    let mut away: BTreeSet<String> = BTreeSet::new();
    let folders: BTreeSet<&str> = batch.iter().filter(|c| c.company).filter_map(|c| folder_of(c.write.key())).collect();
    for folder in folders {
        let page = drive.list(&ListRequest::recursive(folder).with_max_keys(1));
        if page.is_ok_and(|page| page.objects.is_empty() && page.folders.is_empty()) {
            away.insert(folder.to_string());
        }
    }
    // A delete that waits for a write goes after it, wherever it stands in the batch.
    let (now, mut later): (Vec<Checked>, Vec<Checked>) = batch.into_iter().partition(|c| c.after.is_empty());
    later.sort_by_key(|c| matches!(c.write, Write::Delete { .. }));
    for item in now.into_iter().chain(later) {
        let key = item.write.key().to_string();
        if item.company && folder_of(&key).is_some_and(|folder| away.contains(folder)) {
            out.failed.push((item.write, String::from(AWAY)));
            continue;
        }
        let failed = |first: &String| out.failed.iter().any(|(w, _)| matches!(w, Write::Put { key, .. } if key == first));
        if let Some(first) = item.after.iter().find(|first| item.waits || failed(first)) {
            let why = format!("{first} is not written yet");
            out.failed.push((item.write, why));
            continue;
        }
        let tracked = item.base != Base::Untracked;
        let result = match &item.write {
            Write::Put { bytes, .. } => put(drive, &key, bytes, &item, merge, &mut out.copies),
            Write::Delete { .. } => delete(drive, &key, &item),
        };
        match result {
            Ok(Done { now, other, made_again, chain, unsure, met, gave_way }) => {
                let stamp = match (&now, tracked) {
                    // Read again by the next scan when it was written just now, so a coarse date is no harm.
                    (Some(_), true) => drive.head(&key).map(|i| list_stamp(&i)).unwrap_or_default(),
                    _ => Stamp::default(),
                };
                out.landed.push(Landed {
                    key,
                    sent: match item.write {
                        Write::Put { bytes, .. } => Some(bytes),
                        Write::Delete { .. } => None,
                    },
                    now,
                    other,
                    stamp,
                    tracked,
                    made_again,
                    chain,
                    unsure,
                    met,
                    gave_way,
                    also: item.also,
                });
            }
            Err(Stop::Failed(why)) => out.failed.push((item.write, why)),
            Err(Stop::Unsettled(bytes)) => {
                out.unsettled.push((key.clone(), bytes));
                out.failed.push((item.write, format!("{key} is being written by another program")));
            }
        }
    }
    out
}

/// A stamp of a file just written: a listing has no tag, so it carries none, and the next scan reads
/// the file once more.
fn list_stamp(info: &ObjectInfo) -> Stamp {
    Stamp {
        size: info.size,
        modified: info.modified,
        etag: None,
        fresh: true,
    }
}

/// The file `key` now, with the tag of the version that was read.
fn look(drive: &dyn Drive, key: &str) -> Result<Option<(Vec<u8>, Option<String>)>, DriveError> {
    // The tag first: a file replaced between the two has another one, and the write starts over.
    let info = match drive.head(key) {
        Ok(info) => info,
        Err(DriveError::NotFound { .. }) => return Ok(None),
        Err(e) => return Err(e),
    };
    match drive.get(key) {
        Ok(bytes) => Ok(Some((bytes, info.etag))),
        Err(DriveError::NotFound { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Writes `bytes` to `key` while it is still the version `at` (`None`: no file). `false`: it is not.
fn put_over(
    drive: &dyn Drive,
    key: &str,
    bytes: &[u8],
    at: Option<&Option<String>>,
) -> Result<bool, DriveError> {
    let condition = match at {
        None => Precondition::Absent,
        Some(Some(tag)) => Precondition::Matches(tag.clone()),
        // A drive that tells no tag cannot be asked.
        Some(None) => return drive.put(key, bytes).map(|()| true),
    };
    match drive.put_if(key, bytes, &condition) {
        Ok(_) => Ok(true),
        Err(DriveError::Conflict { .. } | DriveError::NotFound { .. }) => Ok(false),
        Err(DriveError::Unsupported(_)) => drive.put(key, bytes).map(|()| true),
        Err(e) => Err(e),
    }
}

/// Writes a file that must not replace another one: the same bytes there already are fine, others
/// make the name one longer (`scan (2).pdf`). Returns the key it has.
///
/// # Errors
///
/// The drive's, or a hundred files have the name already.
pub fn put_beside(drive: &dyn Drive, key: &str, bytes: &[u8]) -> Result<String, DriveError> {
    let (stem, suffix) = match key.rfind('.') {
        Some(dot) if !key[dot..].contains('/') => key.split_at(dot),
        _ => (key, ""),
    };
    let mut name = key.to_string();
    for n in 2..100 {
        match look(drive, &name)? {
            Some((there, _)) if there == bytes => return Ok(name),
            None if put_over(drive, &name, bytes, None)? => return Ok(name),
            _ => name = format!("{stem} ({n}){suffix}"),
        }
    }
    Err(DriveError::Conflict { key: key.to_string() })
}

/// The name damaged bytes of `key` are put aside under: the same for the same bytes.
fn damaged_key(key: &str, bytes: &[u8]) -> String {
    let hash = sha256_hex(bytes);
    format!("{key}.damaged-{}", hash.get(..8).unwrap_or_default())
}

fn put(
    drive: &dyn Drive,
    key: &str,
    mine: &[u8],
    item: &Checked,
    merge: MergeFn,
    copies: &mut Vec<String>,
) -> Result<Done, Stop> {
    let done = |now: Vec<u8>, other: bool, made_again: bool, chain: Option<Chain>| Done {
        now: Some(now),
        other,
        made_again,
        chain,
        unsure: false,
        met: Vec::new(),
        gave_way: false,
    };
    let base = match &item.base {
        Base::Untracked => {
            drive.put(key, mine)?;
            return Ok(done(mine.to_vec(), false, false, None));
        }
        Base::Absent => None,
        Base::Bytes(bytes) => Some(bytes.as_slice()),
    };
    // What the app's version was made from: its file, or the newest of those it had before it moved here.
    let newest = item.sources.values().max_by_key(|file| (file.version.at(), &file.version.id));
    let known = base.or(newest.map(|file| file.bytes.as_slice())).map(|bytes| (lineage::version_of(bytes), bytes));
    let my_line = known.as_ref().map(|(v, _)| v.line.clone()).unwrap_or_default();
    let my_text = lineage::version_of(mine).text;
    let own = known.as_ref().map(|(version, bytes)| Own::of(version, bytes, Some(&item.also)));
    let mut found: Vec<Vec<u8>> = Vec::new();
    let mut looks = 0;
    for _ in 0..ROUNDS {
        let there = look(drive, key)?;
        let Some((theirs, tag)) = &there else {
            // Deleted elsewhere, edited here: the edit stays.
            let (bytes, chain) = lineage::made_in(mine, &my_line.join(&item.also), &item.chain);
            if put_over(drive, key, &bytes, None)? {
                return Ok(done(bytes, false, base.is_some(), Some(chain)));
            }
            continue;
        };
        let version = lineage::version_of(theirs);
        // A file that moved here meets one it has never seen.
        let place = match (item.aside, base) {
            (true, _) => Place::Copied,
            (false, Some(_)) => Place::Over,
            (false, None) => Place::Beside,
        };
        let met = against(&version, own.as_ref(), &item.past, &item.sources, place);
        let gives_way = known.as_ref().is_some_and(|(v, bytes)| gives_way(&version, v, bytes, &met));
        let line = if gives_way { version.line.clone() } else { version.line.join(&my_line) };
        let mut line = line.join(&item.also);
        // Nobody changed it since, or the same was done.
        let is_base = |base: &[u8]| lineage::version_of(base).text == version.text;
        let is_done = met == Against::Nothing || my_text == version.text || matches!(&met, Against::Base(b) if is_base(b));
        let merged = if is_done { Merged::One(mine.to_vec()) } else { merge(key, met.base(), mine, theirs) };
        if known.as_ref().is_none_or(|(v, _)| v.id != version.id) && !found.contains(theirs) {
            // A base of later merges.
            found.push(theirs.clone());
        }
        let text = match merged {
            Merged::One(text) => text,
            // The version that lost first: a crash after it leaves one too many, not one too few.
            Merged::Two { bytes, other_key, other } => {
                let other = lineage::made_from(&other, &version.line);
                copies.push(put_beside(drive, &other_key, &other)?);
                bytes
            }
            Merged::Refused(why) => return Err(Stop::Failed(why)),
            Merged::Unreadable if item.damaged.as_ref() == Some(theirs) => {
                copies.push(put_beside(drive, &damaged_key(key, theirs), theirs)?);
                mine.to_vec()
            }
            Merged::Unreadable => {
                looks += 1;
                if looks >= LOOKS {
                    return Err(Stop::Unsettled(theirs.clone()));
                }
                std::thread::sleep(LOOK_WAIT);
                continue;
            }
        };
        let new_text = lineage::version_of(&text).text;
        let other = new_text != my_text;
        let as_there = new_text == version.text;
        if as_there && !gives_way && known.as_ref().is_some_and(|(v, _)| item.changed || v.text != my_text) {
            // No new version that would hold the edits: they are named by themselves ([`Known::name_edits`]).
            if let Some(edits) = line_of_edits(mine, &my_line.join(&item.also)) {
                line = line.join(&edits);
            }
        }
        let is_over = |line: &Line| item.sources.values().all(|old| {
            let old = &old.version.line;
            line.holds(old) && !old.holds(line)
        });
        let unsure = met.is_unsure() && !is_done;
        // It says all that is in it: also what the app's version was made from, which may still come as a copy.
        if as_there && version.line.says(&line) && is_over(&version.line) {
            return Ok(Done { unsure, met: found, gave_way: gives_way, ..done(theirs.clone(), other, false, None) });
        }
        // The text that is there, with one more version it holds: no new one, so that two devices write the
        // same file.
        let named = lineage::with_line(&text, &line);
        let (bytes, chain) = if as_there && version.says && is_over(&lineage::version_of(&named).line) {
            (named, None)
        } else {
            let (bytes, chain) = lineage::made_in(&text, &line, &item.chain);
            (bytes, Some(chain))
        };
        if put_over(drive, key, &bytes, Some(tag))? {
            return Ok(Done { unsure, met: found, gave_way: gives_way, ..done(bytes, other, false, chain) });
        }
    }
    Err(Stop::Failed(format!("{key} keeps changing")))
}

fn delete(drive: &dyn Drive, key: &str, item: &Checked) -> Result<Done, Stop> {
    let gone = Done::left(None);
    if item.base == Base::Untracked {
        drive.delete(key)?;
        return Ok(gone);
    }
    let known = match &item.base {
        Base::Bytes(bytes) => Some(lineage::version_of(bytes)),
        _ => None,
    };
    for _ in 0..ROUNDS {
        let Some((theirs, tag)) = look(drive, key)? else {
            return Ok(gone);
        };
        let version = lineage::version_of(&theirs);
        let seen = known
            .as_ref()
            .is_some_and(|v| matches!(lineage::relate(&version, v), Relation::Same | Relation::Older));
        if !seen {
            // Edited elsewhere since: the edit stays.
            return Ok(Done::left(Some(theirs)));
        }
        if let Some(holder) = &item.holder {
            if !holder.holds(drive, &version)? {
                // The file that stays is not there, or is another version since: this one stays too, and the app
                // looks at both again.
                return Ok(Done::left(Some(theirs)));
            }
        }
        let Some(tag) = tag else {
            drive.delete(key)?;
            return Ok(gone);
        };
        match drive.delete_many(&[BatchDelete::new(key).of_version(&tag)]).pop() {
            Some(Err(DriveError::Conflict { .. })) => {}
            Some(Err(DriveError::NotFound { .. }) | Ok(())) => return Ok(gone),
            Some(Err(DriveError::Unsupported(_))) | None => {
                drive.delete(key)?;
                return Ok(gone);
            }
            Some(Err(e)) => return Err(e.into()),
        }
    }
    Err(Stop::Failed(format!("{key} keeps changing")))
}

/// Whether `name` (a file name without its folder) is a copy a sync tool made of the file `stem` +
/// `suffix` when two devices wrote it: `<stem> (Ann's conflicted copy 2026-12-21).json`,
/// `<stem> (conflict laptop 2026-12-21).json`, `<stem>.sync-conflict-20261221-101112-ABC.json`,
/// `<stem>-LAPTOP.json`, `<stem> (1).json`, `<stem> 2.json`. The stems here are ids, so whatever
/// follows one is no part of a name somebody chose; the caller checks that the file holds that id.
#[must_use]
pub fn is_copy_name(name: &str, stem: &str, suffix: &str) -> bool {
    name.strip_suffix(suffix)
        .and_then(|rest| rest.strip_prefix(stem))
        .is_some_and(|rest| rest.starts_with([' ', '-', '_', '.', '(', '~']))
}

/// The id of a file made from others: the same parts give the same id on every device (a version 4
/// UUID in form).
#[must_use]
pub fn derived_id(parts: &[&[u8]]) -> String {
    let mut all = Vec::new();
    for part in parts {
        all.extend_from_slice(&(part.len() as u64).to_le_bytes());
        all.extend_from_slice(part);
    }
    let hash = sha256_hex(&all);
    let word = |at: usize| u64::from_str_radix(hash.get(at..at + 16).unwrap_or_default(), 16).unwrap_or_default();
    azul_storage::ids::uuid_from_words(word(0), word(16))
}

#[cfg(test)]
#[path = "shared_files_test.rs"]
mod shared_files_test;

#[cfg(test)]
#[path = "rough_test.rs"]
pub(crate) mod rough;

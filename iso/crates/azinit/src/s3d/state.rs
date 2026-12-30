//! The node's own state files and the directory that holds them (ARCH27 RF3; K1-2, K4-12).
//!
//! The state home is the disk that holds the node's metadata ([`super::state_home`]): the SSD, or
//! the data disk whose `meta/` is the group's (R01). Every file of node state kept there is a
//! [`StateFile`] of the registry, and the only way to a path in the home is
//! [`StateHome::file`]: a file kept there is carried when the home moves (R01's SSD, `node replace
//! --meta-disk`, an SSD that did not mount and came back), never left behind.
//!
//! Each home carries a marker ([`MARKER`]) with the time it became the node's home and how many
//! times the home had moved by then. At start [`settle`] takes the set of the newest home the
//! disks show, as a whole, and moves it: the copies left behind are removed, so the events a
//! previous home did not send are not sent again at every start, and an older set never wins over
//! a newer one (K4-12). Which home is newer is decided by the move counter, which every disk the
//! node sees keeps ([`MOVES_FILE`]), and only then by the clock: a clock that stepped back (a bad
//! RTC at the boot the SSD was missing) must not hand the win to the older set (REVIEW28 B1-13).
//! The node's memory of signed rows (the sticky file, the generations and map keys it trusted, the
//! newest map) is merged over every copy ([`Carry::Merge`]): a set that wins whole must not drop
//! what an older copy remembered. Only the release floor stays everywhere: every copy counts and
//! the highest wins ([`super::raise_floor_from`]).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::util::durable::DurableFile;

/// The marker of a state home: when it became the node's home.
pub const MARKER: &str = "state-home.json";

/// The highest move counter the node has seen, kept on the home and on every other data disk it
/// sees at a start: `{"moves": N}`. A marker lives only in the home (a copy on another disk would
/// claim a set that was moved away), so a boot that runs without the SSD cannot read the SSD's
/// marker; it reads this file on the data disks, written while the SSD was the home, and counts on
/// from there. Not a registry file: it is the marker's own, the highest wins, and no start
/// carries or removes it.
pub const MOVES_FILE: &str = "state-home-moves.json";

/// The largest state file carried over (the control cache is the big one).
const CARRY_MAX: u64 = 256 << 20;

/// How a start carries a file when the home moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Carry {
    /// With the newest home's set, and away from where it was: a copy left behind would be acted
    /// on again (the unsent events), or win when the home flips back.
    Move,
    /// Every copy counts and the highest wins: copied when the home lacks one, the copies stay.
    Highest,
    /// A memory that only grows (signed rows seen, the newest map epoch, the keys and generations
    /// trusted): on a home move the newest home's copy and every other copy are merged into the
    /// home's file ([`StateFile::merge`]) before any copy is replaced or removed; the other
    /// disks' copies are removed afterwards, as `Move`'s are. A home that flipped to a disk
    /// that relearned from Turso and flipped back must not replace the SSD's memory with it: a
    /// Turso restored from an old export would then be believed (REVIEW28 B1-1).
    Merge,
}

/// The registry is one table (`registry!` below): each row a file of the node's state, its name
/// in the home (the owning module's constant) and how a start carries it. [`StateFile`],
/// [`StateFile::ALL`], [`StateFile::name`] and [`StateFile::carry`] are all made from the rows, so
/// no list can leave a file out and no file gets its kind by default (ARCH27 RF12: STATE_FILES and
/// its kind were kept by hand).
macro_rules! registry {
    ($($(#[$doc:meta])* $file:ident => $name:expr, $carry:ident;)*) => {
        /// One file of the node's state in its home.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        pub enum StateFile {
            $($(#[$doc])* $file,)*
        }

        impl StateFile {
            /// The registry: every file of the node's state in its home, in the table's order.
            pub const ALL: [StateFile; [$(stringify!($file)),*].len()] = [$(StateFile::$file),*];

            /// Its name in the home (the owning module's constant).
            pub fn name(self) -> &'static str {
                match self {
                    $(StateFile::$file => $name,)*
                }
            }

            /// How a start carries it.
            pub fn carry(self) -> Carry {
                match self {
                    $(StateFile::$file => Carry::$carry,)*
                }
            }
        }
    };
}

registry! {
    /// The control tables' cache.
    ControlCache => super::CONTROL_CACHE_FILE, Move;
    /// The signed rows' revocations and highest versions (K1-2: it was not carried before RF3).
    ControlSticky => super::control::STICKY_FILE, Merge;
    /// The token-master generations pinned on first use.
    MasterPins => super::control::PINS_FILE, Move;
    /// The generation rows this node trusted.
    MasterGenerations => super::control::REMEMBERED_FILE, Merge;
    /// The newest verified cluster map.
    ClusterMap => super::map::MAP_FILE, Merge;
    /// The map keys pinned on first use.
    MapPins => super::map::MAP_PINS_FILE, Move;
    /// The numbers of the metadata group's keys. `keyholder::Pins` keeps a second copy on the mirror and reads both.
    GroupKeyPins => super::keyholder::pins::FILE, Move;
    /// A new identity key of the metadata group, until the signed map names it.
    GroupIdentity => super::keyholder::identity::FILE, Move;
    /// The box keys of the other voters, as the signed map names them. The servers are asked again when it is lost.
    VoterBoxKeys => super::keyholder::others::FILE, Move;
    /// The map-key rows trusted before.
    MapKeys => super::map::MAP_KEYS_FILE, Merge;
    /// The highest release this node ran: every copy counts, the highest wins (R01).
    ReleaseFloor => super::release_floor::FILE, Highest;
    /// The PG engine's own state (the repair pause, what must survive a restart).
    PgEngine => super::pg::STATE_FILE, Move;
    /// The map epochs whose holders the repair still lists.
    PgMaps => super::pg::MAPS_FILE, Move;
    /// The slot audit's last pass, and a newcomer's audit still owed.
    Audit => super::repair::AUDIT_FILE, Move;
    /// The events the previous run did not send.
    EventsUnsent => super::status::UNSENT_FILE, Move;
    /// The resolver's last good answers.
    DnsCache => crate::util::dns::CACHE_FILE, Move;
    /// The node's TLS key.
    TlsKey => super::tls_node::KEY_FILE, Move;
    /// The lost chunks asked of the off-site copy, and what came of it.
    OffsiteTried => super::offsite::TRIED_FILE, Move;
    /// The chunks whose shards the garbage collection dropped here.
    GcDone => super::gc::DONE_FILE, Move;
    /// The running or last off-site restore's state.
    OffsiteRestore => super::offsite::RESTORE_FILE, Move;
    /// When this server last ran each of the leader's daily jobs.
    LeaderJobs => super::leader_jobs::FILE, Move;
    /// The row version each freeze record (`bucket_frozen`) is of.
    FrozenGenerations => super::status::FROZEN_FILE, Move;
    /// The releases handed over to init, while the control row asks for them.
    Handovers => super::upgrade::HANDOVER_FILE, Move;
}

impl StateFile {
    /// The bytes a home keeps of this file's `copies` (the first wins a tie; none for a file that
    /// is not a [`Carry::Merge`] one). A copy that does not decode is an error when `strict`
    /// (the sticky file: a copy that does not read stops the move); otherwise it is left out,
    /// and when no copy decodes the result is none (the bytes stay as carried: a start that
    /// cannot read them says so).
    pub fn merge(self, copies: &[Vec<u8>], strict: bool) -> Result<Option<Vec<u8>>, String> {
        fn decoded<T: serde::de::DeserializeOwned>(
            name: &str,
            copies: &[Vec<u8>],
            strict: bool,
        ) -> Result<Vec<T>, String> {
            let mut out = Vec::new();
            for c in copies {
                match serde_json::from_slice::<T>(c) {
                    Ok(v) => out.push(v),
                    Err(e) if strict => return Err(format!("{name}: does not decode: {e}")),
                    Err(_) => {}
                }
            }
            Ok(out)
        }
        match self {
            StateFile::ControlSticky => {
                let all = decoded::<azlin_proto::rowsig::Sticky>(self.name(), copies, strict)?;
                let mut it = all.into_iter();
                let Some(mut merged) = it.next() else {
                    return Ok(None);
                };
                for c in it {
                    merged.merge_older(&c);
                }
                serde_json::to_vec(&merged)
                    .map(Some)
                    .map_err(|e| format!("{}: {e}", self.name()))
            }
            StateFile::MapKeys => {
                // every copy's rows; the root key decides each time which of them count, and of two under one number the first
                let all = decoded::<Vec<azlin_proto::placement::sign::KeyRow>>(
                    self.name(),
                    copies,
                    strict,
                )?;
                if all.is_empty() {
                    return Ok(None);
                }
                let mut merged = Vec::new();
                for row in all.into_iter().flatten() {
                    if !merged.contains(&row) {
                        merged.push(row);
                    }
                }
                merged.sort_by_key(|row| row.gen);
                serde_json::to_vec_pretty(&merged)
                    .map(Some)
                    .map_err(|e| format!("{}: {e}", self.name()))
            }
            StateFile::MasterGenerations => {
                let all = decoded::<Vec<azlin_proto::master::GenerationRow>>(
                    self.name(),
                    copies,
                    strict,
                )?;
                let mut it = all.into_iter();
                let Some(mut merged) = it.next() else {
                    return Ok(None);
                };
                for c in it {
                    merged = azlin_proto::master::merge_remembered(&merged, &c);
                }
                serde_json::to_vec_pretty(&merged)
                    .map(Some)
                    .map_err(|e| format!("{}: {e}", self.name()))
            }
            StateFile::ClusterMap => {
                // the copy of the highest epoch, the first on a tie; the memory of another
                // cluster than the first copy's is not this node's
                #[derive(serde::Deserialize)]
                struct Head {
                    memory: Memory,
                }
                #[derive(serde::Deserialize)]
                struct Memory {
                    cluster: String,
                    epoch: u64,
                }
                let mut best: Option<(u64, &Vec<u8>)> = None;
                let mut cluster: Option<String> = None;
                for c in copies {
                    let head = match serde_json::from_slice::<Head>(c) {
                        Ok(h) => h,
                        Err(e) if strict => {
                            return Err(format!("{}: does not decode: {e}", self.name()))
                        }
                        Err(_) => continue,
                    };
                    let first = cluster.get_or_insert_with(|| head.memory.cluster.clone());
                    if *first != head.memory.cluster {
                        continue;
                    }
                    if best.is_none_or(|(e, _)| head.memory.epoch > e) {
                        best = Some((head.memory.epoch, c));
                    }
                }
                Ok(best.map(|(_, bytes)| bytes.clone()))
            }
            _ => Ok(None),
        }
    }
}

/// The node's state home ([`super::state_home`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateHome {
    dir: PathBuf,
}

impl StateHome {
    /// The home at `dir`. Only `s3d::start` (and tests) make one.
    pub fn at(dir: impl Into<PathBuf>) -> StateHome {
        StateHome { dir: dir.into() }
    }

    /// The path of `f` in the home: the only way to a file there.
    pub fn file(&self, f: StateFile) -> PathBuf {
        self.dir.join(f.name())
    }

    /// The home's directory, for the modules that keep several registry files and name them by
    /// the registry's constants (the map's, the PG engine's).
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Marker {
    /// When this directory became the node's state home (unix seconds): the order of two markers
    /// from before the counter, and the tie-break of two with the same counter.
    since: i64,
    /// How many times the home had moved when this directory became it, counted over every disk
    /// the node saw ([`MOVES_FILE`]); 0 in a marker from before the counter. A newer home has a
    /// higher number, whatever the clock said at either boot (REVIEW28 B1-13).
    #[serde(default, skip_serializing_if = "is_zero")]
    moves: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl Marker {
    /// What two markers are ordered by: the counter first, then the time.
    fn order(self) -> (u64, i64) {
        (self.moves, self.since)
    }
}

/// What the marker in `dir` says: none when there is none; an error when one is there and does not
/// read. A damaged marker is never taken for none: which set is newest would be guessed, and the
/// guess decides which files are removed (test review 3).
fn read_marker(dir: &Path) -> Result<Option<Marker>, String> {
    let path = dir.join(MARKER);
    match crate::util::safe_fs::read_regular(&path, 4096) {
        Ok(b) => serde_json::from_slice(&b)
            .map(Some)
            .map_err(|e| format!("{}: does not decode: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// [`MOVES_FILE`]'s content.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Moves {
    moves: u64,
}

/// The move counter `dir` keeps: none when there is no file; an error (said by the caller, and the
/// counter then read from the other disks) when one is there and does not read.
fn read_moves(dir: &Path) -> Result<Option<u64>, String> {
    let path = dir.join(MOVES_FILE);
    match crate::util::safe_fs::read_regular(&path, 4096) {
        Ok(b) => serde_json::from_slice::<Moves>(&b)
            .map(|m| Some(m.moves))
            .map_err(|e| format!("{}: does not decode: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Raises the counter `dir` keeps to `want` (never lowers it; writes nothing when it already is
/// that). The directory must be there: a data disk that is not mounted is not made a plain
/// directory on the root. An error says why it could not be written.
fn raise_moves(dir: &Path, want: u64) -> Result<(), String> {
    match read_moves(dir) {
        Ok(Some(n)) if n >= want => return Ok(()),
        // lower, absent, or one that does not read: overwritten, the value written is the highest
        // known (a counter only ever matters at its highest)
        Ok(_) | Err(_) => {}
    }
    let path = dir.join(MOVES_FILE);
    let body = serde_json::to_vec(&Moves { moves: want })
        .map_err(|e| format!("{}: {e}", path.display()))?;
    DurableFile::new(&path)
        .replace(&body)
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// What [`settle`] did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Settled {
    /// The newer home whose set this one took.
    pub took_from: Option<PathBuf>,
    /// The files carried into the home.
    pub carried: Vec<StateFile>,
    /// The memory files whose copies were merged into a file that differs from the one carried
    /// or kept ([`Carry::Merge`]).
    pub merged: Vec<StateFile>,
    /// The memory files a copy of which did not decode and was left out of the merge (the
    /// sticky file's stops the move instead).
    pub left_out: Vec<StateFile>,
    /// Copies left behind elsewhere that were removed.
    pub removed: Vec<PathBuf>,
    /// What failed; with a problem nothing is removed anywhere, and the next start tries again.
    pub problems: Vec<String>,
    /// Markers that are there and do not read: nothing was moved, removed or marked, and the
    /// start must not go on (which set is the node's newest is not known).
    pub damaged: Vec<String>,
}

/// Removes the staging files a crash left in the home (`<file>.<run>.<n>.new` of a registry file):
/// nothing writes there yet when the start settles it, and each replace stages in a file of its
/// own, so they would pile up crash after crash.
fn remove_staging_left(home: &StateHome, s: &mut Settled) {
    let Ok(rd) = std::fs::read_dir(home.dir()) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let ours = StateFile::ALL
            .iter()
            .any(|f| crate::util::durable::is_staging_of(&name, f.name()))
            || crate::util::durable::is_staging_of(&name, MARKER)
            || crate::util::durable::is_staging_of(&name, MOVES_FILE);
        if ours && std::fs::remove_file(e.path()).is_ok() {
            s.removed.push(e.path());
        }
    }
}

/// Every copy of the memory files ([`Carry::Merge`]) in `dir`, read before anything moves: a file
/// that is not there is none, one that cannot be read is a problem (its copy is then kept where
/// it is: a problem stops every removal).
fn read_memories(dir: &Path, s: &mut Settled) -> Vec<(StateFile, Vec<u8>)> {
    let mut out = Vec::new();
    for f in StateFile::ALL
        .into_iter()
        .filter(|f| f.carry() == Carry::Merge)
    {
        let path = dir.join(f.name());
        match crate::util::safe_fs::read_regular(&path, CARRY_MAX) {
            Ok(b) => out.push((f, b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => s.problems.push(format!("{}: {e}", path.display())),
        }
    }
    out
}

/// Copies `from` into the home's `f` (a durable replace, mode 0600).
fn carry_one(home: &StateHome, f: StateFile, from: &Path) -> Result<(), String> {
    let to = DurableFile::secret(home.file(f));
    crate::util::safe_fs::read_regular(from, CARRY_MAX)
        .and_then(|b| to.replace_creating_dirs(&b))
        .map_err(|e| format!("{} -> {}: {e}", from.display(), to.path().display()))
}

/// Merges every copy of each memory file ([`Carry::Merge`]) into the home's file: the taken
/// home's copy first (it wins a tie), then the home's own, then the other disks'. Written (durably,
/// mode 0600) only when it differs from what the home holds now, so settling twice changes nothing.
/// The sticky file's copy that does not decode is a problem; another file's is left out (a start
/// that cannot read what it keeps says so, as it did before).
fn merge_memories(
    home: &StateHome,
    take: Option<&Path>,
    memories: &[(PathBuf, Vec<(StateFile, Vec<u8>)>)],
    s: &mut Settled,
) {
    for f in StateFile::ALL
        .into_iter()
        .filter(|f| f.carry() == Carry::Merge)
    {
        let copy_in = |dir: &Path| {
            memories
                .iter()
                .find(|(d, _)| d == dir)
                .and_then(|(_, files)| files.iter().find(|(g, _)| *g == f))
                .map(|(_, bytes)| bytes.clone())
        };
        let mut copies: Vec<Vec<u8>> = Vec::new();
        copies.extend(take.and_then(copy_in));
        copies.extend(copy_in(home.dir()));
        for (d, _) in memories.iter().filter(|(d, _)| d != home.dir()) {
            if Some(d.as_path()) != take {
                copies.extend(copy_in(d));
            }
        }
        if copies.is_empty() {
            continue;
        }
        let strict = f == StateFile::ControlSticky;
        let merged = match f.merge(&copies, strict) {
            Ok(Some(m)) => m,
            Ok(None) => continue,
            Err(why) => {
                s.problems.push(why);
                return;
            }
        };
        // a copy that did not decode is said, with the file
        if !strict
            && copies.iter().any(|c| {
                f.merge(std::slice::from_ref(c), false)
                    .ok()
                    .flatten()
                    .is_none()
            })
        {
            s.left_out.push(f);
        }
        let path = home.file(f);
        let now = crate::util::safe_fs::read_regular(&path, CARRY_MAX).ok();
        if now.as_deref() == Some(merged.as_slice()) {
            continue;
        }
        match DurableFile::secret(&path).replace_creating_dirs(&merged) {
            Ok(()) => s.merged.push(f),
            Err(e) => {
                s.problems.push(format!("{}: {e}", path.display()));
                return;
            }
        }
    }
}

/// Whether `p` is a regular file of the node's state (a symlink is none): false when it is not there, and
/// the error - with the path - when it cannot be looked at. A failed stat is not "not held": a file the
/// settling removed from the home for it, or a copy it passed over, is the node's state forgotten on a
/// disk's silence (X-DELTA-INTEGRITY3-12).
fn holds_file(p: &Path) -> Result<bool, String> {
    crate::util::present::lstat(p)
        .map(|m| m.is_some_and(|m| m.is_file()))
        .map_err(|e| format!("{}: {e}", p.display()))
}

/// Settles the node's state into `home` at start, from the data disks `dirs` (the home may be one
/// of them): the set of the newest home the disks show is moved in, whole; a home that never had
/// a marker (before RF3) takes the newest copy of each file it lacks. Then the home is marked (one
/// move after the highest counter any disk has seen, which every disk then keeps: [`MOVES_FILE`]),
/// and the copies left on the other disks are removed, except the release floor's.
pub fn settle(
    home: &StateHome,
    dirs: &[PathBuf],
    now: azlin_proto::units::UnixSecs<azlin_proto::units::NodeClock>,
) -> Settled {
    let now = now.get();
    let mut s = Settled::default();
    let others: Vec<&Path> = dirs
        .iter()
        .map(PathBuf::as_path)
        .filter(|d| *d != home.dir())
        .collect();
    // every marker first: one that does not read stops the settling before anything is touched
    let mine = read_marker(home.dir()).unwrap_or_else(|why| {
        s.damaged.push(why);
        None
    });
    let mut marked: Vec<(&Path, Marker)> = Vec::new();
    for d in &others {
        match read_marker(d) {
            Ok(Some(m)) => marked.push((*d, m)),
            Ok(None) => {}
            Err(why) => s.damaged.push(why),
        }
    }
    if !s.damaged.is_empty() {
        return s;
    }
    // the highest move counter any marker or any disk's counter file says: a boot that ran
    // without the SSD could not read the SSD's marker, but the data disks kept the counter
    let mut highest = marked
        .iter()
        .map(|(_, m)| m.moves)
        .chain(mine.map(|m| m.moves))
        .max()
        .unwrap_or(0);
    for dir in std::iter::once(home.dir()).chain(others.iter().copied()) {
        match read_moves(dir) {
            Ok(Some(n)) => highest = highest.max(n),
            Ok(None) => {}
            // said; the counter is the highest of the others', and the file is written again below
            Err(why) => {
                log::warn!(target: "azlin::meta", "{why}: the move counter is read from the other disks")
            }
        }
    }
    remove_staging_left(home, &mut s);
    // every copy of the node's memory of signed rows, the generations and map keys it trusted
    // and the newest map, before anything moves: merged into the home's below, so a set winning
    // whole never drops what another copy remembered (the home's own first, then each disk's)
    let memories: Vec<(PathBuf, Vec<(StateFile, Vec<u8>)>)> = std::iter::once(home.dir())
        .chain(others.iter().copied())
        .map(|d| (d.to_path_buf(), read_memories(d, &mut s)))
        .collect();
    if !s.problems.is_empty() {
        // a copy that does not read: nothing moves over it, nothing is removed
        return s;
    }
    // the newer home is the one with the higher counter, then the later time (a marker from
    // before the counter has 0, so it is ordered by its time among its own kind)
    let newest: Option<(&Path, Marker)> = marked.into_iter().max_by_key(|(_, m)| m.order());
    let take = match (mine, newest) {
        (Some(m), Some((d, o))) if o.order() > m.order() => Some(d),
        (None, Some((d, _))) => Some(d),
        _ => None,
    };
    match take {
        Some(src) => {
            // the newer home's set, whole: a file it does not hold is one it no longer kept - and one it
            // cannot be asked about is not "not held": the home's own file would be removed for it. Every
            // file of the set is looked at before anything moves or goes (X-DELTA-INTEGRITY3-12)
            let holds: Vec<(StateFile, PathBuf, bool)> = StateFile::ALL
                .into_iter()
                .filter_map(|f| {
                    let from = src.join(f.name());
                    match holds_file(&from) {
                        Ok(held) => Some((f, from, held)),
                        Err(e) => {
                            s.problems.push(e);
                            None
                        }
                    }
                })
                .collect();
            if s.problems.is_empty() {
                s.took_from = Some(src.to_path_buf());
                for (f, from, held) in holds {
                    match (held, f.carry()) {
                        (true, _) => match carry_one(home, f, &from) {
                            Ok(()) => s.carried.push(f),
                            Err(e) => s.problems.push(e),
                        },
                        (false, Carry::Move | Carry::Merge) => {
                            if let Err(e) = DurableFile::new(home.file(f)).remove() {
                                s.problems.push(format!("{}: {e}", home.file(f).display()));
                            }
                        }
                        (false, Carry::Highest) => {}
                    }
                }
            }
        }
        None if mine.is_none() => {
            // before the markers: each file the home lacks, from the disk with its newest copy
            for f in StateFile::ALL {
                // a home file or a copy that cannot be looked at is a problem, not "none": carrying over
                // a file that may be there, or from a disk that is not the newest copy's, is a guess
                match crate::util::present::present(&home.file(f)) {
                    Ok(true) => continue,
                    Ok(false) => {}
                    Err(e) => {
                        s.problems.push(format!("{}: {e}", home.file(f).display()));
                        continue;
                    }
                }
                let mut newest: Option<(Option<std::time::SystemTime>, PathBuf)> = None;
                let mut unknown = false;
                for d in &others {
                    let p = d.join(f.name());
                    match crate::util::present::lstat(&p) {
                        Ok(Some(at)) if at.is_file() => {
                            let at = (at.modified().ok(), p);
                            if newest.as_ref().is_none_or(|n| at.0 >= n.0) {
                                newest = Some(at);
                            }
                        }
                        Ok(_) => {}
                        Err(e) => {
                            s.problems.push(format!("{}: {e}", p.display()));
                            unknown = true;
                        }
                    }
                }
                if unknown {
                    continue;
                }
                if let Some((_, from)) = newest {
                    match carry_one(home, f, &from) {
                        Ok(()) => s.carried.push(f),
                        Err(e) => s.problems.push(e),
                    }
                }
            }
        }
        None => {
            // the home is the newest: a floor it lacks still comes over (the highest wins)
            for f in StateFile::ALL
                .into_iter()
                .filter(|f| f.carry() == Carry::Highest)
            {
                match crate::util::present::present(&home.file(f)) {
                    Ok(true) => continue,
                    Ok(false) => {}
                    Err(e) => {
                        s.problems.push(format!("{}: {e}", home.file(f).display()));
                        continue;
                    }
                }
                let mut from: Option<PathBuf> = None;
                let mut unknown = false;
                for d in &others {
                    let p = d.join(f.name());
                    match holds_file(&p) {
                        Ok(true) => {
                            from = Some(p);
                            break;
                        }
                        Ok(false) => {}
                        Err(e) => {
                            s.problems.push(e);
                            unknown = true;
                        }
                    }
                }
                if unknown {
                    continue;
                }
                if let Some(from) = from {
                    match carry_one(home, f, &from) {
                        Ok(()) => s.carried.push(f),
                        Err(e) => s.problems.push(e),
                    }
                }
            }
        }
    }
    if s.problems.is_empty() {
        merge_memories(home, take, &memories, &mut s);
    }
    if !s.problems.is_empty() {
        return s;
    }
    if mine.is_none() || take.is_some() {
        // one move more than any disk has counted
        highest = highest.saturating_add(1);
        let marker = Marker {
            since: now,
            moves: highest,
        };
        let path = home.dir().join(MARKER);
        let written = serde_json::to_vec(&marker)
            .map_err(|e| e.to_string())
            .and_then(|body| {
                DurableFile::new(&path)
                    .replace(&body)
                    .map_err(|e| e.to_string())
            });
        if let Err(e) = written {
            s.problems.push(format!("{}: {e}", path.display()));
            return s;
        }
    }
    // the counter on the home and on every data disk, so that a boot without the SSD counts on
    // from it: the home's must be written, a data disk that cannot take it is said
    if highest > 0 {
        if let Err(e) = raise_moves(home.dir(), highest) {
            s.problems.push(e);
            return s;
        }
        for d in &others {
            if let Err(e) = raise_moves(d, highest) {
                log::warn!(target: "azlin::meta", "the move counter is not kept on that disk: {e}");
            }
        }
    }
    // moved, not copied: what stays elsewhere would be acted on again, or win when the home flips
    for d in &others {
        let files = StateFile::ALL
            .into_iter()
            .filter(|f| matches!(f.carry(), Carry::Move | Carry::Merge))
            .map(|f| d.join(f.name()))
            .chain(std::iter::once(d.join(MARKER)));
        for p in files {
            match holds_file(&p) {
                Ok(true) => {}
                Ok(false) => continue,
                // a copy that cannot be looked at is not "gone": it stays on that disk, acted on again or winning when
                // the home flips. Said, like a copy that cannot be removed; the next start tries again (ARCH30-3)
                Err(e) => {
                    s.problems.push(e);
                    continue;
                }
            }
            match DurableFile::new(&p).remove() {
                Ok(()) => s.removed.push(p),
                Err(e) => s.problems.push(format!("{}: {e}", p.display())),
            }
        }
    }
    s
}

/// Tests: the files under `dir` (paths relative to it) that are neither a registry file nor the
/// marker or its move counter. A writer that runs against a state home must leave this empty.
#[cfg(test)]
pub(crate) fn unregistered_files(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            let rel = p
                .strip_prefix(dir)
                .map(|r| r.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            let known = rel == MARKER
                || rel == MOVES_FILE
                || StateFile::ALL.iter().any(|f| f.name() == rel);
            if !known {
                out.push(rel);
            }
        }
    }
    out.sort();
    out
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;

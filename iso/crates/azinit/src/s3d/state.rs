//! The node's own state files and the directory that holds them (ARCH27 RF3; K1-2, K4-12).
//!
//! The state home is the disk that holds the node's metadata ([`super::state_home`]): the SSD, or
//! the data disk whose `meta/` is the group's (R01). Every file of node state kept there is a
//! [`StateFile`] of the registry, and the only way to a path in the home is
//! [`StateHome::file`]: a file kept there is carried when the home moves (R01's SSD, `node replace
//! --meta-disk`, an SSD that did not mount and came back), never left behind.
//!
//! Each home carries a marker ([`MARKER`]) with the time it became the node's home. At start
//! [`settle`] takes the set of the newest home the disks show, as a whole, and moves it: the copies
//! left behind are removed, so the events a previous home did not send are not sent again at
//! every start, and an older set never wins over a newer one (K4-12). Only the release floor stays
//! everywhere: every copy counts and the highest wins ([`super::raise_floor_from`]).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::util::durable::DurableFile;

/// The marker of a state home: when it became the node's home.
pub const MARKER: &str = "state-home.json";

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
    ControlSticky => super::control::STICKY_FILE, Move;
    /// The token-master generations pinned on first use.
    MasterPins => super::control::PINS_FILE, Move;
    /// The generation rows this node trusted.
    MasterGenerations => super::control::REMEMBERED_FILE, Move;
    /// The newest verified cluster map.
    ClusterMap => super::map::MAP_FILE, Move;
    /// The map keys pinned on first use.
    MapPins => super::map::MAP_PINS_FILE, Move;
    /// The map-key rows trusted before.
    MapKeys => super::map::MAP_KEYS_FILE, Move;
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
    /// When this directory became the node's state home (unix seconds).
    since: i64,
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

/// What [`settle`] did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Settled {
    /// The newer home whose set this one took.
    pub took_from: Option<PathBuf>,
    /// The files carried into the home.
    pub carried: Vec<StateFile>,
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
            || crate::util::durable::is_staging_of(&name, MARKER);
        if ours && std::fs::remove_file(e.path()).is_ok() {
            s.removed.push(e.path());
        }
    }
}

/// The sticky file at `path`: none when there is none, an error when it does not read (its copy is
/// then kept where it is: a problem stops every removal).
fn read_sticky(path: &Path) -> Result<Option<azlin_proto::rowsig::Sticky>, String> {
    match crate::util::safe_fs::read_regular(path, CARRY_MAX) {
        Ok(b) => serde_json::from_slice(&b)
            .map(Some)
            .map_err(|e| format!("{}: does not decode: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Merges every copy in `copies` into the home's sticky file (the newest, after the carry): the
/// revocations, revoked keys and link blocks of each, the highest version of each row
/// ([`azlin_proto::rowsig::Sticky::merge_older`]). Written only when something was added.
fn merge_stickies(home: &StateHome, copies: &[azlin_proto::rowsig::Sticky]) -> Result<(), String> {
    let path = home.file(StateFile::ControlSticky);
    let mut merged = read_sticky(&path)?.unwrap_or_default();
    let before = merged.clone();
    for c in copies {
        merged.merge_older(c);
    }
    if merged == before {
        return Ok(());
    }
    serde_json::to_vec(&merged)
        .map_err(std::io::Error::other)
        .and_then(|b| DurableFile::secret(&path).replace_creating_dirs(&b))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Copies `from` into the home's `f` (a durable replace, mode 0600).
fn carry_one(home: &StateHome, f: StateFile, from: &Path) -> Result<(), String> {
    let to = DurableFile::secret(home.file(f));
    crate::util::safe_fs::read_regular(from, CARRY_MAX)
        .and_then(|b| to.replace_creating_dirs(&b))
        .map_err(|e| format!("{} -> {}: {e}", from.display(), to.path().display()))
}

/// Settles the node's state into `home` at start, from the data disks `dirs` (the home may be one
/// of them): the set of the newest home the disks show is moved in, whole; a home that never had
/// a marker (before RF3) takes the newest copy of each file it lacks. Then the home is marked, and
/// the copies left on the other disks are removed, except the release floor's.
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
    remove_staging_left(home, &mut s);
    // every copy of the node's memory of signed rows, the home's own before anything moves: merged
    // into the home's below, so a set winning whole never drops another copy's revocations
    let stickies: Vec<azlin_proto::rowsig::Sticky> = std::iter::once(home.dir())
        .chain(others.iter().copied())
        .filter_map(
            |d| match read_sticky(&d.join(StateFile::ControlSticky.name())) {
                Ok(found) => found,
                Err(why) => {
                    s.problems.push(why);
                    None
                }
            },
        )
        .collect();
    if !s.problems.is_empty() {
        // a copy that does not read: nothing moves over it, nothing is removed
        return s;
    }
    let newest: Option<(&Path, Marker)> = marked.into_iter().max_by_key(|(_, m)| m.since);
    let take = match (mine, newest) {
        (Some(m), Some((d, o))) if o.since > m.since => Some(d),
        (None, Some((d, _))) => Some(d),
        _ => None,
    };
    match take {
        Some(src) => {
            // the newer home's set, whole: a file it does not hold is one it no longer kept
            s.took_from = Some(src.to_path_buf());
            for f in StateFile::ALL {
                let from = src.join(f.name());
                let held = std::fs::symlink_metadata(&from).is_ok_and(|m| m.is_file());
                match (held, f.carry()) {
                    (true, _) => match carry_one(home, f, &from) {
                        Ok(()) => s.carried.push(f),
                        Err(e) => s.problems.push(e),
                    },
                    (false, Carry::Move) => {
                        if let Err(e) = DurableFile::new(home.file(f)).remove() {
                            s.problems.push(format!("{}: {e}", home.file(f).display()));
                        }
                    }
                    (false, Carry::Highest) => {}
                }
            }
        }
        None if mine.is_none() => {
            // before the markers: each file the home lacks, from the disk with its newest copy
            for f in StateFile::ALL {
                if home.file(f).exists() {
                    continue;
                }
                let newest = others
                    .iter()
                    .map(|d| d.join(f.name()))
                    .filter_map(|p| {
                        let at = std::fs::symlink_metadata(&p).ok()?;
                        at.is_file().then(|| (at.modified().ok(), p))
                    })
                    .max_by_key(|(at, _)| *at);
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
                .filter(|f| f.carry() == Carry::Highest && !home.file(*f).exists())
            {
                let from = others
                    .iter()
                    .map(|d| d.join(f.name()))
                    .find(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file()));
                if let Some(from) = from {
                    match carry_one(home, f, &from) {
                        Ok(()) => s.carried.push(f),
                        Err(e) => s.problems.push(e),
                    }
                }
            }
        }
    }
    if s.problems.is_empty() && !stickies.is_empty() {
        if let Err(why) = merge_stickies(home, &stickies) {
            s.problems.push(why);
        }
    }
    if !s.problems.is_empty() {
        return s;
    }
    if mine.is_none() || take.is_some() {
        let body = serde_json::to_vec(&Marker { since: now }).unwrap_or_default();
        if let Err(e) = DurableFile::new(home.dir().join(MARKER)).replace(&body) {
            s.problems
                .push(format!("{}: {e}", home.dir().join(MARKER).display()));
            return s;
        }
    }
    // moved, not copied: what stays elsewhere would be acted on again, or win when the home flips
    for d in &others {
        let files = StateFile::ALL
            .into_iter()
            .filter(|f| f.carry() == Carry::Move)
            .map(|f| d.join(f.name()))
            .chain(std::iter::once(d.join(MARKER)));
        for p in files {
            if !std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_file()) {
                continue;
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
/// marker. A writer that runs against a state home must leave this empty.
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
            let known = rel == MARKER || StateFile::ALL.iter().any(|f| f.name() == rel);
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

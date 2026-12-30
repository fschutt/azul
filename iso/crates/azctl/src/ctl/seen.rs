//! What this computer remembers of the rows of the servers and the clusters.
//!
//! A signature has no end. Example: server n3 is replaced and its row is deleted. Whoever can write
//! the control database kept a copy of the row and puts it back: the signature on it is still good,
//! and azctl would hand the server that was thrown out the keys once more.
//!
//! So azctl remembers the highest version it has seen of every server's row, and which servers were
//! removed. The servers do the same among themselves (`azlin_proto::rowsig::Sticky`). It learns of a
//! removal from the signed word in the database (`node_removed:3`), or because it made the removal
//! itself. The memory is a file in the configuration folder of this computer, where a writer of the
//! database cannot change it.
//!
//! A row can also be deleted and never come back. Example: the row of a cluster is gone, and the next
//! `azctl lb sync` would delete the load balancer of that cluster, since none of ours needs it. So
//! azctl also remembers which servers and clusters there were, and a step that needs all of them stops when one
//! is missing.
//!
//! It remembers the newest map of every cluster for the same reason, and the map keys that the root
//! key vouches for. The map says which servers belong together. Without it two addresses of one
//! cluster look like two clusters, and a new map on top of an older one would bring back a server
//! that was removed. This memory never goes down, also not with a database that the owner sets back:
//! the servers kept the newer map, and azctl puts it back into the database (`azctl map apply`).
//!
//! To have seen a map is less than to have signed it. So this computer also remembers which maps and price lists
//! were signed on it: the others are shown to the operator before he puts his signature on them
//! ([`super::map::unread`]).
//!
//! A computer that sees an environment for the first time takes every row with a good signature: it
//! has seen no newer one yet.
//!
//! The owner may set the database back himself, with a backup of its provider. Then older rows are
//! right, and `azctl node strangers --take-back` takes them ([`Seen::take_back`]). A server that was
//! removed stays removed: its row may be right for the day of the backup, and the server still is out.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use azlin_proto::placement::dispute::Dispute;
use azlin_proto::placement::names::MapHash;
use azlin_proto::placement::sign::{KeyRow, MapMemory, MapRow};
use serde::{Deserialize, Serialize};

use super::config;
use super::env::Env;
use super::file_lock::{FileLock, NotTaken};
use super::signed::NotOurs;

/// A map that was signed on this computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedMap {
    pub epoch: u64,
    pub hash: MapHash,
}

/// The servers and clusters this computer has seen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Seen {
    /// The highest version of each server's row, by the server's number.
    versions: BTreeMap<i64, i64>,
    /// The numbers of the servers that were removed. A number is never given twice.
    removed: BTreeSet<i64>,
    /// The numbers of the clusters. azctl has no command that removes one.
    #[serde(default)]
    clusters: BTreeSet<i64>,
    /// The numbers of clusters whose rows are gone with the owner's word. They are not given again.
    #[serde(default)]
    forgotten: BTreeSet<i64>,
    /// For every line of images the lowest version that a signed image still allows.
    #[serde(default)]
    floors: BTreeMap<String, String>,
    /// The newest map of each cluster, by the name of the cluster in the map.
    #[serde(default)]
    maps: BTreeMap<String, MapMemory>,
    /// The rows of the map keys that the root key vouches for.
    #[serde(default)]
    map_keys: Vec<KeyRow>,
    /// The newest map of each cluster that was signed on this computer, by the name of the cluster.
    #[serde(default)]
    signed_maps: BTreeMap<String, SignedMap>,
    /// The hash of every price list that was signed on this computer, by a name such as `price_ladders:3`.
    #[serde(default)]
    signed_lists: BTreeMap<String, String>,
    /// The generation of the map key with which not everything is signed again yet: the run that made it was cut off.
    #[serde(default)]
    rotation: Option<u32>,
}

impl Seen {
    /// Takes in the row of server `id` at `version`, which has a good signature.
    ///
    /// # Errors
    /// The server was removed, or a newer version of its row was here before.
    pub fn row(&mut self, id: i64, version: i64) -> Result<(), NotOurs> {
        if self.removed.contains(&id) {
            return Err(NotOurs::Removed);
        }
        let highest = self.versions.entry(id).or_insert(version);
        if version < *highest {
            return Err(NotOurs::Older);
        }
        *highest = version;
        Ok(())
    }

    /// Server `id` was removed: none of its rows counts from now on.
    pub fn remove(&mut self, id: i64) {
        self.removed.insert(id);
    }

    /// Whether server `id` was removed, as far as this computer knows.
    #[must_use]
    pub fn was_removed(&self, id: i64) -> bool {
        self.removed.contains(&id)
    }

    /// Whether a row of server `id` counted here before.
    #[must_use]
    pub fn knows(&self, id: i64) -> bool {
        self.versions.contains_key(&id)
    }

    /// The servers this computer has seen that are neither in `there` nor removed: somebody deleted
    /// their rows.
    #[must_use]
    pub fn gone(&self, there: &[i64]) -> Vec<i64> {
        self.versions
            .keys()
            .filter(|id| !there.contains(id) && !self.removed.contains(id))
            .copied()
            .collect()
    }

    /// Takes in the row of cluster `id`, which has a good signature.
    pub fn cluster(&mut self, id: i64) {
        self.forgotten.remove(&id);
        self.clusters.insert(id);
    }

    /// Whether a row of cluster `id` counted here before.
    #[must_use]
    pub fn knows_cluster(&self, id: i64) -> bool {
        self.clusters.contains(&id)
    }

    /// The clusters this computer has seen that are not in `there`: somebody deleted their rows.
    #[must_use]
    pub fn gone_clusters(&self, there: &[i64]) -> Vec<i64> {
        self.clusters
            .iter()
            .filter(|id| !there.contains(id))
            .copied()
            .collect()
    }

    /// Cluster `id` is not missed any more: the owner set the database back to a state without it.
    pub fn forget_cluster(&mut self, id: i64) {
        self.clusters.remove(&id);
        self.forgotten.insert(id);
    }

    /// The highest number a server had that this computer knows of, the removed ones included; 0
    /// when it knows none.
    #[must_use]
    pub fn highest_server(&self) -> i64 {
        let seen = self.versions.last_key_value().map(|(id, _)| *id);
        seen.max(self.removed.last().copied()).unwrap_or(0)
    }

    /// The highest number a cluster had that this computer knows of; 0 when it knows none.
    #[must_use]
    pub fn highest_cluster(&self) -> i64 {
        let seen = self.clusters.last().copied();
        seen.max(self.forgotten.last().copied()).unwrap_or(0)
    }

    /// Takes in the lowest version that a signed manifest of the image line `slug` names; the
    /// highest of those this computer has seen. It never goes down, also when the newer images are
    /// gone from the database.
    pub fn image(&mut self, slug: &str, floor: Option<&str>) -> Option<String> {
        let held = self.floors.get(slug);
        if let Some(floor) = floor {
            if held.is_none_or(|h| azlin_proto::release::is_downgrade(h, floor)) {
                self.floors.insert(slug.to_string(), floor.to_string());
            }
        }
        self.floors.get(slug).cloned()
    }

    /// Takes in a published map that has a good signature. An older one than the newest changes nothing.
    pub fn map(&mut self, map: &MapMemory) {
        let older = |held: &MapMemory| held.epoch < map.epoch;
        if self.maps.get(&map.cluster).is_none_or(older) {
            self.maps.insert(map.cluster.clone(), map.clone());
        }
    }

    /// Two signed maps of `cluster` have one number. It is remembered beside the newest map, so putting the old row back into the
    /// database ends nothing. The map that ends it is a newer one, and that one takes the place of both ([`Seen::map`]).
    pub fn disputed(&mut self, cluster: &str, dispute: &Dispute) {
        if let Some(held) = self.maps.get_mut(cluster) {
            held.dispute = Some(dispute.clone());
        }
    }

    /// The newest map of each cluster that this computer has seen.
    #[must_use]
    pub fn maps(&self) -> BTreeMap<String, MapMemory> {
        self.maps.clone()
    }

    /// Takes in the rows of map keys that the root key vouches for.
    pub fn keep_map_keys(&mut self, rows: &[KeyRow]) {
        for row in rows {
            if !self.map_keys.contains(row) {
                self.map_keys.push(row.clone());
            }
        }
    }

    #[must_use]
    pub fn map_keys(&self) -> Vec<KeyRow> {
        self.map_keys.clone()
    }

    /// The map in `row` was signed on this computer and published.
    pub fn signed_map(&mut self, row: &MapRow) {
        let newer = |held: &SignedMap| held.epoch > row.epoch;
        if !self.signed_maps.get(&row.cluster).is_some_and(newer) {
            let map = SignedMap {
                epoch: row.epoch,
                hash: row.hash_of_body(),
            };
            self.signed_maps.insert(row.cluster.clone(), map);
        }
    }

    /// The newest map of `cluster` that was signed on this computer.
    #[must_use]
    pub fn own_map(&self, cluster: &str) -> Option<SignedMap> {
        self.signed_maps.get(cluster).cloned()
    }

    /// The price list `name` was signed on this computer; `hash` is the one of what it says.
    pub fn signed_list(&mut self, name: String, hash: &str) {
        self.signed_lists.insert(name, hash.to_string());
    }

    /// Whether the price list `name` was signed on this computer, and said what `hash` stands for.
    #[must_use]
    pub fn is_own_list(&self, name: &str, hash: &str) -> bool {
        self.signed_lists.get(name).is_some_and(|own| own == hash)
    }

    /// From here on everything gets a signature of map key `gen`.
    pub fn rotation_begins(&mut self, gen: u32) {
        self.rotation = Some(gen);
    }

    /// Everything has it.
    pub fn rotation_ends(&mut self) {
        self.rotation = None;
    }

    /// The generation of a rotation that was cut off.
    #[must_use]
    pub fn rotation(&self) -> Option<u32> {
        self.rotation
    }

    /// A backup was restored whose row of server `id` has `version`: that one counts from now on. A
    /// server that was removed since the backup was made stays removed.
    pub fn restored(&mut self, id: i64, version: i64) {
        if !self.removed.contains(&id) {
            self.versions.insert(id, version);
        }
    }

    /// The row of server `id` at `version` counts again, although this computer saw a newer one: the
    /// owner set the database back. A server that was removed stays removed, as with
    /// [`Seen::restored`].
    pub fn take_back(&mut self, id: i64, version: i64) {
        self.restored(id, version);
    }
}

/// Where the memory is kept.
#[derive(Debug)]
enum Place {
    /// In a file: `<config folder>/seen-servers/<env>.json`.
    File { dir: PathBuf, env: String },
    /// For this run: the local stack, whose database is made and thrown away on this computer, and
    /// the tests.
    ThisRun(Mutex<Seen>),
}

/// What azctl remembers of an environment's rows, and what this run has said about them.
#[derive(Debug)]
pub struct Memory {
    place: Place,
    /// The lines this run has told the operator: a command reads the servers several times and
    /// says each row that it leaves out once.
    said: Mutex<BTreeSet<String>>,
}

/// How long a run waits for another one that is writing the file, which takes milliseconds.
const PATIENCE: Duration = Duration::from_secs(5);
const LOOK_AGAIN: Duration = Duration::from_millis(20);

impl Memory {
    /// The memory of the environment `env` on this computer.
    #[must_use]
    pub fn of(env: &str) -> Memory {
        if Env::of(env).is_dev() {
            return Memory::this_run();
        }
        Memory::at(Place::File {
            dir: config::config_dir().join("seen-servers"),
            env: env.to_string(),
        })
    }

    /// A memory that ends with this run.
    #[must_use]
    pub fn this_run() -> Memory {
        Memory::at(Place::ThisRun(Mutex::default()))
    }

    fn at(place: Place) -> Memory {
        Memory {
            place,
            said: Mutex::default(),
        }
    }

    /// Whether `line` was not said in this run yet; from now on it was.
    pub fn is_new(&self, line: &str) -> bool {
        held(&self.said).insert(line.to_string())
    }

    /// What `look` finds in the memory.
    ///
    /// # Errors
    /// The file is there and could not be read.
    pub fn read<R>(&self, look: impl FnOnce(&Seen) -> R) -> anyhow::Result<R> {
        match &self.place {
            Place::ThisRun(seen) => Ok(look(&held(seen))),
            Place::File { dir, env } => Ok(look(&load(&file(dir, env)?)?)),
        }
    }

    /// Does `step` with the memory and keeps what it changed.
    ///
    /// # Errors
    /// The file could not be read or written: which rows are old is not known then, and the caller
    /// takes none.
    pub async fn change<R>(&self, step: impl Fn(&mut Seen) -> R) -> anyhow::Result<R> {
        let (dir, env) = match &self.place {
            Place::ThisRun(seen) => return Ok(step(&mut held(seen))),
            Place::File { dir, env } => (dir, env),
        };
        let path = file(dir, env)?;
        // most runs see what the runs before them saw: they need no lock and write no file
        let before = load(&path)?;
        let mut after = before.clone();
        let found = step(&mut after);
        if after == before {
            return Ok(found);
        }
        let _lock = lock(dir, env).await?;
        let mut seen = load(&path)?;
        let found = step(&mut seen);
        config::write_private(&path, &serde_json::to_vec_pretty(&seen)?)?;
        Ok(found)
    }
}

/// What a lock guards, also after a thread that held it panicked: every change of these values is
/// one insertion, which is there or is not.
fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn file(dir: &Path, env: &str) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(
        azlin_proto::backup::plain_env(env),
        "{env:?}: an environment is a plain name"
    );
    Ok(dir.join(format!("{env}.json")))
}

/// The memory in the file at `path`; an empty one when there is no file yet.
fn load(path: &Path) -> anyhow::Result<Seen> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Seen::default()),
        Err(e) => return Err(unreadable(path, &e)),
    };
    serde_json::from_slice(&bytes).map_err(|e| unreadable(path, &e))
}

fn unreadable(path: &Path, why: &dyn std::fmt::Display) -> anyhow::Error {
    super::out::err(
        super::out::FAILED,
        format!(
            "{}: {why}. The file says which servers of this environment this computer has seen and which were removed; without it azctl cannot tell an old row that was put back, so it goes on with none. Put the file back from a copy of the configuration folder. Without the file azctl starts to remember anew",
            path.display()
        ),
    )
}

/// The lock of the file, waiting for a run that writes it at this moment.
async fn lock(dir: &Path, env: &str) -> anyhow::Result<FileLock> {
    let started = std::time::Instant::now();
    loop {
        match FileLock::try_in(dir, env) {
            Ok(lock) => return Ok(lock),
            Err(NotTaken::Held) if started.elapsed() < PATIENCE => {
                tokio::time::sleep(LOOK_AGAIN).await;
            }
            Err(why) => anyhow::bail!("{}/{env}.lock: {why}", dir.display()),
        }
    }
}

#[cfg(test)]
#[path = "seen_tests.rs"]
mod tests;

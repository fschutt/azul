//! Where the pieces of the stored data lie, asked of the disks themselves.
//!
//! Every chunk has six pieces, each with a home: the disk that the signed map gives it. While a server is away
//! the two others hold three pieces each, and the loss of a second server leaves three, one too few to read.
//! The pieces go home when the server is back. A promise about the next loss holds only from then on:
//!
//! | right after n1 is back | on n1 | on n2 | on n3 | in place |
//! |---|---|---|---|---|
//! | the chunk was written while n1 was away | - | 0, 1, 2 | 3, 4, 5 | **no**: two pieces are not at home |
//! | half a minute later | 0, 1 | 2, 3 | 4, 5 | yes |
//!
//! A node's own report about its groups may be some minutes old and counts the first row as whole. So the test
//! asks each node what lies on its disks now (`POST /admin/pg/disk`), and compares that with the map.
//!
//! What has to be in place comes from the metadata (`POST /admin/pg/object`), by the names of the packs, the
//! heads and the entries that a client was told are there. A write that was broken off leaves pieces that no
//! name leads to, and nobody completes them. They are listed and hold nothing up.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use azlin_proto::admin_doc::{PgDiskList, PgDiskRequest, PgObjectDoc, Route};
use azlin_proto::hwcheck::Level;
use azlin_proto::pghealth::{ChunkCheck, NodeCheck, ShardState};
use azlin_proto::placement::map::ClusterMap;
use azlin_proto::placement::{DiskId, Placer, ServerId, DATA_SHARDS, SHARDS};
use azlin_proto::units::UnixSecs;
use http::StatusCode;
use serde::Serialize;
use serde_json::json;

use crate::ctl::dev::DevNode;
use crate::ctl::mapedit;

/// How many pieces one answer about a disk has.
const PAGE: u32 = 2_000;
/// How long a node may take for one answer. A check reads whole chunks.
const ANSWER: Duration = Duration::from_secs(30);

/// The id of a chunk, in hexadecimal digits.
pub type ChunkId = String;

/// One chunk, as it lies on the disks that were asked.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Lies {
    /// Its placement group.
    pub group: u32,
    /// The disks that hold each piece. While a piece goes home, two disks have it for a moment.
    pub pieces: BTreeMap<u8, BTreeSet<DiskId>>,
}

/// Every chunk on the disks that were asked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Held(BTreeMap<ChunkId, Lies>);

impl Held {
    pub fn add(&mut self, chunk: &str, group: u32, piece: u8, disk: DiskId) {
        let lies = self.0.entry(chunk.to_string()).or_default();
        lies.group = group;
        lies.pieces.entry(piece).or_default().insert(disk);
    }

    pub fn chunks(&self) -> impl Iterator<Item = (&ChunkId, &Lies)> {
        self.0.iter()
    }

    /// How many different pieces of this chunk there are. Four are enough to read it.
    pub fn different(&self, chunk: &str) -> usize {
        // collapse-ok: every disk that was asked has given its whole list, or there is no `Held` at all but an
        // error. A chunk that is in none of the lists has 0 pieces on these disks
        self.0.get(chunk).map_or(0, |lies| lies.pieces.len())
    }

    /// The same for the worst of the chunks of an object.
    ///
    /// # Errors
    /// The object has no chunk. That says nothing about pieces, and "0 pieces" would excuse a reader that gets
    /// nothing. The storage of the test has at least one chunk for everything, also for a head of 71 bytes.
    pub fn fewest(&self, chunks: &[ChunkId]) -> Result<usize, String> {
        let pieces = chunks.iter().map(|chunk| self.different(chunk));
        let fewest = pieces.min();
        fewest.ok_or_else(|| "the metadata names no chunk of it".to_string())
    }

    /// Whether this disk has this piece of the chunk.
    pub fn has(&self, chunk: &str, piece: u8, disk: DiskId) -> bool {
        let lies = self.0.get(chunk);
        let on = lies.and_then(|lies| lies.pieces.get(&piece));
        on.is_some_and(|disks| disks.contains(&disk))
    }

    /// The pieces of this chunk that are not at home; all six when no disk has any.
    pub fn away(&self, chunk: &str, homes: &[DiskId; SHARDS]) -> Vec<u8> {
        let lies = self.0.get(chunk);
        let at_home = |piece: u8, home: &DiskId| {
            let on = lies.and_then(|lies| lies.pieces.get(&piece));
            on.is_some_and(|disks| disks.contains(home))
        };
        (0..)
            .zip(homes)
            .filter(|(piece, home)| !at_home(*piece, home))
            .map(|(piece, _)| piece)
            .collect()
    }

    /// The first difference between these disks and what was on the same ones `before`. Chunks that were
    /// written since are left out, and so is every disk that was not asked now.
    pub fn moved_since(&self, before: &Held, disks: &BTreeSet<DiskId>) -> Option<String> {
        for (chunk, then) in &before.0 {
            let on = |lies: Option<&Lies>| -> BTreeSet<(u8, DiskId)> {
                let pieces = lies.into_iter().flat_map(|lies| &lies.pieces);
                pieces
                    .flat_map(|(piece, on)| on.iter().map(|disk| (*piece, *disk)))
                    .filter(|(_, disk)| disks.contains(disk))
                    .collect()
            };
            let (then, now) = (on(Some(then)), on(self.0.get(chunk)));
            if then != now {
                return Some(format!(
                    "chunk {chunk}: (piece, disk) {then:?} before, {now:?} now"
                ));
            }
        }
        None
    }
}

/// An object of the storage as its metadata has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub chunks: Vec<ChunkId>,
    /// Each time an object is written its version is higher.
    pub version: u64,
    /// When it was committed, by the clock of this computer.
    pub committed_at: UnixSecs,
}

/// Whether everything that has a name is where the map wants it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stand {
    /// Every piece of these chunks is at home.
    InPlace { chunks: usize },
    /// So many pieces are not at home, for example this one.
    NotYet { pieces: usize, example: String },
}

/// Compares the disks with the homes of `chunks`.
///
/// # Errors
/// The map has no place for a chunk.
pub fn stand(
    held: &Held,
    chunks: &BTreeSet<ChunkId>,
    homes: impl Fn(&str) -> Result<[DiskId; SHARDS], String>,
) -> Result<Stand, String> {
    let mut away = 0;
    let mut example = None;
    for chunk in chunks {
        let homes = homes(chunk)?;
        let pieces = held.away(chunk, &homes);
        away += pieces.len();
        if !pieces.is_empty() && example.is_none() {
            let on = held.0.get(chunk).map(|lies| &lies.pieces);
            example = Some(format!(
                "pieces {pieces:?} of chunk {chunk}: homes {homes:?}, on the disks {on:?}"
            ));
        }
    }
    Ok(match example {
        None => Stand::InPlace {
            chunks: chunks.len(),
        },
        Some(example) => Stand::NotYet {
            pieces: away,
            example,
        },
    })
}

/// The chunks whose first piece is gone from its home `disk`, with the five others left. The server of that disk does
/// the repair for them, and no other server does while it runs.
///
/// # Errors
/// The map has no place for a chunk.
pub fn first_is_gone(
    held: &Held,
    chunks: &BTreeSet<ChunkId>,
    disk: DiskId,
    homes: impl Fn(&str) -> Result<[DiskId; SHARDS], String>,
) -> Result<BTreeSet<ChunkId>, String> {
    let mut gone = BTreeSet::new();
    for chunk in chunks {
        let [first, ..] = homes(chunk)?;
        if first == disk && !held.has(chunk, 0, disk) && held.different(chunk) == SHARDS - 1 {
            gone.insert(chunk.clone());
        }
    }
    Ok(gone)
}

/// Whether a name of the storage leads to a chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Name {
    Leads,
    /// The metadata has read well and has no name for it.
    None,
    /// The node could not tell.
    NotKnown,
}

/// What a node found when it read all pieces of a chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    pub name: Name,
    /// None: six pieces are there with the right bytes, and the metadata says the same. Else what is wrong.
    pub fault: Option<String>,
}

impl Checked {
    /// A disk may list a piece whose bytes are torn. Only a check that has read all six is a proof.
    pub fn of(check: &ChunkCheck) -> Checked {
        let whole = check.shards.len() == SHARDS
            && check.level() == Level::Green
            && check.catalog_ok == Some(true)
            && check.fixed.is_empty();
        Checked {
            name: Name::of(check),
            fault: (!whole).then(|| format!("{check:?}")),
        }
    }
}

impl Name {
    /// Reads the answer of a node about one chunk. It compares with the metadata only after it has read a
    /// piece, so without one its silence says nothing.
    pub fn of(check: &ChunkCheck) -> Name {
        let read = check.shards.iter().any(|s| s.state == ShardState::Ok);
        match check.catalog_ok {
            Some(_) => Name::Leads,
            None if read => Name::None,
            None => Name::NotKnown,
        }
    }
}

/// The signed map of the run, and what follows from it for each chunk.
pub struct Homes {
    map: ClusterMap,
    placer: Placer,
}

impl Homes {
    pub fn of(map: ClusterMap) -> Homes {
        Homes {
            placer: Placer::new(&map),
            map,
        }
    }

    /// The homes of the six pieces of a chunk.
    ///
    /// # Errors
    /// It is no id of a chunk, or the map has no place for it.
    pub fn homes(&self, chunk: &str) -> Result<[DiskId; SHARDS], String> {
        let group = self.group(chunk)?;
        let place = self.placer.place(group);
        place
            .map(|place| place.disks)
            .map_err(|e| format!("group {group}: {e}"))
    }

    /// The placement group of a chunk, which follows from its id.
    ///
    /// # Errors
    /// It is no id of a chunk.
    pub fn group(&self, chunk: &str) -> Result<u32, String> {
        let id = hex::decode(chunk).map_err(|e| format!("chunk {chunk}: {e}"))?;
        let id = <[u8; 16]>::try_from(id.as_slice());
        let id = id.map_err(|e| format!("chunk {chunk}: {e}"))?;
        Ok(azlin_proto::placement::pg_of(&id))
    }

    fn server(&self, name: &str) -> Result<ServerId, String> {
        let server = self.map.servers.iter().find(|server| server.name == name);
        server
            .map(|server| server.id)
            .ok_or_else(|| format!("the map has no server {name}"))
    }

    /// The servers that vote on the metadata, by the map. Two servers have one voter, three and four have three.
    pub fn voting(&self) -> BTreeSet<String> {
        let voting = self.map.voting();
        let servers = self.map.servers.iter();
        let servers = servers.filter(|server| voting.contains(&server.id));
        servers.map(|server| server.name.clone()).collect()
    }

    /// Whether everything can still be read when any one server is gone, by the places that the map gives.
    pub fn survives_a_server(&self) -> bool {
        mapedit::survival(&self.map).server
    }

    /// The disks of a server.
    ///
    /// # Errors
    /// The map does not have it.
    pub fn disks(&self, name: &str) -> Result<BTreeSet<DiskId>, String> {
        let server = self.server(name)?;
        let disks = self.map.disks.iter().filter(|disk| disk.server == server);
        Ok(disks.map(|disk| disk.id).collect())
    }

    /// The server that answers a check of the group of this chunk while all run: the one with the home of
    /// the first piece.
    ///
    /// # Errors
    /// As [`Homes::homes`].
    pub fn answers_for(&self, chunk: &str) -> Result<&str, String> {
        let first = self.homes(chunk)?[0];
        let disk = self.map.disks.iter().find(|disk| disk.id == first);
        let server = disk.and_then(|disk| {
            let mut servers = self.map.servers.iter();
            servers.find(|server| server.id == disk.server)
        });
        server
            .map(|server| server.name.as_str())
            .ok_or_else(|| format!("the map has no server for disk {first}"))
    }

    /// Adds what lies on the disks of `node` now, from the index of each disk.
    ///
    /// # Errors
    /// The node gave no whole answer.
    pub async fn look(&self, node: &DevNode, held: &mut Held) -> Result<(), String> {
        for disk in self.disks(&node.name)? {
            let mut ask = PgDiskRequest {
                disk,
                limit: Some(PAGE),
                ..PgDiskRequest::default()
            };
            loop {
                let page: PgDiskList = answered(node, Route::PgDisk.path(), json!(ask)).await?;
                if !page.errors.is_empty() || page.epoch != self.map.epoch {
                    return Err(format!(
                        "{}, disk {disk}: epoch {} of the map, {:?}",
                        node.name, page.epoch, page.errors
                    ));
                }
                for piece in &page.entries {
                    held.add(&piece.chunk, piece.pg, piece.pos, disk);
                }
                if !page.more {
                    break;
                }
                let next = PgDiskRequest {
                    after_pg: page.next_pg,
                    after_chunk: page.next_chunk,
                    after_pos: page.next_pos,
                    ..ask.clone()
                };
                if next == ask {
                    return Err(format!("{}, disk {disk}: no next page", node.name));
                }
                ask = next;
            }
        }
        Ok(())
    }
}

/// The object with this key as the metadata on `node` has it; none when it has no such object.
///
/// # Errors
/// The node gave no answer, or the object has no chunk that could be looked for.
pub async fn named(node: &DevNode, bucket: &str, key: &str) -> Result<Option<Named>, String> {
    let ask = json!({"bucket": bucket, "key": key});
    let (status, text) = asked(node, Route::PgObject.path(), ask).await?;
    if status == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let object: PgObjectDoc = read(node, Route::PgObject.path(), status, &text)?;
    if object.deleted_at.is_some() {
        return Ok(None);
    }
    if object.chunks.is_empty() || object.chunks.iter().any(|chunk| !chunk.placed) {
        return Err(format!(
            "{}: {key} has no chunk with a place in the map: {:?}",
            node.name, object.chunks
        ));
    }
    Ok(Some(Named {
        chunks: object.chunks.into_iter().map(|c| c.chunk).collect(),
        version: object.version,
        committed_at: object.created_at,
    }))
}

/// What `node`, which answers for `group`, finds in the chunks of that group. It reads each of them whole.
///
/// # Errors
/// The node gave no answer.
pub async fn check(node: &DevNode, group: u32) -> Result<BTreeMap<ChunkId, Checked>, String> {
    let ask = json!({"pg": group, "deep": true});
    let check: NodeCheck = answered(node, Route::PgCheck.path(), ask).await?;
    let of = |check: &ChunkCheck| (check.chunk.clone(), Checked::of(check));
    Ok(check.chunks.iter().map(of).collect())
}

async fn asked(
    node: &DevNode,
    path: &str,
    body: serde_json::Value,
) -> Result<(StatusCode, String), String> {
    let fault = |e: reqwest::Error| format!("{} {path}: {e}", node.name);
    let answer = crate::ctl::ops::dev_admin(node)?
        .post(path)
        .timeout(ANSWER)
        .bearer_auth(node.admin_token.expose())
        .json(&body)
        .send()
        .await
        .map_err(fault)?;
    let status = answer.status();
    Ok((status, answer.text().await.map_err(fault)?))
}

fn read<T: serde::de::DeserializeOwned>(
    node: &DevNode,
    path: &str,
    status: StatusCode,
    text: &str,
) -> Result<T, String> {
    if !status.is_success() {
        return Err(format!("{} {path}: {status}: {text}", node.name));
    }
    serde_json::from_str(text).map_err(|e| format!("{} {path}: {e}", node.name))
}

async fn answered<T: serde::de::DeserializeOwned>(
    node: &DevNode,
    path: &str,
    body: serde_json::Value,
) -> Result<T, String> {
    let (status, text) = asked(node, path, body).await?;
    read(node, path, status, &text)
}

/// A write is confirmed when so many different pieces are on the disks. The sixth may still be missing.
const CONFIRMED_WITH: usize = SHARDS - 1;

/// Looks whether every one of these confirmed chunks has the pieces with which it was confirmed. All disks were
/// asked, and no server has lost one.
///
/// # Errors
/// A chunk has fewer.
pub fn as_confirmed(held: &Held, chunks: &BTreeSet<ChunkId>) -> Result<(), String> {
    for chunk in chunks {
        let different = held.different(chunk);
        if different < CONFIRMED_WITH {
            return Err(format!(
                "LOST: chunk {chunk} belongs to something that was confirmed, which needs {CONFIRMED_WITH} different pieces, and all disks together have {different}"
            ));
        }
    }
    Ok(())
}

/// Whether so many different pieces are too few to read a chunk.
pub const fn too_few(different: usize) -> bool {
    different < DATA_SHARDS
}

#[cfg(test)]
#[path = "pieces_tests.rs"]
mod tests;

//! The files of a copy: release files, uploads and pictures of people, kept in the repository's own
//! store by the hash of their content.
//!
//! LAYOUT. A file is cut into blocks of [`BLOCK`] bytes. A block is `b/<content id>.bin` under the
//! ref `refs/azlin/files/<xx>`, where `xx` is the first byte of its hash: 256 refs, so no ref and no
//! merge ever holds more than a part. The same content is there once, however many names it has. The
//! ref `refs/azlin/files/index` holds immutable records ([`crate::records`]):
//!
//! - `f/<xx>/`: one [`FileRecord`] per address (in 256 folders by its hash): what it belongs to, its name and size, the hash of the
//!   whole file and its blocks; or why it is still a link.
//! - `r/<xx>/`: one record per release, which names the block with the release itself (its text can be
//!   longer than a record).
//!
//! A newer record of the same address has a higher `seq` and wins; `seq` counts versions, it is no
//! time, so two runs over the same source write the same records. All of these are union refs: they
//! sync like the packs.
//!
//! A big file that is half read has a record under `refs/azlin-local/partial`. That ref is this computer's
//! own and is never pushed.

use std::collections::{BTreeMap, BTreeSet};

use azlin_cbor::{decode, encode, IntMap, IntMapBuilder, Limits, Value};
use azul_crypto::hash::Hasher;

use crate::algs::{default_hash, AlgId, HashId};
use crate::filelinks::plain_name;
use crate::limits::{cap_text, MAX_DIGEST_BYTES, MAX_NAME_IN_RECORD, MAX_URL_LEN};
use crate::model::Release;
use crate::ops::{id_text, OpsError, PackHasher, FORMAT};
use crate::records::{content_id, parse_record_path, record_path, MAX_RECORD_BYTES};
use crate::store::{ShardRepo, ShardStore, Skipped, StoreError, FILES_PREFIX};

/// One block: 8 MiB. A call reads one, so a file of any size needs this much memory.
pub const BLOCK: usize = 8 * 1024 * 1024;
/// The most blocks of one file (8 GiB): what one record can name.
pub const MAX_BLOCKS: usize = 1024;
/// The files one copy keeps.
pub const MAX_FILES: usize = 200_000;
const FILE_DIR: &str = "f";
const RELEASE_DIR: &str = "r";
const PARTIAL_DIR: &str = "p";
/// Not under `refs/azlin/`: a person who pushes `refs/azlin/*` must not carry it along.
const PARTIAL_REF: &str = "refs/azlin-local/partial";

/// The ref of the records.
#[must_use]
pub fn index_ref() -> String {
    format!("{FILES_PREFIX}index")
}

fn block_ref(id: &HashId) -> String {
    format!("{FILES_PREFIX}{:02x}", id.digest.first().copied().unwrap_or(0))
}

fn block_path(id: &HashId) -> String {
    format!("b/{}.bin", id_text(id))
}

/// What a file belongs to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Owner {
    /// The release with this tag.
    Release(String),
    /// The text of an issue, a pull request or a comment. The number is the first item that named it.
    Item(u64),
    /// The person with this identity id.
    Person(String),
}

impl Owner {
    fn parts(&self) -> (u64, String) {
        match self {
            Owner::Release(tag) => (1, tag.clone()),
            Owner::Item(number) => (2, number.to_string()),
            Owner::Person(id) => (3, id.clone()),
        }
    }

    fn from_parts(code: u64, name: &str) -> Result<Owner, OpsError> {
        let bad = OpsError::BadCode {
            what: "file owner",
            code,
        };
        match code {
            1 => Ok(Owner::Release(name.to_string())),
            2 => name.parse().map(Owner::Item).map_err(|_| bad),
            3 => Ok(Owner::Person(name.to_string())),
            _ => Err(bad),
        }
    }
}

/// Why a file is still a link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LinkReason {
    /// Seen, not read yet.
    NotYet,
    /// The host has no such file: it was deleted.
    Gone,
    /// The host refused it, or answered with a page that asks for a sign-in.
    Refused,
    /// Bigger than the size the person must agree to, and they did not.
    Ask,
    /// The copy has reached the size the person allowed.
    OverCap,
    /// Not on a host the forge keeps files on.
    Elsewhere,
    /// More blocks than one record names.
    TooBig,
    /// What came is not what the host announced (its size or its hash).
    Damaged,
    /// The repository is private and the file is behind a page that takes no token: nobody can say from
    /// here whether it is still there. The person can open it in the browser.
    Hidden,
}

/// Every reason with its number in a record and its word.
static REASONS: [(LinkReason, u64, &str); 9] = [
    (LinkReason::NotYet, 1, "not-yet"),
    (LinkReason::Gone, 2, "gone"),
    (LinkReason::Refused, 3, "refused"),
    (LinkReason::Ask, 4, "ask"),
    (LinkReason::OverCap, 5, "over-cap"),
    (LinkReason::Elsewhere, 6, "elsewhere"),
    (LinkReason::TooBig, 7, "too-big"),
    (LinkReason::Damaged, 8, "damaged"),
    (LinkReason::Hidden, 9, "hidden"),
];

impl LinkReason {
    /// A stable word for the report and the page.
    #[must_use]
    pub fn word(self) -> &'static str {
        REASONS.iter().find(|(r, _, _)| *r == self).map_or("", |(_, _, w)| w)
    }

    fn code(self) -> u64 {
        REASONS.iter().find(|(r, _, _)| *r == self).map_or(0, |(_, c, _)| *c)
    }

    fn from_code(code: u64) -> Result<LinkReason, OpsError> {
        REASONS
            .iter()
            .find(|(_, c, _)| *c == code)
            .map(|(r, _, _)| *r)
            .ok_or(OpsError::BadCode {
                what: "file state",
                code,
            })
    }

    /// Whether a later run asks the host again. A person's answer or a bigger cap changes the
    /// others only through the options.
    #[must_use]
    pub fn try_again(self) -> bool {
        matches!(
            self,
            LinkReason::NotYet | LinkReason::Refused | LinkReason::Damaged | LinkReason::Hidden
        )
    }
}

/// The content of a file: the hash of all of it, and its blocks in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Content {
    pub id: HashId,
    pub size: u64,
    pub blocks: Vec<HashId>,
}

/// One file of the source, by its address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRecord {
    pub url: String,
    pub owner: Owner,
    pub name: String,
    /// The version of this record: the highest one counts.
    pub seq: u64,
    pub state: Result<Content, LinkReason>,
    /// The size the host announced, when it did.
    pub announced: Option<u64>,
    /// What the host names this version of the file by (its hash, or an id): another one means the
    /// file behind the same address was replaced.
    pub version: Option<String>,
}

fn put_id(id: &HashId) -> Value {
    Value::Array(vec![Value::Uint(u64::from(id.alg.0)), Value::Bytes(id.digest.clone())])
}

fn get_id(value: &Value) -> Result<HashId, OpsError> {
    let bad = || OpsError::BadCode {
        what: "content id",
        code: 0,
    };
    let Value::Array(parts) = value else {
        return Err(bad());
    };
    match parts.as_slice() {
        [alg, Value::Bytes(digest)] if !digest.is_empty() && digest.len() <= MAX_DIGEST_BYTES => Ok(HashId {
            alg: AlgId(alg.as_uint().and_then(|n| u16::try_from(n).ok()).ok_or_else(bad)?),
            digest: digest.clone(),
        }),
        _ => Err(bad()),
    }
}

impl FileRecord {
    /// The canonical bytes.
    ///
    /// # Errors
    ///
    /// The codec's refusal.
    pub fn to_bytes(&self) -> Result<Vec<u8>, OpsError> {
        let (code, owner) = self.owner.parts();
        let mut m = IntMapBuilder::new()
            .put(1, Value::Uint(FORMAT))
            .put(2, Value::Text(cap_text(&self.url, MAX_URL_LEN).0))
            .put(3, Value::Uint(code))
            .put(4, Value::Text(cap_text(&owner, MAX_NAME_IN_RECORD).0))
            .put(5, Value::Text(cap_text(&self.name, MAX_NAME_IN_RECORD).0))
            .put(6, Value::Uint(self.seq));
        match &self.state {
            Ok(content) => {
                m = m
                    .put(7, Value::Uint(0))
                    .put(8, put_id(&content.id))
                    .put(9, Value::Uint(content.size))
                    .put(10, Value::Array(content.blocks.iter().map(put_id).collect()));
            }
            Err(reason) => m = m.put(7, Value::Uint(reason.code())),
        }
        if let Some(size) = self.announced {
            m = m.put(11, Value::Uint(size));
        }
        if let Some(version) = &self.version {
            m = m.put(12, Value::Text(cap_text(version, MAX_NAME_IN_RECORD).0));
        }
        Ok(encode(&m.build()?, &Limits::OBJECT)?)
    }

    /// A record from its bytes.
    ///
    /// # Errors
    ///
    /// The codec's refusal or a wrong shape.
    pub fn from_bytes(bytes: &[u8]) -> Result<FileRecord, OpsError> {
        let value = decode(bytes, &Limits::OBJECT)?;
        let mut m = IntMap::new(&value)?;
        let format = m.req_u64(1)?;
        if format != FORMAT {
            return Err(OpsError::Format(format));
        }
        let url = m.req_text(2)?.to_string();
        let code = m.req_u64(3)?;
        let owner = Owner::from_parts(code, m.req_text(4)?)?;
        // A record can come from anybody who may push: the name is shown and saved under.
        let name = plain_name(m.req_text(5)?);
        let seq = m.req_u64(6)?;
        let state_code = m.req_u64(7)?;
        let missing = OpsError::BadCode {
            what: "file content",
            code: state_code,
        };
        let id = m.opt_array(8)?.map(|l| get_id(&Value::Array(l.to_vec()))).transpose()?;
        let size = m.opt_u64(9)?;
        let blocks = m
            .opt_array(10)?
            .map(|l| l.iter().take(MAX_BLOCKS + 1).map(get_id).collect::<Result<Vec<_>, _>>())
            .transpose()?;
        let announced = m.opt_u64(11)?;
        let version = m.opt_text(12)?.map(str::to_string);
        m.finish()?;
        let state = if state_code == 0 {
            match (id, size, blocks) {
                (Some(id), Some(size), Some(blocks)) if blocks.len() <= MAX_BLOCKS => Ok(Content { id, size, blocks }),
                _ => return Err(missing),
            }
        } else {
            Err(LinkReason::from_code(state_code)?)
        };
        Ok(FileRecord {
            url,
            owner,
            name,
            seq,
            state,
            announced,
            version,
        })
    }
}

/// The part of a big file that is there already.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Partial {
    /// Counts the saves of one address: the highest one counts, also when it names fewer blocks
    /// (the file was replaced and began again).
    pub seq: u64,
    /// The host's tag (or time) of the file the blocks came from.
    pub etag: String,
    pub total: u64,
    pub blocks: Vec<HashId>,
}

/// What the copy knows about its files: the newest record of each address, and the releases.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileIndex {
    pub files: BTreeMap<String, FileRecord>,
    /// By [`release_key`]; the newest version of each.
    pub releases: BTreeMap<String, Release>,
    /// The version of the record of each release.
    release_seq: BTreeMap<String, (u64, HashId)>,
    pub skipped: Vec<Skipped>,
}

impl FileIndex {
    /// The record of an address.
    #[must_use]
    pub fn get(&self, url: &str) -> Option<&FileRecord> {
        self.files.get(url)
    }

    /// The file id and the name of an address that is in the copy.
    #[must_use]
    pub fn copied(&self, url: &str) -> Option<(String, String)> {
        let record = self.files.get(url)?;
        let content = record.state.as_ref().ok()?;
        Some((id_text(&content.id), record.name.clone()))
    }

    /// The record of a file by the id its links carry.
    #[must_use]
    pub fn by_id(&self, id: &str) -> Option<&FileRecord> {
        self.files
            .values()
            .find(|r| r.state.as_ref().is_ok_and(|c| id_text(&c.id) == id))
    }

    /// The bytes the copied files take, each content counted once.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        let mut seen = BTreeSet::new();
        self.files
            .values()
            .filter_map(|r| r.state.as_ref().ok())
            .filter(|c| seen.insert(&c.id))
            .map(|c| c.size)
            .fold(0, u64::saturating_add)
    }
}

/// What a release is kept under: its tag. Several drafts can carry one tag, and a draft has no
/// place of its own yet, so its address goes along.
#[must_use]
pub fn release_key(release: &Release) -> String {
    if release.draft {
        format!("{} {}", release.tag, release.url)
    } else {
        release.tag.clone()
    }
}

/// Which of two records of one address counts. The higher version, and with one exception: a link
/// does not hide a file that is here. It does when the link is about another version of the file,
/// which means that the source replaced it.
fn counts_more(a: &FileRecord, b: &FileRecord) -> bool {
    match (&a.state, &b.state) {
        (Ok(_), Err(_)) => !replaces(b, a),
        (Err(_), Ok(_)) => replaces(a, b),
        _ => a.seq > b.seq,
    }
}

/// Whether `link` is a newer record than `file` and of another version of the file.
fn replaces(link: &FileRecord, file: &FileRecord) -> bool {
    link.seq > file.seq && link.version.is_some() && link.version != file.version
}

/// Hashes a file as its blocks arrive.
pub(crate) struct Whole {
    hasher: Hasher,
    size: u64,
}

impl Whole {
    pub(crate) fn new() -> Self {
        Whole {
            hasher: Hasher::new(default_hash()),
            size: 0,
        }
    }

    pub(crate) fn update(&mut self, bytes: &[u8]) {
        self.hasher.update(bytes);
        self.size += bytes.len() as u64;
    }

    pub(crate) fn finish(self) -> (HashId, u64) {
        let id = HashId {
            alg: default_hash().id(),
            digest: self.hasher.finalize().bytes,
        };
        (id, self.size)
    }
}

impl<R: ShardRepo> ShardStore<R> {
    /// Keeps blocks (at most [`BLOCK`] bytes each) and gives their ids.
    ///
    /// # Errors
    ///
    /// [`StoreError::Limit`] for a block that is too big, or what the repository says.
    pub fn put_blocks(&mut self, blocks: &[&[u8]], hasher: &dyn PackHasher) -> Result<Vec<HashId>, StoreError> {
        let mut ids = Vec::with_capacity(blocks.len());
        let mut groups: BTreeMap<String, Vec<(String, &[u8])>> = BTreeMap::new();
        for bytes in blocks {
            if bytes.len() > BLOCK {
                return Err(StoreError::Limit(format!("a block is at most {BLOCK} bytes")));
            }
            let id = content_id(bytes, hasher)?;
            groups.entry(block_ref(&id)).or_default().push((block_path(&id), bytes));
            ids.push(id);
        }
        self.write_groups(groups, "file blocks")?;
        Ok(ids)
    }

    /// The bytes of one block, checked against its id.
    ///
    /// # Errors
    ///
    /// [`StoreError::Missing`] for a block that is not here, [`StoreError::Conflict`] for one whose
    /// bytes are not its name's.
    pub fn block(&self, id: &HashId, hasher: &dyn PackHasher) -> Result<Vec<u8>, StoreError> {
        let path = block_path(id);
        let tip = self.repo.ref_tip(&block_ref(id))?;
        let blob = self
            .files_of(tip.as_ref())?
            .into_iter()
            .find(|f| f.path == path)
            .ok_or_else(|| StoreError::Missing(path.clone()))?;
        let bytes = self
            .repo
            .read_blobs(&[blob.blob])?
            .into_iter()
            .next()
            .ok_or_else(|| StoreError::Missing(path.clone()))?;
        match hasher.digest(id.alg, &bytes) {
            Some(digest) if digest == id.digest => Ok(bytes),
            _ => Err(StoreError::Conflict(path)),
        }
    }

    /// Reads a file block by block into `sink` and checks its size and the hash of the whole.
    ///
    /// # Errors
    ///
    /// As [`ShardStore::block`]; [`StoreError::Conflict`] when the whole is not what the record says;
    /// what `sink` says.
    pub fn read_file(
        &self,
        content: &Content,
        hasher: &dyn PackHasher,
        sink: &mut dyn FnMut(&[u8]) -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        let mut whole = Whole::new();
        for id in &content.blocks {
            let bytes = self.block(id, hasher)?;
            whole.update(&bytes);
            sink(&bytes)?;
        }
        let (id, size) = whole.finish();
        // A record of a later version may use a hash this build does not make for a whole file:
        // its blocks were checked one by one.
        if size != content.size || (id.alg == content.id.alg && id != content.id) {
            return Err(StoreError::Conflict(id_text(&content.id)));
        }
        Ok(())
    }

    /// Writes records of files.
    ///
    /// # Errors
    ///
    /// What [`ShardStore::add_records`] says.
    pub fn save_files(&mut self, records: &[FileRecord], hasher: &dyn PackHasher) -> Result<usize, StoreError> {
        let bytes = records.iter().map(FileRecord::to_bytes).collect::<Result<Vec<_>, _>>()?;
        self.add_index(FILE_DIR, &bytes, hasher)
    }

    /// Writes records into the 256 folders of `dir`: a commit then writes one small folder anew and
    /// not the list of all files.
    fn add_index(&mut self, dir: &str, records: &[Vec<u8>], hasher: &dyn PackHasher) -> Result<usize, StoreError> {
        if records.is_empty() {
            return Ok(0);
        }
        let mut files = Vec::with_capacity(records.len());
        for bytes in records {
            if bytes.len() > MAX_RECORD_BYTES {
                return Err(StoreError::Limit(format!("a record of {} bytes", bytes.len())));
            }
            let id = content_id(bytes, hasher)?;
            let folder = id.digest.first().copied().unwrap_or(0);
            files.push((record_path(&format!("{dir}/{folder:02x}"), &id), bytes.as_slice()));
        }
        Ok(self.write_groups(BTreeMap::from([(index_ref(), files)]), "file records")?.written)
    }

    /// The records of every folder of `dir`, by id, each checked against its name.
    fn read_index(&self, dir: &str, hasher: &dyn PackHasher, skipped: &mut Vec<Skipped>) -> Result<Vec<(HashId, Vec<u8>)>, StoreError> {
        let tip = self.repo.ref_tip(&index_ref())?;
        let folder = format!("{dir}/");
        let mut wanted = Vec::new();
        for file in self.files_of(tip.as_ref())? {
            let Some((place, _)) = file.path.rsplit_once('/').filter(|(p, _)| p.starts_with(&folder)) else {
                continue;
            };
            match parse_record_path(place, &file.path) {
                Some(id) => wanted.push((file, id)),
                None => skipped.push(Skipped {
                    path: file.path,
                    code: "store-not-a-record",
                }),
            }
        }
        let blobs: Vec<String> = wanted.iter().map(|(f, _)| f.blob.clone()).collect();
        let mut out = Vec::with_capacity(wanted.len());
        for ((file, id), bytes) in wanted.into_iter().zip(self.repo.read_blobs(&blobs)?) {
            if hasher.digest(id.alg, &bytes).is_some_and(|d| d == id.digest) {
                out.push((id, bytes));
            } else {
                skipped.push(Skipped {
                    path: file.path,
                    code: "store-bad-hash",
                });
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(out)
    }

    /// Writes the releases that are not in `index` as they are now, and takes them into it.
    ///
    /// # Errors
    ///
    /// As [`ShardStore::put_blocks`].
    pub fn save_releases(
        &mut self,
        releases: &[Release],
        index: &mut FileIndex,
        hasher: &dyn PackHasher,
    ) -> Result<usize, StoreError> {
        let mut records = Vec::new();
        for release in releases {
            let key = release_key(release);
            if index.releases.get(&key) == Some(release) {
                continue;
            }
            let doc = serde_json::to_vec(release)
                .map_err(|_| StoreError::Limit(String::from("a release could not be written")))?;
            let blocks = self.put_blocks(&doc.chunks(BLOCK).collect::<Vec<_>>(), hasher)?;
            let Some(first) = blocks.first().filter(|_| blocks.len() == 1).cloned() else {
                return Err(StoreError::Limit(format!("a release is at most {BLOCK} bytes")));
            };
            let seq = index.release_seq.get(&key).map_or(1, |(s, _)| s + 1);
            let m = IntMapBuilder::new()
                .put(1, Value::Uint(FORMAT))
                .put(2, Value::Text(key.clone()))
                .put(3, Value::Uint(seq))
                .put(4, put_id(&first));
            let limits = Limits::OBJECT;
            records.push(encode(&m.build().map_err(OpsError::from)?, &limits).map_err(OpsError::from)?);
            index.release_seq.insert(key.clone(), (seq, first));
            index.releases.insert(key, release.clone());
        }
        self.add_index(RELEASE_DIR, &records, hasher)
    }

    /// Reads the list of the files and the releases.
    ///
    /// # Errors
    ///
    /// What the repository says. A record that is damaged is skipped and listed.
    pub fn file_index(&self, hasher: &dyn PackHasher) -> Result<FileIndex, StoreError> {
        let mut out = FileIndex::default();
        for (id, bytes) in self.read_index(FILE_DIR, hasher, &mut out.skipped)? {
            match FileRecord::from_bytes(&bytes) {
                Ok(record) => {
                    // The records come ordered by id, so two of one version end the same everywhere.
                    let newer = out.files.get(&record.url).is_none_or(|have| !counts_more(have, &record));
                    if newer {
                        out.files.insert(record.url.clone(), record);
                    }
                }
                Err(e) => out.skipped.push(Skipped {
                    path: record_path(FILE_DIR, &id),
                    code: e.code(),
                }),
            }
        }
        for (id, bytes) in self.read_index(RELEASE_DIR, hasher, &mut out.skipped)? {
            match release_pointer(&bytes) {
                Ok((tag, seq, block)) => {
                    if out.release_seq.get(&tag).is_none_or(|(s, _)| *s <= seq) {
                        out.release_seq.insert(tag, (seq, block));
                    }
                }
                Err(e) => out.skipped.push(Skipped {
                    path: record_path(RELEASE_DIR, &id),
                    code: e.code(),
                }),
            }
        }
        for (tag, (_, block)) in &out.release_seq {
            let release = self
                .block(block, hasher)
                .ok()
                .and_then(|b| serde_json::from_slice::<Release>(&b).ok());
            match release {
                Some(release) => {
                    out.releases.insert(tag.clone(), release);
                }
                None => out.skipped.push(Skipped {
                    path: block_path(block),
                    code: "store-release",
                }),
            }
        }
        Ok(out)
    }

    /// Remembers the part of a big file that is here, on this computer.
    pub(crate) fn save_partial(&mut self, url: &str, part: &Partial, hasher: &dyn PackHasher) -> Result<(), StoreError> {
        let m = IntMapBuilder::new()
            .put(1, Value::Uint(FORMAT))
            .put(2, Value::Text(url.to_string()))
            .put(3, Value::Text(part.etag.clone()))
            .put(4, Value::Uint(part.total))
            .put(5, Value::Array(part.blocks.iter().map(put_id).collect()))
            .put(6, Value::Uint(part.seq));
        let bytes = encode(&m.build().map_err(OpsError::from)?, &Limits::OBJECT).map_err(OpsError::from)?;
        self.add_records(PARTIAL_REF, PARTIAL_DIR, &[bytes], hasher)?;
        Ok(())
    }

    /// The part of the file at `url` that was remembered last.
    pub(crate) fn partial(&self, url: &str, hasher: &dyn PackHasher) -> Result<Option<Partial>, StoreError> {
        let mut best: Option<Partial> = None;
        for (_, bytes) in self.read_records(PARTIAL_REF, PARTIAL_DIR, hasher)?.records {
            let Ok((at, part)) = partial_from(&bytes) else {
                continue;
            };
            if at == url && best.as_ref().is_none_or(|b| b.seq < part.seq) {
                best = Some(part);
            }
        }
        Ok(best)
    }
}

fn release_pointer(bytes: &[u8]) -> Result<(String, u64, HashId), OpsError> {
    let value = decode(bytes, &Limits::OBJECT)?;
    let mut m = IntMap::new(&value)?;
    let format = m.req_u64(1)?;
    if format != FORMAT {
        return Err(OpsError::Format(format));
    }
    let tag = m.req_text(2)?.to_string();
    let seq = m.req_u64(3)?;
    let block = match m.opt_array(4)? {
        Some(list) => get_id(&Value::Array(list.to_vec()))?,
        None => {
            return Err(OpsError::BadCode {
                what: "release block",
                code: 0,
            })
        }
    };
    m.finish()?;
    Ok((tag, seq, block))
}

fn partial_from(bytes: &[u8]) -> Result<(String, Partial), OpsError> {
    let value = decode(bytes, &Limits::OBJECT)?;
    let mut m = IntMap::new(&value)?;
    let _ = m.req_u64(1)?;
    let url = m.req_text(2)?.to_string();
    let etag = m.req_text(3)?.to_string();
    let total = m.req_u64(4)?;
    let blocks = m
        .opt_array(5)?
        .map(|l| l.iter().take(MAX_BLOCKS).map(get_id).collect::<Result<Vec<_>, _>>())
        .transpose()?
        .unwrap_or_default();
    let seq = m.req_u64(6)?;
    m.finish()?;
    Ok((url, Partial { seq, etag, total, blocks }))
}

#[cfg(test)]
#[path = "files_test.rs"]
mod files_test;

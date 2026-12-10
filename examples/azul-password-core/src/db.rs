//! The vault in its database: [`read`] turns the tables into a [`VaultData`], [`write`] makes the
//! tables say what a [`VaultData`] says, in one transaction, rewriting only the items whose digest
//! changed. The schema is `schema.rs`'s.
//!
//! Folders: an item's `folder` ("Work/Servers") is a chain of `folders` rows. A group's id is a
//! digest of its full path, so the same folder made on two devices is one group. A group nobody
//! uses is dropped at the next write.
//!
//! Deletions: an item that is in the database and not in the data written is deleted, and its id
//! and the time of the write go into `deleted` (a tombstone). A tombstone is kept until the item
//! comes back with a later `modified`; at most [`TOMBSTONES_KEPT`] are kept, the oldest go first.

use std::collections::{BTreeMap, BTreeSet};

use azul_crypto::hash::{hash, HashAlg};

use crate::crypto::VaultError;
use crate::engine::{Cell, SqlEngine};
use crate::model::{Card, Field, Item, Kind, PastPassword, Vault};
use crate::schema;

/// The most tombstones a vault keeps.
pub const TOMBSTONES_KEPT: usize = 50_000;
/// The most earlier copies of one item a merge keeps.
pub const VERSIONS_KEPT: usize = 10;

/// An earlier copy of an item: what a merge replaced by a newer one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryVersion {
    pub entry_id: String,
    /// The item's `modified` of that copy.
    pub modified: u64,
    /// The item as JSON.
    pub body: String,
}

impl EntryVersion {
    fn key(&self) -> String {
        format!("{}/{}", self.entry_id, self.modified)
    }
}

/// One of the vault's own settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setting {
    pub value: String,
    pub modified: u64,
}

/// Everything a vault database holds, except the attachments' bytes (`attachment_*` below).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct VaultData {
    pub vault: Vault,
    /// Tombstones: an item's id and when it was deleted.
    pub deleted: BTreeMap<String, u64>,
    pub versions: Vec<EntryVersion>,
    pub settings: BTreeMap<String, Setting>,
}

/// What a [`write`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct WriteStats {
    pub added: usize,
    pub changed: usize,
    pub deleted: usize,
    pub unchanged: usize,
}

fn corrupt(e: impl std::fmt::Display) -> VaultError {
    VaultError::Corrupt(e.to_string())
}

/// The digest of an item: what the database compares to find what changed.
#[must_use]
pub fn item_digest(item: &Item) -> String {
    let json = serde_json::to_vec(item).unwrap_or_default();
    hex_sha256(&json)
}

/// The SHA-256 of `bytes` as lower-case hex: the digest of an item and of an attachment is stored
/// in the file this way, so the hash is the same on every device.
fn hex_sha256(bytes: &[u8]) -> String {
    hash(HashAlg::Sha256, bytes)
        .bytes
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The id of the group at `path` ("Work/Servers") in vault `vault_id`.
#[must_use]
pub fn folder_id(vault_id: &str, path: &str) -> String {
    let hex: String = hex_sha256(format!("azvault-group/{vault_id}/{path}").as_bytes())
        .chars()
        .take(32)
        .collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Login => "login",
        Kind::Card => "card",
        Kind::Note => "note",
        Kind::Identity => "identity",
        Kind::SshKey => "ssh_key",
    }
}

/// A kind a newer build wrote that this one does not know is shown as a note: the content is
/// still readable.
fn kind_of(name: &str) -> Kind {
    match name {
        "login" => Kind::Login,
        "card" => Kind::Card,
        "identity" => Kind::Identity,
        "ssh_key" => Kind::SshKey,
        _ => Kind::Note,
    }
}

/// Makes the tables of a new vault and writes `data` into them.
pub fn create(db: &dyn SqlEngine, data: &VaultData, now: u64) -> Result<WriteStats, VaultError> {
    schema::create(db)?;
    write(db, data, now)
}

/// The vault the database holds.
pub fn read(db: &dyn SqlEngine) -> Result<VaultData, VaultError> {
    schema::version(db)?;
    let meta = |key: &str| schema::meta(db, key);
    let mut vault = Vault {
        id: meta("vault_id")?.unwrap_or_default(),
        name: meta("vault_name")?.unwrap_or_default(),
        created: meta("created")?.and_then(|t| t.parse().ok()).unwrap_or(0),
        modified: meta("modified")?.and_then(|t| t.parse().ok()).unwrap_or(0),
        items: Vec::new(),
    };

    // The folders as paths.
    let folders = db
        .rows("SELECT id, parent_id, name FROM folders", &[])
        .map_err(corrupt)?;
    let by_id: BTreeMap<String, (String, String)> = folders
        .iter()
        .map(|r| (r[0].text(), (r[1].text(), r[2].text())))
        .collect();
    let path_of = |id: &str| -> String {
        let mut parts = Vec::new();
        let mut at = id.to_string();
        // A cycle in a damaged file stops at the number of folders.
        for _ in 0..=by_id.len() {
            match by_id.get(&at) {
                Some((parent, name)) => {
                    parts.push(name.clone());
                    at = parent.clone();
                }
                None => break,
            }
        }
        parts.reverse();
        parts.join("/")
    };

    let rows = db
        .rows(
            "SELECT id, folder_id, kind, title, username, password, totp, notes, favorite, \
             card_holder, card_brand, card_number, card_expiry, card_code, created, modified, \
             password_changed FROM entries ORDER BY id",
            &[],
        )
        .map_err(corrupt)?;
    let mut index: BTreeMap<String, usize> = BTreeMap::new();
    for r in &rows {
        let item = Item {
            id: r[0].text(),
            folder: path_of(&r[1].text()),
            kind: kind_of(&r[2].text()),
            title: r[3].text(),
            username: r[4].text(),
            password: r[5].text(),
            totp: r[6].text(),
            notes: r[7].text(),
            favorite: r[8].int() != 0,
            card: Card {
                holder: r[9].text(),
                brand: r[10].text(),
                number: r[11].text(),
                expiry: r[12].text(),
                code: r[13].text(),
            },
            created: r[14].uint(),
            modified: r[15].uint(),
            password_changed: r[16].uint(),
            ..Item::default()
        };
        index.insert(item.id.clone(), vault.items.len());
        vault.items.push(item);
    }
    for r in db
        .rows(
            "SELECT entry_id, url FROM entry_urls ORDER BY entry_id, position",
            &[],
        )
        .map_err(corrupt)?
    {
        if let Some(&i) = index.get(&r[0].text()) {
            vault.items[i].urls.push(r[1].text());
        }
    }
    for r in db
        .rows(
            "SELECT entry_id, tag FROM entry_tags ORDER BY entry_id, position",
            &[],
        )
        .map_err(corrupt)?
    {
        if let Some(&i) = index.get(&r[0].text()) {
            vault.items[i].tags.push(r[1].text());
        }
    }
    for r in db
        .rows(
            "SELECT entry_id, name, value, hidden FROM entry_fields ORDER BY entry_id, position",
            &[],
        )
        .map_err(corrupt)?
    {
        if let Some(&i) = index.get(&r[0].text()) {
            vault.items[i].fields.push(Field {
                name: r[1].text(),
                value: r[2].text(),
                hidden: r[3].int() != 0,
            });
        }
    }
    for r in db
        .rows(
            "SELECT entry_id, password, until FROM entry_history ORDER BY entry_id, position",
            &[],
        )
        .map_err(corrupt)?
    {
        if let Some(&i) = index.get(&r[0].text()) {
            vault.items[i].history.push(PastPassword {
                password: r[1].text(),
                until: r[2].uint(),
            });
        }
    }

    let deleted = db
        .rows("SELECT id, deleted FROM deleted", &[])
        .map_err(corrupt)?
        .iter()
        .map(|r| (r[0].text(), r[1].uint()))
        .collect();
    let versions = db
        .rows(
            "SELECT entry_id, modified, body FROM entry_versions ORDER BY entry_id, modified",
            &[],
        )
        .map_err(corrupt)?
        .iter()
        .map(|r| EntryVersion {
            entry_id: r[0].text(),
            modified: r[1].uint(),
            body: r[2].text(),
        })
        .collect();
    let settings = db
        .rows("SELECT key, value, modified FROM settings", &[])
        .map_err(corrupt)?
        .iter()
        .map(|r| {
            (
                r[0].text(),
                Setting {
                    value: r[1].text(),
                    modified: r[2].uint(),
                },
            )
        })
        .collect();
    Ok(VaultData {
        vault,
        deleted,
        versions,
        settings,
    })
}

/// Runs `body` inside a transaction: committed when it answers `Ok`, rolled back when it fails.
fn in_transaction<T>(
    db: &dyn SqlEngine,
    body: impl FnOnce() -> Result<T, VaultError>,
) -> Result<T, VaultError> {
    db.execute("BEGIN", &[]).map_err(corrupt)?;
    match body() {
        Ok(out) => {
            db.execute("COMMIT", &[]).map_err(corrupt)?;
            Ok(out)
        }
        Err(e) => {
            let _ = db.execute("ROLLBACK", &[]);
            Err(e)
        }
    }
}

/// The paths a folder is made of: "A/B/C" -> "A", "A/B", "A/B/C".
fn prefixes(folder: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = String::new();
    for part in folder.split('/').filter(|p| !p.is_empty()) {
        if !at.is_empty() {
            at.push('/');
        }
        at.push_str(part);
        out.push(at.clone());
    }
    out
}

/// Tidies what the database cannot hold apart: the folders of every item lose empty parts and the
/// spaces around a part ("A / B//C" is "A/B/C"). A save runs this first, so that what is written is
/// what is read back.
pub fn normalize(vault: &mut Vault) {
    for item in &mut vault.items {
        item.folder = clean_folder(&item.folder);
    }
}

/// The folder of an item with its slashes tidied: no empty parts.
fn clean_folder(folder: &str) -> String {
    folder
        .split('/')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

/// Makes the database say what `data` says: the meta rows, the folders, the items whose digest
/// changed (and the ones that are gone, with tombstones), the versions and the settings.
pub fn write(db: &dyn SqlEngine, data: &VaultData, now: u64) -> Result<WriteStats, VaultError> {
    in_transaction(db, || write_rows(db, data, now))
}

fn write_rows(db: &dyn SqlEngine, data: &VaultData, now: u64) -> Result<WriteStats, VaultError> {
    let run = |sql: &str, params: &[Cell]| db.execute(sql, params).map_err(corrupt);
    let vault = &data.vault;
    for (key, value) in [
        ("vault_id", vault.id.clone()),
        ("vault_name", vault.name.clone()),
        ("created", vault.created.to_string()),
        ("modified", vault.modified.to_string()),
        ("application", "AzPasswordManager".to_string()),
    ] {
        schema::set_meta(db, key, &value)?;
    }

    // The folders the items name.
    let mut wanted: BTreeMap<String, (String, String)> = BTreeMap::new();
    for item in &vault.items {
        let folder = clean_folder(&item.folder);
        let mut parent = String::new();
        for path in prefixes(&folder) {
            let id = folder_id(&vault.id, &path);
            let name = path.rsplit('/').next().unwrap_or(&path).to_string();
            wanted.insert(id.clone(), (parent.clone(), name));
            parent = id;
        }
    }
    let known: BTreeSet<String> = db
        .rows("SELECT id FROM folders", &[])
        .map_err(corrupt)?
        .iter()
        .map(|r| r[0].text())
        .collect();
    for id in known.iter().filter(|id| !wanted.contains_key(*id)) {
        run("DELETE FROM folders WHERE id = ?", &[Cell::from(id.as_str())])?;
    }
    for (id, (parent, name)) in &wanted {
        if !known.contains(id) {
            run(
                "INSERT INTO folders (id, parent_id, name, created, modified) VALUES (?, ?, ?, ?, ?)",
                &[
                    Cell::from(id.as_str()),
                    Cell::from(parent.as_str()),
                    Cell::from(name.as_str()),
                    Cell::from(now),
                    Cell::from(now),
                ],
            )?;
        }
    }

    // The items: what the database has (id and digest) against what is to be there.
    let had: BTreeMap<String, String> = db
        .rows("SELECT id, digest FROM entries", &[])
        .map_err(corrupt)?
        .iter()
        .map(|r| (r[0].text(), r[1].text()))
        .collect();
    let mut stats = WriteStats::default();
    let mut deleted = data.deleted.clone();
    let present: BTreeSet<&str> = vault.items.iter().map(|i| i.id.as_str()).collect();
    for id in had.keys().filter(|id| !present.contains(id.as_str())) {
        delete_entry(db, id)?;
        // The attachments of a deleted item go with it (a changed item keeps its own).
        run("DELETE FROM attachments WHERE entry_id = ?", &[Cell::from(id.as_str())])?;
        deleted.entry(id.clone()).or_insert(now);
        stats.deleted += 1;
    }
    for item in &vault.items {
        let digest = item_digest(item);
        match had.get(&item.id) {
            Some(old) if *old == digest => {
                stats.unchanged += 1;
                continue;
            }
            Some(_) => {
                delete_entry(db, &item.id)?;
                stats.changed += 1;
            }
            None => stats.added += 1,
        }
        insert_entry(db, item, &digest, &vault.id)?;
        // An item that is here is not deleted (it came back, or a merge kept it).
        deleted.remove(&item.id);
    }

    // The tombstones: the newest `TOMBSTONES_KEPT`.
    let mut tombstones: Vec<(&String, &u64)> = deleted.iter().collect();
    tombstones.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    tombstones.truncate(TOMBSTONES_KEPT);
    run("DELETE FROM deleted", &[])?;
    for (id, when) in tombstones {
        run(
            "INSERT INTO deleted (id, kind, deleted) VALUES (?, 'entry', ?)",
            &[Cell::from(id.as_str()), Cell::from(*when)],
        )?;
    }

    // The versions, at most `VERSIONS_KEPT` of an item (the newest).
    run("DELETE FROM entry_versions", &[])?;
    let mut kept: BTreeMap<&str, usize> = BTreeMap::new();
    let mut newest_first: Vec<&EntryVersion> = data.versions.iter().collect();
    newest_first.sort_by_key(|v| std::cmp::Reverse(v.modified));
    for v in newest_first {
        let n = kept.entry(v.entry_id.as_str()).or_insert(0);
        if *n >= VERSIONS_KEPT {
            continue;
        }
        *n += 1;
        run(
            "INSERT INTO entry_versions (version_key, entry_id, modified, body) VALUES (?, ?, ?, ?)",
            &[
                Cell::from(v.key()),
                Cell::from(v.entry_id.as_str()),
                Cell::from(v.modified),
                Cell::from(v.body.as_str()),
            ],
        )?;
    }

    run("DELETE FROM settings", &[])?;
    for (key, s) in &data.settings {
        run(
            "INSERT INTO settings (key, value, modified) VALUES (?, ?, ?)",
            &[
                Cell::from(key.as_str()),
                Cell::from(s.value.as_str()),
                Cell::from(s.modified),
            ],
        )?;
    }
    Ok(stats)
}

fn delete_entry(db: &dyn SqlEngine, id: &str) -> Result<(), VaultError> {
    for table in [
        "entry_urls",
        "entry_tags",
        "entry_fields",
        "entry_history",
    ] {
        db.execute(
            &format!("DELETE FROM {table} WHERE entry_id = ?"),
            &[Cell::from(id)],
        )
        .map_err(corrupt)?;
    }
    db.execute("DELETE FROM entries WHERE id = ?", &[Cell::from(id)])
        .map_err(corrupt)?;
    Ok(())
}

fn insert_entry(
    db: &dyn SqlEngine,
    item: &Item,
    digest: &str,
    vault_id: &str,
) -> Result<(), VaultError> {
    let folder = clean_folder(&item.folder);
    let group = if folder.is_empty() {
        String::new()
    } else {
        folder_id(vault_id, &folder)
    };
    db.execute(
        "INSERT INTO entries (id, folder_id, kind, title, username, password, totp, notes, \
         favorite, card_holder, card_brand, card_number, card_expiry, card_code, created, \
         modified, password_changed, digest) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        &[
            Cell::from(item.id.as_str()),
            Cell::from(group),
            Cell::from(kind_name(item.kind)),
            Cell::from(item.title.as_str()),
            Cell::from(item.username.as_str()),
            Cell::from(item.password.as_str()),
            Cell::from(item.totp.as_str()),
            Cell::from(item.notes.as_str()),
            Cell::from(item.favorite),
            Cell::from(item.card.holder.as_str()),
            Cell::from(item.card.brand.as_str()),
            Cell::from(item.card.number.as_str()),
            Cell::from(item.card.expiry.as_str()),
            Cell::from(item.card.code.as_str()),
            Cell::from(item.created),
            Cell::from(item.modified),
            Cell::from(item.password_changed),
            Cell::from(digest),
        ],
    )
    .map_err(corrupt)?;
    let position = |n: usize| Cell::from(n as u64);
    for (n, url) in item.urls.iter().enumerate() {
        db.execute(
            "INSERT INTO entry_urls (entry_id, position, url) VALUES (?, ?, ?)",
            &[Cell::from(item.id.as_str()), position(n), Cell::from(url.as_str())],
        )
        .map_err(corrupt)?;
    }
    for (n, tag) in item.tags.iter().enumerate() {
        db.execute(
            "INSERT INTO entry_tags (entry_id, position, tag) VALUES (?, ?, ?)",
            &[Cell::from(item.id.as_str()), position(n), Cell::from(tag.as_str())],
        )
        .map_err(corrupt)?;
    }
    for (n, f) in item.fields.iter().enumerate() {
        db.execute(
            "INSERT INTO entry_fields (entry_id, position, name, value, hidden) \
             VALUES (?, ?, ?, ?, ?)",
            &[
                Cell::from(item.id.as_str()),
                position(n),
                Cell::from(f.name.as_str()),
                Cell::from(f.value.as_str()),
                Cell::from(f.hidden),
            ],
        )
        .map_err(corrupt)?;
    }
    for (n, p) in item.history.iter().enumerate() {
        db.execute(
            "INSERT INTO entry_history (entry_id, position, password, until) \
             VALUES (?, ?, ?, ?)",
            &[
                Cell::from(item.id.as_str()),
                position(n),
                Cell::from(p.password.as_str()),
                Cell::from(p.until),
            ],
        )
        .map_err(corrupt)?;
    }
    Ok(())
}

// ==== Attachments ====

/// The most bytes of one attachment.
pub const ATTACHMENT_MAX: usize = 64 * 1024 * 1024;

/// An attachment's facts, without its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttachmentInfo {
    pub id: String,
    pub entry_id: String,
    pub name: String,
    pub media_type: String,
    pub size: u64,
    pub sha256: String,
    pub created: u64,
}

/// Attaches `bytes` to the item `entry_id`; the new attachment's id. A file past
/// [`ATTACHMENT_MAX`] is refused with a sentence that says so.
pub fn attachment_put(
    db: &dyn SqlEngine,
    entry_id: &str,
    name: &str,
    media_type: &str,
    bytes: &[u8],
    now: u64,
) -> Result<String, VaultError> {
    if bytes.len() > ATTACHMENT_MAX {
        return Err(VaultError::Unsupported(format!(
            "the attachment is {} bytes, more than the limit of {ATTACHMENT_MAX} bytes",
            bytes.len()
        )));
    }
    let known = db
        .rows("SELECT id FROM entries WHERE id = ?", &[Cell::from(entry_id)])
        .map_err(corrupt)?;
    if known.is_empty() {
        return Err(VaultError::Unsupported(
            "the item to attach to is not in the vault".to_string(),
        ));
    }
    let id = crate::crypto::random_hex(16)?;
    let sha = hex_sha256(bytes);
    db.execute(
        "INSERT INTO attachments (id, entry_id, name, media_type, size, sha256, created, data) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        &[
            Cell::from(id.as_str()),
            Cell::from(entry_id),
            Cell::from(name.chars().take(255).collect::<String>()),
            Cell::from(media_type.chars().take(127).collect::<String>()),
            Cell::from(bytes.len() as u64),
            Cell::from(sha),
            Cell::from(now),
            Cell::Blob(bytes.to_vec()),
        ],
    )
    .map_err(corrupt)?;
    Ok(id)
}

/// The attachments of an item, or of every item (`entry_id` = `None`).
pub fn attachment_list(
    db: &dyn SqlEngine,
    entry_id: Option<&str>,
) -> Result<Vec<AttachmentInfo>, VaultError> {
    let (sql, params): (&str, Vec<Cell>) = match entry_id {
        Some(id) => (
            "SELECT id, entry_id, name, media_type, size, sha256, created FROM attachments \
             WHERE entry_id = ? ORDER BY created, id",
            vec![Cell::from(id)],
        ),
        None => (
            "SELECT id, entry_id, name, media_type, size, sha256, created FROM attachments \
             ORDER BY created, id",
            Vec::new(),
        ),
    };
    Ok(db
        .rows(sql, &params)
        .map_err(corrupt)?
        .iter()
        .map(|r| AttachmentInfo {
            id: r[0].text(),
            entry_id: r[1].text(),
            name: r[2].text(),
            media_type: r[3].text(),
            size: r[4].uint(),
            sha256: r[5].text(),
            created: r[6].uint(),
        })
        .collect())
}

/// The bytes of an attachment.
pub fn attachment_get(db: &dyn SqlEngine, id: &str) -> Result<Option<Vec<u8>>, VaultError> {
    let rows = db
        .rows("SELECT data FROM attachments WHERE id = ?", &[Cell::from(id)])
        .map_err(corrupt)?;
    Ok(rows.first().and_then(|r| r.first()).map(Cell::blob))
}

/// Removes an attachment.
pub fn attachment_delete(db: &dyn SqlEngine, id: &str) -> Result<(), VaultError> {
    db.execute("DELETE FROM attachments WHERE id = ?", &[Cell::from(id)])
        .map_err(corrupt)?;
    Ok(())
}

/// Brings the attachments of `remote` into `local` for a merge: the ones `local` lacks whose item
/// is in `local` and not deleted; and drops the ones whose item is gone from `local`.
pub fn merge_attachments(local: &dyn SqlEngine, remote: &dyn SqlEngine) -> Result<usize, VaultError> {
    let have: BTreeSet<String> = attachment_list(local, None)?
        .into_iter()
        .map(|a| a.id)
        .collect();
    let items: BTreeSet<String> = local
        .rows("SELECT id FROM entries", &[])
        .map_err(corrupt)?
        .iter()
        .map(|r| r[0].text())
        .collect();
    let mut copied = 0;
    for info in attachment_list(remote, None)? {
        if have.contains(&info.id) || !items.contains(&info.entry_id) {
            continue;
        }
        if let Some(bytes) = attachment_get(remote, &info.id)? {
            local
                .execute(
                    "INSERT INTO attachments (id, entry_id, name, media_type, size, sha256, \
                     created, data) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                    &[
                        Cell::from(info.id.as_str()),
                        Cell::from(info.entry_id.as_str()),
                        Cell::from(info.name.as_str()),
                        Cell::from(info.media_type.as_str()),
                        Cell::from(info.size),
                        Cell::from(info.sha256.as_str()),
                        Cell::from(info.created),
                        Cell::Blob(bytes),
                    ],
                )
                .map_err(corrupt)?;
            copied += 1;
        }
    }
    for info in attachment_list(local, None)? {
        if !items.contains(&info.entry_id) {
            attachment_delete(local, &info.id)?;
        }
    }
    Ok(copied)
}

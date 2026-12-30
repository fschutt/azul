//! What an account takes along when it moves to another group.
//!
//! An account is more than one kind of rows. The registry has who is in it, the signed logs of its team and its spaces, and its links. The
//! list of its files is somewhere else. Whoever keeps such rows gives them as one part, in one canonical form: the same rows always give
//! the same bytes.
//! [`export_all`] takes all parts and a hash over them, and [`import_all`] writes no part before every one has been checked.
//!
//! Example: the list of files of a company arrives with one byte changed. The new group has read the other parts by then, but
//! written none, and says which part is wrong. The company stays where it was.

use azlin_proto::control::ReadOnlyWhy;
use azlin_regbase::{AccountId, LogIndex};
use azlin_registry::{dump_account, load_dump, AccountDump, DumpError, RegistryStore, StoreError};
use azlin_seams::{Hash48, Hash48Writer};
use thiserror::Error;

/// What the hash over all parts begins with.
const MOVE_DOMAIN: &str = "azlin-account-move-v1";

/// What the hash of one part begins with.
const PART_DOMAIN: &str = "azlin-account-move-part-v1";

/// The parts of an account, in the order in which they travel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PartName {
    /// What the registry has of it: members, devices, sessions, groups and the paid plan, the signed logs of its team and its spaces with
    /// the wrapped keys, and its links. They travel together, because the rows are only right together with the logs they come from.
    Registry,
    /// The list of its files, their versions, and the logs that were not put together yet.
    Objects,
}

impl PartName {
    /// All of them. An account moves with each one or not at all.
    pub const ALL: [PartName; 2] = [PartName::Registry, PartName::Objects];

    /// The name as it goes into the hash. It never changes.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            PartName::Registry => "registry",
            PartName::Objects => "objects",
        }
    }
}

/// The rows of one part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartBlob {
    pub part: PartName,
    pub rows: Vec<u8>,
}

impl PartBlob {
    /// The hash of the rows, under the name of the part and the account.
    #[must_use]
    pub fn hash(&self, account: &AccountId) -> Hash48 {
        let mut hash = Hash48Writer::new(PART_DOMAIN);
        hash.part(self.part.name().as_bytes());
        hash.part(account.as_bytes());
        hash.part(&self.rows);
        hash.finish()
    }
}

/// What a group has of one part of an account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stored {
    /// It does not have the account.
    Nothing,
    /// The rows in their canonical form. An account without a single link has rows here too: a form that says "no link".
    Rows(Vec<u8>),
}

/// Why a part cannot be read, checked or written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PartError {
    #[error("the group does not have this account")]
    NoSuchAccount,
    /// The rows can still change, so a copy of them would be old at once.
    #[error("the account takes writes")]
    NotHeld,
    #[error("the rows are not in their form")]
    Malformed,
    /// They are of another account, or were changed on their way.
    #[error("the rows do not belong to this account")]
    Foreign,
    #[error("the group already has other rows of this account")]
    Exists,
    /// It was erased, or its deletion is under way. A move would bring it back.
    #[error("the account was erased, or its deletion is under way")]
    Erased,
    /// It has more rows than fit into one piece.
    #[error("the account is too large to move in one piece")]
    TooLarge,
    #[error("store: {0}")]
    Store(#[from] StoreError),
}

/// One kind of rows, in one group.
///
/// Caller: each unit that keeps rows of accounts writes one. The registry's is [`RegistryPart`].
pub trait AccountPart {
    fn name(&self) -> PartName;

    /// The rows that this group has of `account`.
    fn stored(&self, account: &AccountId) -> Result<Stored, PartError>;

    /// Whether `rows` can be written as they are: they are in their form, and all of them belong to `account`. It does
    /// not write them.
    fn check(&self, account: &AccountId, rows: &[u8]) -> Result<(), PartError>;

    /// Writes `rows` in one step: all of them or none.
    fn import(&mut self, account: &AccountId, rows: &[u8]) -> Result<(), PartError>;
}

/// What an account consists of: the hash of each part, and one over all of them.
///
/// Two groups have the same rows of an account when their manifests are equal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveManifest {
    account: AccountId,
    parts: Vec<(PartName, Hash48)>,
    total: Hash48,
}

impl MoveManifest {
    /// The manifest of these parts, which are all parts in their order.
    fn of(account: &AccountId, blobs: &[PartBlob]) -> MoveManifest {
        let parts: Vec<(PartName, Hash48)> =
            blobs.iter().map(|b| (b.part, b.hash(account))).collect();
        let total = total_of(account, &parts);
        MoveManifest {
            account: *account,
            parts,
            total,
        }
    }

    /// The manifest that another server sent. None when its hash over all parts is not that of its parts.
    #[must_use]
    pub fn received(
        account: AccountId,
        parts: Vec<(PartName, Hash48)>,
        total: Hash48,
    ) -> Option<MoveManifest> {
        (total_of(&account, &parts) == total).then_some(MoveManifest {
            account,
            parts,
            total,
        })
    }

    #[must_use]
    pub fn account(&self) -> &AccountId {
        &self.account
    }

    #[must_use]
    pub fn parts(&self) -> &[(PartName, Hash48)] {
        &self.parts
    }

    /// The hash over everything. It is all that has to be compared.
    #[must_use]
    pub fn total(&self) -> Hash48 {
        self.total
    }
}

fn total_of(account: &AccountId, parts: &[(PartName, Hash48)]) -> Hash48 {
    let mut hash = Hash48Writer::new(MOVE_DOMAIN);
    hash.part(account.as_bytes());
    for (name, part) in parts {
        hash.part(name.name().as_bytes());
        hash.part(part.as_bytes());
    }
    hash.finish()
}

/// Why an account was not exported. There is never half of one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ExportError {
    /// The group was read at an entry before the one that holds the writes back. A write between the two would be lost.
    #[error(
        "the rows were read at entry {read}, before the writes were held back at entry {held}"
    )]
    BeforeTheHold { read: LogIndex, held: LogIndex },
    /// These are not all parts in their order.
    #[error("the parts are not complete, or not in their order")]
    WrongParts,
    #[error("{0:?}: {1}")]
    Part(PartName, PartError),
}

/// Everything that a group has of `account`, with its manifest. The group was read at the entry `read`, and its writes
/// are held back since the entry `held`.
pub fn export_all(
    parts: &[&dyn AccountPart],
    account: &AccountId,
    read: LogIndex,
    held: LogIndex,
) -> Result<(Vec<PartBlob>, MoveManifest), ExportError> {
    if read < held {
        return Err(ExportError::BeforeTheHold { read, held });
    }
    if !parts.iter().map(|p| p.name()).eq(PartName::ALL) {
        return Err(ExportError::WrongParts);
    }
    let mut blobs = Vec::with_capacity(parts.len());
    for part in parts {
        let name = part.name();
        match part.stored(account) {
            Ok(Stored::Rows(rows)) => blobs.push(PartBlob { part: name, rows }),
            Ok(Stored::Nothing) => {
                return Err(ExportError::Part(name, PartError::NoSuchAccount));
            }
            Err(why) => return Err(ExportError::Part(name, why)),
        }
    }
    let manifest = MoveManifest::of(account, &blobs);
    Ok((blobs, manifest))
}

/// Why an account was not taken in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ImportError {
    #[error("the manifest is of another account")]
    OtherAccount,
    /// One is missing, one is too many, or they are in another order.
    #[error("the parts are not complete, or not in their order")]
    WrongParts,
    /// A byte of it was changed on its way.
    #[error("the part {0:?} does not have the hash that the manifest says")]
    HashMismatch(PartName),
    /// No part was written, unless the store failed while it wrote. Then the same call again goes on.
    #[error("{0:?}: {1}")]
    Part(PartName, PartError),
}

/// Writes an account into a group that does not have it. First every part is checked, then the first one is written.
///
/// When the server fails in between, the same call again writes the parts that are missing. A part that is there with the
/// same rows is left alone, and one with other rows is an error.
pub fn import_all(
    parts: &mut [&mut dyn AccountPart],
    account: &AccountId,
    blobs: &[PartBlob],
    manifest: &MoveManifest,
) -> Result<(), ImportError> {
    if manifest.account() != account {
        return Err(ImportError::OtherAccount);
    }
    let complete = blobs.iter().map(|b| b.part).eq(PartName::ALL)
        && parts.iter().map(|p| p.name()).eq(PartName::ALL)
        && manifest
            .parts()
            .iter()
            .map(|(name, _)| *name)
            .eq(PartName::ALL);
    if !complete {
        return Err(ImportError::WrongParts);
    }
    for (blob, (name, hash)) in blobs.iter().zip(manifest.parts()) {
        if blob.hash(account) != *hash {
            return Err(ImportError::HashMismatch(*name));
        }
    }
    let mut missing = Vec::with_capacity(blobs.len());
    for (part, blob) in parts.iter().zip(blobs) {
        let failed = |why| ImportError::Part(blob.part, why);
        part.check(account, &blob.rows).map_err(failed)?;
        match part.stored(account).map_err(failed)? {
            Stored::Nothing => missing.push(blob.part),
            Stored::Rows(rows) if rows == blob.rows => {}
            Stored::Rows(_) => return Err(failed(PartError::Exists)),
        }
    }
    for (part, blob) in parts.iter_mut().zip(blobs) {
        if missing.contains(&blob.part) {
            part.import(account, &blob.rows)
                .map_err(|why| ImportError::Part(blob.part, why))?;
        }
    }
    Ok(())
}

/// The registry's part ([`PartName::Registry`]).
pub struct RegistryPart<'a, S: RegistryStore> {
    store: &'a mut S,
}

impl<'a, S: RegistryStore> RegistryPart<'a, S> {
    pub fn new(store: &'a mut S) -> RegistryPart<'a, S> {
        RegistryPart { store }
    }
}

fn part_error(why: DumpError) -> PartError {
    match why {
        DumpError::NotFound => PartError::NoSuchAccount,
        DumpError::Exists => PartError::Exists,
        DumpError::DigestMismatch | DumpError::ForeignRow | DumpError::BrokenLog => {
            PartError::Foreign
        }
        DumpError::TooManyEntries { .. } | DumpError::TooLong { .. } => PartError::TooLarge,
        DumpError::Erased => PartError::Erased,
        DumpError::Store(why) => PartError::Store(why),
        DumpError::Malformed(_) => PartError::Malformed,
    }
}

/// The dump in `rows`, when it is one of `account` that says so of itself, taken while the writes were held back.
fn dump_of(account: &AccountId, rows: &[u8]) -> Result<AccountDump, PartError> {
    let dump = AccountDump::from_bytes(rows).map_err(part_error)?;
    if dump.account.account != *account || dump.rows_digest() != dump.digest {
        return Err(PartError::Foreign);
    }
    if !dump.account.holds.contains(ReadOnlyWhy::Moving) {
        return Err(PartError::NotHeld);
    }
    Ok(dump)
}

impl<S: RegistryStore> AccountPart for RegistryPart<'_, S> {
    fn name(&self) -> PartName {
        PartName::Registry
    }

    /// An error while the account takes writes.
    fn stored(&self, account: &AccountId) -> Result<Stored, PartError> {
        let dump = match dump_account(&*self.store, account) {
            Ok(dump) => dump,
            Err(DumpError::NotFound) => return Ok(Stored::Nothing),
            Err(why) => return Err(part_error(why)),
        };
        if !dump.account.holds.contains(ReadOnlyWhy::Moving) {
            return Err(PartError::NotHeld);
        }
        Ok(Stored::Rows(dump.to_bytes()))
    }

    fn check(&self, account: &AccountId, rows: &[u8]) -> Result<(), PartError> {
        dump_of(account, rows).map(|_| ())
    }

    fn import(&mut self, account: &AccountId, rows: &[u8]) -> Result<(), PartError> {
        let dump = dump_of(account, rows)?;
        load_dump(self.store, &dump).map_err(part_error)
    }
}

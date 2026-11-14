//! Moving an account out of a metadata group and into another (planning/architecture.md section
//! 2.4: "an account moves to another group whole"; build unit S9, lane W1-S9a).
//!
//! [`dump_account`] reads every row of one account through the bounded pages of a registry view and
//! gives them with the account's digest ([`crate::digest::account_digest`]); [`load_dump`] checks
//! that the digest is the digest of the rows, that every row belongs to the account and that the
//! account does not exist yet, and writes the rows in ONE commit. A dump has a canonical byte form
//! ([`AccountDump::to_bytes`] and the strict [`AccountDump::from_bytes`]) so that the account move
//! of S34b can carry it as a blob; a byte that was changed anywhere is refused (a malformed dump,
//! or a digest that does not match).
//!
//! What a dump holds: the account row, its members, devices and families in key order, the
//! revocations tied to them (see `digest`) and its log lines. The account's OPAQUE setup moves with
//! its row (planning/architecture.md section 5.3 `opaque_setup`: "it moves with the account"), byte
//! for byte. What it does not hold: the team-log segment, the spaces, the links and the objects:
//! the other units' parts of the move.

use azlin_regbase::AccountId;

use crate::canon::{Canon, Reader, Writer};
use crate::digest::{collect_account, digest_of_rows, AccountRows};
use crate::error::{CanonError, DumpError};
use crate::rows::{
    AccountRow, DeviceRow, FamilyRow, LogLine, MemberRow, RevocationRow, RevocationSubject,
};
use crate::store::{Change, RegistryRead, RegistryStore};

/// The first bytes of a dump's byte form: its format and version.
pub const DUMP_MAGIC: &str = "azlin-account-dump-v1";

/// The longest magic a reader accepts.
const MAGIC_MAX_LEN: usize = 64;

/// Every row of one account and its digest.
///
/// Implements planning/architecture.md section 2.4 (the account move exports "the account's rows
/// ... with a hash of the exported state").
///
/// Caller: `dump_account`, `load_dump`; S34b (`RegistryPart`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountDump {
    /// The account's row.
    pub account: AccountRow,
    /// Its members, in member-id order.
    pub members: Vec<MemberRow>,
    /// Its devices, in device-id order.
    pub devices: Vec<DeviceRow>,
    /// Its token families, in family-id order.
    pub families: Vec<FamilyRow>,
    /// The revocations tied to its families, devices and members, in subject order.
    pub revocations: Vec<RevocationRow>,
    /// Its log lines, oldest first.
    pub log: Vec<LogLine>,
    /// The digest of the rows above (`account_digest`).
    pub digest: [u8; 32],
}

impl AccountDump {
    /// The rows as the digest functions read them.
    fn rows(&self) -> AccountRows {
        AccountRows {
            account: Some(self.account.clone()),
            members: self.members.clone(),
            devices: self.devices.clone(),
            families: self.families.clone(),
            revocations: self.revocations.clone(),
            log: self.log.clone(),
        }
    }

    /// The digest of the rows of this dump (what `digest` must equal).
    pub fn rows_digest(&self) -> [u8; 32] {
        digest_of_rows(&self.account.account, &self.rows())
    }

    /// The canonical byte form: the magic, the account row, the five sections and the digest.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.blob(DUMP_MAGIC.as_bytes());
        self.account.put(&mut w);
        self.members.put(&mut w);
        self.devices.put(&mut w);
        self.families.put(&mut w);
        self.revocations.put(&mut w);
        self.log.put(&mut w);
        w.raw(&self.digest);
        w.into_bytes()
    }

    /// The dump of canonical bytes. Strict: all bytes are read, none is left, and every value is in
    /// its canonical form. It does NOT check the digest (that is [`load_dump`]'s).
    pub fn from_bytes(bytes: &[u8]) -> Result<AccountDump, DumpError> {
        let mut r = Reader::new(bytes);
        if r.blob(MAGIC_MAX_LEN)? != DUMP_MAGIC.as_bytes() {
            return Err(DumpError::Malformed(CanonError::BadValue("dump magic")));
        }
        let dump = AccountDump {
            account: AccountRow::get(&mut r)?,
            members: Vec::<MemberRow>::get(&mut r)?,
            devices: Vec::<DeviceRow>::get(&mut r)?,
            families: Vec::<FamilyRow>::get(&mut r)?,
            revocations: Vec::<RevocationRow>::get(&mut r)?,
            log: Vec::<LogLine>::get(&mut r)?,
            digest: r.array::<32>()?,
        };
        r.finish()?;
        Ok(dump)
    }
}

/// Every row of one account, with the digest of what was read. `NotFound` when there is no such
/// account; a failed read is a `Store` error, never a smaller dump. Complete whatever the number of
/// rows (it reads page after page).
///
/// Implements planning/architecture.md section 2.4 ("exports the account's rows").
///
/// Caller: S34b (the registry's part of an account move, `RegistryPart::export`).
pub fn dump_account(r: &impl RegistryRead, id: &AccountId) -> Result<AccountDump, DumpError> {
    let rows = collect_account(r, id)?;
    let digest = digest_of_rows(id, &rows);
    let AccountRows {
        account,
        members,
        devices,
        families,
        revocations,
        log,
    } = rows;
    Ok(AccountDump {
        account: account.ok_or(DumpError::NotFound)?,
        members,
        devices,
        families,
        revocations,
        log,
        digest,
    })
}

/// Whether a revocation row belongs to the dump's account: its subject is one of the dump's
/// families or devices, or a member of the account.
fn revocation_belongs(dump: &AccountDump, row: &RevocationRow) -> bool {
    match row.subject {
        RevocationSubject::Family(id) => dump.families.iter().any(|f| f.family == id),
        RevocationSubject::Device(id) => dump.devices.iter().any(|d| d.device == id),
        RevocationSubject::Member(account, _) => account == dump.account.account,
        RevocationSubject::CredentialNonce(_) | RevocationSubject::KeyEpoch(..) => false,
    }
}

/// Writes a dump into a store, all rows in ONE commit. Refused: a dump whose digest is not the
/// digest of its rows (`DigestMismatch`), a row that belongs to another account (`ForeignRow`), and
/// an account, member, device or family that already exists in the store (`Exists`): nothing is
/// overwritten and nothing is written.
///
/// Implements planning/architecture.md section 2.4 (the receiving group recomputes the digest and
/// refuses any difference).
///
/// Caller: S34b (the registry's part of an account move, `RegistryPart::import`).
pub fn load_dump(w: &mut impl RegistryStore, dump: &AccountDump) -> Result<(), DumpError> {
    if dump.rows_digest() != dump.digest {
        return Err(DumpError::DigestMismatch);
    }
    let id = dump.account.account;
    let foreign = dump.members.iter().any(|row| row.account != id)
        || dump.devices.iter().any(|row| row.account != id)
        || dump.families.iter().any(|row| row.account != id)
        || dump.log.iter().any(|row| row.account != id)
        || dump
            .revocations
            .iter()
            .any(|row| !revocation_belongs(dump, row));
    if foreign {
        return Err(DumpError::ForeignRow);
    }
    if w.account(&id)?.is_some() {
        return Err(DumpError::Exists);
    }
    for row in &dump.members {
        if w.member(&id, &row.member)?.is_some() {
            return Err(DumpError::Exists);
        }
    }
    for row in &dump.devices {
        if w.device(&row.device)?.is_some() {
            return Err(DumpError::Exists);
        }
    }
    for row in &dump.families {
        if w.family(&row.family)?.is_some() {
            return Err(DumpError::Exists);
        }
    }

    let mut changes = vec![Change::PutAccount(dump.account.clone())];
    changes.extend(dump.members.iter().cloned().map(Change::PutMember));
    changes.extend(dump.devices.iter().cloned().map(Change::PutDevice));
    changes.extend(dump.families.iter().cloned().map(Change::PutFamily));
    changes.extend(dump.revocations.iter().cloned().map(Change::PutRevocation));
    changes.extend(dump.log.iter().cloned().map(Change::AppendLog));
    w.commit(&changes)?;
    Ok(())
}

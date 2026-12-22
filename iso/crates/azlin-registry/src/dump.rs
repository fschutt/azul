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
//! revocations tied to them (see `digest`), its log lines and, when it has any, its user groups with
//! their memberships and policy patches. The account's OPAQUE setup moves with
//! its row (planning/architecture.md section 5.3 `opaque_setup`: "it moves with the account"), byte
//! for byte. What it does not hold: the team-log segment, the spaces, the links and the objects:
//! the other units' parts of the move.

use azlin_regbase::AccountId;

use crate::canon::{Canon, Reader, Writer};
use crate::digest::{collect_account, digest_of_rows, AccountRows};
use crate::error::{CanonError, DumpError};
use crate::rows::{
    AccountRow, DeviceRow, FamilyRow, GroupMemberRow, GroupPolicyRow, GroupRow, LogLine, MemberRow,
    RevocationRow, RevocationSubject,
};
use crate::store::{Change, RegistryRead, RegistryStore};

/// The first bytes of a dump's byte form: its format and version.
pub const DUMP_MAGIC: &str = "azlin-account-dump-v1";

/// The first bytes of the byte form of a dump that holds user groups. A dump without any is written
/// with [`DUMP_MAGIC`] and the layout it always had, so a dump of an account without groups is the
/// same bytes as before the groups existed.
pub const DUMP_MAGIC_GROUPS: &str = "azlin-account-dump-v2";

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
    /// Its user groups, in group-id order.
    pub groups: Vec<GroupRow>,
    /// Its memberships in the user groups, in (group, member) order.
    pub group_members: Vec<GroupMemberRow>,
    /// Its policy patches of the user groups, in group-id order.
    pub group_policies: Vec<GroupPolicyRow>,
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
            groups: self.groups.clone(),
            group_members: self.group_members.clone(),
            group_policies: self.group_policies.clone(),
        }
    }

    /// Whether the dump holds a row of the user groups.
    fn has_groups(&self) -> bool {
        !self.groups.is_empty() || !self.group_members.is_empty() || !self.group_policies.is_empty()
    }

    /// The digest of the rows of this dump (what `digest` must equal).
    pub fn rows_digest(&self) -> [u8; 32] {
        digest_of_rows(&self.account.account, &self.rows())
    }

    /// The canonical byte form: the magic, the account row, the five sections, the three sections of
    /// the user groups when there is a row in one of them (and then the magic of the groups), and the
    /// digest.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = Writer::new();
        let with_groups = self.has_groups();
        let magic = if with_groups {
            DUMP_MAGIC_GROUPS
        } else {
            DUMP_MAGIC
        };
        w.blob(magic.as_bytes());
        self.account.put(&mut w);
        self.members.put(&mut w);
        self.devices.put(&mut w);
        self.families.put(&mut w);
        self.revocations.put(&mut w);
        self.log.put(&mut w);
        if with_groups {
            self.groups.put(&mut w);
            self.group_members.put(&mut w);
            self.group_policies.put(&mut w);
        }
        w.raw(&self.digest);
        w.into_bytes()
    }

    /// The dump of canonical bytes. Strict: all bytes are read, none is left, and every value is in
    /// its canonical form. It does NOT check the digest (that is [`load_dump`]'s).
    pub fn from_bytes(bytes: &[u8]) -> Result<AccountDump, DumpError> {
        let mut r = Reader::new(bytes);
        let magic = r.blob(MAGIC_MAX_LEN)?;
        let with_groups = if magic == DUMP_MAGIC.as_bytes() {
            false
        } else if magic == DUMP_MAGIC_GROUPS.as_bytes() {
            true
        } else {
            return Err(DumpError::Malformed(CanonError::BadValue("dump magic")));
        };
        let account = AccountRow::get(&mut r)?;
        let members = Vec::<MemberRow>::get(&mut r)?;
        let devices = Vec::<DeviceRow>::get(&mut r)?;
        let families = Vec::<FamilyRow>::get(&mut r)?;
        let revocations = Vec::<RevocationRow>::get(&mut r)?;
        let log = Vec::<LogLine>::get(&mut r)?;
        let (groups, group_members, group_policies) = if with_groups {
            (
                Vec::<GroupRow>::get(&mut r)?,
                Vec::<GroupMemberRow>::get(&mut r)?,
                Vec::<GroupPolicyRow>::get(&mut r)?,
            )
        } else {
            (Vec::new(), Vec::new(), Vec::new())
        };
        let dump = AccountDump {
            account,
            members,
            devices,
            families,
            revocations,
            log,
            groups,
            group_members,
            group_policies,
            digest: r.array::<32>()?,
        };
        r.finish()?;
        // one byte form for one dump: the groups magic is written only when there is a group row
        if with_groups && !dump.has_groups() {
            return Err(DumpError::Malformed(CanonError::BadValue("dump magic")));
        }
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
        groups,
        group_members,
        group_policies,
    } = rows;
    Ok(AccountDump {
        account: account.ok_or(DumpError::NotFound)?,
        members,
        devices,
        families,
        revocations,
        log,
        groups,
        group_members,
        group_policies,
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
        || dump.groups.iter().any(|row| row.account != id)
        || dump.group_members.iter().any(|row| row.account != id)
        || dump.group_policies.iter().any(|row| row.account != id)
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
    for row in &dump.groups {
        if w.group(&id, &row.group)?.is_some() {
            return Err(DumpError::Exists);
        }
    }
    for row in &dump.group_members {
        if w.group_member(&id, &row.group, &row.member)?.is_some() {
            return Err(DumpError::Exists);
        }
    }
    for row in &dump.group_policies {
        if w.group_policy(&id, &row.group)?.is_some() {
            return Err(DumpError::Exists);
        }
    }

    let mut changes = vec![Change::PutAccount(dump.account.clone())];
    changes.extend(dump.members.iter().cloned().map(Change::PutMember));
    changes.extend(dump.devices.iter().cloned().map(Change::PutDevice));
    changes.extend(dump.families.iter().cloned().map(Change::PutFamily));
    changes.extend(dump.revocations.iter().cloned().map(Change::PutRevocation));
    changes.extend(dump.log.iter().cloned().map(Change::AppendLog));
    changes.extend(dump.groups.iter().cloned().map(Change::PutGroup));
    changes.extend(
        dump.group_members
            .iter()
            .cloned()
            .map(Change::PutGroupMember),
    );
    changes.extend(
        dump.group_policies
            .iter()
            .cloned()
            .map(Change::PutGroupPolicy),
    );
    w.commit(&changes)?;
    Ok(())
}

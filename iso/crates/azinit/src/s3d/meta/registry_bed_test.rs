//! What the tests of the registry in the database stand on: the made-up accounts of the registry's test kit, copied into a
//! `meta.db` in memory.

use azlin_keys::ChainSeq;
use azlin_regbase::{AccountId, DeviceId, KeyEpoch, LeaderTime, MetaGroupId, SignerPublic};
use azlin_registry::devices::{
    apply_device, DeviceCmd, DeviceOutcome, DeviceRemoveFacts, DeviceReply,
};
use azlin_registry::rows::{KeyKind, KeyState};
use azlin_registry::testkit::{first_entry, Fixture};
use azlin_registry::{ApplyCtx, Change, KeyEpochRow, PageLimit, RegistryRead, RegistryStore};
use rusqlite::Connection;

use super::super::db::MetaDb;
use super::SqlRegistry;

/// The time of the first entry. The test kit's accounts were made on this day.
pub(crate) const NOW: u64 = 1_800_000_000;

/// A key with which the group signs credentials.
pub(crate) fn credential_key(public: SignerPublic, number: u8, state: KeyState) -> KeyEpochRow {
    KeyEpochRow {
        group: MetaGroupId::FIRST,
        kind: KeyKind::Credential,
        epoch: KeyEpoch::new(u32::from(number)),
        public,
        cert: None,
        not_before: LeaderTime::from_secs(NOW - 1_000_000),
        not_after: LeaderTime::from_secs(NOW + 8_000_000),
        state,
        failure: None,
        sealed: Vec::new(),
    }
}

/// The first account of `base` in a database of its own: its people, their devices, and the first entry of its team's
/// log, which every credential names.
pub(crate) fn filled(base: &Fixture) -> MetaDb {
    let db = MetaDb::open_memory().unwrap();
    db.conn.execute_batch(super::SCHEMA).unwrap();
    let limit = PageLimit::MAX;
    let account = base.reg.account(&base.account).unwrap().unwrap();
    let mut changes = vec![Change::PutAccount(account)];
    let members = base.reg.members_page(&base.account, None, limit).unwrap();
    changes.extend(members.into_iter().map(Change::PutMember));
    let devices = base.reg.devices_page(&base.account, None, limit).unwrap();
    changes.extend(devices.into_iter().map(Change::PutDevice));
    let families = base.reg.families_page(&base.account, None, limit).unwrap();
    changes.extend(families.into_iter().map(Change::PutFamily));
    changes.push(Change::AddEntry(first_entry(base.account)));
    SqlRegistry::new(&db.conn).commit(&changes).unwrap();
    db
}

/// The device `by` takes `device` out of the account.
pub(crate) fn take_out(
    conn: &Connection,
    ctx: &ApplyCtx,
    account: AccountId,
    device: DeviceId,
    by: DeviceId,
) {
    let order = DeviceCmd::Remove(DeviceRemoveFacts {
        account,
        device,
        signer: by,
        quorum_met: false,
        entry_seq: ChainSeq::new(9),
        entry_hash: [0; 32],
    });
    let mut registry = SqlRegistry::new(conn);
    let applied = apply_device(&registry, ctx, &order).unwrap();
    registry.commit(&applied.changes).unwrap();
    assert_eq!(
        applied.reply,
        DeviceOutcome::Done(DeviceReply::Revoked { devices: 1 })
    );
    assert!(
        !applied.events.is_empty(),
        "the devices of the person hear of it"
    );
}

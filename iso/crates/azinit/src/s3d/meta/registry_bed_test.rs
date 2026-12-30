//! What the tests of the registry in the database stand on: the made-up accounts of the registry's test kit, copied into a
//! `meta.db` in memory.

use azlin_keys::ChainSeq;
use azlin_proto::contract4::native::Right;
use azlin_proto::raft::{ObjectMeta, QuotaCheck, RaftRequest, StoredBytes};
use azlin_regbase::{
    AccountId, AccountKind, AccountRole, CredentialNonce, DeviceId, KeyEpoch, LeaderTime, MemberId,
    MetaGroupId, Place, SignerPublic,
};
use azlin_registry::check::{About, Asker, Known, Reach, Whether, Who};
use azlin_registry::devices::{
    apply_device, DeviceCmd, DeviceOutcome, DeviceRemoveFacts, DeviceReply,
};
use azlin_registry::entries::{EntryKey, EntryRow, LogMark, LogOf};
use azlin_registry::rows::{DeviceState, KeyKind, KeyState, MemberState};
use azlin_registry::testkit::{filler_keys, first_entry, Fixture};
use azlin_registry::{ApplyCtx, Change, KeyEpochRow, PageLimit, RegistryRead, RegistryStore};
use azlin_seams::{Hash48, RestoreEpoch};
use azlin_teamlog::{
    account_number, entry_bytes, entry_hash, AccountRandom, DecodedEntry, Op, PublicKeys, Signer,
    TeamState,
};
use azlin_wire::head::Header;
use azlin_wire::values::{List, Setting, Signatures, TeamEntryBytes};
use azlin_wire::verbs::TeamEntry;
use rusqlite::Connection;

use super::super::db::MetaDb;
use super::{right, SqlRegistry};

/// The time of the first entry. The test kit's accounts were made on this day.
pub(crate) const NOW: u64 = 1_800_000_000;

/// How long a credential of [`Opened`] is good.
pub(crate) const TEN_MINUTES: u64 = 600;

/// The device of [`Opened`].
pub(crate) const DEVICE: DeviceId = DeviceId::from_bytes([7; 16]);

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

/// An account that somebody has opened, and what he has in his hand for it.
pub(crate) struct Opened {
    pub(crate) rows: Vec<Change>,
    pub(crate) mark: LogMark,
    pub(crate) owner: Known,
    /// The newest entry of the team's log.
    pub(crate) end: Place,
}

/// The first entry of the account by `owner`, and the rows that come of it. The number of an account hangs on the key of the
/// first device and on 16 random bytes and not on the person, so two people can open the same one: here with one device.
pub(crate) fn opened_by(owner: MemberId) -> Opened {
    let device_keys = PublicKeys::from_columns(filler_keys(b"device")).unwrap();
    let random = AccountRandom::from_bytes([3; 16]);
    let account = account_number(device_keys.signer(), &random);
    let op = Op::Genesis {
        owner,
        device: DEVICE,
        member_keys: PublicKeys::from_columns(filler_keys(owner.as_bytes())).unwrap(),
        device_keys,
        random,
        policy: TeamState::empty(account).policy().clone(),
    };
    let (row, place) = entry(account, ChainSeq::MIN, Hash48::ZERO, op);
    let mark = LogMark::after(None, &row, None);
    let base = Fixture::new();
    let of_account = base.account_row(account, AccountKind::Personal);
    let rules = of_account.policy_epoch;
    let rows = vec![
        Change::PutAccount(of_account),
        Change::PutMember(base.member_row(account, owner, AccountRole::Owner, MemberState::Active)),
        Change::PutDevice(base.device_row(account, owner, DEVICE, DeviceState::Active)),
        Change::AddEntry(row),
        Change::PutLogMark(mark.clone()),
    ];
    let owner = Known {
        who: Who {
            account,
            member: owner,
            device: Some(DEVICE),
        },
        nonce: CredentialNonce::from_bytes([1; 16]),
        rules,
        place,
        reach: Reach::AllOfThePerson,
        since: LeaderTime::from_secs(NOW),
        until: LeaderTime::from_secs(NOW + TEN_MINUTES),
    };
    Opened {
        rows,
        mark,
        owner,
        end: place,
    }
}

/// The entry `seq` of a team's log, signed by the device, after the one with the hash `prev`.
fn entry(account: AccountId, seq: ChainSeq, prev: Hash48, op: Op) -> (EntryRow, Place) {
    let at = LeaderTime::from_secs(NOW);
    let entry = entry_bytes(&DecodedEntry {
        account,
        seq,
        prev,
        at,
        epoch: RestoreEpoch::ZERO,
        signer: Signer::Device(DEVICE),
        op,
    })
    .unwrap();
    let place = Place {
        seq,
        hash: entry_hash(&entry),
        restores: RestoreEpoch::ZERO,
    };
    let row = EntryRow {
        account,
        key: EntryKey {
            log: LogOf::Team,
            seq,
        },
        time: at,
        hash: place.hash,
        entry: as_sent(entry),
    };
    (row, place)
}

/// The entry as a message carries it. A server that reads its own rows does not check the signatures again.
fn as_sent(entry: Vec<u8>) -> Vec<u8> {
    let sent = TeamEntry {
        entry: TeamEntryBytes::new(entry).unwrap(),
        signatures: Signatures::new(vec![1]).unwrap(),
        cosigners: List::new(Vec::new()).unwrap(),
        passkeys: List::new(Vec::new()).unwrap(),
        names: Setting::Unset,
    };
    sent.encode().unwrap()
}

impl Opened {
    /// The owner's device signs the next entry of the log. Its rows come after the others.
    pub(crate) fn signs(&mut self, op: Op) {
        let seq = self.end.seq.next().unwrap();
        let (row, place) = entry(self.owner.who.account, seq, self.end.hash, op);
        self.mark = LogMark::after(Some(&self.mark), &row, None);
        self.end = place;
        self.rows.push(Change::AddEntry(row));
        self.rows.push(Change::PutLogMark(self.mark.clone()));
    }

    /// The owner writes the file `key` at `at`. Whether he may is looked up when the request applies.
    pub(crate) fn writes(&self, key: &str, at: u64) -> RaftRequest {
        let whether = Whether {
            asker: Asker::Known(Box::new(self.owner.clone())),
            right: Right::Own,
            about: About::Account,
        };
        right::asked(&whether, put(key, at))
    }
}

/// Somebody writes the file `key`, and nobody asks who he is.
pub(crate) fn put(key: &str, at: u64) -> RaftRequest {
    RaftRequest::Put {
        bucket: "b".into(),
        key: key.into(),
        meta: ObjectMeta {
            etag: key.into(),
            created_at: i64::try_from(at).unwrap(),
            ..ObjectMeta::default()
        },
        if_match: None,
        if_none_match_any: false,
        quota: QuotaCheck::Enforce(StoredBytes(u64::MAX)),
    }
}

//! What the tests of a restore stand on: the account of Alice with a real team log and a real member list, and the files of her space.

use azlin_chain::{
    verify_record, RestoreRecord, RestoreRefusal, RestoreSig, RestoreSigVerifier, RestoreSigner,
    StrictTrust, VerifiedRestore,
};
use azlin_regbase::{LeaderTime, SpaceId};
use azlin_seams::{hash48, Epoch, Hash48, RestoreEpoch, VerifyError};
use azlin_space_log::{EntryName, EntryNumber, EntryRef, LogPoint};
use azlin_spaces::HistoryMode;
use azlin_wire::ids::HeadNumber;
use azlin_wire::verbs::SignedRestore;

use super::plan::{newest_head, sync_of, Plan};
use super::{paper, ReadBy};
use crate::dispatch::spaces::bed::{account, point, Bed, ALICE};
use crate::dispatch::spaces::lists::RecentSpaces;
use crate::dispatch::sync::heads::hash_of;
use crate::dispatch::team_log::RecentTeams;
use crate::store::{Change, MemRegistry, RegistryStore};
use crate::sync_rows::{
    HeadPlace, HeadRow, HeadStays, HeadWriter, KeptHeads, SpaceSync, SyncFact, SyncRow,
};

pub const DAY: u64 = 24 * 3_600;

pub fn at(secs: u64) -> LeaderTime {
    LeaderTime::from_secs(secs)
}

pub fn number(number: u64) -> RestoreEpoch {
    RestoreEpoch::new(number)
}

pub fn head(number: u64) -> HeadNumber {
    HeadNumber::new(number).expect("a number from 1 on")
}

/// A storage in which Alice has one space, and nobody has written a file yet.
pub fn storage() -> MemRegistry {
    Bed::new(HistoryMode::Full).reg
}

/// The entry with this number. `lost` tells the entries with one number apart that were written in two histories.
pub fn entry(number: u64, lost: u8) -> EntryRef {
    let LogPoint { hash, .. } = point(number);
    let mut bytes = *hash.as_bytes();
    bytes[0] = lost;
    EntryRef {
        point: LogPoint {
            number: EntryNumber::new(number).expect("a number from 1 on"),
            hash: Hash48::from_bytes(bytes),
        },
        name: EntryName::from_bytes([lost; 16]),
    }
}

/// A device puts a head there that names `entry`, like `head_set`, but without the objects.
pub fn writes_a_head(reg: &mut MemRegistry, space: SpaceId, number: u64, entry: EntryRef) {
    let sync = sync_of(reg, &account(), &space).expect("a registry that answers");
    let value = entry.to_head_value();
    let place = HeadPlace {
        number: head(number),
        hash: hash_of(&value),
        time: at(1_900_000_000 + number),
    };
    let before = sync.heads.map(|kept| {
        let row = newest_head(reg, &account(), &space, &kept);
        let row = row.expect("a registry that answers");
        EntryRef::from_head_value(&row.value)
            .expect("the value of a head")
            .point
    });
    let row = HeadRow {
        at: place,
        writer: HeadWriter::Device(crate::dispatch::spaces::bed::device(ALICE)),
        key_epoch: Epoch::FIRST,
        restores: sync.restores,
        restored: None,
        before,
        locked: None,
        stays: HeadStays::Newest,
        value,
    };
    let now = SpaceSync {
        heads: Some(KeptHeads {
            oldest: sync.heads.map_or(place.number, |kept| kept.oldest),
            newest: place,
        }),
        ..sync
    };
    commits(
        reg,
        vec![SyncFact::Head(space, row), SyncFact::Now(space, now)],
    );
}

/// The devices write the entries up to `last`, each as the head with its number.
pub fn writes_up_to(reg: &mut MemRegistry, space: SpaceId, last: u64, lost: u8) {
    let sync = sync_of(reg, &account(), &space).expect("a registry that answers");
    let next = sync.heads.map_or(1, |kept| kept.newest.number.get() + 1);
    for number in next..=last {
        writes_a_head(reg, space, number, entry(number, lost));
    }
}

pub fn commits(reg: &mut MemRegistry, facts: Vec<SyncFact>) {
    let account = account();
    let changes = facts
        .into_iter()
        .map(|fact| Change::PutSyncRow(SyncRow { account, fact }));
    let changes: Vec<Change> = changes.collect();
    reg.commit(&changes).expect("rows that fit");
}

pub fn newest(reg: &MemRegistry, space: SpaceId) -> (SpaceSync, Option<HeadRow>) {
    let sync = sync_of(reg, &account(), &space).expect("a registry that answers");
    let row = sync.heads.map(|kept| {
        newest_head(reg, &account(), &space, &kept).expect("the newest head has a row")
    });
    (sync, row)
}

/// The operator. In the place of a signature there is a hash of the text.
pub fn signs(record: &RestoreRecord) -> Vec<RestoreSig> {
    vec![RestoreSig {
        by: RestoreSigner::MapKey,
        key: Hash48::from_bytes([7; 48]),
        sig: hash48("a-test-signature", &[&record.signed_bytes()])
            .as_bytes()
            .to_vec(),
    }]
}

struct Hashes;

impl RestoreSigVerifier for Hashes {
    fn verify_signature(&self, rec: &RestoreRecord, sig: &RestoreSig) -> Result<(), VerifyError> {
        let right = signs(rec).iter().any(|good| good.sig == sig.sig);
        right.then_some(()).ok_or(VerifyError::BadSignature)
    }
}

/// A device reads the record.
pub fn believes(paper: SignedRestore) -> Result<VerifiedRestore, RestoreRefusal> {
    verify_record(&paper.into(), &StrictTrust::new(&Hashes))
}

/// The storage burnt down, and comes back out of `copy`.
pub fn comes_back(copy: &MemRegistry, now: u64) -> (MemRegistry, RestoreEpoch) {
    let highest = crate::dispatch::sync::restore::newest(copy).expect("a registry that answers");
    let number = super::numbers::next(at(now), highest).expect("a number");
    let plan = plan(copy, number, now);
    let mut store = copy.clone();
    let signatures = signs(plan.record());
    plan.write(&mut store, signatures)
        .expect("a restore that can be written");
    (store, number)
}

pub fn plan(copy: &MemRegistry, number: RestoreEpoch, now: u64) -> Plan {
    match Plan::read(copy, number, at(now)) {
        Ok(plan) => plan,
        Err(why) => panic!("the copy cannot be read: {why}"),
    }
}

/// What a device of this space reads about a restore, and believes.
pub fn record_for(reg: &MemRegistry, space: SpaceId, number: RestoreEpoch) -> VerifiedRestore {
    let paper = paper(reg, &account(), &space, number, ReadBy::Team);
    let paper = paper.expect("a registry that answers").expect("a record");
    believes(paper).expect("a signed record with its proofs")
}

/// The same account after the storage came back out of what `bed` has now. `teams` is the memory of the new server, which is empty.
pub fn after_a_restore(bed: &Bed, now: u64, teams: &'static RecentTeams) -> (Bed, RestoreEpoch) {
    let (store, restore) = comes_back(&bed.reg, now);
    let mut back = Bed::new(HistoryMode::Full);
    back.reg = store;
    back.memory = RecentSpaces::new(10_000);
    back.teams = teams;
    back.now = now + 10;
    (back, restore)
}

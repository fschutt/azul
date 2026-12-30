//! A team that is read during a trial stays in the memory of the server when the rows are taken back. It may answer about the
//! log it was read from, and about no other one.

use azlin_metasafety::dryrun::Scratch;
use azlin_proto::contract4::native::Right;
use azlin_proto::raft::{ObjectMeta, QuotaCheck, RaftRequest, RaftResponse, StoredBytes};
use azlin_regbase::{
    AccountKind, AccountRole, CredentialNonce, DeviceId, LeaderTime, LogIndex, MemberId, Place,
};
use azlin_registry::check::{About, Asker, Known, Reach, Whether, Who};
use azlin_registry::entries::{EntryKey, EntryRow, LogMark, LogOf};
use azlin_registry::rows::{DeviceState, MemberState};
use azlin_registry::testkit::{filler_keys, Fixture};
use azlin_registry::{Change, RegistryStore};
use azlin_seams::{Hash48, RestoreEpoch};
use azlin_teamlog::{
    account_number, entry_bytes, entry_hash, AccountRandom, DecodedEntry, Op, PublicKeys, Signer,
    TeamState,
};
use azlin_wire::head::Header;
use azlin_wire::values::{List, Setting, Signatures, TeamEntryBytes};
use azlin_wire::verbs::TeamEntry;

use super::{outcome_of, Numbered, Trial};
use crate::s3d::meta::db::MetaDb;
use crate::s3d::meta::registry::{right, SqlRegistry};

const LEADER: u64 = 1;
const NOW: LeaderTime = LeaderTime::from_secs(1_800_000_000);
const ANNA: MemberId = MemberId::from_bytes([0xa; 16]);
const BOB: MemberId = MemberId::from_bytes([0xb; 16]);
const DEVICE: DeviceId = DeviceId::from_bytes([7; 16]);

/// An account that somebody has opened, and what he has in his hand for it.
struct Opened {
    rows: Vec<Change>,
    mark: LogMark,
    owner: Known,
}

/// The first entry of the account by `owner`, and the rows that come of it. The number of an account hangs on the key of the
/// first device and on 16 random bytes and not on the person, so two people can open the same one: here with one device.
fn opened_by(owner: MemberId) -> Opened {
    let device_keys = PublicKeys::from_columns(filler_keys(b"device")).unwrap();
    let random = AccountRandom::from_bytes([3; 16]);
    let account = account_number(device_keys.signer(), &random);
    let key = EntryKey::first_of(LogOf::Team);
    let entry = entry_bytes(&DecodedEntry {
        account,
        seq: key.seq,
        prev: Hash48::ZERO,
        at: NOW,
        epoch: RestoreEpoch::ZERO,
        signer: Signer::Device(DEVICE),
        op: Op::Genesis {
            owner,
            device: DEVICE,
            member_keys: PublicKeys::from_columns(filler_keys(owner.as_bytes())).unwrap(),
            device_keys,
            random,
            policy: TeamState::empty(account).policy().clone(),
        },
    })
    .unwrap();
    let place = Place {
        seq: key.seq,
        hash: entry_hash(&entry),
        restores: RestoreEpoch::ZERO,
    };
    let row = EntryRow {
        account,
        key,
        time: NOW,
        hash: place.hash,
        entry: as_sent(entry),
    };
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
        family: None,
        nonce: CredentialNonce::from_bytes([1; 16]),
        rules,
        place,
        reach: Reach::AllOfThePerson,
        since: NOW,
        until: LeaderTime::from_secs(NOW.as_secs() + 600),
    };
    Opened { rows, mark, owner }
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

/// The owner writes the file `key`. Whether he may is looked up in the team when the request applies.
fn writes(opened: &Opened, key: &str) -> RaftRequest {
    let whether = Whether {
        asker: Asker::Known(Box::new(opened.owner.clone())),
        right: Right::Own,
        about: About::Account,
    };
    let put = RaftRequest::Put {
        bucket: "b".into(),
        key: key.into(),
        meta: ObjectMeta {
            etag: key.into(),
            created_at: i64::try_from(NOW.as_secs()).unwrap(),
            ..ObjectMeta::default()
        },
        if_match: None,
        if_none_match_any: false,
        quota: QuotaCheck::Enforce(StoredBytes(u64::MAX)),
    };
    right::asked(&whether, put)
}

/// The rows of `opened` and a file of the owner go through a trial, which is taken back.
fn tried_and_taken_back(db: &MetaDb, opened: &Opened) {
    let mut trial = Trial {
        tx: db.conn.unchecked_transaction().unwrap(),
        applied: LogIndex::new(0),
        leader: LEADER,
        checker: &db.checker,
    };
    trial.savepoint().unwrap();
    SqlRegistry::new(&trial.tx).commit(&opened.rows).unwrap();
    let request = writes(opened, "in the trial");
    let said = trial.try_apply(&Numbered { index: 1, request }).unwrap();
    assert_ne!(said, outcome_of(&RaftResponse::RightGone), "he may");
    trial.rollback_to_savepoint().unwrap();
    drop(trial);
    assert!(!is_there(db, "in the trial"));
    let kept = db.checker.teams().at(&opened.mark);
    assert!(kept.is_some(), "the team of the trial is in the memory");
}

fn applies(db: &MetaDb, index: u64, request: &RaftRequest) -> RaftResponse {
    let tx = db.conn.unchecked_transaction().unwrap();
    let answer = MetaDb::apply_logged(&tx, index, Some(LEADER), request, &db.checker).unwrap();
    tx.commit().unwrap();
    answer
}

fn is_there(db: &MetaDb, key: &str) -> bool {
    db.object("b", key, false).unwrap().is_some()
}

/// Anna's account was tried and never written. Then she has none, although the server still has her team in memory. When Bob
/// opens the account, he is its owner and she is a stranger.
#[test]
fn a_team_of_a_trial_answers_about_no_other_log() {
    let db = MetaDb::open_memory().unwrap();
    let (anna, bob) = (opened_by(ANNA), opened_by(BOB));
    assert_eq!(anna.owner.who.account, bob.owner.who.account);
    tried_and_taken_back(&db, &anna);

    let hers = applies(&db, 2, &writes(&anna, "before"));
    assert_eq!(hers, RaftResponse::RightGone);

    SqlRegistry::new(&db.conn).commit(&bob.rows).unwrap();
    let his = applies(&db, 3, &writes(&bob, "his"));
    assert_ne!(his, RaftResponse::RightGone);
    assert!(is_there(&db, "his"), "{his:?}");
    let hers = applies(&db, 4, &writes(&anna, "hers"));
    assert_eq!(hers, RaftResponse::RightGone);
    assert!(!is_there(&db, "before") && !is_there(&db, "hers"));
}

/// The entry comes into the log after its trial, as nearly every one does. The team in memory is the right one then.
#[test]
fn a_team_of_a_trial_is_used_again_for_the_same_log() {
    let db = MetaDb::open_memory().unwrap();
    let anna = opened_by(ANNA);
    tried_and_taken_back(&db, &anna);
    let of_the_trial = db.checker.teams().at(&anna.mark).unwrap();

    SqlRegistry::new(&db.conn).commit(&anna.rows).unwrap();
    applies(&db, 2, &writes(&anna, "hers"));
    assert!(is_there(&db, "hers"));
    let now = db.checker.teams().at(&anna.mark).unwrap();
    assert!(std::sync::Arc::ptr_eq(&of_the_trial, &now));
}

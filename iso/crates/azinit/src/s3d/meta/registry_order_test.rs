//! An order of the registry and a change of objects in one entry of the log.
//!
//! The entries of these tests carry a refresh: it is the order of a device that says no as soon as the device was
//! removed. The object beside it stands for the file that the device writes.

use azlin_contract::native::Right;
use azlin_keys::OsEntropy;
use azlin_proto::raft::{
    ObjectMeta, OrderFrom, QuotaCheck, RaftRequest, RaftResponse, StoredBytes, Sure,
};
use azlin_regbase::{
    AsksFrom, ClientVersion, CredentialNonce, DocumentKey, PeerAddress, PeerId, Place, PolicyEpoch,
    SignerId, Written,
};
use azlin_registry::check::{About, Asker, Known, Places, Reach, Whether, Who, Yes};
use azlin_registry::dispatch::watch::{WatchCmd, WatchReply, Way};
use azlin_registry::dispatch::{Answer, Answered, By, Command, Entry, Refresh, Stopped};
use azlin_registry::registry_digest;
use azlin_registry::rows::KeyState;
use azlin_registry::session::{RefreshCmd, RefreshOutcome, RefreshRefusal, RefreshSubject};
use azlin_registry::testkit::{
    filler_signer, key_proof, keys_with, signing_key, Fixture, FIRST_KEY,
};
use azlin_seams::{ChainSeq, RestoreEpoch};
use rusqlite::Transaction;

use super::super::db::MetaDb;
use super::bed_tests::{credential_key, filled, take_out};
use super::checks::Checker;
use super::order::{answer, apply, both, Logged, Outcome, ANYBODY};
use super::*;

const BUCKET: &str = "drive";

/// An account with two devices of the same person. The first one signs with a key of its own.
struct Bed {
    db: MetaDb,
    checker: Checker,
    base: Fixture,
    second: DeviceId,
    /// The key of the first device.
    own: DocumentKey,
    /// The key that this leader has open.
    signs_with: SignerId,
    /// The number of the last entry.
    index: u64,
}

impl Bed {
    fn new() -> Bed {
        let mut base = Fixture::personal();
        let second = base.add_device(base.account, base.owner, DeviceState::Active);
        let own = signing_key(1);
        let row = base.reg.device(&base.device).unwrap().unwrap();
        base.reg.seed(&[Change::PutDevice(DeviceRow {
            keys: keys_with(&own),
            ..row
        })]);
        let db = filled(&base);
        let key = credential_key(filler_signer(1), 1, KeyState::Active);
        let signs_with = key.public.id();
        SqlRegistry::new(&db.conn)
            .commit(&[Change::PutKeyEpoch(key)])
            .unwrap();
        Bed {
            db,
            checker: Checker::new(),
            base,
            second,
            own,
            signs_with,
            index: 0,
        }
    }

    /// One entry of the log: a transaction of its own, as the state machine makes it. After an error nothing of it
    /// is there.
    fn entry<R>(
        &mut self,
        apply: impl FnOnce(&Transaction<'_>, &Entry<'_>) -> Result<R, MetaError>,
    ) -> Result<R, MetaError> {
        self.index += 1;
        let entry = Entry {
            ctx: self.base.ctx(self.index, 1_800_000_000 + self.index),
            checks: &self.checker.checks(),
        };
        let tx = self.db.conn.transaction().unwrap();
        let answer = apply(&tx, &entry)?;
        tx.commit().unwrap();
        Ok(answer)
    }

    /// The first device asks for the credential number `gives`, and writes the object `key` if it may. `last` is the
    /// credential that it has.
    fn write(&mut self, last: Option<u8>, gives: u8, key: &str) -> Outcome {
        let order = self.refresh(last, gives);
        let put = put(key);
        let index = self.index + 1;
        self.entry(|tx, entry| {
            both(tx, entry, EVERYBODY, &order, |tx| {
                MetaDb::apply(tx, index, &put)
            })
        })
        .unwrap()
    }

    fn refresh(&self, last: Option<u8>, gives: u8) -> Command {
        let (account, device) = (self.base.account, self.base.device);
        let (last, attempt) = (last.map(credential), 1);
        let from = AsksFrom::Device {
            device,
            last,
            attempt,
        };
        Command::Refresh(Refresh {
            cmd: RefreshCmd {
                account,
                subject: RefreshSubject::Device {
                    device,
                    proof: key_proof(&from, &account, 1, &self.own),
                    last,
                    attempt,
                },
                nonce: credential(gives),
                client: ClientVersion::new(1, 0, 0),
                restores: RestoreEpoch::ZERO,
                sso: None,
                attestation: None,
            },
            signs_with: self.signs_with,
        })
    }

    /// The first device is taken out, in an entry of its own.
    fn remove(&mut self) {
        let device = self.base.device;
        self.entry(|tx, entry| {
            take_out(tx, &entry.ctx, device);
            Ok(())
        })
        .unwrap();
    }

    /// The row of the first device.
    fn row(&self) -> DeviceRow {
        let rows = SqlRegistry::new(&self.db.conn);
        rows.device(&self.base.device).unwrap().unwrap()
    }

    fn has(&self, key: &str) -> bool {
        self.db.object(BUCKET, key, false).unwrap().is_some()
    }

    /// Everything that the registry holds, as one number.
    fn registry(&self) -> Hash48 {
        registry_digest(&SqlRegistry::new(&self.db.conn)).unwrap()
    }
}

/// A yes that says nothing about any account.
static NOBODYS: Yes = Yes {
    owner: None,
    space: None,
    places: Places {
        team: None,
        space: None,
    },
};

/// The right of a refresh.
const EVERYBODY: By<'static> = By::Asked {
    whether: &ANYBODY,
    yes: &NOBODYS,
};

/// The first device asks for something of its own, and may.
fn of_the_laptop(bed: &Bed) -> (Whether, Yes) {
    let who = Who {
        account: bed.base.account,
        member: bed.base.owner,
        device: Some(bed.base.device),
    };
    let known = Known {
        who,
        nonce: credential(1),
        signed_with: FIRST_KEY,
        rules: PolicyEpoch::ZERO,
        place: Place {
            seq: ChainSeq::MIN,
            hash: Hash48::ZERO,
            restores: RestoreEpoch::ZERO,
        },
        reach: Reach::AllOfThePerson,
        since: LeaderTime::from_secs(1_800_000_000),
        until: LeaderTime::from_secs(1_800_000_000 + 600),
        signed_in: None,
    };
    let whether = Whether {
        asker: Asker::Known(Box::new(known)),
        right: Right::Own,
        about: About::Account,
    };
    let yes = Yes {
        owner: Some(who.account),
        ..NOBODYS.clone()
    };
    (whether, yes)
}

/// Whoever asks may do one thing, and the entry has an order for another one with it. RED when the node does not hand the right on:
/// then a server that somebody has broken into writes whatever it likes with the smallest right.
#[test]
fn an_order_without_its_right_changes_nothing() {
    let mut bed = Bed::new();
    let before = bed.registry();
    let refresh = bed.refresh(None, 1);
    let (whether, yes) = of_the_laptop(&bed);
    let by = By::Asked {
        whether: &whether,
        yes: &yes,
    };
    for by in [by, By::Cluster] {
        let outcome = bed.entry(|tx, entry| both(tx, entry, by, &refresh, |_| panic!("no object")));
        let answer = refused(outcome.unwrap());
        assert!(
            matches!(answer, Answer::Stopped(Stopped::Contradiction(_))),
            "{answer:?}"
        );
        assert_eq!(bed.registry(), before);
    }
}

const fn credential(number: u8) -> CredentialNonce {
    CredentialNonce::from_bytes([number; 16])
}

/// A new object that nobody has yet.
fn put(key: &str) -> RaftRequest {
    RaftRequest::Put {
        bucket: BUCKET.into(),
        key: key.into(),
        meta: ObjectMeta {
            etag: format!("etag of {key}"),
            created_at: 1_800_000_000,
            ..ObjectMeta::default()
        },
        if_match: None,
        if_none_match_any: true,
        quota: QuotaCheck::Enforce(StoredBytes(u64::MAX)),
    }
}

/// The device was let in and its object is there.
fn is_written(outcome: &Outcome) -> bool {
    matches!(
        outcome,
        Outcome::Answered {
            answered: Answered {
                answer: Answer::Refresh(RefreshOutcome::Granted(_)),
                ..
            },
            objects: Some(RaftResponse::Written { .. }),
        }
    )
}

/// What the registry said to an order that it refused. Nobody touched the objects.
fn refused(outcome: Outcome) -> Answer {
    match outcome {
        Outcome::Answered {
            answered,
            objects: None,
        } => answered.answer,
        other => panic!("not refused: {other:?}"),
    }
}

fn refusal(outcome: Outcome) -> RefreshRefusal {
    match refused(outcome) {
        Answer::Refresh(RefreshOutcome::Refused(why)) => why,
        other => panic!("not refused by the session: {other:?}"),
    }
}

/// Bob's laptop writes a file, and in the same second it is taken out. Whichever of the two entries comes first in
/// the log, the laptop is out afterwards. What it wrote before stays, and what comes after the removal is not
/// written.
#[test]
fn a_removed_device_is_refused_in_both_orders_of_the_two_commits() {
    // the file first
    let mut bed = Bed::new();
    assert!(is_written(&bed.write(None, 1, "before")));
    bed.remove();
    let late = bed.write(Some(1), 2, "after");
    assert_eq!(refusal(late), RefreshRefusal::Unauthorized);
    assert!(
        bed.has("before"),
        "what was written before the removal stays"
    );
    assert!(!bed.has("after"));

    // the removal first
    let mut bed = Bed::new();
    bed.remove();
    let late = bed.write(None, 1, "before");
    assert_eq!(refusal(late), RefreshRefusal::Unauthorized);
    assert!(!bed.has("before"));

    // the row says it, whatever is asked next
    let row = bed.row();
    assert_eq!(row.state, DeviceState::Revoked);
    assert_eq!(row.removed_seq, Some(9));
    assert_eq!(row.last_given, None);
}

/// The object is refused, because one of that name is there. Then the row does not say either that the device got a
/// credential: it never sees one, and its next question would look like the one of a second computer.
#[test]
fn a_refused_object_takes_the_order_back() {
    let mut bed = Bed::new();
    assert!(is_written(&bed.write(None, 1, "a")));
    let before = bed.registry();
    let twice = bed.write(Some(1), 2, "a");
    assert_eq!(
        twice,
        Outcome::ObjectsRefused(RaftResponse::PreconditionFailed)
    );
    assert_eq!(bed.registry(), before);
    assert!(is_written(&bed.write(Some(1), 3, "b")));
    let row = bed.row();
    assert_eq!(row.last_given.map(|last| last.gave), Some(credential(3)));
    assert_eq!(row.twice_on, None);
}

/// A leader that was away has an old key open. It gives out nothing that every server would refuse, and no object is
/// written.
#[test]
fn a_leader_with_an_old_key_changes_nothing() {
    let mut bed = Bed::new();
    let new = credential_key(filler_signer(2), 2, KeyState::Active);
    let new_id = new.public.id();
    SqlRegistry::new(&bed.db.conn)
        .commit(&[
            Change::PutKeyEpoch(credential_key(filler_signer(1), 1, KeyState::Retired)),
            Change::PutKeyEpoch(new),
        ])
        .unwrap();
    let before = bed.registry();
    let old = bed.write(None, 1, "a");
    assert_eq!(refused(old), Answer::Stopped(Stopped::AnotherKeyIsActive));
    assert_eq!(bed.registry(), before);
    assert!(!bed.has("a"));
    bed.signs_with = new_id;
    assert!(is_written(&bed.write(None, 1, "a")));
}

/// Two rows contradict each other: a device, and nobody whose device it is. The entry is answered, and the next one goes
/// on. If it were an error, every server of the group would stop at the same entry.
#[test]
fn an_entry_that_meets_a_contradiction_changes_nothing_and_stops_nobody() {
    let mut bed = Bed::new();
    let rows = SqlRegistry::new(&bed.db.conn);
    let person = rows.member(&bed.base.account, &bed.base.owner);
    let person = person.unwrap().unwrap();
    bed.db.conn.execute("delete from reg_member", []).unwrap();
    let before = bed.registry();
    let order = bed.refresh(None, 1);
    let broken = bed
        .entry(|tx, entry| {
            both(tx, entry, EVERYBODY, &order, |_| {
                panic!("no object is written")
            })
        })
        .unwrap();
    let answer = refused(broken);
    assert!(
        matches!(answer, Answer::Stopped(Stopped::Contradiction(_))),
        "{answer:?}"
    );
    assert_eq!(bed.registry(), before);
    SqlRegistry::new(&bed.db.conn)
        .commit(&[Change::PutMember(person)])
        .unwrap();
    assert!(is_written(&bed.write(None, 1, "a")));
}

/// The database fails in the middle. That is no answer but an error: the entry is not applied, neither half of it,
/// and the server stops at it instead of going on with another state than the others.
#[test]
fn a_database_that_fails_leaves_neither_half() {
    // while the objects are written
    let mut bed = Bed::new();
    let before = bed.registry();
    let order = bed.refresh(None, 1);
    let broken = |tx: &Transaction<'_>| {
        MetaDb::apply(tx, 1, &put("a"))?;
        tx.execute_batch("insert into no_such_table values(1)")?;
        Ok(RaftResponse::Ok)
    };
    let failed = bed.entry(|tx, entry| both(tx, entry, EVERYBODY, &order, broken));
    assert!(matches!(failed, Err(MetaError::Sql(_))), "{failed:?}");
    assert_eq!(bed.registry(), before);
    assert!(!bed.has("a"));

    // while the registry is asked
    bed.db.conn.execute_batch("drop table reg_member").unwrap();
    let failed = bed.entry(|tx, entry| {
        both(tx, entry, EVERYBODY, &order, |_| {
            panic!("no object is written when the registry did not answer")
        })
    });
    assert!(matches!(failed, Err(MetaError::Sql(_))), "{failed:?}");
}

/// The laptop says where its other devices reach it. They hear of it from a row that is written in the step of the entry. If that row
/// cannot be written, the entry is not applied either: the change would be there, and nobody would ever be told.
#[test]
fn what_the_devices_are_to_hear_is_written_with_the_change_or_not_at_all() {
    let mut bed = Bed::new();
    let until = LeaderTime::from_secs(1_800_000_000 + 600);
    let peer = PeerId::from_bytes([7; 32]);
    let address = PeerAddress::sign(
        bed.base.device,
        peer,
        until,
        &signing_key(1),
        &mut OsEntropy,
    );
    let order = to_vec(&Command::Watch(WatchCmd::Reach {
        account: bed.base.account,
        member: bed.base.owner,
        device: bed.base.device,
        way: Way::Peer(address.unwrap()),
    }));
    let reach = |bed: &mut Bed| {
        bed.index += 1;
        let (whether, yes) = of_the_laptop(bed);
        let by = By::Asked {
            whether: &whether,
            yes: &yes,
        };
        let logged = Logged {
            from: OrderFrom::Somebody,
            at: 1_800_000_000,
            sure: Sure::Agreed,
            order: &order,
            objects: None,
        };
        let tx = bed.db.conn.transaction().unwrap();
        let said = apply(&tx, bed.index, &logged, by, &bed.checker)?;
        tx.commit().unwrap();
        Ok::<_, MetaError>(said)
    };
    let told = |bed: &Bed| -> i64 {
        let count = "select count(*) from feed where account = ?1";
        let account = bed.base.account;
        let rows = bed
            .db
            .conn
            .query_row(count, params![account.as_bytes()], |r| r.get(0));
        rows.unwrap()
    };
    assert_eq!(told(&bed), 0);
    let said = answer(reach(&mut bed).unwrap());
    assert_eq!(said, Ok(Answer::Watch(WatchReply::Kept)));
    assert_eq!(told(&bed), 1);
    assert_eq!(bed.row().p2p_id, Some([7; 32]));

    let mut bed = Bed::new();
    bed.db.conn.execute_batch("drop table feed").unwrap();
    let failed = reach(&mut bed);
    assert!(matches!(failed, Err(MetaError::Sql(_))), "{failed:?}");
    assert_eq!(bed.row().p2p_id, None);
}

/// Two servers apply the same entries and have the same registry after each of them.
#[test]
fn two_servers_agree_after_every_entry() {
    let (mut one, mut other) = (Bed::new(), Bed::new());
    let asked = [
        (None, 1),
        (Some(1), 2),
        // a second computer has the key, and names a credential that was replaced long ago
        (None, 3),
        (Some(3), 4),
    ];
    for (last, gives) in asked {
        let key = format!("object {gives}");
        let answer = one.write(last, gives, &key);
        assert!(is_written(&answer));
        assert_eq!(answer, other.write(last, gives, &key));
        assert_eq!(one.registry(), other.registry());
        assert_eq!(one.has(&key), other.has(&key));
    }
    assert!(one.row().twice_on.is_some());
    one.remove();
    other.remove();
    assert_eq!(one.registry(), other.registry());
}

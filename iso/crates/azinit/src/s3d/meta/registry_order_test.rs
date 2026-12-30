//! An order of the registry and a change of objects in one entry of the log.
//!
//! The entries of these tests carry a refresh: it is the order of a device that says no as soon as the device was
//! removed. The object beside it stands for the file that the device writes.

use azlin_keys::ChainSeq;
use azlin_proto::raft::{ObjectMeta, QuotaCheck, RaftRequest, RaftResponse, StoredBytes};
use azlin_regbase::{ClientVersion, CredentialNonce, TokenHash};
use azlin_registry::devices::{
    apply_device, DeviceCmd, DeviceOutcome, DeviceRemoveFacts, DeviceReply,
};
use azlin_registry::session::{
    apply_refresh, DeviceProof, RefreshCmd, RefreshOutcome, RefreshRefusal, RefreshSubject,
};
use azlin_registry::testkit::{Fixture, TestToken};
use azlin_registry::{registry_digest, ApplyCtx};
use rusqlite::Transaction;

use super::super::db::MetaDb;
use super::order::{alone, both, Objects, Outcome};
use super::*;

const BUCKET: &str = "drive";

/// An account with two devices of the same person. The first one has a session.
struct Bed {
    db: MetaDb,
    base: Fixture,
    second: DeviceId,
    /// The number of the last entry.
    index: u64,
}

impl Bed {
    fn new() -> Bed {
        let mut base = Fixture::personal();
        let second = base.add_device(base.account, base.owner, DeviceState::Active);
        let db = MetaDb::open_memory().unwrap();
        db.conn.execute_batch(SCHEMA).unwrap();
        let limit = PageLimit::MAX;
        let account = base.reg.account(&base.account).unwrap().unwrap();
        let mut changes = vec![Change::PutAccount(account)];
        let members = base.reg.members_page(&base.account, None, limit).unwrap();
        changes.extend(members.into_iter().map(Change::PutMember));
        let devices = base.reg.devices_page(&base.account, None, limit).unwrap();
        changes.extend(devices.into_iter().map(Change::PutDevice));
        let families = base.reg.families_page(&base.account, None, limit).unwrap();
        changes.extend(families.into_iter().map(Change::PutFamily));
        SqlRegistry::new(&db.conn).commit(&changes).unwrap();
        Bed {
            db,
            base,
            second,
            index: 0,
        }
    }

    /// One entry of the log: a transaction of its own, as the state machine makes it. After an error nothing of it
    /// is there.
    fn entry<R>(
        &mut self,
        apply: impl FnOnce(&Transaction<'_>, &ApplyCtx) -> Result<R, MetaError>,
    ) -> Result<R, MetaError> {
        self.index += 1;
        let ctx = self.base.ctx(self.index, 1_800_000_000 + self.index);
        let tx = self.db.conn.transaction().unwrap();
        let answer = apply(&tx, &ctx)?;
        tx.commit().unwrap();
        Ok(answer)
    }

    /// The first device shows `token`, and writes the object `key` if it may.
    fn write(&mut self, token: TokenHash, next: TokenHash, key: &str) -> Outcome<RefreshOutcome> {
        let order = self.refresh(token, next);
        let put = put(key);
        let index = self.index + 1;
        self.entry(|tx, ctx| written(tx, ctx, &order, |tx| MetaDb::apply(tx, index, &put)))
            .unwrap()
    }

    fn refresh(&self, token: TokenHash, next: TokenHash) -> RefreshCmd {
        RefreshCmd {
            account: self.base.account,
            subject: RefreshSubject::Device {
                device: self.base.device,
                proof: DeviceProof::Token {
                    family: self.base.family,
                    hash: token,
                },
            },
            new_hash: Some(next),
            new_family: None,
            nonce: CredentialNonce::from_bytes([1; 16]),
            client: ClientVersion::new(1, 0, 0),
            sso: None,
            attestation: None,
        }
    }

    /// The second device removes the first one.
    fn remove(&mut self) -> Outcome<DeviceOutcome> {
        let order = DeviceCmd::Remove(DeviceRemoveFacts {
            account: self.base.account,
            device: self.base.device,
            signer: self.second,
            quorum_met: false,
            entry_seq: ChainSeq::new(9),
            entry_hash: [0; 32],
        });
        self.entry(|tx, ctx| alone(tx, |registry| apply_device(registry, ctx, &order)))
            .unwrap()
    }

    fn token(&mut self) -> TokenHash {
        TestToken::new(&mut self.base.rng).hash
    }

    fn first_token(&self) -> TokenHash {
        self.base.token.hash
    }

    fn has(&self, key: &str) -> bool {
        self.db.object(BUCKET, key, false).unwrap().is_some()
    }

    /// Everything that the registry holds, as one number.
    fn registry(&self) -> [u8; 32] {
        registry_digest(&SqlRegistry::new(&self.db.conn)).unwrap()
    }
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

/// The refresh, and after a yes the objects.
fn written(
    tx: &Transaction<'_>,
    ctx: &ApplyCtx,
    order: &RefreshCmd,
    objects: impl FnOnce(&Transaction<'_>) -> Result<RaftResponse, MetaError>,
) -> Result<Outcome<RefreshOutcome>, MetaError> {
    let refresh = |registry: &SqlRegistry<'_>| {
        let applied = apply_refresh(registry, ctx, order)?;
        let then = match applied.reply {
            RefreshOutcome::Granted(_) => Objects::Change,
            RefreshOutcome::Refused(_) => Objects::Leave,
        };
        Ok((applied, then))
    };
    both(tx, refresh, objects)
}

/// The device was let in and its object is there.
fn is_written(outcome: &Outcome<RefreshOutcome>) -> bool {
    matches!(
        outcome,
        Outcome::Done {
            reply: RefreshOutcome::Granted(_),
            objects: Some(RaftResponse::Written { .. }),
            ..
        }
    )
}

/// The device was refused, and nobody touched the objects.
fn refusal(outcome: Outcome<RefreshOutcome>) -> RefreshRefusal {
    match outcome {
        Outcome::Done {
            reply: RefreshOutcome::Refused(why),
            objects: None,
            ..
        } => why,
        other => panic!("not refused: {other:?}"),
    }
}

/// Bob's laptop writes a file, and in the same second it is taken out. Whichever of the two entries comes first in
/// the log, the laptop is out afterwards. What it wrote before stays, and what comes after the removal is not
/// written.
#[test]
fn a_removed_device_is_refused_in_both_orders_of_the_two_commits() {
    let removed = Outcome::Done {
        reply: DeviceOutcome::Done(DeviceReply::Revoked { devices: 1 }),
        events: Vec::new(),
        effects: Vec::new(),
        objects: None,
    };
    let without_news = |outcome: Outcome<DeviceOutcome>| match outcome {
        Outcome::Done {
            reply,
            events,
            effects,
            objects,
        } => {
            assert!(!events.is_empty(), "the devices of the person hear of it");
            Outcome::Done {
                reply,
                events: Vec::new(),
                effects,
                objects,
            }
        }
        other => other,
    };

    // the file first
    let mut bed = Bed::new();
    let (first, second, third) = (bed.first_token(), bed.token(), bed.token());
    assert!(is_written(&bed.write(first, second, "before")));
    assert_eq!(without_news(bed.remove()), removed);
    let refused = bed.write(second, third, "after");
    assert_eq!(refusal(refused), RefreshRefusal::CredentialsRevoked);
    assert!(
        bed.has("before"),
        "what was written before the removal stays"
    );
    assert!(!bed.has("after"));

    // the removal first
    let mut bed = Bed::new();
    assert_eq!(without_news(bed.remove()), removed);
    let refused = bed.write(first, second, "before");
    assert_eq!(refusal(refused), RefreshRefusal::CredentialsRevoked);
    assert!(!bed.has("before"));

    // the row says it, whatever is asked next
    let row = SqlRegistry::new(&bed.db.conn)
        .device(&bed.base.device)
        .unwrap()
        .unwrap();
    assert_eq!(row.state, DeviceState::Revoked);
    assert_eq!(row.removed_seq, Some(9));
}

/// The object is refused, because one of that name is there. Then the token is not used up either: else the device
/// would lose its session over a file that it could not write.
#[test]
fn a_refused_object_takes_the_order_back() {
    let mut bed = Bed::new();
    let (first, second, third) = (bed.first_token(), bed.token(), bed.token());
    assert!(is_written(&bed.write(first, second, "a")));
    let before = bed.registry();
    let twice = bed.write(second, third, "a");
    assert_eq!(
        twice,
        Outcome::ObjectsRefused(RaftResponse::PreconditionFailed)
    );
    assert_eq!(bed.registry(), before);
    assert!(is_written(&bed.write(second, third, "b")));
}

/// A stolen token that was used before ends the session. That is written although the request is refused, and the
/// object that came with it is not.
#[test]
fn what_a_refusal_writes_down_stays() {
    let mut bed = Bed::new();
    let (first, second) = (bed.first_token(), bed.token());
    let (third, fourth) = (bed.token(), bed.token());
    assert!(is_written(&bed.write(first, second, "a")));
    assert!(is_written(&bed.write(second, third, "b")));
    let before = bed.registry();
    let stolen = bed.write(first, fourth, "c");
    assert_eq!(refusal(stolen), RefreshRefusal::TokenReuse);
    assert_ne!(bed.registry(), before);
    assert!(!bed.has("c"));
    let own = bed.write(third, fourth, "d");
    assert_eq!(refusal(own), RefreshRefusal::CredentialsRevoked);
}

/// An entry that no server may apply is answered, and the next one goes on. If it were an error, every server of the
/// group would stop at the same entry.
#[test]
fn an_entry_that_breaks_a_rule_changes_nothing_and_stops_nobody() {
    let mut bed = Bed::new();
    let (first, second) = (bed.first_token(), bed.token());
    let before = bed.registry();
    let mut order = bed.refresh(first, second);
    order.new_hash = None;
    let broken = bed
        .entry(|tx, ctx| written(tx, ctx, &order, |_| panic!("no object is written")))
        .unwrap();
    assert!(matches!(broken, Outcome::Broken(_)), "{broken:?}");
    assert_eq!(bed.registry(), before);
    assert!(is_written(&bed.write(first, second, "a")));
}

/// The database fails in the middle. That is no answer but an error: the entry is not applied, neither half of it,
/// and the server stops at it instead of going on with another state than the others.
#[test]
fn a_database_that_fails_leaves_neither_half() {
    // while the objects are written
    let mut bed = Bed::new();
    let (first, second) = (bed.first_token(), bed.token());
    let before = bed.registry();
    let order = bed.refresh(first, second);
    let broken = |tx: &Transaction<'_>| {
        MetaDb::apply(tx, 1, &put("a"))?;
        tx.execute_batch("insert into no_such_table values(1)")?;
        Ok(RaftResponse::Ok)
    };
    let failed = bed.entry(|tx, ctx| written(tx, ctx, &order, broken));
    assert!(matches!(failed, Err(MetaError::Sql(_))), "{failed:?}");
    assert_eq!(bed.registry(), before);
    assert!(!bed.has("a"));

    // while the registry is asked
    bed.db.conn.execute_batch("drop table reg_member").unwrap();
    let failed = bed.entry(|tx, ctx| {
        written(tx, ctx, &order, |_| {
            panic!("no object is written when the registry did not answer")
        })
    });
    assert!(matches!(failed, Err(MetaError::Sql(_))), "{failed:?}");
}

/// Two servers apply the same entries and have the same registry after each of them.
#[test]
fn two_servers_agree_after_every_entry() {
    let (mut one, mut other) = (Bed::new(), Bed::new());
    let tokens: Vec<TokenHash> = (0..4).map(|_| one.token()).collect();
    let shown = [
        (one.first_token(), tokens[0]),
        (tokens[0], tokens[1]),
        // one that was used before
        (one.first_token(), tokens[2]),
        (tokens[1], tokens[3]),
    ];
    for (n, (token, next)) in shown.into_iter().enumerate() {
        let key = format!("object {n}");
        let answer = one.write(token, next, &key);
        assert_eq!(answer, other.write(token, next, &key));
        assert_eq!(one.registry(), other.registry());
        assert_eq!(one.has(&key), other.has(&key));
    }
    assert_eq!(one.remove(), other.remove());
    assert_eq!(one.registry(), other.registry());
}

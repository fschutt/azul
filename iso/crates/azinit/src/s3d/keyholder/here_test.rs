//! The keys of the group on a cluster of one server, from the first identity key to a signed credential, and what happens when a key is
//! revoked or the database is that of last week.

use azlin_creds::{Credential, Holder as PaperFor, LogRef, Scope, Scopes};
use azlin_keys::ChainSeq;
use azlin_proto::placement::fixture::{dc, first, map_key, root, server, vouched};
use azlin_proto::placement::map::{GroupKey, Rule};
use azlin_proto::placement::sign::PublicKeys;
use azlin_proto::placement::ClusterMap;
use azlin_regbase::{
    AnchorsFrom, CredentialNonce, KeyWindow, LogIndex, MemberId, Place, PolicyEpoch,
};
use azlin_registry::keys::{apply_key, KeyOutcome};
use azlin_registry::rows::RevokeReason;
use azlin_registry::{ApplyCtx, Change, RegistryStore};
use azlin_seams::{Hash48, RestoreEpoch};
use rusqlite::Connection;
use tempfile::TempDir;

use super::*;
use crate::s3d::meta::registry::{SqlRegistry, SCHEMA};
use crate::s3d::BuildKind;

const T0: i64 = 1_760_000_000;
const ME: ServerId = 1;
const DAY: u64 = 24 * 60 * 60;

fn at(seconds: u64) -> LeaderTime {
    LeaderTime::from_secs(T0.unsigned_abs() + seconds)
}

/// One server: its folder, its database, the map it holds and its keys.
struct Bed {
    dir: TempDir,
    seed: Seed,
    /// Writes into the same file from which the server reads.
    db: Connection,
    maps: Arc<MapState>,
    map: ClusterMap,
    pins: Arc<Pins>,
    keys: Keys,
    index: u64,
}

impl Bed {
    /// A server that has taken the first map, which names no identity key.
    fn new() -> Bed {
        let dir = tempfile::tempdir().unwrap();
        let sm = StateMachine::open(&dir.path().join("meta.db"), &dir.path().join("snaps"));
        let sm = sm.unwrap();
        let db = crate::util::sqlite::open(&dir.path().join("meta.db")).unwrap();
        db.busy_timeout(Duration::from_secs(30)).unwrap();
        db.execute_batch(SCHEMA).unwrap();
        let seed = Seed::generate();
        let release = BuildKind::Release;
        let maps = Arc::new(MapState::load("eu1", Some(root().id()), release, None));
        let mut map = first("eu1", Rule::ONE_SERVER, T0);
        map.dcs.push(dc(1));
        map.servers.push(server(ME, 1));
        map.seeds = vec![ME];
        let folders = [dir.path().to_path_buf()];
        let pins = Arc::new(Pins::open(&folders, seed.clone(), ME, Before::New));
        let keys = Keys::new(&seed, ME, dir.path(), pins.clone(), maps.clone(), sm);
        let mut bed = Bed {
            dir,
            seed,
            db,
            maps,
            map,
            pins,
            keys,
            index: 0,
        };
        bed.sign_map();
        bed
    }

    /// The operator signs the map as it stands, the server takes it, and the leader writes who votes and what the map trusts.
    fn sign_map(&mut self) {
        let key = map_key(0);
        let row = key.sign(&self.map).unwrap();
        let report = self.maps.judge(&[vouched(&key, T0)], &[row], T0);
        assert_eq!(report.took, Some(self.map.epoch), "{report:?}");
        let current = self.maps.current().unwrap();
        let identity = self.map.groups.iter().map(|named| {
            let window = KeyWindow {
                public: SignerPublic::from_bytes(
                    &[&3u16.to_be_bytes()[..], &named.key.to_bytes()].concat(),
                )
                .unwrap(),
                not_before: LeaderTime::from_secs(named.from.unsigned_abs()),
                not_after: None,
                revoked_from: None,
            };
            (GROUP, window)
        });
        self.commit(&[
            Change::PutAnchors(AnchorSet {
                identity: identity.collect(),
                from: AnchorsFrom::Map(current.memory.mark().unwrap()),
                ..AnchorSet::empty()
            }),
            Change::PutVoters(VoterSet::new(vec![VoterId::new(u64::from(ME))]).unwrap()),
        ]);
    }

    fn commit(&self, changes: &[Change]) {
        SqlRegistry::new(&self.db).commit(changes).unwrap();
    }

    /// An entry of the log, as the state machine applies it: the numbers are on the disk before the rows are.
    fn apply(&mut self, cmd: &KeyCmd, now: LeaderTime) {
        self.index += 1;
        let ctx = ApplyCtx::new(GROUP, LogIndex::new(self.index), now);
        self.db.execute_batch("begin immediate").unwrap();
        let mut registry = SqlRegistry::new(&self.db);
        let applied = apply_key(&registry, &ctx, cmd).unwrap();
        assert_eq!(applied.reply, KeyOutcome::Done, "{cmd:?}");
        registry.commit(&applied.changes).unwrap();
        let rows = KeyRows::read(&registry, GROUP).unwrap();
        self.pins.looked_at(&rows).unwrap();
        self.db.execute_batch("commit").unwrap();
    }

    /// The leader does what the plan says until it says no more.
    async fn lead(&mut self, now: LeaderTime) {
        for _ in 0..4 {
            let plan = self.keys.plan(now, RotationRules::DEFAULT).await.unwrap();
            let cmd = if let Some(next) = plan.stage {
                self.keys.step(Step::NextKey(next), now).await.unwrap()
            } else if plan.probe.is_some() {
                self.keys.step(Step::Try, now).await.unwrap()
            } else if let Some(epoch) = plan.activate {
                KeyCmd::Activate { epoch }
            } else {
                return;
            };
            self.apply(&cmd, now);
        }
        panic!("the plan has no end");
    }

    /// The first identity key: made here, named by the operator, brought in, and the first credential key after it.
    async fn founded() -> Bed {
        let mut bed = Bed::new();
        let made = bed.keys.identity_to_name().await.unwrap();
        assert_eq!(
            bed.keys.step(Step::Identity, at(0)).await,
            Err(NoStep::NotNamed),
            "a key that the map does not name comes in on nobody's word"
        );
        bed.map = bed.map.successor(T0);
        bed.map.groups = vec![GroupKey {
            group: GROUP.get(),
            key: PublicKeys::from_bytes(made.keys()).unwrap(),
            from: T0,
            until: None,
        }];
        bed.sign_map();
        let cmd = bed.keys.step(Step::Identity, at(0)).await.unwrap();
        bed.apply(&cmd, at(0));
        bed.lead(at(0)).await;
        bed
    }

    /// The same server after a restart.
    fn restart(&mut self) {
        let db = self.dir.path().join("meta.db");
        let sm = StateMachine::open(&db, &self.dir.path().join("snaps")).unwrap();
        let folders = [self.dir.path().to_path_buf()];
        self.pins = Arc::new(Pins::open(&folders, self.seed.clone(), ME, Before::Known));
        let (pins, maps) = (self.pins.clone(), self.maps.clone());
        self.keys = Keys::new(&self.seed, ME, self.dir.path(), pins, maps, sm);
    }

    fn key_rows(&self) -> Vec<azlin_registry::rows::KeyEpochRow> {
        SqlRegistry::new(&self.db).key_epochs(GROUP).unwrap()
    }
}

fn facts(account: u8, now: LeaderTime) -> GrantClaims {
    let log = LogRef::from_bytes([3; 16]);
    GrantClaims {
        account: AccountId::from_bytes([account; 16]),
        member: MemberId::from_bytes([2; 16]),
        device: None,
        family: None,
        policy_epoch: PolicyEpoch::ZERO,
        scopes: Some(Scopes::new(vec![Scope::LogAppend { log }]).unwrap()),
        issued_at: now,
        expires_at: LeaderTime::from_secs(now.as_secs() + 60),
        nonce: CredentialNonce::from_bytes([4; 16]),
        sso: None,
        holder: PaperFor::WhoeverHasIt,
        hardware: None,
        place: Place {
            seq: ChainSeq::MIN,
            hash: Hash48::from_bytes([5; 48]),
            restores: RestoreEpoch::ZERO,
        },
    }
}

#[tokio::test]
async fn a_new_group_gets_its_keys_and_signs_a_credential() {
    let mut bed = Bed::new();
    assert_eq!(bed.keys.open().await, Err(NotSigned::NoKey));
    bed = Bed::founded().await;
    let id = bed.keys.open().await.unwrap();
    let paper = bed.keys.credential(id, facts(1, at(60))).await.unwrap();
    let paper = Credential::decode(&paper).unwrap();
    assert_eq!(paper.certificate().cred_pub.id(), id);
    assert_eq!(paper.claims().account, AccountId::from_bytes([1; 16]));
    // the server restarts, opens its sealed copy again, and it is the same key
    bed.restart();
    assert_eq!(bed.keys.open().await, Ok(id));
}

/// The refresh was logged with key 1, and the entry that revokes key 1 is applied before the credential is signed.
#[tokio::test]
async fn a_key_that_was_revoked_signs_nothing_more() {
    let mut bed = Bed::founded().await;
    let old = bed.keys.open().await.unwrap();
    bed.keys.credential(old, facts(1, at(60))).await.unwrap();
    let revoke = KeyCmd::Revoke {
        kind: KeyKind::Credential,
        epoch: KeyEpoch::new(1),
        reason: RevokeReason::Lockdown,
    };
    bed.apply(&revoke, at(60));
    let late = bed.keys.credential(old, facts(1, at(61))).await;
    assert_eq!(late, Err(NotSigned::AnotherKey));
    assert_eq!(bed.keys.open().await, Err(NotSigned::NoKey));
    bed.lead(at(62)).await;
    let new = bed.keys.open().await.unwrap();
    assert_ne!(new, old);
    bed.keys.credential(new, facts(1, at(63))).await.unwrap();
}

#[tokio::test]
async fn a_database_of_last_week_brings_no_old_key_back() {
    let mut bed = Bed::founded().await;
    let old = bed.keys.open().await.unwrap();
    let last_week = bed.key_rows();
    let revoke = KeyCmd::Revoke {
        kind: KeyKind::Credential,
        epoch: KeyEpoch::new(1),
        reason: RevokeReason::Lockdown,
    };
    bed.apply(&revoke, at(7 * DAY));
    bed.lead(at(7 * DAY)).await;
    let gone = bed
        .key_rows()
        .into_iter()
        .map(|row| Change::DeleteKeyEpoch(azlin_registry::testkit::key_of(&row)));
    bed.commit(&gone.collect::<Vec<_>>());
    let back = last_week.into_iter().map(Change::PutKeyEpoch);
    bed.commit(&back.collect::<Vec<_>>());
    bed.restart();
    match bed.keys.open().await {
        Err(NotSigned::Fault(why)) => assert!(why.contains("older than what"), "{why}"),
        other => panic!("the stolen key is open again: {other:?}"),
    }
    let late = bed.keys.credential(old, facts(1, at(7 * DAY))).await;
    assert_eq!(late, Err(NotSigned::NoKey));
    // the leader makes a key with a number above all that were given out
    bed.lead(at(7 * DAY)).await;
    let new = bed.keys.open().await.unwrap();
    assert_ne!(new, old);
    let paper = bed.keys.credential(new, facts(1, at(7 * DAY))).await;
    let paper = Credential::decode(&paper.unwrap()).unwrap();
    assert!(paper.certificate().epoch > KeyEpoch::new(2));
}

#[test]
fn one_account_gets_so_many_papers_in_an_hour_and_the_others_get_theirs() {
    let mut papers = Papers::new();
    let begin = papers.since;
    let (greedy, other) = (
        AccountId::from_bytes([1; 16]),
        AccountId::from_bytes([2; 16]),
    );
    for _ in 0..PAPERS_IN_AN_HOUR {
        papers.one_more(greedy, begin).unwrap();
    }
    assert_eq!(papers.one_more(greedy, begin), Err(NotSigned::TooMany));
    assert_eq!(papers.one_more(other, begin), Ok(()));
    let later = begin + Duration::from_secs(60 * 60);
    assert_eq!(papers.one_more(greedy, later), Ok(()));
}

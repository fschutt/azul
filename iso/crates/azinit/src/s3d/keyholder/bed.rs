//! One server with its folder, its database, its maps and its keys, for the tests of this folder.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use azlin_creds::{AssertionClaims, GrantClaims, Holder as PaperFor, LogRef, Scope, Scopes};
use azlin_keys::{ChainSeq, SystemClockSeam, UnixTime};
use azlin_proto::keys::{strong_public_of, Seed};
use azlin_proto::placement::fixture::{dc, first, map_key, root, server, vouched};
use azlin_proto::placement::map::{GroupKey, Rule};
use azlin_proto::placement::names::BoxId;
use azlin_proto::placement::sign::PublicKeys;
use azlin_proto::placement::{ClusterMap, Server, ServerId};
use azlin_regbase::{
    AccountId, AccountRole, AnchorSet, AnchorsFrom, CredentialNonce, DeviceId, KeyEpoch, KeyWindow,
    LeaderTime, LogIndex, MemberId, MetaGroupId, Place, PolicyEpoch, SignerId, SignerPublic,
    VoterId,
};
use azlin_registry::keys::{apply_key, KeyCmd, KeyOutcome, KeyRows};
use azlin_registry::rows::{KeyEpochRow, KeyKind, VoterSet};
use azlin_registry::testkit::end_group_key;
use azlin_registry::{ApplyCtx, Change, RegistryRead, RegistryStore, Sure};
use azlin_seams::{Hash48, RestoreEpoch};
use rusqlite::Connection;
use tempfile::TempDir;

use super::apart::Apart;
use super::ask::Voters;
use super::clock::OwnClock;
use super::keeper::Keeper;
use super::pins::Remembers;
use super::{Before, Keys, NoStep, Pins, Step, Way};
use crate::s3d::map::MapState;
use crate::s3d::meta::registry::{SqlRegistry, SCHEMA};
use crate::s3d::meta::StateMachine;
use crate::s3d::BuildKind;

pub const GROUP: MetaGroupId = MetaGroupId::FIRST;
pub const T0: i64 = 1_760_000_000;
pub const ME: ServerId = 1;
pub const DAY: u64 = 24 * 60 * 60;

pub fn at(seconds: u64) -> LeaderTime {
    LeaderTime::from_secs(T0.unsigned_abs() + seconds)
}

/// The facts of a credential for somebody who opened a link of the account.
pub fn facts(account: u8, now: LeaderTime) -> GrantClaims {
    let log = LogRef::from_bytes([3; 16]);
    GrantClaims {
        account: AccountId::from_bytes([account; 16]),
        member: MemberId::from_bytes([2; 16]),
        device: None,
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

/// The same person in a paper for another service.
pub fn assertion(now: LeaderTime) -> AssertionClaims {
    let of = facts(1, now);
    AssertionClaims {
        account: of.account,
        member: of.member,
        device: DeviceId::from_bytes([6; 16]),
        role: AccountRole::Member,
        groups: Vec::new(),
        issued: now,
        expires: of.expires_at,
        holder: SignerId::from_bytes([7; 48]),
        place: of.place,
    }
}

/// What each other server says when it is asked for its box key. One that is not in the list is away.
pub struct Says(BTreeMap<ServerId, String>);

impl Says {
    /// Each server in `there` shows the key that it has made from its seed.
    pub fn of(there: &[(ServerId, &Seed)]) -> Says {
        let there = there.iter();
        let keys = there.map(|(id, seed)| (*id, seed.box_key().public_b64()));
        Says(keys.collect())
    }
}

impl Voters for Says {
    async fn box_key(&self, server: ServerId) -> Result<String, String> {
        self.0.get(&server).cloned().ok_or("away".to_string())
    }
}

/// A clock that shows the seconds in `time`.
pub fn clock_of(time: &Arc<AtomicU64>) -> OwnClock {
    let time = time.clone();
    let read = move || Ok(UnixTime::from_secs(time.load(Ordering::SeqCst)));
    OwnClock::of_a_test(SystemClockSeam::new(read))
}

/// Server `id` as the map names it: with the hash of the box key that it makes from `seed`.
pub fn server_of(id: ServerId, seed: &Seed) -> Server {
    let key = strong_public_of(&seed.box_key().public_b64()).unwrap();
    Server {
        seal: BoxId::of(&key),
        ..server(id, 1)
    }
}

/// One server: its folder, its database, the map it holds and its keys.
pub struct Bed {
    pub dir: TempDir,
    pub seed: Seed,
    /// Writes into the same file from which the server reads.
    pub db: Connection,
    pub maps: Arc<MapState>,
    pub map: ClusterMap,
    pub pins: Arc<Pins>,
    /// Who remembers the numbers of the keys before an entry counts: [`Bed::pins`], or the program of [`Bed::part`].
    pub remembers: Arc<dyn Remembers>,
    pub keys: Keys,
    /// What the clock of the server shows.
    pub time: Arc<AtomicU64>,
    pub index: u64,
}

impl Bed {
    /// A server that has taken the first map, which names no identity key.
    pub fn new() -> Bed {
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
        map.servers.push(server_of(ME, &seed));
        map.seeds = vec![ME];
        let folders = [dir.path().to_path_buf()];
        let pins = Arc::new(Pins::open(&folders, seed.clone(), ME, Before::New));
        let time = Arc::new(AtomicU64::new(T0.unsigned_abs()));
        let clock = clock_of(&time);
        let (home, pinned, map_of) = (dir.path(), pins.clone(), maps.clone());
        let keys = Keys::with_clock(&seed, ME, home, pinned, map_of, sm, clock);
        let mut bed = Bed {
            dir,
            seed,
            db,
            maps,
            map,
            remembers: pins.clone(),
            pins,
            keys,
            time,
            index: 0,
        };
        bed.sign_map();
        bed
    }

    /// The operator signs the map as it stands, the server takes it, and the leader writes who votes and what the map trusts.
    pub fn sign_map(&mut self) {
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
        let voters = self.map.eligible();
        let voters = voters.map(|server| VoterId::new(u64::from(server.id)));
        self.commit(&[
            Change::PutAnchors(AnchorSet {
                identity: identity.collect(),
                from: AnchorsFrom::Map(current.memory.mark().unwrap()),
                ..AnchorSet::empty()
            }),
            Change::PutVoters(VoterSet::new(voters.collect()).unwrap()),
        ]);
    }

    pub fn commit(&self, changes: &[Change]) {
        SqlRegistry::new(&self.db).commit(changes).unwrap();
    }

    /// An entry of the log, as the state machine applies it: the numbers are on the disk before the rows are.
    pub fn apply(&mut self, cmd: &KeyCmd, now: LeaderTime) {
        assert_eq!(self.log(cmd, now), KeyOutcome::Done, "{cmd:?}");
    }

    /// The same, and what the entry says.
    pub fn log(&mut self, cmd: &KeyCmd, now: LeaderTime) -> KeyOutcome {
        self.index += 1;
        let ctx = ApplyCtx::new(GROUP, LogIndex::new(self.index), now, Sure::Agreed);
        self.db.execute_batch("begin immediate").unwrap();
        let mut registry = SqlRegistry::new(&self.db);
        let applied = apply_key(&registry, &ctx, cmd).unwrap();
        registry.commit(&applied.changes).unwrap();
        let rows = KeyRows::read(&registry, GROUP).unwrap();
        self.remembers.remember(&rows).unwrap();
        self.db.execute_batch("commit").unwrap();
        applied.reply
    }

    /// The operator says that the credential key with this number is over, and the entry is applied as [`Bed::log`] does it.
    pub fn revoke(&mut self, epoch: KeyEpoch, now: LeaderTime) {
        let rows = self.key_rows().into_iter();
        let mut keys = rows.filter(|row| row.kind == KeyKind::Credential && row.epoch == epoch);
        let key = keys.next().unwrap().public.id();
        self.index += 1;
        let ctx = ApplyCtx::new(GROUP, LogIndex::new(self.index), now, Sure::Agreed);
        let mut registry = SqlRegistry::new(&self.db);
        let applied = end_group_key(&registry, &ctx, key).unwrap();
        assert!(!applied.changes.is_empty(), "{:?}", applied.reply);
        registry.commit(&applied.changes).unwrap();
        let rows = KeyRows::read(&registry, GROUP).unwrap();
        self.remembers.remember(&rows).unwrap();
    }

    /// The leader does what the plan says until no step goes on. Gives the reasons of the steps that did not go in the last round. From now
    /// on the clock of the server shows `now`.
    pub async fn lead(&mut self, now: LeaderTime) -> Vec<String> {
        self.time.store(now.as_secs(), Ordering::SeqCst);
        for _ in 0..8 {
            let plan = self.keys.plan(now).await.unwrap();
            let copies = plan.reseal.iter();
            let copies = copies.map(|(kind, epoch, to)| Step::CopyFor(*kind, *epoch, *to));
            let mut steps: Vec<Step> = copies.collect();
            steps.extend((!plan.needs.is_empty()).then_some(Step::Identity));
            steps.extend(plan.stage.map(|_| Step::NextKey));
            steps.extend(plan.probe.map(|_| Step::Try));
            let (mut went_on, mut failed) = (false, Vec::new());
            for step in steps {
                match self.keys.step(step, now).await {
                    Ok(cmd) => went_on |= self.log(&cmd, now) == KeyOutcome::Done,
                    Err(NoStep::NotNamed) => {}
                    Err(why) => failed.push(why.to_string()),
                }
            }
            if let Some(epoch) = plan.activate {
                self.apply(&KeyCmd::Activate { epoch }, now);
                went_on = true;
            }
            if !went_on {
                return failed;
            }
        }
        panic!("the plan has no end");
    }

    /// The operator lets server `id` in, which has made its keys from `seed`.
    pub fn let_in(&mut self, id: ServerId, seed: &Seed) {
        self.map = self.map.successor(T0);
        self.map.servers.push(server_of(id, seed));
        self.sign_map();
    }

    /// This server makes the identity key, and the operator signs a map that names it.
    pub async fn name_the_identity(&mut self) {
        let made = self.keys.identity_to_name().await.unwrap();
        self.map = self.map.successor(T0);
        self.map.groups = vec![GroupKey {
            group: GROUP.get(),
            key: PublicKeys::from_bytes(made.keys()).unwrap(),
            from: T0,
            until: None,
        }];
        self.sign_map();
    }

    /// The first identity key: made here, named by the operator, brought in, and the first credential key after it.
    pub async fn founded() -> Bed {
        let mut bed = Bed::new();
        bed.keys.identity_to_name().await.unwrap();
        assert_eq!(
            bed.keys.step(Step::Identity, at(0)).await,
            Err(NoStep::NotNamed),
            "a key that the map does not name comes in on nobody's word"
        );
        bed.name_the_identity().await;
        assert_eq!(bed.lead(at(0)).await, Vec::<String>::new());
        bed
    }

    /// The same server after a restart.
    pub fn restart(&mut self) {
        let db = self.dir.path().join("meta.db");
        let sm = StateMachine::open(&db, &self.dir.path().join("snaps")).unwrap();
        let folders = [self.dir.path().to_path_buf()];
        self.pins = Arc::new(Pins::open(&folders, self.seed.clone(), ME, Before::Known));
        self.remembers = self.pins.clone();
        let (pins, maps) = (self.pins.clone(), self.maps.clone());
        let clock = clock_of(&self.time);
        self.keys = Keys::with_clock(&self.seed, ME, self.dir.path(), pins, maps, sm, clock);
    }

    /// The program with the keys of this server, on what its own folder has.
    pub fn program(&self) -> Keeper {
        let home = self.dir.path().join("keys");
        std::fs::create_dir_all(&home).unwrap();
        let release = BuildKind::Release;
        let maps = MapState::load("eu1", Some(root().id()), release, Some(home.clone()));
        let (seed, clock) = (self.seed.clone(), clock_of(&self.time));
        Keeper::new(seed, ME, &home, vec![home.clone()], Arc::new(maps), clock)
    }

    /// From now on the keys lie with a program of their own, which has taken no part in the cluster yet.
    pub fn part(&mut self) -> Apart {
        let program = Apart::default();
        program.starts(self.program());
        let way = Way::there(program.clone(), self.maps.clone()).unwrap();
        way.begin(Before::New).unwrap();
        let db = self.dir.path().join("meta.db");
        let sm = StateMachine::open(&db, &self.dir.path().join("snaps")).unwrap();
        self.keys = Keys::new(way.clone(), ME, self.maps.clone(), sm);
        self.remembers = Arc::new(way);
        program
    }

    pub fn key_rows(&self) -> Vec<KeyEpochRow> {
        SqlRegistry::new(&self.db).key_epochs(GROUP).unwrap()
    }
}

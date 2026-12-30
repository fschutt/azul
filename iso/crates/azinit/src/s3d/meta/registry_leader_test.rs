//! A server that leads the metadata group: its state machine, its folder, the signed map, and the real keys of the group. Every order goes
//! through the state machine as an entry of the log. What it has not is the other servers and the wire between them.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use azlin_proto::keys::Seed;
use azlin_proto::placement::fixture::{dc, first, map_key, map_key_of, root, vouched};
use azlin_proto::placement::map::{GroupKey, PaymentsKey, Rule};
use azlin_proto::placement::sign::PublicKeys;
use azlin_proto::placement::{ClusterMap, ServerId};
use azlin_proto::raft::{RaftRequest, RaftResponse, Sure};
use azlin_regbase::{LeaderTime, MetaGroupId};
use azlin_registry::check::Whether;
use azlin_registry::dispatch::{Answer, Checks, Command};
use azlin_registry::keys::{KeyCmd, KeyOutcome, KeyRows};
use azlin_registry::{Change, RegistryRead, RegistryStore, StoreError};
use openraft::storage::RaftStateMachine;
use openraft::{CommittedLeaderId, EntryPayload, LogId};
use tempfile::TempDir;

use super::issue::{Leads, Signs};
use super::look::look_with;
use super::map::{Bringer, Brought};
use super::visitors::Opens;
use super::{order, right, SqlRegistry};
use crate::s3d::keyholder::bed::{clock_of, server_of};
use crate::s3d::keyholder::{Before, Keys, Pins, Step};
use crate::s3d::map::MapState;
use crate::s3d::meta::StateMachine;
use crate::s3d::{BuildKind, NodeError};

pub(crate) const T0: u64 = 1_800_000_000;
/// When the operator signed the maps.
pub(crate) const SIGNED: i64 = 1_800_000_000;
pub(crate) const DAY: u64 = 24 * 60 * 60;
const ME: ServerId = 1;
const GROUP: MetaGroupId = MetaGroupId::FIRST;

pub(crate) struct Leader {
    pub(crate) dir: TempDir,
    pub(crate) sm: StateMachine,
    pub(crate) maps: Arc<MapState>,
    /// The newest map, before the operator has signed it.
    pub(crate) map: ClusterMap,
    pub(crate) pins: Arc<Pins>,
    pub(crate) keys: Keys,
    /// The number of the last entry of the log.
    log: AtomicU64,
    /// What the clock of the server shows, also to the keys.
    now: Arc<AtomicU64>,
    /// Whether the server can say that this is the time.
    knows_the_time: AtomicBool,
}

impl Leads for Leader {
    fn signs(&self) -> &dyn Signs {
        &self.keys
    }

    fn now(&self) -> Result<LeaderTime, NodeError> {
        if self.knows_the_time.load(Ordering::SeqCst) {
            Ok(self.now())
        } else {
            Err(NodeError::Unavailable("the clock is wrong".into()))
        }
    }

    async fn look_with<T: Send + 'static>(
        &self,
        rows: impl FnOnce(&dyn RegistryRead, &Checks<'_>) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, NodeError> {
        let read = look_with(&self.sm, rows).await;
        read.map_err(|why| NodeError::Internal(why.to_string()))
    }

    async fn log(&self, order: &Command) -> Result<Answer, NodeError> {
        self.applies(order::request_of_the_leader(order)).await
    }
}

impl Opens for Leader {
    async fn log_for(&self, whether: &Whether, order: &Command) -> Result<Answer, NodeError> {
        self.applies(right::asked(whether, order::request(order)))
            .await
    }
}

impl Leader {
    /// The next entry of the log, with the time of now.
    async fn applies(&self, mut entry: RaftRequest) -> Result<Answer, NodeError> {
        let now = i64::try_from(self.now.load(Ordering::SeqCst)).unwrap();
        entry.stamp(now, Sure::Agreed);
        let index = self.log.fetch_add(1, Ordering::SeqCst) + 1;
        let entry = openraft::Entry {
            log_id: LogId::new(CommittedLeaderId::new(1, u64::from(ME)), index),
            payload: EntryPayload::Normal(entry),
        };
        let mut said: Vec<RaftResponse> = self
            .sm
            .clone()
            .apply([entry])
            .await
            .map_err(|why| NodeError::Internal(why.to_string()))?;
        order::every_answer(said.pop().unwrap()).map_err(NodeError::from)
    }
}

impl Leader {
    /// A server that has no map yet, and `map` is what the operator is going to sign.
    pub(crate) fn without_a_map() -> Leader {
        let dir = tempfile::tempdir().unwrap();
        let sm = StateMachine::open(&dir.path().join("meta.db"), &dir.path().join("snaps"));
        let seed = Seed::generate();
        let maps = MapState::load("eu1", Some(root().id()), BuildKind::Release, None);
        let maps = Arc::new(maps);
        let folders = [dir.path().to_path_buf()];
        let pins = Arc::new(Pins::open(&folders, seed.clone(), ME, Before::New));
        let sm = sm.unwrap().with_pins(pins.clone());
        let sm = sm.with_maps(maps.clone());
        let now = Arc::new(AtomicU64::new(T0));
        let keys = Keys::with_clock(
            &seed,
            ME,
            dir.path(),
            pins.clone(),
            maps.clone(),
            sm.clone(),
            clock_of(&now),
        );
        let mut map = first("eu1", Rule::ONE_SERVER, SIGNED);
        map.dcs.push(dc(1));
        map.servers.push(server_of(ME, &seed));
        map.seeds = vec![ME];
        map.payments = vec![PaymentsKey {
            key: map_key_of(&root(), 0, 20).public().clone(),
            from: SIGNED,
            until: None,
        }];
        Leader {
            dir,
            sm,
            maps,
            map,
            pins,
            keys,
            log: AtomicU64::new(0),
            now,
            knows_the_time: AtomicBool::new(true),
        }
    }

    /// The registry has the first map, which names no identity key.
    pub(crate) async fn new() -> Leader {
        let mut leader = Leader::without_a_map();
        leader.sign_map().await;
        leader
    }

    /// The operator signs the map as it stands, and this server takes it.
    pub(crate) fn hears_of_the_map(&self) {
        let key = map_key(0);
        let row = key.sign(&self.map).unwrap();
        let report = self.maps.judge(&[vouched(&key, SIGNED)], &[row], SIGNED);
        assert_eq!(report.took, Some(self.map.epoch), "{report:?}");
    }

    /// The operator signs the map as it stands. The server takes it, and so does the registry.
    async fn sign_map(&mut self) {
        self.hears_of_the_map();
        let brought = Bringer::default().look(self, &self.maps).await;
        assert_eq!(brought.unwrap(), Brought::Taken);
    }

    /// The operator lets server `id` in, which has made its keys from `seed`.
    pub(crate) async fn let_in(&mut self, id: ServerId, seed: &Seed) {
        self.map = self.map.successor(SIGNED);
        self.map.servers.push(server_of(id, seed));
        self.sign_map().await;
    }

    /// The operator asks this server for a new identity key and signs a map that names it.
    pub(crate) async fn name_a_new_identity(&mut self) {
        let made = self.keys.identity_to_name().await.unwrap();
        self.map = self.map.successor(SIGNED);
        self.map.groups = vec![GroupKey {
            group: GROUP.get(),
            key: PublicKeys::from_bytes(made.keys()).unwrap(),
            from: SIGNED,
            until: None,
        }];
        self.sign_map().await;
    }

    pub(crate) fn commit(&self, changes: &[Change]) {
        SqlRegistry::new(&self.sm.lock().conn)
            .commit(changes)
            .unwrap();
    }

    /// What the clock shows, for the test itself.
    pub(crate) fn now(&self) -> LeaderTime {
        LeaderTime::from_secs(self.now.load(Ordering::SeqCst))
    }

    /// From now on the server cannot say whether its clock is right (`false`), or it can again.
    pub(crate) fn knows_the_time(&self, knows: bool) {
        self.knows_the_time.store(knows, Ordering::SeqCst);
    }

    pub(crate) fn days_later(&self, days: u64) {
        self.now.store(T0 + days * DAY, Ordering::SeqCst);
    }

    /// How many entries the log has.
    pub(crate) fn entries(&self) -> u64 {
        self.log.load(Ordering::SeqCst)
    }

    pub(crate) fn key_rows(&self) -> KeyRows {
        KeyRows::read(&SqlRegistry::new(&self.sm.lock().conn), GROUP).unwrap()
    }

    /// A step for the keys, as an entry of the log.
    pub(crate) async fn log_key(&self, cmd: KeyCmd) -> Result<KeyOutcome, NodeError> {
        match self.log(&Command::GroupKey(cmd)).await? {
            Answer::GroupKey(outcome) => Ok(outcome),
            other => panic!("the answer to another order: {other:?}"),
        }
    }

    /// The group has its keys: the operator has named the identity key, and the first credential key is active.
    pub(crate) async fn founded() -> Leader {
        let mut leader = Leader::new().await;
        leader.name_a_new_identity().await;
        let step = leader.keys.step(Step::Identity, leader.now()).await;
        let mut next = Some(step.unwrap());
        while let Some(cmd) = next {
            assert_eq!(leader.log_key(cmd).await.unwrap(), KeyOutcome::Done);
            let plan = leader.keys.plan(leader.now()).await.unwrap();
            next = if plan.stage.is_some() {
                let made = leader.keys.step(Step::NextKey, leader.now()).await;
                Some(made.unwrap())
            } else if plan.probe.is_some() {
                let tried = leader.keys.step(Step::Try, leader.now()).await;
                Some(tried.unwrap())
            } else {
                plan.activate.map(|epoch| KeyCmd::Activate { epoch })
            };
        }
        leader
    }
}

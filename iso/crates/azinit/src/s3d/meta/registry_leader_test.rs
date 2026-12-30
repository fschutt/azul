//! A server that leads the metadata group: its state machine, its folder, the signed map, and the real keys of the group. Every order goes
//! through the state machine as an entry of the log. What it has not is the other servers and the wire between them.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use azlin_proto::keys::Seed;
use azlin_proto::placement::fixture::{dc, first, map_key, root, server, vouched};
use azlin_proto::placement::map::{GroupKey, Rule};
use azlin_proto::placement::sign::PublicKeys;
use azlin_proto::placement::{ClusterMap, ServerId};
use azlin_proto::raft::RaftResponse;
use azlin_regbase::{
    AnchorSet, AnchorsFrom, KeyWindow, LeaderTime, MetaGroupId, SignerPublic, VoterId,
};
use azlin_registry::dispatch::{Answer, Command};
use azlin_registry::keys::{KeyCmd, KeyOutcome, KeyRows, RotationRules};
use azlin_registry::rows::VoterSet;
use azlin_registry::{Change, RegistryRead, RegistryStore, StoreError};
use azlin_seams::RestoreEpoch;
use openraft::storage::RaftStateMachine;
use openraft::{CommittedLeaderId, EntryPayload, LogId};
use tempfile::TempDir;

use super::issue::{Leads, Signs};
use super::look::look;
use super::{order, SqlRegistry};
use crate::s3d::keyholder::{Before, Keys, Pins, Step};
use crate::s3d::map::MapState;
use crate::s3d::meta::StateMachine;
use crate::s3d::{BuildKind, NodeError};

pub(crate) const T0: u64 = 1_800_000_000;
pub(crate) const DAY: u64 = 24 * 60 * 60;
const ME: ServerId = 1;
const GROUP: MetaGroupId = MetaGroupId::FIRST;

pub(crate) struct Leader {
    pub(crate) dir: TempDir,
    pub(crate) sm: StateMachine,
    pub(crate) maps: Arc<MapState>,
    map: ClusterMap,
    pub(crate) pins: Arc<Pins>,
    pub(crate) keys: Keys,
    /// The number of the last entry of the log.
    log: AtomicU64,
    now: AtomicU64,
}

impl Leads for Leader {
    fn signs(&self) -> &dyn Signs {
        &self.keys
    }

    fn now(&self) -> LeaderTime {
        LeaderTime::from_secs(self.now.load(Ordering::SeqCst))
    }

    fn restores(&self) -> RestoreEpoch {
        RestoreEpoch::ZERO
    }

    async fn look<T: Send + 'static>(
        &self,
        rows: impl FnOnce(&dyn RegistryRead) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, NodeError> {
        let read = look(&self.sm, rows).await;
        read.map_err(|why| NodeError::Internal(why.to_string()))
    }

    async fn log(&self, order: &Command) -> Result<Answer, NodeError> {
        let mut entry = order::request(order);
        entry.stamp(i64::try_from(self.now.load(Ordering::SeqCst)).unwrap());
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
        order::answer(said.pop().unwrap()).map_err(NodeError::from)
    }
}

impl Leader {
    /// The operator has signed the first map. It names no identity key.
    pub(crate) fn new() -> Leader {
        let dir = tempfile::tempdir().unwrap();
        let sm = StateMachine::open(&dir.path().join("meta.db"), &dir.path().join("snaps"));
        let seed = Seed::generate();
        let maps = MapState::load("eu1", Some(root().id()), BuildKind::Release, None);
        let maps = Arc::new(maps);
        let folders = [dir.path().to_path_buf()];
        let pins = Arc::new(Pins::open(&folders, seed.clone(), ME, Before::New));
        let sm = sm.unwrap().with_pins(pins.clone());
        let keys = Keys::new(
            &seed,
            ME,
            dir.path(),
            pins.clone(),
            maps.clone(),
            sm.clone(),
        );
        let mut map = first("eu1", Rule::ONE_SERVER, i64::try_from(T0).unwrap());
        map.dcs.push(dc(1));
        map.servers.push(server(ME, 1));
        map.seeds = vec![ME];
        let mut leader = Leader {
            dir,
            sm,
            maps,
            map,
            pins,
            keys,
            log: AtomicU64::new(0),
            now: AtomicU64::new(T0),
        };
        leader.sign_map();
        leader
    }

    /// The operator signs the map as it stands. The server takes it, and so does the registry.
    fn sign_map(&mut self) {
        let (key, at) = (map_key(0), i64::try_from(T0).unwrap());
        let row = key.sign(&self.map).unwrap();
        let report = self.maps.judge(&[vouched(&key, at)], &[row], at);
        assert_eq!(report.took, Some(self.map.epoch), "{report:?}");
        let mark = self.maps.current().unwrap().memory.mark().unwrap();
        let identity = self.map.groups.iter().map(|named| {
            let public = [&3u16.to_be_bytes()[..], &named.key.to_bytes()].concat();
            let window = KeyWindow {
                public: SignerPublic::from_bytes(&public).unwrap(),
                not_before: LeaderTime::from_secs(T0),
                not_after: None,
                revoked_from: None,
            };
            (GROUP, window)
        });
        self.commit(&[
            Change::PutAnchors(AnchorSet {
                identity: identity.collect(),
                from: AnchorsFrom::Map(mark),
                ..AnchorSet::empty()
            }),
            Change::PutVoters(VoterSet::new(vec![VoterId::new(u64::from(ME))]).unwrap()),
        ]);
    }

    /// The operator asks this server for a new identity key and signs a map that names it.
    pub(crate) async fn name_a_new_identity(&mut self) {
        let made = self.keys.identity_to_name().await.unwrap();
        self.map = self.map.successor(i64::try_from(T0).unwrap());
        self.map.groups = vec![GroupKey {
            group: GROUP.get(),
            key: PublicKeys::from_bytes(made.keys()).unwrap(),
            from: i64::try_from(T0).unwrap(),
            until: None,
        }];
        self.sign_map();
    }

    pub(crate) fn commit(&self, changes: &[Change]) {
        SqlRegistry::new(&self.sm.lock().conn)
            .commit(changes)
            .unwrap();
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
        let mut leader = Leader::new();
        leader.name_a_new_identity().await;
        let step = leader.keys.step(Step::Identity, leader.now()).await;
        let mut next = Some(step.unwrap());
        while let Some(cmd) = next {
            assert_eq!(leader.log_key(cmd).await.unwrap(), KeyOutcome::Done);
            let plan = leader.keys.plan(leader.now(), RotationRules::DEFAULT);
            let plan = plan.await.unwrap();
            next = if let Some(key) = plan.stage {
                let made = leader.keys.step(Step::NextKey(key), leader.now()).await;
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

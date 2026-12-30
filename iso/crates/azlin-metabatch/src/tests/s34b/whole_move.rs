//! A company moves from one group to another, with two real registries. AzCtl knows only what it sees.

use azlin_proto::control::ReadOnlyWhy;
use azlin_regbase::{AccountId, DayStart, LogIndex, MetaGroupId};
use azlin_registry::{Change, MemRegistry, RegistryRead, StoreError};

use super::support::{company, day, hold, no_others, others, Rows, A, B};
use crate::export::{
    export_all, import_all, AccountPart, ExportError, MoveManifest, PartBlob, PartError,
    RegistryPart,
};
use crate::groups::{
    route, AccountHold, Moving, Placed, Placement, PlacementView, RouteAnswer, RouteOp,
};
use crate::moves::{next_step, MapSays, MoveOrder, NewSide, OldSide, Seen, Step, Wish};

struct Group {
    registry: MemRegistry,
    others: Vec<Rows>,
    opened: DayStart,
}

impl Group {
    fn export(
        &mut self,
        account: &AccountId,
    ) -> Result<(Vec<PartBlob>, MoveManifest), ExportError> {
        let registry = RegistryPart::new(&mut self.registry);
        let mut parts: Vec<&dyn AccountPart> = vec![&registry];
        parts.extend(self.others.iter().map(|p| p as &dyn AccountPart));
        export_all(&parts, account, LogIndex::new(9), LogIndex::new(9))
    }

    fn import(&mut self, account: &AccountId, blobs: &[PartBlob], manifest: &MoveManifest) {
        let mut registry = RegistryPart::new(&mut self.registry);
        let mut parts: Vec<&mut dyn AccountPart> = vec![&mut registry];
        parts.extend(self.others.iter_mut().map(|p| p as &mut dyn AccountPart));
        import_all(&mut parts, account, blobs, manifest).unwrap();
    }

    fn hold_of(&self, account: &AccountId) -> AccountHold {
        match self.registry.account(account).unwrap() {
            Some(row) if row.holds.contains(ReadOnlyWhy::Moving) => AccountHold::Held,
            Some(_) | None => AccountHold::Free,
        }
    }
}

struct SignedMap {
    epoch: u64,
    says: MapSays,
}

impl SignedMap {
    fn sign(&mut self, says: MapSays) {
        self.epoch += 1;
        self.says = says;
    }
}

impl PlacementView for SignedMap {
    fn placement(&self, _: &AccountId) -> Result<Placed, StoreError> {
        let (group, moving) = match self.says {
            MapSays::In(group) => (group, Moving::No),
            MapSays::Moving { from, to } => (from, Moving::To(to)),
        };
        Ok(Placed::In(Placement {
            group,
            moving,
            map_epoch: self.epoch,
        }))
    }
}

struct Cluster {
    account: AccountId,
    map: SignedMap,
    old: Group,
    new: Group,
    today: DayStart,
}

impl Cluster {
    fn seen(&mut self) -> Seen {
        let account = self.account;
        let old = match self.old.export(&account) {
            Ok((_, manifest)) => OldSide::Held(manifest.total()),
            Err(ExportError::Part(_, PartError::NotHeld)) => OldSide::Open,
            Err(ExportError::Part(_, PartError::NoSuchAccount)) => OldSide::Gone,
            Err(why) => panic!("{why}"),
        };
        let new = match self.new.export(&account) {
            Ok((_, manifest)) => NewSide::Copy(manifest.total()),
            Err(ExportError::Part(_, PartError::NotHeld)) => NewSide::Open(self.new.opened),
            Err(ExportError::Part(_, PartError::NoSuchAccount)) => NewSide::Nothing,
            Err(why) => panic!("{why}"),
        };
        Seen {
            map: self.map.says,
            old,
            new,
            today: self.today,
        }
    }

    /// Who answers a request: exactly one group reads, and at most one writes.
    fn answers(&self) -> (MetaGroupId, Option<MetaGroupId>) {
        let ask = |op: RouteOp| -> Vec<MetaGroupId> {
            [(A, &self.old), (B, &self.new)]
                .into_iter()
                .filter(|(id, group)| {
                    let hold = group.hold_of(&self.account);
                    route(&self.map, *id, &self.account, op, hold) == Ok(RouteAnswer::Serve)
                })
                .map(|(id, _)| id)
                .collect()
        };
        let (reads, writes) = (ask(RouteOp::Read), ask(RouteOp::Write));
        assert_eq!(reads.len(), 1, "one group answers a read: {reads:?}");
        assert!(writes.len() <= 1, "two groups write");
        (reads[0], writes.first().copied())
    }

    fn does(&mut self, step: Step) {
        let account = self.account;
        match step {
            Step::SignMoving => self.map.sign(MapSays::Moving { from: A, to: B }),
            Step::Hold => hold(&mut self.old.registry, &account, true),
            Step::Copy => {
                let (blobs, manifest) = self.old.export(&account).unwrap();
                self.new.import(&account, &blobs, &manifest);
            }
            Step::SignArrived => self.map.sign(MapSays::In(B)),
            Step::OpenNew => {
                let registry = &mut self.new.registry;
                let mut row = registry.account(&account).unwrap().unwrap();
                row.meta_group = B;
                registry.seed(&[Change::PutAccount(row)]);
                hold(registry, &account, false);
                self.new.opened = self.today;
            }
            Step::WaitUntil(day) => self.today = day,
            Step::DeleteOld => {
                self.old.registry = MemRegistry::new();
                self.old.others = no_others();
            }
            Step::SignStaying => self.map.sign(MapSays::In(A)),
            Step::Release => hold(&mut self.old.registry, &account, false),
            Step::DiscardCopy => {
                self.new.registry = MemRegistry::new();
                self.new.others = no_others();
            }
            Step::Done | Step::Cancelled => {}
        }
    }
}

fn cluster() -> Cluster {
    let (registry, account) = company(false);
    Cluster {
        account,
        map: SignedMap {
            epoch: 4,
            says: MapSays::In(A),
        },
        old: Group {
            registry,
            others: others(account),
            opened: day(0),
        },
        new: Group {
            registry: MemRegistry::new(),
            others: no_others(),
            opened: day(0),
        },
        today: day(0),
    }
}

/// The company reads all the time. It writes in the old group, then nowhere for a moment, then in the new one, where it has
/// the same members, devices and files as before.
#[test]
fn a_company_moves_and_reads_all_the_time() {
    let mut cluster = cluster();
    let account = cluster.account;
    let before = cluster.old.registry.clone();
    let order = MoveOrder {
        account,
        from: A,
        to: B,
        wish: Wish::Move,
    };
    let mut answered = Vec::new();
    for _ in 0..20 {
        answered.push(cluster.answers());
        let step = next_step(&order, &cluster.seen()).unwrap();
        if step == Step::Done {
            break;
        }
        cluster.does(step);
    }
    answered.dedup();
    assert_eq!(
        answered,
        vec![(A, Some(A)), (A, None), (B, None), (B, Some(B))]
    );
    assert_eq!(cluster.today, day(7));

    let page = azlin_registry::PageLimit::MAX;
    let after = &cluster.new.registry;
    assert_eq!(
        after.devices_page(&account, None, page),
        before.devices_page(&account, None, page)
    );
    assert_eq!(
        after.families_page(&account, None, page),
        before.families_page(&account, None, page)
    );
    assert_eq!(cluster.new.others, others(account));
    assert_eq!(after.account(&account).unwrap().unwrap().meta_group, B);
    assert_eq!(cluster.old.registry.account(&account), Ok(None));
}

/// The operator calls it off after the copy. The company writes in the old group again, and the new group has no copy left.
#[test]
fn a_move_that_is_called_off_leaves_no_copy() {
    let mut cluster = cluster();
    let account = cluster.account;
    let mut order = MoveOrder {
        account,
        from: A,
        to: B,
        wish: Wish::Move,
    };
    for step in [Step::SignMoving, Step::Hold, Step::Copy] {
        assert_eq!(next_step(&order, &cluster.seen()), Ok(step));
        cluster.does(step);
    }
    order.wish = Wish::Cancel;
    for step in [Step::SignStaying, Step::Release, Step::DiscardCopy] {
        assert_eq!(next_step(&order, &cluster.seen()), Ok(step));
        cluster.does(step);
        assert_eq!(cluster.answers().0, A);
    }
    assert_eq!(next_step(&order, &cluster.seen()), Ok(Step::Cancelled));
    assert_eq!(cluster.answers(), (A, Some(A)));
    assert_eq!(cluster.new.registry.account(&account), Ok(None));
    assert_eq!(cluster.new.others, no_others());
}

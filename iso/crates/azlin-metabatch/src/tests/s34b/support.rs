//! Accounts, days and parts for the tests of the groups.

use std::collections::BTreeMap;

use azlin_proto::control::ReadOnlyWhy;
use azlin_regbase::{AccountId, DayStart, LeaderTime, MetaGroupId};
use azlin_registry::testkit::Fixture;
use azlin_registry::{MemRegistry, RegistryRead};

use crate::export::{AccountPart, PartError, PartName, Stored};

pub(super) const A: MetaGroupId = MetaGroupId::new(0);
pub(super) const B: MetaGroupId = MetaGroupId::new(1);
pub(super) const C: MetaGroupId = MetaGroupId::new(2);

pub(super) fn account(n: u8) -> AccountId {
    AccountId::from_bytes([n; 16])
}

pub(super) fn day(n: u64) -> DayStart {
    DayStart::of(LeaderTime::from_secs(1_800_000_000 + n * 86_400))
}

/// Rows of one kind, as a unit other than the registry would keep them. A row is its account and one text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Rows {
    name: PartName,
    pub(super) of: BTreeMap<AccountId, Vec<u8>>,
}

impl Rows {
    pub(super) fn empty(name: PartName) -> Rows {
        Rows {
            name,
            of: BTreeMap::new(),
        }
    }

    pub(super) fn with(name: PartName, account: AccountId, text: &str) -> Rows {
        let mut rows = Rows::empty(name);
        rows.of.insert(account, text.as_bytes().to_vec());
        rows
    }
}

impl AccountPart for Rows {
    fn name(&self) -> PartName {
        self.name
    }

    fn stored(&self, account: &AccountId) -> Result<Stored, PartError> {
        Ok(match self.of.get(account) {
            None => Stored::Nothing,
            Some(text) => Stored::Rows([account.as_bytes().as_slice(), text].concat()),
        })
    }

    fn check(&self, account: &AccountId, rows: &[u8]) -> Result<(), PartError> {
        match rows.strip_prefix(account.as_bytes().as_slice()) {
            Some(_) => Ok(()),
            None => Err(PartError::Foreign),
        }
    }

    fn import(&mut self, account: &AccountId, rows: &[u8]) -> Result<(), PartError> {
        self.check(account, rows)?;
        if self.of.contains_key(account) {
            return Err(PartError::Exists);
        }
        self.of
            .insert(*account, rows[account.as_bytes().len()..].to_vec());
        Ok(())
    }
}

/// All parts of one group but the registry's.
pub(super) fn others(account: AccountId) -> Vec<Rows> {
    PartName::ALL
        .into_iter()
        .filter(|name| *name != PartName::Registry)
        .map(|name| Rows::with(name, account, &format!("rows of {}", name.name())))
        .collect()
}

pub(super) fn no_others() -> Vec<Rows> {
    PartName::ALL
        .into_iter()
        .filter(|name| *name != PartName::Registry)
        .map(Rows::empty)
        .collect()
}

/// A company with admins, members, devices and sessions. Its writes are held back when `held`.
pub(super) fn company(held: bool) -> (MemRegistry, AccountId) {
    let mut f = Fixture::business(2, 4);
    let account = f.account;
    let devices = f
        .reg
        .devices_page(&account, None, azlin_registry::PageLimit::MAX)
        .unwrap();
    for device in &devices {
        assert!(f.add_family(device.device).is_some());
    }
    hold(&mut f.reg, &account, held);
    (f.reg, account)
}

/// Holds the writes of an account back, or lets them go.
pub(super) fn hold(registry: &mut MemRegistry, account: &AccountId, held: bool) {
    let mut row = registry.account(account).unwrap().unwrap();
    row.holds = if held {
        row.holds.with(ReadOnlyWhy::Moving).unwrap()
    } else {
        row.holds.without(ReadOnlyWhy::Moving)
    };
    registry.seed(&[azlin_registry::Change::PutAccount(row)]);
}

/// A generator with a seed, so that a run that fails can be done again.
pub(super) struct Draw(u64);

impl Draw {
    pub(super) fn new(seed: u64) -> Draw {
        Draw(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub(super) fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub(super) fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

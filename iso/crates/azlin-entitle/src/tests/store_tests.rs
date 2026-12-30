//! N22: the suites a SQL store of the integration unit must pass, and proof that they can fail: each broken store below
//! breaks one rule of the contract and the suite names it.

use std::cell::Cell;
use std::collections::BTreeMap;

use super::*;
use crate::sim::Fast;
use crate::{
    conformance, outbox_conformance, AccountStore, DuePage, MemOutbox, OutboxStore, PageToken,
    Queued, StoreError, Violation, MAX_PAGE,
};

#[test]
fn n22_account_store_conformance() {
    assert_eq!(conformance(&mut MemStore::new), Ok(()));
}

/// A store that ignores the revision: every write wins (a lost update).
struct NoCas(MemStore);

impl AccountStore for NoCas {
    fn get(&self, a: &AccountId) -> Result<Option<AccountState>, StoreError> {
        self.0.get(a)
    }
    fn put_cas(&mut self, a: &AccountId, _: u64, new: AccountState) -> Result<(), StoreError> {
        let rev = match self.0.get(a)? {
            Some(state) => state.rev,
            None => 0,
        };
        self.0.put_cas(a, rev, new)
    }
    fn accounts_due(&self, d: Day, p: PageToken, l: usize) -> Result<DuePage, StoreError> {
        self.0.accounts_due(d, p, l)
    }
}

/// A store that pages by OFFSET: a row that changes between two pages makes the next page skip or repeat a row.
struct Offset {
    inner: MemStore,
    given: Cell<usize>,
}

impl AccountStore for Offset {
    fn get(&self, a: &AccountId) -> Result<Option<AccountState>, StoreError> {
        self.inner.get(a)
    }
    fn put_cas(&mut self, a: &AccountId, e: u64, new: AccountState) -> Result<(), StoreError> {
        self.inner.put_cas(a, e, new)
    }
    fn accounts_due(&self, day: Day, page: PageToken, limit: usize) -> Result<DuePage, StoreError> {
        if limit == 0 || limit > MAX_PAGE {
            return Err(StoreError::BadLimit);
        }
        // the token is read only for "start or not": the n-th page lists the rows after the ones already given
        let skip = if page.position().is_none() {
            0
        } else {
            self.given.get()
        };
        let due: Vec<AccountId> = self
            .inner
            .iter()
            .filter(|(_, s)| s.due_at(day))
            .map(|(id, _)| *id)
            .collect();
        let listed: Vec<AccountId> = due.iter().skip(skip).take(limit).copied().collect();
        self.given.set(skip + listed.len());
        let next = match listed.last() {
            Some(last) if skip + listed.len() < due.len() => Some(PageToken::after(*last)),
            _ => None,
        };
        Ok((listed, next))
    }
}

/// A store that accepts any state, whatever its shape.
struct NoCheck(BTreeMap<AccountId, AccountState>);

impl AccountStore for NoCheck {
    fn get(&self, a: &AccountId) -> Result<Option<AccountState>, StoreError> {
        Ok(self.0.get(a).cloned())
    }
    fn put_cas(
        &mut self,
        a: &AccountId,
        expect: u64,
        mut new: AccountState,
    ) -> Result<(), StoreError> {
        match self.0.get(a) {
            None if expect == 0 => new.rev = 1,
            Some(have) if expect != 0 && have.rev == expect => new.rev = expect + 1,
            _ => return Err(StoreError::Conflict),
        }
        self.0.insert(*a, new);
        Ok(())
    }
    fn accounts_due(&self, day: Day, page: PageToken, limit: usize) -> Result<DuePage, StoreError> {
        let mut store = MemStore::new();
        for (id, state) in &self.0 {
            if state.check().is_ok() {
                store.put_cas(id, 0, state.clone())?;
            }
        }
        store.accounts_due(day, page, limit)
    }
}

/// A store that lists every account, due or not.
struct ListsAll(MemStore);

impl AccountStore for ListsAll {
    fn get(&self, a: &AccountId) -> Result<Option<AccountState>, StoreError> {
        self.0.get(a)
    }
    fn put_cas(&mut self, a: &AccountId, e: u64, new: AccountState) -> Result<(), StoreError> {
        self.0.put_cas(a, e, new)
    }
    fn accounts_due(&self, _: Day, page: PageToken, limit: usize) -> Result<DuePage, StoreError> {
        let all: Vec<AccountId> = self
            .0
            .iter()
            .map(|(id, _)| *id)
            .filter(|id| page.position().is_none_or(|after| id > after))
            .take(limit)
            .collect();
        Ok((all, None))
    }
}

fn broken(verdict: Result<(), Violation>) -> &'static str {
    verdict
        .expect_err("the broken store must fail the suite")
        .rule
}

#[test]
fn n22_the_suite_can_fail_each_rule_of_the_contract() {
    // a store without compare-and-set
    let rule = broken(conformance(&mut || NoCas(MemStore::new())));
    assert!(rule.contains("Conflict"), "{rule}");
    // a store that pages by offset
    let rule = broken(conformance(&mut || Offset {
        inner: MemStore::new(),
        given: Cell::new(0),
    }));
    assert!(rule.contains("ahead of the cursor"), "{rule}");
    // a store that accepts a state with a version and no tier
    let rule = broken(conformance(&mut || NoCheck(BTreeMap::new())));
    assert!(rule.contains("Corrupt"), "{rule}");
    // a store that lists accounts that are not due
    let rule = broken(conformance(&mut || ListsAll(MemStore::new())));
    assert!(rule.contains("due_at"), "{rule}");
}

#[test]
fn n22_outbox_store_conformance() {
    let facts = plan(AccountKind::Personal, 1, 1, 1, &[], &[]);
    assert_eq!(
        outbox_conformance(&mut Fast, &facts, &mut MemOutbox::new),
        Ok(())
    );
}

/// A queue that keeps both versions of an account (a second `put` adds a row instead of replacing it).
struct TwoRows(Vec<Queued>);

impl OutboxStore for TwoRows {
    fn get(&self, a: &AccountId) -> Result<Option<Queued>, StoreError> {
        Ok(self
            .0
            .iter()
            .find(|q| q.entitlement.account() == *a)
            .cloned())
    }
    fn put(&mut self, q: Queued) -> Result<(), StoreError> {
        self.0.push(q);
        Ok(())
    }
    fn remove(&mut self, a: &AccountId, v: u64) -> Result<bool, StoreError> {
        let before = self.0.len();
        self.0
            .retain(|q| !(q.entitlement.account() == *a && q.entitlement.version() == v));
        Ok(self.0.len() < before)
    }
    fn due(&self, now: crate::ServiceTime, limit: usize) -> Result<Vec<Queued>, StoreError> {
        Ok(self
            .0
            .iter()
            .filter(|q| q.next_at <= now)
            .take(limit)
            .cloned()
            .collect())
    }
    fn len(&self) -> Result<usize, StoreError> {
        Ok(self.0.len())
    }
}

/// A queue that removes the item whatever version is named.
struct RemovesAny(MemOutbox);

impl OutboxStore for RemovesAny {
    fn get(&self, a: &AccountId) -> Result<Option<Queued>, StoreError> {
        self.0.get(a)
    }
    fn put(&mut self, q: Queued) -> Result<(), StoreError> {
        self.0.put(q)
    }
    fn remove(&mut self, a: &AccountId, _: u64) -> Result<bool, StoreError> {
        match self.0.get(a)? {
            Some(queued) => self.0.remove(a, queued.entitlement.version()),
            None => Ok(false),
        }
    }
    fn due(&self, now: crate::ServiceTime, limit: usize) -> Result<Vec<Queued>, StoreError> {
        self.0.due(now, limit)
    }
    fn len(&self) -> Result<usize, StoreError> {
        self.0.len()
    }
}

/// A queue that lists in insertion order, not in the order of time.
struct Unordered(Vec<Queued>);

impl OutboxStore for Unordered {
    fn get(&self, a: &AccountId) -> Result<Option<Queued>, StoreError> {
        Ok(self
            .0
            .iter()
            .find(|q| q.entitlement.account() == *a)
            .cloned())
    }
    fn put(&mut self, q: Queued) -> Result<(), StoreError> {
        self.0
            .retain(|have| have.entitlement.account() != q.entitlement.account());
        self.0.push(q);
        Ok(())
    }
    fn remove(&mut self, a: &AccountId, v: u64) -> Result<bool, StoreError> {
        let before = self.0.len();
        self.0
            .retain(|q| !(q.entitlement.account() == *a && q.entitlement.version() == v));
        Ok(self.0.len() < before)
    }
    fn due(&self, now: crate::ServiceTime, limit: usize) -> Result<Vec<Queued>, StoreError> {
        Ok(self
            .0
            .iter()
            .filter(|q| q.next_at <= now)
            .take(limit)
            .cloned()
            .collect())
    }
    fn len(&self) -> Result<usize, StoreError> {
        Ok(self.0.len())
    }
}

#[test]
fn n22_the_outbox_suite_can_fail_each_rule_of_the_contract() {
    let facts = plan(AccountKind::Personal, 1, 1, 1, &[], &[]);
    let rule = broken(outbox_conformance(&mut Fast, &facts, &mut || {
        TwoRows(Vec::new())
    }));
    assert!(rule.contains("one item per account"), "{rule}");
    let rule = broken(outbox_conformance(&mut Fast, &facts, &mut || {
        RemovesAny(MemOutbox::new())
    }));
    assert!(rule.contains("another version"), "{rule}");
    let rule = broken(outbox_conformance(&mut Fast, &facts, &mut || {
        Unordered(Vec::new())
    }));
    assert!(rule.contains("soonest first"), "{rule}");
}

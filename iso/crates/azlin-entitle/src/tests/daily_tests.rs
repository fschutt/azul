//! N8 and N9: the daily pass lapses an unpaid account once, and pages through 250,000 accounts. Every test enters
//! through `daily_pass`.

use std::collections::HashSet;

use super::*;
use crate::{daily_pass, AccountStore, DuePage, LedgerError, PageToken, StoreError, MAX_PAGE};

/// Runs the whole pass for `today`, handing every draft over (marking it), and returns the drafts.
fn run_pass(l: &mut Ledger<'_, MemStore, PlanTable>, today: u32) -> Vec<crate::EntitlementDraft> {
    let mut all = Vec::new();
    let mut page = PageToken::START;
    loop {
        let done = daily_pass(l, day(today), page).unwrap();
        assert!(done.skipped.is_empty());
        for draft in &done.drafts {
            l.handed_over(&draft.account, draft.version).unwrap();
        }
        all.extend(done.drafts);
        match done.next {
            Some(next) => page = next,
            None => return all,
        }
    }
}

#[test]
fn n8_the_daily_pass_lapses_an_unpaid_account_once() {
    let book = book();
    let mut l = ledger(&book);
    let first = l
        .apply(day(1000), grant(1, "P1", 30, 1))
        .unwrap()
        .draft
        .unwrap();
    l.handed_over(&acct(1), first.version).unwrap();

    // the period's last day is not past: nothing to say
    assert!(run_pass(&mut l, 1030).is_empty());

    // the day after: ONE draft, state Lapsed, the next version, the same period
    let drafts = run_pass(&mut l, 1031);
    assert_eq!(drafts.len(), 1);
    let lapsed = &drafts[0];
    assert_eq!(lapsed.state, EntitlementState::Lapsed);
    assert_eq!(
        (lapsed.version, lapsed.period_until, lapsed.issued_at),
        (2, Some(day(1030)), day(1031))
    );
    assert_eq!(lapsed.quota, first.quota, "the plan is the one it was");

    // the same day, the next day, a year later: nothing more
    for today in [1031, 1032, 1400] {
        assert!(run_pass(&mut l, today).is_empty(), "day {today}");
    }
    assert_eq!(l.state(&acct(1)).unwrap().unwrap().version, 2);

    // a payment after the lapse issues Active again
    let paid = l
        .apply(day(1500), grant(1, "P1", 30, 2))
        .unwrap()
        .draft
        .unwrap();
    assert_eq!(
        (paid.state, paid.version, paid.period_until),
        (EntitlementState::Active, 3, Some(day(1530)))
    );
    l.handed_over(&acct(1), 3).unwrap();
    assert!(run_pass(&mut l, 1530).is_empty());

    // and it can lapse again
    let again = run_pass(&mut l, 1531);
    assert_eq!(
        (again.len(), again[0].version, again[0].state),
        (1, 4, EntitlementState::Lapsed)
    );
}

#[test]
fn n8_accounts_that_are_paid_or_have_no_end_are_never_lapsed() {
    let book = book();
    let mut l = ledger(&book);
    let paid = l
        .apply(day(1000), grant(1, "P1", 300, 1))
        .unwrap()
        .draft
        .unwrap();
    let free = l
        .apply(day(1000), invite(2, "F2", None))
        .unwrap()
        .draft
        .unwrap();
    l.handed_over(&acct(1), paid.version).unwrap();
    l.handed_over(&acct(2), free.version).unwrap();
    // a shell holding a reversal is no account the pass can lapse
    l.apply(day(1000), reduce(3, 5, 9, 10)).unwrap();
    assert!(run_pass(&mut l, 1299).is_empty());
    let drafts = run_pass(&mut l, 9000);
    assert_eq!(
        drafts.len(),
        1,
        "only the paid account lapses, the others never"
    );
    assert_eq!(drafts[0].account, acct(1));
    assert_eq!(l.state(&acct(2)).unwrap().unwrap().version, 1);
    assert_eq!(l.state(&acct(3)).unwrap().unwrap().version, 0);
}

#[test]
fn n8_a_draft_that_was_never_handed_over_comes_out_again_and_a_lapse_supersedes_it() {
    let book = book();
    let mut l = ledger(&book);
    // version 1 is applied and the service dies before it hands the draft over
    let owed = l
        .apply(day(1000), grant(1, "P1", 30, 1))
        .unwrap()
        .draft
        .unwrap();

    // the pass on a day the period is still running returns the very same draft
    let page = daily_pass(&mut l, day(1010), PageToken::START).unwrap();
    assert_eq!(page.drafts, vec![owed.clone()]);
    // and again, until it is handed over
    let page = daily_pass(&mut l, day(1011), PageToken::START).unwrap();
    assert_eq!(page.drafts, vec![owed]);
    l.handed_over(&acct(1), 1).unwrap();
    assert!(daily_pass(&mut l, day(1012), PageToken::START)
        .unwrap()
        .drafts
        .is_empty());

    // a second account whose version 1 was never handed over, found after its period ended: the new draft is the
    // lapse, version 2, and it carries the current truth
    l.apply(day(1000), grant(2, "P1", 30, 2)).unwrap();
    let page = daily_pass(&mut l, day(1100), PageToken::START).unwrap();
    let lapse = page.drafts.iter().find(|d| d.account == acct(2)).unwrap();
    assert_eq!((lapse.version, lapse.state), (2, EntitlementState::Lapsed));
}

#[test]
fn n9_the_daily_pass_is_paged_and_bounded() {
    const ACCOUNTS: u32 = 250_000;
    let book = book();
    let mut store = MemStore::new();
    // 250,000 accounts whose period ended on day 10 and whose latest entitlement said Active
    for n in 0..ACCOUNTS {
        let mut state = AccountState::new();
        state.tier = Some(tier("P1"));
        state.period_until = Some(day(10));
        state.version = 1;
        state.last_issued = Some(day(5));
        state.handed_over = 1;
        let mut id = [0u8; 16];
        id[..4].copy_from_slice(&n.to_be_bytes());
        store.put_cas(&AccountId::from_bytes(id), 0, state).unwrap();
    }
    let mut l = Ledger::new(store, &book);

    let mut visited: HashSet<AccountId> = HashSet::new();
    let mut pages = 0usize;
    let mut page = PageToken::START;
    loop {
        let done = daily_pass(&mut l, day(100), page).unwrap();
        assert!(done.drafts.len() <= MAX_PAGE, "a page is bounded");
        pages += 1;
        for draft in &done.drafts {
            assert!(
                visited.insert(draft.account),
                "every due account is visited exactly once"
            );
            assert_eq!((draft.version, draft.state), (2, EntitlementState::Lapsed));
        }
        match done.next {
            Some(next) => page = next,
            None => break,
        }
    }
    assert_eq!(visited.len(), ACCOUNTS as usize);
    assert_eq!(
        pages,
        ACCOUNTS as usize / MAX_PAGE,
        "pages of 1,000, the last one named by no token"
    );
}

/// A store whose reads and writes fail when told to.
struct Flaky {
    inner: MemStore,
    fail_due: bool,
    fail_put_after: Option<usize>,
}

impl AccountStore for Flaky {
    fn get(&self, a: &AccountId) -> Result<Option<AccountState>, StoreError> {
        self.inner.get(a)
    }
    fn put_cas(&mut self, a: &AccountId, expect: u64, new: AccountState) -> Result<(), StoreError> {
        match self.fail_put_after {
            Some(0) => Err(StoreError::Unavailable),
            Some(n) => {
                self.fail_put_after = Some(n - 1);
                self.inner.put_cas(a, expect, new)
            }
            None => self.inner.put_cas(a, expect, new),
        }
    }
    fn accounts_due(&self, day: Day, page: PageToken, limit: usize) -> Result<DuePage, StoreError> {
        if self.fail_due {
            return Err(StoreError::Unavailable);
        }
        self.inner.accounts_due(day, page, limit)
    }
}

fn due_accounts(n: u8) -> MemStore {
    let mut store = MemStore::new();
    for a in 1..=n {
        let mut state = AccountState::new();
        state.tier = Some(tier("P1"));
        state.period_until = Some(day(10));
        state.version = 1;
        state.last_issued = Some(day(5));
        state.handed_over = 1;
        store.put_cas(&acct(a), 0, state).unwrap();
    }
    store
}

#[test]
fn n9_a_failed_page_read_is_an_error_and_the_pass_resumes_from_its_token() {
    let book = book();
    let mut l = Ledger::new(
        Flaky {
            inner: due_accounts(5),
            fail_due: true,
            fail_put_after: None,
        },
        &book,
    );
    // never "no more accounts": the error comes out, with no draft and no change
    assert_eq!(
        daily_pass(&mut l, day(100), PageToken::START),
        Err(LedgerError::Store(StoreError::Unavailable))
    );
    assert!(l.store().inner.iter().all(|(_, s)| s.version == 1));
    // the store is back: the same token gives the page
    l.store_mut().fail_due = false;
    let page = daily_pass(&mut l, day(100), PageToken::START).unwrap();
    assert_eq!(page.drafts.len(), 5);
}

#[test]
fn n9_a_store_failure_in_the_middle_of_a_page_ends_it_and_what_was_written_is_owed_again() {
    let book = book();
    let mut l = Ledger::new(
        Flaky {
            inner: due_accounts(5),
            fail_due: false,
            fail_put_after: Some(2),
        },
        &book,
    );
    // the third write fails: the page ends with the error, the first two accounts are lapsed in the store
    assert_eq!(
        daily_pass(&mut l, day(100), PageToken::START),
        Err(LedgerError::Store(StoreError::Unavailable))
    );
    let versions: Vec<u64> = l.store().inner.iter().map(|(_, s)| s.version).collect();
    assert_eq!(versions, vec![2, 2, 1, 1, 1]);

    // the store is back: the same page returns the two owed drafts (not lapsed a second time) and the other three
    l.store_mut().fail_put_after = None;
    let page = daily_pass(&mut l, day(100), PageToken::START).unwrap();
    assert_eq!(page.drafts.len(), 5);
    assert!(page
        .drafts
        .iter()
        .all(|d| d.version == 2 && d.state == EntitlementState::Lapsed));
    let versions: Vec<u64> = l.store().inner.iter().map(|(_, s)| s.version).collect();
    assert_eq!(versions, vec![2; 5], "no account was lapsed twice");
}

#[test]
fn n9_an_account_the_pass_cannot_settle_is_listed_and_the_page_goes_on() {
    // the book lost the tier of account 2: its lapse cannot be built, the others are settled
    let book = book();
    let mut store = due_accounts(3);
    let mut odd = store.get(&acct(2)).unwrap().unwrap();
    odd.tier = Some(tier("RETIRED"));
    store.put_cas(&acct(2), 1, odd).unwrap();
    let mut l = Ledger::new(store, &book);
    let page = daily_pass(&mut l, day(100), PageToken::START).unwrap();
    assert_eq!(page.drafts.len(), 2);
    assert_eq!(page.skipped.len(), 1);
    assert_eq!(
        (page.skipped[0].account, page.skipped[0].why),
        (acct(2), LedgerError::UnknownTier)
    );
    // it stays due
    let again = daily_pass(&mut l, day(101), PageToken::START).unwrap();
    assert_eq!(again.skipped.len(), 1);
}

/// A store that lists more accounts than a page may hold.
struct Greedy;

impl AccountStore for Greedy {
    fn get(&self, _: &AccountId) -> Result<Option<AccountState>, StoreError> {
        Ok(None)
    }
    fn put_cas(&mut self, _: &AccountId, _: u64, _: AccountState) -> Result<(), StoreError> {
        Ok(())
    }
    fn accounts_due(&self, _: Day, _: PageToken, _: usize) -> Result<DuePage, StoreError> {
        let ids = (0..=MAX_PAGE as u32)
            .map(|n| {
                let mut bytes = [0u8; 16];
                bytes[..4].copy_from_slice(&n.to_be_bytes());
                AccountId::from_bytes(bytes)
            })
            .collect();
        Ok((ids, None))
    }
}

#[test]
fn n9_a_store_that_ignores_the_page_limit_is_refused() {
    let book = book();
    let mut l = Ledger::new(Greedy, &book);
    assert_eq!(
        daily_pass(&mut l, day(100), PageToken::START),
        Err(LedgerError::PageTooLarge)
    );
}

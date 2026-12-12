use super::*;

use std::collections::BTreeSet;

use azul_erp_core::mem_db::MemDb;
use azul_erp_core::registry::Registry;

use crate::ctx::Session;
use crate::testkit::{CounterIds, FixedClock};

fn day() -> chrono::NaiveDate {
    chrono::NaiveDate::from_ymd_opt(2026, 10, 3).expect("a real day")
}

fn not_built(what: &'static str) -> ErpError {
    ErpError::not_built(what, "L3a")
}

#[test]
fn posting_says_it_is_not_built_yet() {
    let db = MemDb::new(Registry::empty()).expect("the shell is made");
    let clock = FixedClock::new(day(), 0);
    let mut ids = CounterIds::new("je");
    let session = Session::new("u-1", "r-admin", BTreeSet::new(), 0);
    let mut ctx = Ctx { db: &db, clock: &clock, ids: &mut ids, session: &session, outbox: None, pdf: None };
    assert_eq!(post_journal_entry(&mut ctx, "je-1"), Err(PostError::NotBuilt(not_built("post_journal_entry"))));
    assert_eq!(
        reverse_journal_entry(&mut ctx, "je-1", day(), "wrong account"),
        Err(PostError::NotBuilt(not_built("reverse_journal_entry")))
    );
    assert_eq!(trial_balance(&ctx, Some(2026)), Err(DbError::NotBuilt(not_built("trial_balance"))));
    assert_eq!(trial_balance(&ctx, None), Err(DbError::NotBuilt(not_built("trial_balance"))));
}

#[test]
fn the_invariants_say_it_is_not_built_yet() {
    let db = MemDb::new(Registry::empty()).expect("the shell is made");
    let why = check_invariants(&db).err().expect("not built");
    assert!(why.contains("check_invariants") && why.contains("L3a"), "{why}");
}

#[test]
fn this_lane_registers_its_tools_in_its_own_function() {
    let mut registry = ToolRegistry::new();
    register(&mut registry);
    let names = registry.names();
    let mut sorted = names.clone();
    sorted.dedup();
    assert_eq!(names, sorted, "no name twice");
}

#[test]
fn a_refusal_says_why_without_a_value_of_a_row() {
    assert_eq!(
        PostError::Unbalanced { debit: 1_000, credit: 900 }.to_string(),
        "the entry does not balance: debit 1000, credit 900 (minor units)"
    );
    assert_eq!(PostError::LineHasBothSides(3).to_string(), "line 3 has a debit and a credit");
    assert!(PostError::PeriodClosed { period: "2025".to_string() }.to_string().contains("2025"));
    assert!(PostError::NoPostingDevice.to_string().contains("posting device"));
    assert!(PostError::AlreadyPosted.to_string().contains("cannot change"));
    assert!(PostError::NotPosted.to_string().contains("not posted"));
    assert!(PostError::NegativeAmount.to_string().contains("negative"));
    assert!(PostError::AccountInactive("1200".to_string()).to_string().contains("1200"));
    assert!(PostError::UnknownAccount("9999".to_string()).to_string().contains("9999"));
}

#[test]
fn a_posted_entry_and_a_trial_row_are_json() {
    let entry = PostedEntry { id: "je-1".to_string(), number: "2026-0001".to_string() };
    let text = serde_json::to_string(&entry).expect("written");
    assert_eq!(text, r#"{"id":"je-1","number":"2026-0001"}"#);
    assert_eq!(serde_json::from_str::<PostedEntry>(&text).expect("read back"), entry);
    let row = TrialRow { account_id: "1200".to_string(), debit: 119_000, credit: 0 };
    let back: TrialRow = serde_json::from_str(&serde_json::to_string(&row).expect("written")).expect("read back");
    assert_eq!(back, row);
}

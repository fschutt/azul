use super::*;

use azul_erp_core::mem_db::MemDb;
use azul_erp_core::registry::Registry;

use crate::folder::MemFolder;

fn db() -> MemDb {
    MemDb::new(Registry::empty()).unwrap_or_else(|error| panic!("{error}"))
}

fn state() -> SyncState {
    SyncState::new("d-1").unwrap_or_else(|error| panic!("{error}"))
}

#[test]
fn a_new_device_has_written_and_applied_nothing() {
    let st = state();
    assert_eq!(st.device, "d-1");
    assert_eq!(st.seq, 0);
    assert!(st.applied.is_empty());
    assert!(!st.posting_device);
}

#[test]
fn a_device_id_is_checked_when_the_state_is_made() {
    for device in ["", "a/b", "..", "a b", "a.b"] {
        assert!(matches!(SyncState::new(device), Err(SyncError::Format(_))), "{device}");
    }
    assert!(SyncState::new("anna_laptop-2").is_ok());
}

#[test]
fn publishing_says_it_is_not_built_yet_and_changes_nothing() {
    let db = db();
    let mut st = state();
    let mut folder = MemFolder::new();
    assert_eq!(
        publish(&db, &Touched::default(), &mut st, &mut folder),
        Err(SyncError::NotBuilt(ErpError::not_built("publish", "L4")))
    );
    assert_eq!(st, state());
    assert!(folder.is_empty());
}

#[test]
fn replaying_says_it_is_not_built_yet_and_changes_nothing() {
    let db = db();
    let mut st = state();
    let folder = MemFolder::new();
    assert_eq!(replay(&db, &mut st, &folder), Err(SyncError::NotBuilt(ErpError::not_built("replay", "L4"))));
    assert_eq!(st, state());
}

#[test]
fn an_empty_report_is_the_default() {
    let report = ReplayReport::default();
    assert_eq!(report, ReplayReport { applied: 0, held: Vec::new(), conflicts: 0 });
}

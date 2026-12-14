//! Sync (`azlin-erp-sync`): two devices that post offline, the last writer, the terminal posted state,
//! gaps, checkpoints, the posting device.
//!
//! Lane L4 fills these in with `publish` and `replay` over a `MemFolder` and two `MemDb`s.
//!
//! Each test is a stub: ignored, with the exact assertion of design section 10.1 above it. The body is
//! `todo!()`, so a test whose lane feature is switched on before it is filled in fails. Every test that
//! changes the books ends with the three global invariants (G1 every posted entry balances, G2 the
//! trial balance is zero, G3 the stock levels equal the movements) on the dump of the database;
//! `azul-erp-core/tests/common/mod.rs` has them over a `TableMap`. The fixture is
//! `fixtures/mustermann.json`, today is 2026-10-03, the ids come from a counter.
//!
//! lane L5: owns this file until a lane fills a test in.

/// Design 10.1: after both exchange files, both databases have both entries, G1 and G2 hold on both,
/// and the two dumps are equal
#[test]
#[cfg_attr(not(feature = "lane-l4"), ignore = "lane L4 is not built yet; the feature switches the test on")]
fn sync_two_devices_offline_both_post() {
    todo!("lane L4");
}

/// Design 10.1: two edits of one customer: the later clock wins on both; the other value is in
/// `sync_conflicts`
#[test]
#[cfg_attr(not(feature = "lane-l4"), ignore = "lane L4 is not built yet; the feature switches the test on")]
fn sync_same_row_lww_and_conflict() {
    todo!("lane L4");
}

/// Design 10.1: a stale edit of a posted entry is not applied and is listed
#[test]
#[cfg_attr(not(feature = "lane-l4"), ignore = "lane L4 is not built yet; the feature switches the test on")]
fn sync_posted_is_terminal() {
    todo!("lane L4");
}

/// Design 10.1: a file with `seq` 3 while 2 is missing is not applied until 2 arrives
#[test]
#[cfg_attr(not(feature = "lane-l4"), ignore = "lane L4 is not built yet; the feature switches the test on")]
fn sync_gap_is_held() {
    todo!("lane L4");
}

/// Design 10.1: a device bootstrapped from a checkpoint and the following files has the same dump as
/// one that replayed everything
#[test]
#[cfg_attr(not(feature = "lane-l4"), ignore = "lane L4 is not built yet; the feature switches the test on")]
fn sync_checkpoint_equals_replay() {
    todo!("lane L4");
}

/// Design 10.1: a second device cannot post an invoice and the refusal names the posting device
#[test]
#[cfg_attr(not(feature = "lane-l4"), ignore = "lane L4 is not built yet; the feature switches the test on")]
fn sync_only_posting_device_posts() {
    todo!("lane L4");
}

/// Design 10.1: after the folder is rolled back, the device republishes its missing files and the state
/// is equal again
#[test]
#[cfg_attr(not(feature = "lane-l4"), ignore = "lane L4 is not built yet; the feature switches the test on")]
fn sync_restore_republishes() {
    todo!("lane L4");
}

//! What a server without the metadata and a writer that waits are taken for.

use super::*;

#[test]
fn a_server_that_is_ready_without_the_metadata_is_a_fault_of_its_own() {
    let said = |ready| without_the_metadata("n2", ready, "no leader", "pack 3 is not known");
    assert!(said(true).starts_with("READY WITHOUT THE METADATA: n2"));
    let not_ready = said(false);
    assert!(not_ready.starts_with("WITHOUT THE METADATA: n2"));
    assert!(not_ready.contains("no leader") && not_ready.contains("pack 3"));
}

#[test]
fn a_writer_that_hears_only_silence_was_not_told_to_wait() {
    let (silence, wait) = (FailureKind::NoAnswer, FailureKind::NotNow);
    assert!(was_told_to_wait(&[silence.clone(), wait]).is_ok());
    assert!(was_told_to_wait(&[silence]).is_err());
    assert!(was_told_to_wait(&[]).is_err());
}

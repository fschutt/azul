//! What a writer has to hear while a whole datacenter is away.

use super::*;

#[test]
fn a_write_that_waits_for_a_datacenter_hears_that_it_waits() {
    let (silence, wait) = (FailureKind::NoAnswer, FailureKind::NotNow);
    let judged = |tries: &[FailureKind]| waits_clearly(Away::WritesWait, tries);
    assert!(judged(&[silence.clone(), wait]).is_ok());
    // five minutes in which nobody answers
    assert!(judged(&[silence.clone(), silence]).is_err());
    // the two others have taken over at once, which is another rule than the one of the map
    assert!(judged(&[]).is_err());
    assert!(waits_clearly(Away::TakenOver, &[]).is_ok());
}

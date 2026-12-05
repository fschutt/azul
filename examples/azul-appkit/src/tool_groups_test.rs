//! The folded groups of a tools zone: every group starts open, a title press folds or opens one group, the state survives a save.

use super::*;

#[test]
fn every_group_starts_open() {
    let groups = ToolGroups::default();
    assert_eq!(groups.bits(), 0);
    assert!((0..64).all(|n| !groups.is_closed(n)));
}

#[test]
fn the_event_of_a_title_folds_and_opens_exactly_its_group() {
    let mut groups = ToolGroups::default();
    groups.set_open(1, false);
    assert!(groups.is_closed(1));
    assert!(!groups.is_closed(0) && !groups.is_closed(2));
    groups.set_open(3, false);
    groups.set_open(1, true);
    assert!(!groups.is_closed(1) && groups.is_closed(3));
}

#[test]
fn the_state_is_what_the_sidebar_takes_and_survives_a_save() {
    let mut groups = ToolGroups::default();
    groups.set_open(0, false);
    groups.set_open(2, false);
    assert_eq!(groups.bits(), 0b101);
    assert_eq!(ToolGroups::from_bits(groups.bits()), groups);
}

#[test]
fn a_group_past_the_sixty_fourth_never_folds_and_changes_nothing() {
    let mut groups = ToolGroups::default();
    groups.set_open(64, false);
    groups.set_open(1000, false);
    assert_eq!(groups.bits(), 0);
    assert!(!groups.is_closed(64));
    groups.set_open(63, false);
    assert!(groups.is_closed(63));
}

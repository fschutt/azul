use super::*;

#[test]
fn the_bar_holds_the_devices_the_sound_the_view_and_leave_in_that_order() {
    assert_eq!(
        bar_controls(false, true, false),
        vec![
            BarControl::Mic,
            BarControl::Camera,
            BarControl::Deafen,
            BarControl::View,
            BarControl::Leave
        ]
    );
}

#[test]
fn sharing_the_screen_is_offered_only_where_the_system_can_capture_one() {
    assert!(!bar_controls(false, true, false).contains(&BarControl::Share));
    let with = bar_controls(true, true, false);
    assert!(with.contains(&BarControl::Share));
    // it stands after the camera, before the sound
    let at = |c| with.iter().position(|x| *x == c).unwrap();
    assert!(at(BarControl::Camera) < at(BarControl::Share));
    assert!(at(BarControl::Share) < at(BarControl::Deafen));
}

#[test]
fn leave_is_only_in_a_room_and_the_debug_control_only_when_asked() {
    assert!(!bar_controls(true, false, false).contains(&BarControl::Leave));
    assert!(!bar_controls(true, true, false).contains(&BarControl::Drop));
    assert!(bar_controls(true, true, true).contains(&BarControl::Drop));
}

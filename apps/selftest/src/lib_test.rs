//! The list's own button.

use super::*;

/// "Run all" could not be called off: every probe had to run to its end.
#[test]
fn a_run_of_all_rows_can_be_stopped() {
    let mut state = SelfTest::new(false);
    state.stop();
    assert_eq!(state.header_button().0, "Run all");
    state.queue_all();
    assert_eq!(state.header_button().0, "Stop");
    state.stop();
    assert!(state.idle());
    assert_eq!(state.header_button().0, "Run all");
}

use std::{io::ErrorKind, time::Duration};

use azlin_run_program::End;

use super::*;

#[test]
fn only_a_code_of_launchctl_says_whether_the_login_item_is_loaded() {
    assert_eq!(loaded(End::Code(0)), Ok(Loaded::Yes));
    // 113 is "Could not find service"
    assert_eq!(loaded(End::Code(113)), Ok(Loaded::No));
    // the item may be loaded in all of these, so the person is told
    for end in [End::OverTime(Duration::from_secs(20)), End::Signal(9), End::NotKnown(ErrorKind::Other)] {
        assert!(loaded(end).unwrap_err().contains(&end.to_string()), "{end:?}");
    }
}

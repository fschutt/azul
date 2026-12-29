use super::*;
use crate::testkit::machine::{unreadable, Bed};

#[test]
fn a_time_that_cannot_be_measured_is_over() {
    let bed = Bed::new("undo-due");
    let boot = Boot("first".into());
    let made = Phase::Made { at: Moment(1) };
    let (sooner, later) = (Moment(1_000_000), Moment(1_000_001));
    assert_eq!(due(made, &boot, later, &bed.machine), Due::Later);
    assert_eq!(due(made, &boot, sooner, &bed.machine), Due::Now);
    assert_eq!(due(Phase::Open, &boot, later, &bed.machine), Due::Now, "the program stopped in the middle");
    assert_eq!(due(made, &Boot("before".into()), later, &bed.machine), Due::Now, "the machine was started again");
    bed.machine.now.set(unreadable());
    assert_eq!(due(made, &boot, later, &bed.machine), Due::Now);
}

//! What waits for the keyring and when it starts: nothing before the gate opened, the activation
//! once after it, the claims each time the person enters the Add drive flow.

use crate::lifecycle::Lifecycle;

#[test]
fn nothing_is_due_at_the_start() {
    let mut lifecycle = Lifecycle::default();
    assert!(!lifecycle.take_activation());
    assert!(!lifecycle.take_claims());
    assert!(!lifecycle.activated());
}

#[test]
fn the_activation_starts_once_after_the_gate_opened() {
    let mut lifecycle = Lifecycle::default();
    lifecycle.gate_opened();
    assert!(!lifecycle.activated(), "due is not started");
    assert!(lifecycle.take_activation(), "the first turn starts it");
    assert!(lifecycle.activated());
    assert!(!lifecycle.take_activation(), "a second turn starts nothing");
    // Opening again (a second action of the person) does not start it again.
    lifecycle.gate_opened();
    assert!(!lifecycle.take_activation());
    assert!(lifecycle.activated());
}

#[test]
fn the_claims_start_once_for_each_time_the_person_entered_the_flow() {
    let mut lifecycle = Lifecycle::default();
    lifecycle.want_claims();
    lifecycle.want_claims();
    assert!(lifecycle.take_claims(), "entering the flow asks for them");
    assert!(!lifecycle.take_claims(), "taken once");
    lifecycle.want_claims();
    assert!(lifecycle.take_claims(), "the next time the person enters the flow");
    assert!(!lifecycle.activated(), "the claims are no activation");
}

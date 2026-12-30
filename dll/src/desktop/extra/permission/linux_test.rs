//! In a sandbox, a question that nobody was asked is not answered with yes.

use super::*;

#[test]
fn without_a_portal_only_a_program_outside_a_sandbox_is_let_in() {
    assert_eq!(
        Sandbox::Inside.without_a_portal(),
        PermissionState::NotDetermined
    );
    assert!(Sandbox::Outside.without_a_portal().is_granted());
}

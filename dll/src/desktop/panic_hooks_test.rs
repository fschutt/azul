//! What an app asked for is what the hook finds. The order of the hooks is held by libs/srcgate/tests/contain_gate.rs.

use super::Report;

/// One test, because the answer is one for the process.
#[test]
fn the_hook_reads_what_the_app_asked_for() {
    Report::ask(true);
    assert_eq!(Report::asked(), Report::LogOnly);
    Report::ask(false);
    assert_eq!(Report::asked(), Report::LogAndDialog);
    Report::ask(true);
}

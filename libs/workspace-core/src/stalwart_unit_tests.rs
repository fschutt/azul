//! The unit of the mail service. Found on a real Stalwart 1.2.4 by `azworkspace-vmrelay`: the default log
//! of the server is a file in `/var/log/stalwart`, the service user cannot make that directory, and
//! the server then writes no log at all (the journal holds only the start and the stop). The unit asks
//! systemd to make the directory for the service user.

use crate::{
    limits::Limits,
    stalwart_plan::{install_scripts, Release, Spec, StepId},
};

#[test]
fn the_unit_has_a_log_directory_that_belongs_to_the_service_user() {
    let spec = Spec::new("example.org", Release::default(), &Limits::default()).unwrap();
    let steps = install_scripts(&spec, "x86_64-unknown-linux-musl").unwrap();
    let service = steps.iter().find(|s| s.id == StepId::Service).expect("the step that makes the unit");
    assert!(service.script.contains("\nUser=stalwart\n"), "{}", service.script);
    assert!(service.script.contains("\nLogsDirectory=stalwart\n"), "systemd makes /var/log/stalwart for the service user: {}", service.script);
    // with `ProtectSystem=strict` the service writes to its data and to the directory that `LogsDirectory` names, and nowhere else
    assert!(service.script.contains("\nProtectSystem=strict\n") && service.script.contains("\nReadWritePaths=/var/lib/stalwart\n"), "{}", service.script);
}

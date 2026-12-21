use std::path::PathBuf;

use azworkspace_core::{
    admin_model::Workspace,
    installs::{InstallError, InstallStage},
    limits::Limits,
    mesh::MeshError,
    pages_backend::PagesError,
};

use super::*;
use crate::ws::Services;

#[test]
fn a_run_for_users_holds_backends_that_say_what_is_missing() {
    let real = Backends::unbuilt();
    assert!(!real.pages.is_sample());
    assert!(!real.mesh.is_sample());
    assert!(!real.install.is_sample());
    assert!(matches!(real.pages.read_networks(), Err(PagesError::NotBuilt("azproxy"))));
    assert!(matches!(real.mesh.machines(), Err(MeshError::NotBuilt("azci"))));
    assert!(matches!(real.mesh.requests(0), Err(MeshError::NotBuilt("azci"))));
    let plan = {
        let (workspace, _machines) = azworkspace_core::networks_sample::sample_world();
        let c = azworkspace_core::pages::PagesCtx { actor: "anna@example.org", today: 20_000, limits: &Limits::default() };
        let id = workspace.pages_vm_servers().first().map(|s| s.id.clone()).unwrap_or_default();
        workspace.plan_install(&c, &id, azworkspace_core::installs::Program::Azproxy).expect("a plan")
    };
    let mut stages = Vec::new();
    let result = real.install.install(&plan, &mut |stage: InstallStage| stages.push(stage));
    assert!(matches!(result, Err(InstallError::NotBuilt(_))));
    assert!(stages.is_empty(), "nothing was started");
}

#[test]
fn a_sample_run_holds_the_stand_ins_and_the_mesh_has_a_request() {
    let sample = Backends::sample(1_800_000_000);
    assert!(sample.pages.is_sample());
    assert!(sample.mesh.is_sample());
    assert!(sample.install.is_sample());
    assert_eq!(sample.mesh.requests(1_800_000_000).map(|r| r.len()), Ok(1));
}

#[test]
fn machines_can_be_put_into_a_window() {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None);
    ws.services.backends = Backends::unbuilt();
    assert!(!ws.services.backends.pages.is_sample());
    stand_in(&mut ws, FakePages::new(5));
    assert!(ws.services.backends.pages.is_sample());
    assert!(!ws.services.backends.mesh.is_sample(), "only the machines of the pages were changed");
}

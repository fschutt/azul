//! The whole way of a runner with real programs: this window's install, list, question, update and removal against an sshd of a test bed,
//! and the line the window prints, typed into a shell as it stands. `scripts/runner_bed.sh` makes the bed and starts this test.

use std::{path::PathBuf, process::Command, sync::Arc, time::Duration};

use azworkspace_core::{
    installs::{InstallBackend, InstallError, InstallPlan, InstallStage, Program},
    mesh::{MachineKind, MachineState, MeshBackend, Removed, UpdateState},
};

use super::AzciMesh;
use crate::{ws_install_real::AzproxyInstall, ws_keyssh::KeySsh};

fn told(bed: &std::path::Path, name: &str) -> String {
    std::fs::read_to_string(bed.join(name)).unwrap_or_else(|e| panic!("{name} of the bed: {e}")).trim().to_string()
}

#[test]
#[cfg_attr(not(feature = "real-runner-bed"), ignore = "needs the bed that scripts/runner_bed.sh makes (AZ_RUNNER_BED)")]
fn a_runner_is_installed_listed_asked_updated_and_removed_with_real_programs() {
    let bed = PathBuf::from(std::env::var("AZ_RUNNER_BED").expect("scripts/runner_bed.sh sets AZ_RUNNER_BED"));
    let home = bed.join("owner");
    let name = format!("{}-one", "b".repeat(44));
    let plan = InstallPlan {
        program: Program::Azci,
        server: "s1".to_string(),
        server_name: "Box".to_string(),
        name: name.clone(),
        login: told(&bed, "login"),
        ssh_port: told(&bed, "port").parse().unwrap(),
        key_file: Some(bed.join("ssh/id").display().to_string()),
        key_store: None,
        host_key: told(&bed, "host-key"),
        update: false,
    };
    let release = told(&bed, "key/release.pub");
    let install = AzproxyInstall::at(home.clone(), Arc::new(KeySsh::new(None))).with_azci_release_key(release.clone());

    // another key than the one the machine shows: nothing is sent
    let wrong = InstallPlan { host_key: format!("SHA256:{}", "A".repeat(43)), ..plan.clone() };
    assert_eq!(install.install(&wrong, &mut |_| panic!("no step begins")).unwrap_err(), InstallError::HostKeyChanged);

    let mut stages = Vec::new();
    let done = install.install(&plan, &mut |stage| stages.push(stage)).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(stages, [InstallStage::Connect, InstallStage::Copy, InstallStage::Install, InstallStage::Check]);
    assert!(done.changed && done.version.contains(&told(&bed, "version-1")), "{done:?}");

    let store = home.join("azci");
    let mesh = |source: &str| {
        AzciMesh::at(home.join("mesh"), Duration::from_millis(100), None)
            .with_store_ssh(store.clone(), Arc::new(KeySsh::new(None)))
            .with_release_key(release.clone())
            .with_source(&bed.join(source))
    };
    let now = mesh("source-1");
    let list = now.machines().unwrap().list;
    assert_eq!((list.len(), &list[0].id, &list[0].state, &list[0].update), (1, &name, &MachineState::Unasked, &UpdateState::Current));
    assert_eq!(now.ask_machines().unwrap().list[0].state, MachineState::Idle);

    // the next release comes out
    let next = mesh("source-2");
    let version = told(&bed, "version-2");
    let list = next.machines().unwrap().list;
    assert_eq!(list[0].update, UpdateState::Available(version.clone()));
    next.update(&list[0].id, None).unwrap_or_else(|e| panic!("{e}"));
    let list = next.ask_machines().unwrap().list;
    assert_eq!((list[0].version.as_deref(), &list[0].update, &list[0].state), (Some(version.as_str()), &UpdateState::Current, &MachineState::Idle));

    // the printed line, for a second owner with a home of his own
    let line = InstallPlan { name: "typed".to_string(), ..plan }.command();
    let typed = |line: &str| {
        let path = format!("{}:{}", bed.join("cli").display(), std::env::var("PATH").unwrap());
        Command::new("sh").arg("-c").arg(line).env("HOME", bed.join("second")).env("PATH", path).env("AZCI_SERVICE", "off").output().unwrap()
    };
    let out = typed(&line);
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{line}\n{said}");
    let second = bed.join("second/.azlin/ci");
    let known = std::fs::read_to_string(second.join("known_hosts")).or_else(|_| std::fs::read_to_string(bed.join("second/.azci/known_hosts"))).unwrap_or_default();
    assert!(known.contains(" ssh-ed25519 "), "the key of --host-key is pinned: {said}");
    let refused = typed(&line.replace(&told(&bed, "host-key"), &format!("SHA256:{}", "A".repeat(43))));
    assert!(!refused.status.success() && String::from_utf8_lossy(&refused.stderr).contains("shows no key with that fingerprint"));

    // the machine is switched off
    assert!(Command::new("sh").arg(bed.join("stop-sshd.sh")).status().unwrap().success());
    assert_eq!(next.ask_machines().unwrap().list[0].state, MachineState::Silent(0));

    assert_eq!(next.remove(&name, MachineKind::Ssh), Ok(Removed::Everywhere));
    assert_eq!(next.machines().unwrap().list, Vec::new());
    println!("RUNNER-BED passed");
}

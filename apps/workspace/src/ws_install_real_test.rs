//! azproxy's install in this process, against its home in a folder of a test and transports that stand for a server: one that
//! does not answer, one that shows another host key than the one the person confirmed. Nothing reaches a server and no step
//! begins before the host key is the confirmed one.

use std::{path::PathBuf, sync::Arc, time::Duration};

use azul_storage::testing::TempDir;
use azworkspace_core::{
    installs::{InstallBackend, InstallError, InstallPlan, InstallStage, Program},
    ssh::{HostKey, Output, SshTransport, Target},
    words::{Outcome, Words},
};

use super::{error_of, install_args, AzproxyInstall};
use crate::ws_fakes::UnreachableSsh;

const SEEN: &str = "SHA256:HIZtEQv3FVtQqcVb6wfrN+Z6jPBZCB3ypH9AcjZ0KtU";

/// A server that shows its host key and runs nothing.
struct ShowsKey;

impl SshTransport for ShowsKey {
    fn scan_host_key(&self, host: &str, _port: u16) -> Outcome<HostKey> {
        Ok(HostKey { line: format!("{host} ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKRXV5SCpECPszp/IH5lbzyilMVsbssgYt9YU48KgmmD"), algorithm: "ssh-ed25519".to_string(), fingerprint: SEEN.to_string() })
    }

    fn run(&self, target: &Target, _script: &str, _timeout: Duration) -> Outcome<Output> {
        Err(Words::new("azworkspace-ssh-unreachable").arg("host", &target.host))
    }
}

fn plan(program: Program, host_key: &str) -> InstallPlan {
    InstallPlan {
        program,
        server: "srv-1".to_string(),
        server_name: "web1".to_string(),
        name: "web1".to_string(),
        login: "root@203.0.113.12".to_string(),
        ssh_port: 22,
        key_file: None,
        key_store: Some("deploy-0011".to_string()),
        host_key: host_key.to_string(),
        update: false,
    }
}

fn install(backend: &AzproxyInstall, plan: &InstallPlan) -> (Vec<u8>, Result<azworkspace_core::installs::Installed, InstallError>) {
    let mut stages = Vec::new();
    let result = backend.install(plan, &mut |stage: InstallStage| stages.push(stage.number()));
    (stages, result)
}

fn home(dir: &TempDir) -> PathBuf {
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    home
}

#[test]
fn another_host_key_than_the_confirmed_one_stops_before_the_first_step() {
    let dir = TempDir::new("install-real-host-key");
    let backend = AzproxyInstall::at(home(&dir), Arc::new(ShowsKey));
    let (stages, result) = install(&backend, &plan(Program::Azproxy, "SHA256:another"));
    assert_eq!(result, Err(InstallError::HostKeyChanged));
    assert!(stages.is_empty(), "{stages:?}");
}

#[test]
fn a_server_that_does_not_answer_is_unreachable() {
    let dir = TempDir::new("install-real-down");
    let backend = AzproxyInstall::at(home(&dir), Arc::new(UnreachableSsh));
    let (stages, result) = install(&backend, &plan(Program::Azproxy, SEEN));
    assert_eq!(result, Err(InstallError::Unreachable));
    assert!(stages.is_empty());
}

#[test]
fn the_runner_program_has_no_library_yet_and_a_server_without_a_key_is_refused() {
    let dir = TempDir::new("install-real-azci");
    let backend = AzproxyInstall::at(home(&dir), Arc::new(UnreachableSsh));
    assert_eq!(install(&backend, &plan(Program::Azci, SEEN)), (Vec::new(), Err(InstallError::NotBuilt("azci"))));
    let mut keyless = plan(Program::Azproxy, SEEN);
    keyless.key_store = None;
    assert_eq!(install(&backend, &keyless).1, Err(InstallError::Refused(Words::new("azworkspace-program-no-key"))));
}

#[test]
fn the_arguments_are_the_ones_of_the_command_line() {
    let mut one = plan(Program::Azproxy, SEEN);
    let args = install_args(&one, PathBuf::from("store:deploy-0011"), None);
    assert_eq!((args.ssh.as_str(), args.name.as_deref(), args.host_key.as_deref()), ("root@203.0.113.12", Some("web1"), Some(SEEN)));
    assert_eq!(args.key, PathBuf::from("store:deploy-0011"));
    one.ssh_port = 2222;
    assert_eq!(install_args(&one, PathBuf::from("/k"), None).ssh, "root@203.0.113.12:2222");
    assert_eq!(error_of("host-key-changed", 77, "", None), InstallError::HostKeyChanged);
    assert_eq!(error_of("no-binary", 2, "no program for the server", Some(2)), InstallError::Failed { step: Some(2), text: "no program for the server".to_string() });
}

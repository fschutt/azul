//! azproxy's and azci's install in this process, against test folders and transports that stand for a server: one that
//! does not answer, one that shows another host key than the one the person confirmed, and one that walks all four steps
//! for azci. Nothing reaches a server and no step begins before the host key is the confirmed one.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use azul_storage::testing::TempDir;
use azworkspace_core::{
    installs::{InstallBackend, InstallError, InstallPlan, InstallStage, Program},
    ssh::{HostKey, Output, SshTransport, Target},
    words::{Outcome, Words},
};

use super::{account_script, azci_install_args, error_of, install_args, AzproxyInstall, TEST_KEY};
use crate::ws_fakes::UnreachableSsh;

const SEEN: &str = "SHA256:HIZtEQv3FVtQqcVb6wfrN+Z6jPBZCB3ypH9AcjZ0KtU";
const HOST_LINE: &str = "203.0.113.12 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKRXV5SCpECPszp/IH5lbzyilMVsbssgYt9YU48KgmmD";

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

struct ScriptedSsh {
    answers: Mutex<VecDeque<Output>>,
    copies: Mutex<Vec<String>>,
}

impl ScriptedSsh {
    fn new(answers: Vec<Output>) -> ScriptedSsh {
        ScriptedSsh { answers: Mutex::new(answers.into()), copies: Mutex::new(Vec::new()) }
    }
}

impl SshTransport for ScriptedSsh {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Ok(HostKey { line: HOST_LINE.to_string(), algorithm: "ssh-ed25519".to_string(), fingerprint: SEEN.to_string() })
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        Ok(self.answers.lock().unwrap().pop_front().unwrap_or_else(|| panic!("unexpected script: {script}")))
    }

    fn copy_file(&self, _target: &Target, _local: &Path, remote: &str, _timeout: Duration) -> Outcome<()> {
        self.copies.lock().unwrap().push(remote.to_string());
        Ok(())
    }
}

fn unhex(hex: &str) -> Vec<u8> {
    (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect()
}

fn write_signed_azci(dir: &Path) -> String {
    let signer = azci::cache_trust::Signing::generate().unwrap();
    let mut bytes = vec![0u8; 64];
    bytes[..4].copy_from_slice(b"\x7fELF");
    bytes[4] = 2;
    bytes[5] = 1;
    bytes[18..20].copy_from_slice(&0x3eu16.to_le_bytes());
    bytes.extend_from_slice(b"azci-workspace-test");
    let file = dir.join("azci-x86_64-unknown-linux-musl");
    std::fs::write(&file, &bytes).unwrap();
    let program = azci::update::Program::read(&file, &azci::replicate::sha384_of).unwrap();
    let text = azci::update_record::text_of(&program);
    let sig_hex = azci::cache_trust::sign_bytes(&signer, azci::cache_trust::DOMAIN_POOL, text.as_bytes()).unwrap();
    let (record, sig) = azci::update_record::files_of(&file);
    std::fs::write(record, text).unwrap();
    std::fs::write(sig, unhex(&sig_hex)).unwrap();
    signer.public_hex()
}

fn ok(stdout: &str) -> Output {
    Output { code: 0, stdout: stdout.to_string(), stderr: String::new(), truncated: false, ..Output::default() }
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
    let (stages, result) = install(&backend, &plan(Program::Azci, "SHA256:another"));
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
    let (stages, result) = install(&backend, &plan(Program::Azci, SEEN));
    assert_eq!(result, Err(InstallError::Unreachable));
    assert!(stages.is_empty());
}

#[test]
fn azci_installs_in_an_account_of_its_own_and_a_server_that_did_not_join_is_not_done() {
    let dir = TempDir::new("install-real-azci");
    let exe_dir = dir.path().join("bin");
    std::fs::create_dir_all(&exe_dir).unwrap();
    let release_hex = write_signed_azci(&exe_dir);
    let ssh = Arc::new(ScriptedSsh::new(vec![
        ok("x86_64\n"),
        ok(""), // the account of azci, made by root
        ok("Linux x86_64\n"),
        ok(""),
        ok("AZ-STATE=changed\n"),
        ok("yes\n"),
        ok("hello from AzCI\n"),
        ok("azci=0.1.0+g0123456789ab\ntarget=x86_64-unknown-linux-musl\nos=linux\narch=x86_64\nproto=3\nkvm=yes\n"),
        Output { code: 1, stderr: "unknown command `__join`\n".to_string(), ..ok("") },
        ok(""), // the box of native jobs, once, by root
    ]));
    let home_dir = home(&dir);
    let backend = AzproxyInstall::at(home_dir.clone(), ssh.clone()).with_exe_dir(exe_dir).with_azci_release_key(release_hex);
    let (stages, result) = install(&backend, &plan(Program::Azci, SEEN));
    assert_eq!(stages, vec![1, 2, 3, 4]);
    assert_eq!(result, Err(InstallError::NotJoined("unknown command `__join`".to_string())), "a server outside of the network is not done");
    assert!(ssh.answers.lock().unwrap().is_empty());
    assert_eq!(ssh.copies.lock().unwrap().len(), 1);
    assert!(std::fs::read_to_string(home_dir.join("azci/nodes/web1")).unwrap().contains("azci@203.0.113.12"), "azci has an account of its own");

    let mut keyless = plan(Program::Azproxy, SEEN);
    keyless.key_store = None;
    assert_eq!(install(&backend, &keyless).1, Err(InstallError::Refused(Words::new("azworkspace-program-no-key"))));
    keyless.program = Program::Azci;
    assert_eq!(install(&backend, &keyless).1, Err(InstallError::Refused(Words::new("azworkspace-program-no-key"))));
}

/// The one answer of the script is the processor: any other word to the server is a panic of the test transport.
#[test]
fn a_missing_azci_for_the_processor_is_said_by_name_and_changes_nothing() {
    let dir = TempDir::new("install-real-no-file");
    let exe_dir = dir.path().join("exe");
    std::fs::create_dir_all(&exe_dir).unwrap();
    let release_hex = write_signed_azci(&exe_dir);
    let ssh = Arc::new(ScriptedSsh::new(vec![ok("riscv64\n")]));
    let backend = AzproxyInstall::at(home(&dir), ssh.clone()).with_exe_dir(exe_dir).with_azci_release_key(release_hex);
    let (stages, result) = install(&backend, &plan(Program::Azci, SEEN));
    assert!(matches!(&result, Err(InstallError::Refused(words)) if words.key == "azworkspace-program-no-file" && words.to_string().contains("riscv64")), "{result:?}");
    assert!(stages.is_empty() && ssh.copies.lock().unwrap().is_empty());
    let missing = "the release 0.3.2 has no file engine-aarch64-linux";
    assert!(matches!(error_of("no-server-build", 2, missing, Some(1)), InstallError::Refused(words) if words.to_string().contains("engine-aarch64-linux")));
}

#[test]
fn the_arguments_are_the_ones_of_the_command_line() {
    let mut one = plan(Program::Azproxy, SEEN);
    let args = install_args(&one, PathBuf::from("store:deploy-0011"), None);
    assert_eq!((args.ssh.as_str(), args.name.as_deref(), args.host_key.as_deref()), ("root@203.0.113.12", Some("web1"), Some(SEEN)));
    assert_eq!(args.key, PathBuf::from("store:deploy-0011"));
    assert!(azproxy::install::https_lines(&args).unwrap().is_some_and(|lines| lines.contains("443") && lines.contains("80")), "a server for pages answers its visitors");
    one.ssh_port = 2222;
    assert_eq!(install_args(&one, PathBuf::from("/k"), None).ssh, "root@203.0.113.12:2222");
    let azci_args = azci_install_args(&one, PathBuf::from("store:deploy-0011"), None);
    assert_eq!((azci_args.ssh.as_str(), azci_args.name.as_deref(), azci_args.host_key.as_deref()), ("root@203.0.113.12:2222", Some("web1"), Some(SEEN)));
    assert_eq!(error_of("host-key-changed", 77, "", None), InstallError::HostKeyChanged);
    assert_eq!(error_of("no-binary", 2, "no program for the server", Some(2)), InstallError::Failed { step: Some(2), text: "no program for the server".to_string() });
}

#[test]
fn root_leaves_the_folder_of_the_account_to_the_account() {
    let script = account_script(TEST_KEY).unwrap();
    let before = script.split("runuser").next().unwrap();
    assert!(!before.contains(".ssh"), "{before}");
    assert!(script.contains("runuser -u azci -- env HOME=\"$folder\" sh -s <<'AZCI-KEY'\nset -eu\n") && script.ends_with("\nAZCI-KEY\n"), "{script}");
    assert!(account_script("no key").is_err());
}

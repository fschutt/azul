//! The eleven-step set-up against a stand-in server: the order of the steps, what is refused before
//! the first script runs, where a failure stops, and that a step that is done is not run again.
//! No network, no process.

use std::{cell::RefCell, path::{Path, PathBuf}, sync::Mutex, time::Duration};

use crate::{
    admin_model::{Install, StepStatus},
    limits::Limits,
    server_files::{DriveLink, DropFile, DropKey, Rules, ServerBinary},
    ssh::{HostKey, Output, SshTransport, Target},
    stalwart_flow::{Flow, StorageInputs, STORAGE_STEPS},
    stalwart_plan::{parse_probe, Release, Spec, StepId, StepState},
    stalwart_ssh::{Event, HostCheck},
    words::{Outcome, Words},
};

const PROBE_OUTPUT: &str = "KERNEL=Linux\nARCH=x86_64\nOS=Debian GNU/Linux 12\nRAM_KB=2035000\nDISK_KB=31457280\nIPV4=203.0.113.7\nPRIVILEGE=root\nSYSTEMD=1\nPACKAGES=apt-get\nLISTEN=0.0.0.0:22 users:((\"sshd\",pid=1,fd=3))\nINSTALLED=\nSERVICE=inactive\n";
const RSA_LINE: &str = r#"{"selector":"v1-rsa-20261209","stage":"active","publicKey":"MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAxoifQE8pJ9KLIVa","domainId":"b","id":"k1"}"#;
const ED_LINE: &str = r#"{"selector":"v1-ed25519-20261209","stage":"active","publicKey":"e4EJRGw57q5WFRZ9L9ruOYs3qfbptpUx3HC8KIYjUxA=","domainId":"b","id":"k2"}"#;

fn verify_output() -> String {
    let mut text = String::from("SERVICE=active\nREADY=200\nVERSION=stalwart 1.2.4\nDISK_PCT=20\nCERT_SELF=1\nCERT_FRESH=1\n");
    for port in [25, 587, 465, 993, 80, 443] {
        text.push_str(&format!("LISTEN=[::]:{port} users:((\"stalwart\",pid=1,fd=9))\n"));
    }
    text.push_str("DOMAIN={\"name\":\"example.org\",\"id\":\"b\"}\n");
    text.push_str(&format!("DKIM={RSA_LINE}\nDKIM={ED_LINE}\n"));
    text
}

type Handler = Box<dyn Fn(&str) -> Outcome<Output> + Send + Sync>;

/// A server that answers each script by what the script is.
struct Fake {
    log: Mutex<Vec<String>>,
    handler: Handler,
}

impl Fake {
    fn new(handler: impl Fn(&str) -> Outcome<Output> + Send + Sync + 'static) -> Fake {
        Fake { log: Mutex::new(Vec::new()), handler: Box::new(handler) }
    }

    fn calls(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
}

impl SshTransport for Fake {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-unreachable"))
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        self.log.lock().unwrap().push(script.to_string());
        (self.handler)(script)
    }
}

fn ok(stdout: &str) -> Outcome<Output> {
    Ok(Output { code: 0, stdout: stdout.to_string(), ..Output::default() })
}

fn good_server() -> Fake {
    Fake::new(|script| if script.contains("READY=$CODE") { ok(&verify_output()) } else { ok("AZ-STATE=changed\n") })
}

fn target() -> Target {
    Target { host: "203.0.113.7".to_string(), port: 22, user: "root".to_string(), key_path: PathBuf::from("/keys/id"), known_hosts: PathBuf::from("/keys/known_hosts") }
}

fn host() -> HostCheck {
    let report = parse_probe(PROBE_OUTPUT, &Limits::default());
    let checks = crate::stalwart_plan::host_checks(&report);
    HostCheck { report, checks }
}

fn binary(target: &str) -> ServerBinary {
    ServerBinary {
        name: "azdrive".to_string(),
        version: "0.2.0".to_string(),
        target: target.to_string(),
        url: format!("https://github.com/fschutt/azul/releases/download/server-tools-0.2.0/azdrive-{target}"),
        sha256: "2".repeat(64),
        size: 4_000_000,
        local_path: None,
    }
}

fn drop_file() -> DropFile {
    DropFile::new("d_1234", DropKey { suite: 5, key_id: "0123456789abcdef0123456789abcdef".to_string(), public: "QUJDRA==".to_string() })
}

struct Inputs {
    binaries: Vec<ServerBinary>,
    link: DriveLink,
    drop: DropFile,
    rules: Rules,
}

impl Inputs {
    fn new() -> Inputs {
        Inputs {
            binaries: vec![binary("x86_64-unknown-linux-musl"), binary("aarch64-unknown-linux-musl")],
            link: DriveLink::new("d_1234", "https://storage.example.org", "eu-1", "bucket-1"),
            drop: drop_file(),
            rules: Rules::default(),
        }
    }

    fn storage(&self) -> StorageInputs<'_> {
        StorageInputs { binaries: &self.binaries, list_dir: Path::new("."), link: &self.link, drop: &self.drop, credentials: None, rules: &self.rules, now: 1_800_000_000 }
    }
}

/// Runs the flow; the names step records its call in the same list as the events.
fn run(ssh: &Fake, state: &mut Install, inputs: &Inputs, names_result: Outcome<StepState>) -> (Outcome<crate::stalwart_ssh::Installed>, Vec<String>) {
    let order = RefCell::new(Vec::new());
    let spec = Spec::new("example.org", Release::default(), &Limits::default()).unwrap();
    let storage = inputs.storage();
    let target = target();
    let host = host();
    let limits = Limits::default();
    let flow = Flow { ssh, target: &target, spec: &spec, host: &host, storage: &storage, limits: &limits };
    let result = flow.run(
        state,
        &mut || {
            order.borrow_mut().push("names-called".to_string());
            names_result.clone()
        },
        &mut |step, event| {
            let what = match event {
                Event::Started => "started",
                Event::Done(_) => "done",
                Event::Failed(_) => "failed",
            };
            order.borrow_mut().push(format!("{}:{what}", step.name()));
        },
    );
    (result, order.into_inner())
}

#[test]
fn the_four_storage_steps_come_after_the_seven_in_this_order() {
    assert_eq!(STORAGE_STEPS, [StepId::Deliver, StepId::Names, StepId::Drive, StepId::SyncRule]);
    assert_eq!(&StepId::FLOW[7..], &STORAGE_STEPS);
}

#[test]
fn all_eleven_steps_run_in_order_and_the_names_step_runs_between_deliver_and_drive() {
    let ssh = good_server();
    let mut state = Install::default();
    let (result, order) = run(&ssh, &mut state, &Inputs::new(), Ok(StepState::Changed));
    assert!(result.is_ok(), "{result:?}");
    let storage: Vec<&str> = order.iter().map(String::as_str).skip_while(|e| *e != "deliver:started").collect();
    assert_eq!(
        storage,
        ["deliver:started", "deliver:done", "names:started", "names-called", "names:done", "drive:started", "drive:done", "sync-rule:started", "sync-rule:done"]
    );
    for step in StepId::FLOW {
        assert!(matches!(state.status(step), StepStatus::Done(_)), "{step:?}");
    }
    // the drive step wrote both files and started the units; the rules step wrote the rules
    let calls = ssh.calls();
    assert!(calls.iter().any(|c| c.contains("AZLIN_DRIVE_LINK") && c.contains("AZLIN_DROP_FILE")));
    assert!(calls.last().unwrap().contains("AZLIN_SYNC_RULES"));
}

#[test]
fn a_file_that_is_not_valid_is_refused_before_the_first_script_runs() {
    let ssh = good_server();
    let mut state = Install::default();
    let mut inputs = Inputs::new();
    inputs.link.endpoint = "http://not-https.example.org".to_string();
    let (result, order) = run(&ssh, &mut state, &inputs, Ok(StepState::Changed));
    let error = result.unwrap_err();
    assert_eq!(error.key, "azworkspace-drive-link-bad");
    assert_eq!(error.args, vec![("field".to_string(), "endpoint".to_string())]);
    assert!(ssh.calls().is_empty(), "nothing was run on the server");
    assert!(order.is_empty() && state.steps.iter().all(|(_, status)| matches!(status, StepStatus::Pending)), "no step began");

    let mut inputs = Inputs::new();
    inputs.rules.poll_seconds = 1;
    let (result, _) = run(&ssh, &mut Install::default(), &inputs, Ok(StepState::Changed));
    assert_eq!(result.unwrap_err().key, "azworkspace-rules-bad");
    assert!(ssh.calls().is_empty());
}

#[test]
fn a_program_list_without_the_cpu_of_the_server_is_refused_before_the_first_script_runs() {
    let ssh = good_server();
    let mut inputs = Inputs::new();
    inputs.binaries = vec![binary("aarch64-unknown-linux-musl")];
    let (result, _) = run(&ssh, &mut Install::default(), &inputs, Ok(StepState::Changed));
    assert_eq!(result.unwrap_err().key, "azworkspace-deliver-binaries");
    assert!(ssh.calls().is_empty());
}

#[test]
fn a_storage_step_that_fails_stops_the_run_and_the_later_ones_stay_pending() {
    // the drive step's script is the only one with the drop file
    let ssh = Fake::new(|script| {
        if script.contains("READY=$CODE") {
            ok(&verify_output())
        } else if script.contains("AZLIN_DROP_FILE") {
            Ok(Output { code: 1, stderr: "AZ-ERROR=disk-full\n".to_string(), ..Output::default() })
        } else {
            ok("AZ-STATE=changed\n")
        }
    });
    let mut state = Install::default();
    let (result, order) = run(&ssh, &mut state, &Inputs::new(), Ok(StepState::Changed));
    assert!(result.is_err());
    assert!(matches!(state.status(StepId::Drive), StepStatus::Failed(_)));
    assert!(matches!(state.status(StepId::Names), StepStatus::Done(_)));
    assert!(matches!(state.status(StepId::SyncRule), StepStatus::Pending));
    assert_eq!(order.last().map(String::as_str), Some("drive:failed"));
}

#[test]
fn a_names_step_that_fails_stops_before_the_drive_step() {
    let ssh = good_server();
    let mut state = Install::default();
    let (result, _) = run(&ssh, &mut state, &Inputs::new(), Err(Words::new("azworkspace-dns-unreachable")));
    assert_eq!(result.unwrap_err().key, "azworkspace-dns-unreachable");
    assert!(matches!(state.status(StepId::Deliver), StepStatus::Done(_)));
    assert!(matches!(state.status(StepId::Names), StepStatus::Failed(_)));
    assert!(matches!(state.status(StepId::Drive), StepStatus::Pending));
    assert!(!ssh.calls().iter().any(|c| c.contains("AZLIN_DRIVE_LINK")), "the drive files were not written");
}

#[test]
fn a_storage_step_that_is_done_is_not_run_again() {
    let ssh = good_server();
    let mut state = Install::default();
    state.set(StepId::Deliver, StepStatus::Done(StepState::Changed));
    state.set(StepId::Names, StepStatus::Done(StepState::Changed));
    let (result, order) = run(&ssh, &mut state, &Inputs::new(), Ok(StepState::Changed));
    assert!(result.is_ok());
    assert!(!order.iter().any(|e| e.starts_with("deliver:") || e.starts_with("names") || e == "names-called"));
    assert!(order.contains(&"drive:done".to_string()) && order.contains(&"sync-rule:done".to_string()));
}

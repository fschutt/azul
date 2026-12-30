//! The four steps of the mail to the drive run alone, for a server whose mail is installed: the
//! order, the wait for the names of the domain, what a second run does not repeat, and where a
//! failure stops. No network, no process.

use std::{cell::RefCell, path::{Path, PathBuf}, sync::Mutex, time::Duration};

use crate::{
    admin_model::{Install, StepStatus},
    limits::Limits,
    server_files::ServerBinary,
    ssh::{HostKey, Output, SshTransport, Target},
    stalwart_flow::{AppSteps, Flow, StorageInputs, StorageRun, STORAGE_STEPS},
    stalwart_plan::{parse_probe, Release, Spec, StepId, StepState},
    stalwart_ssh::{Event, HostCheck},
    words::{Outcome, Words},
};

const PROBE_OUTPUT: &str = "KERNEL=Linux\nARCH=x86_64\nOS=Debian GNU/Linux 12\nRAM_KB=2035000\nDISK_KB=31457280\nIPV4=203.0.113.7\nPRIVILEGE=root\nSYSTEMD=1\nPACKAGES=apt-get\nLISTEN=0.0.0.0:22 users:((\"sshd\",pid=1,fd=3))\nINSTALLED=\nSERVICE=inactive\n";

/// The server, and the app that gives it orders. Both write down what was asked of them.
struct Fake {
    log: Mutex<Vec<String>>,
    fail_on: Option<&'static str>,
}

impl Fake {
    fn new(fail_on: Option<&'static str>) -> Fake {
        Fake { log: Mutex::new(Vec::new()), fail_on }
    }

    fn calls(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    /// Whether the step may go on.
    fn note(&self, step: &'static str) -> Outcome<StepState> {
        self.log.lock().unwrap().push(step.to_string());
        if self.fail_on == Some(step) { Err(Words::new("azworkspace-orders-refused")) } else { Ok(StepState::Changed) }
    }
}

impl SshTransport for Fake {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-unreachable"))
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        assert!(script.contains("want_program"), "only the step for the program is a script: {script}");
        self.note("deliver")?;
        Ok(Output { code: 0, stdout: "AZ-STATE=changed\n".to_string(), ..Output::default() })
    }
}

struct App<'a> {
    server: &'a Fake,
    names: Outcome<Option<StepState>>,
    events: &'a RefCell<Vec<String>>,
}

impl AppSteps for App<'_> {
    fn names(&mut self) -> Outcome<Option<StepState>> {
        self.events.borrow_mut().push("names-asked".to_string());
        self.names.clone()
    }

    fn drive(&mut self) -> Outcome<StepState> {
        self.server.note("drive")
    }

    fn rules(&mut self) -> Outcome<StepState> {
        self.server.note("sync-rule")
    }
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
        version: "0.3.0".to_string(),
        target: target.to_string(),
        url: format!("https://github.com/fschutt/azul/releases/download/server-tools-0.3.0/azdrive-{target}"),
        sha256: "2".repeat(64),
        size: 4_000_000,
        local_path: None,
    }
}

/// The program for both processors.
fn both() -> Vec<ServerBinary> {
    vec![binary("x86_64-unknown-linux-musl"), binary("aarch64-unknown-linux-musl")]
}

/// An install of a server whose seven steps are done and which has the four steps of the drive.
fn installed_with_storage() -> Install {
    let mut state = Install::default();
    for step in StepId::ALL {
        state.set(step, StepStatus::Done(StepState::Changed));
    }
    state.set_storage(true);
    state
}

/// Runs the four steps; `names` is asked for the zone.
fn run(ssh: &Fake, state: &mut Install, binaries: &[ServerBinary], names: Outcome<Option<StepState>>) -> (Outcome<StorageRun>, Vec<String>) {
    let events = RefCell::new(Vec::new());
    let spec = Spec::new("example.org", Release::default(), &Limits::default()).unwrap();
    let host = host();
    let target = target();
    let storage = StorageInputs { binaries, list_dir: Path::new(".") };
    let limits = Limits::default();
    let flow = Flow { ssh, target: &target, spec: &spec, host: &host, storage: &storage, limits: &limits };
    let result = flow.run_storage(
        state,
        &mut App { server: ssh, names, events: &events },
        &mut |step, event| {
            let what = match event {
                Event::Started => "started",
                Event::Done(_) => "done",
                Event::Failed(_) => "failed",
            };
            events.borrow_mut().push(format!("{}:{what}", step.name()));
        },
    );
    (result, events.into_inner())
}

#[test]
fn the_four_steps_run_in_order_and_each_is_told_before_and_after() {
    let ssh = Fake::new(None);
    let mut state = installed_with_storage();
    let (result, events) = run(&ssh, &mut state, &both(), Ok(Some(StepState::Unchanged)));
    assert_eq!(result, Ok(StorageRun::Done));
    assert_eq!(
        events,
        ["deliver:started", "deliver:done", "names:started", "names-asked", "names:done", "drive:started", "drive:done", "sync-rule:started", "sync-rule:done"]
    );
    assert_eq!(ssh.calls(), ["deliver", "drive", "sync-rule"], "the names are no script on the server");
    assert!(STORAGE_STEPS.iter().all(|s| matches!(state.status(*s), StepStatus::Done(_))));
    assert_eq!(state.next_storage_step(), None);
}

#[test]
fn lines_that_are_not_all_there_stop_the_run_quietly_and_leave_the_rest_as_it_was() {
    let ssh = Fake::new(None);
    let mut state = installed_with_storage();
    let (result, events) = run(&ssh, &mut state, &both(), Ok(None));
    assert_eq!(result, Ok(StorageRun::WaitingForNames));
    assert_eq!(ssh.calls(), ["deliver"], "nothing of the drive was written yet");
    assert!(matches!(state.status(StepId::Deliver), StepStatus::Done(_)));
    for step in [StepId::Names, StepId::Drive, StepId::SyncRule] {
        assert_eq!(state.status(step), &StepStatus::Pending, "{step:?}");
    }
    assert_eq!(state.next_storage_step(), Some(StepId::Names));
    assert!(!events.iter().any(|e| e == "names:done" || e == "names:failed"), "{events:?}");
}

#[test]
fn a_second_run_after_the_names_are_there_does_not_repeat_the_step_that_is_done() {
    let ssh = Fake::new(None);
    let mut state = installed_with_storage();
    let _first = run(&ssh, &mut state, &both(), Ok(None));
    let (result, events) = run(&ssh, &mut state, &both(), Ok(Some(StepState::Changed)));
    assert_eq!(result, Ok(StorageRun::Done));
    assert_eq!(ssh.calls(), ["deliver", "drive", "sync-rule"], "deliver ran once, in the first run");
    assert!(!events.iter().any(|e| e.starts_with("deliver:")), "{events:?}");
    // a third run has nothing to do
    let (again, quiet) = run(&ssh, &mut state, &both(), Ok(None));
    assert_eq!((again, quiet.len()), (Ok(StorageRun::Done), 0));
    assert_eq!(ssh.calls().len(), 3);
    // asked to run them again it does all of them, so that the server gets the program of today
    state.storage_again();
    assert_eq!(state.next_storage_step(), Some(StepId::Deliver));
    let (all, _) = run(&ssh, &mut state, &both(), Ok(Some(StepState::Unchanged)));
    assert_eq!(all, Ok(StorageRun::Done));
    assert_eq!(ssh.calls()[3..], ["deliver", "drive", "sync-rule"]);
    // while one is open the others stay done, and an install without the drive gets no steps
    state.set(StepId::Drive, StepStatus::Pending);
    state.storage_again();
    assert!(matches!(state.status(StepId::Deliver), StepStatus::Done(_)));
    let mut without = Install::default();
    without.storage_again();
    assert!(!without.has_storage());
}

#[test]
fn a_step_that_fails_is_marked_with_its_words_and_the_later_ones_stay_pending() {
    let ssh = Fake::new(Some("drive"));
    let mut state = installed_with_storage();
    let (result, events) = run(&ssh, &mut state, &both(), Ok(Some(StepState::Unchanged)));
    assert!(result.is_err());
    assert!(matches!(state.status(StepId::Drive), StepStatus::Failed(_)));
    assert_eq!(state.status(StepId::SyncRule), &StepStatus::Pending);
    assert!(events.contains(&"drive:failed".to_string()), "{events:?}");
    assert_eq!(state.next_storage_step(), Some(StepId::Drive));
    // the run after the repair goes on at the failed step
    let ssh = Fake::new(None);
    state.reset_unfinished();
    let (result, _) = run(&ssh, &mut state, &both(), Ok(Some(StepState::Unchanged)));
    assert_eq!(result, Ok(StorageRun::Done));
    assert_eq!(ssh.calls(), ["drive", "sync-rule"]);
}

#[test]
fn a_list_that_is_not_valid_is_refused_before_anything_runs() {
    let ssh = Fake::new(None);
    let mut state = installed_with_storage();
    let bad = ServerBinary { sha256: "abc".to_string(), ..binary("x86_64-unknown-linux-musl") };
    let (result, events) = run(&ssh, &mut state, &[bad], Ok(Some(StepState::Unchanged)));
    assert_eq!(result.expect_err("refused").key, "azworkspace-deliver-binary-bad");
    assert!(ssh.calls().is_empty() && events.is_empty());
    assert_eq!(state.next_storage_step(), Some(StepId::Deliver));
}

#[test]
fn the_four_steps_are_part_of_an_install_only_when_the_drive_is_set() {
    let mut state = Install::default();
    assert!(!state.has_storage());
    assert_eq!(state.next_storage_step(), None);
    state.set_storage(true);
    assert!(state.has_storage());
    assert_eq!(state.steps.len(), 11);
    assert_eq!(state.next_storage_step(), Some(StepId::Deliver));
    // asking twice adds nothing
    state.set_storage(true);
    assert_eq!(state.steps.len(), 11);
    // the mail install is finished whatever the drive steps say
    for step in StepId::ALL {
        state.set(step, StepStatus::Done(StepState::Changed));
    }
    assert!(state.finished(), "the seven steps decide whether the mail is installed");
    assert_eq!(state.next_storage_step(), Some(StepId::Deliver));
    state.set_storage(false);
    assert!(!state.has_storage());
    assert_eq!(state.steps.len(), 7);
}

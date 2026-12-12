//! The check mode of the install scripts and the resume that is built on it: the same script, run
//! with `MODE=check`, changes nothing and says `unchanged`, `needed` or `drift`; a resumed install
//! asks the server what is done and does only the rest, so a second run does nothing.

use std::{
    collections::HashSet,
    path::PathBuf,
    sync::Mutex,
    time::Duration,
};

use crate::{
    admin_model::{Install, StepStatus},
    checks::Level,
    limits::Limits,
    ssh::{HostKey, Output, SshTransport, Target},
    stalwart_plan::{
        drift_word, host_checks, missing_word, parse_check, parse_probe, resume_point, script_for, script_for_mode, CheckReport, CheckState, Mode, Release, Spec,
        StepId, StepState,
    },
    stalwart_ssh::{apply_step, check_install, check_step, Event, HostCheck, Resume},
    words::{Outcome, Words},
};

const TRIPLE: &str = "x86_64-unknown-linux-musl";

fn spec() -> Spec {
    Spec::new("example.org", Release::default(), &Limits::default()).unwrap()
}

fn target() -> Target {
    Target { host: "203.0.113.7".to_string(), port: 22, user: "root".to_string(), key_path: PathBuf::from("/keys/id"), known_hosts: PathBuf::from("/keys/known_hosts") }
}

const PROBE_OUTPUT: &str = "KERNEL=Linux\nARCH=x86_64\nOS=Debian GNU/Linux 12\nRAM_KB=2035000\nDISK_KB=31457280\nIPV4=203.0.113.7\nPRIVILEGE=root\nSYSTEMD=1\nPACKAGES=apt-get\nLISTEN=0.0.0.0:22 users:((\"sshd\",pid=1,fd=3))\nINSTALLED=\nSERVICE=inactive\n";

fn good_host() -> HostCheck {
    let report = parse_probe(PROBE_OUTPUT, &Limits::default());
    let checks = host_checks(&report);
    HostCheck { report, checks }
}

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

/// Which step a script belongs to, by what only that script holds.
fn step_of(script: &str) -> StepId {
    if script.contains("TRIPLE=") {
        StepId::Download
    } else if script.contains("useradd") {
        StepId::Service
    } else if script.contains("apply --file") {
        StepId::Configure
    } else if script.contains("PORTS=") {
        StepId::Firewall
    } else if script.contains("READY=$CODE") {
        StepId::Verify
    } else {
        StepId::Connect
    }
}

/// A server that remembers: a step is done after its apply script ran. A look says what the state
/// is; a step in `drifted` says "drift" until it is applied.
struct Server {
    done: Mutex<HashSet<StepId>>,
    drifted: Mutex<HashSet<StepId>>,
    /// (step, looked) for every script that ran, in order.
    log: Mutex<Vec<(StepId, bool)>>,
    /// The step whose look prints nothing.
    mute: Mutex<Option<StepId>>,
}

impl Server {
    fn new() -> Server {
        Server { done: Mutex::new(HashSet::new()), drifted: Mutex::new(HashSet::new()), log: Mutex::new(Vec::new()), mute: Mutex::new(None) }
    }

    fn applied(&self) -> usize {
        self.log.lock().unwrap().iter().filter(|(_, looked)| !looked).count()
    }

    fn looked(&self) -> usize {
        self.log.lock().unwrap().iter().filter(|(_, looked)| *looked).count()
    }
}

impl SshTransport for Server {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-unreachable"))
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        let step = step_of(script);
        let looks = script.contains("\nMODE=check\n");
        if step == StepId::Verify {
            self.log.lock().unwrap().push((step, false));
            return Ok(Output { code: 0, stdout: verify_output(), ..Output::default() });
        }
        self.log.lock().unwrap().push((step, looks));
        let stdout = if looks {
            if *self.mute.lock().unwrap() == Some(step) {
                String::new()
            } else if self.drifted.lock().unwrap().contains(&step) {
                "AZ-DRIFT=file:/etc/stalwart/config.json\nAZ-STATE=drift\n".to_string()
            } else if self.done.lock().unwrap().contains(&step) {
                "AZ-STATE=unchanged\n".to_string()
            } else {
                "AZ-MISSING=file:/etc/stalwart/config.json\nAZ-STATE=needed\n".to_string()
            }
        } else {
            self.done.lock().unwrap().insert(step);
            self.drifted.lock().unwrap().remove(&step);
            "AZ-STATE=changed\n".to_string()
        };
        Ok(Output { code: 0, stdout, ..Output::default() })
    }
}

fn resume(server: &Server, install: &mut Install, put_back: bool) -> (Outcome<crate::stalwart_ssh::Resumed>, Vec<(StepId, Event)>) {
    let limits = Limits::default();
    let spec = spec();
    let host = good_host();
    let target = target();
    let mut events = Vec::new();
    let result = Resume { ssh: server, target: &target, spec: &spec, host: &host, put_back, limits: &limits }.run(install, &mut |step, event| events.push((step, event.clone())));
    (result, events)
}

#[test]
fn a_look_is_the_same_script_with_one_line_more() {
    for step in [StepId::Download, StepId::Service, StepId::Configure, StepId::Firewall] {
        let apply = script_for(step, &spec(), TRIPLE).unwrap().script;
        let look = script_for_mode(step, &spec(), TRIPLE, Mode::Check).unwrap().script;
        assert!(!apply.contains("MODE=check"), "{step:?}: an apply script is what it always was");
        assert!(look.contains("\nMODE=check\n"), "{step:?}");
        assert_eq!(look.replacen("MODE=check\n", "", 1), apply, "{step:?}: nothing else differs");
        assert!(!look.contains("@@"));
    }
}

#[test]
fn the_steps_that_only_read_say_unchanged_in_a_look() {
    for step in [StepId::Connect, StepId::HostCheck, StepId::Verify] {
        let look = script_for_mode(step, &spec(), TRIPLE, Mode::Check).unwrap().script;
        assert!(look.trim_end().ends_with("echo 'AZ-STATE=unchanged'"), "{step:?}");
    }
}

#[test]
fn the_steps_that_have_no_script_of_this_kind_are_refused_with_their_name() {
    for step in [StepId::Deliver, StepId::Names, StepId::Drive, StepId::SyncRule] {
        let error = script_for_mode(step, &spec(), TRIPLE, Mode::Check).unwrap_err();
        assert_eq!(error.key, "azworkspace-install-step-has-no-script");
        assert_eq!(error.get("step"), Some(step.name()));
    }
}

#[cfg(unix)]
fn assert_valid_shell(name: &str, script: &str) {
    use std::io::Write;
    let dir = azul_storage::testing::TempDir::new("check-shell");
    let path = dir.path().join("script.sh");
    std::fs::File::create(&path).unwrap().write_all(script.as_bytes()).unwrap();
    let out = std::process::Command::new("sh").arg("-n").arg(&path).output().unwrap();
    assert!(out.status.success(), "{name} is not valid shell: {}\n{script}", String::from_utf8_lossy(&out.stderr));
}

#[cfg(unix)]
#[test]
fn every_look_is_valid_shell() {
    for step in StepId::ALL {
        let look = script_for_mode(step, &spec(), TRIPLE, Mode::Check).unwrap();
        assert_valid_shell(step.name(), &look.script);
    }
}

#[cfg(unix)]
#[test]
fn a_look_at_a_computer_with_no_mail_server_says_needed_and_changes_nothing() {
    // The look is read-only, so it may run here. A computer that already runs Stalwart is not the
    // clean computer this test needs.
    if std::path::Path::new("/opt/stalwart").exists() || std::path::Path::new("/etc/stalwart").exists() {
        return;
    }
    let run = |step: StepId| {
        let look = script_for_mode(step, &spec(), TRIPLE, Mode::Check).unwrap();
        let out = std::process::Command::new("sh").arg("-c").arg(&look.script).output().unwrap();
        (out.status.code(), parse_check(&String::from_utf8_lossy(&out.stdout), &Limits::default()))
    };
    for step in [StepId::Download, StepId::Service, StepId::Configure] {
        let (code, report) = run(step);
        assert_eq!(code, Some(0), "{step:?}");
        assert_eq!(report.state, Some(CheckState::Needed), "{step:?}: {report:?}");
    }
    let (code, firewall) = run(StepId::Firewall);
    assert_eq!(code, Some(0));
    // no firewall is on here (a runner or a laptop), or it is, and then it lists the missing ports
    assert!(matches!(firewall.state, Some(CheckState::Unchanged | CheckState::Needed)), "{firewall:?}");
    assert!(!std::path::Path::new("/etc/stalwart").exists() && !std::path::Path::new("/opt/stalwart").exists(), "a look creates nothing");
}

#[test]
fn what_a_look_printed_is_read_in_all_its_parts() {
    let limits = Limits::default();
    let report = parse_check("noise\nAZ-DRIFT=file:/etc/a\nAZ-DRIFT=dir:/var/lib/b\nAZ-MISSING=port:25\nAZ-STATE=drift\n", &limits);
    assert_eq!(report.state, Some(CheckState::Drift));
    assert_eq!(report.drift, vec!["file:/etc/a", "dir:/var/lib/b"]);
    assert_eq!(report.missing, vec!["port:25"]);
    assert!(!report.is_unchanged());
    assert!(parse_check("AZ-STATE=unchanged\n", &limits).is_unchanged());
    assert_eq!(parse_check("AZ-STATE=needed\n", &limits).state, Some(CheckState::Needed));
    // no state, or a state this version does not know, is no answer
    assert_eq!(parse_check("nothing\n", &limits).state, None);
    assert_eq!(parse_check("AZ-STATE=changed\n", &limits).state, None, "an apply answer is not a look");
    assert_eq!(parse_check("AZ-STATE=perhaps\n", &limits).state, None);
    // the last state wins
    assert_eq!(parse_check("AZ-STATE=needed\nAZ-STATE=unchanged\n", &limits).state, Some(CheckState::Unchanged));
}

#[test]
fn a_server_cannot_make_the_app_hold_a_megabyte_or_a_secret_through_the_codes() {
    let limits = Limits::default();
    let many: String = (0..5000).map(|n| format!("AZ-DRIFT=file:/f{n}\n")).collect();
    assert_eq!(parse_check(&many, &limits).drift.len(), limits.dns_records_per_answer);
    let long = format!("AZ-DRIFT=file:{}\n", "a".repeat(10_000));
    assert!(parse_check(&long, &limits).drift[0].chars().count() <= limits.name_chars * 2);
    let secret = format!("AZ-DRIFT=file:/etc/x/{}\n", "0123456789abcdef".repeat(4));
    let report = parse_check(&secret, &limits);
    assert!(!report.drift[0].contains("0123456789abcdef0123456789abcdef"), "{:?}", report.drift);
}

#[test]
fn every_code_has_its_words_and_an_unknown_one_is_shown_as_it_is() {
    assert_eq!(drift_word("file:/etc/a").key, "azworkspace-drift-file");
    assert_eq!(drift_word("file:/etc/a").get("what"), Some("/etc/a"));
    assert_eq!(drift_word("version:v1.2.3-v2.0.1").key, "azworkspace-drift-version");
    assert_eq!(drift_word("checksum:stalwart").key, "azworkspace-drift-checksum");
    assert_eq!(drift_word("listener:https").key, "azworkspace-drift-listener");
    assert_eq!(drift_word("something:new").key, "azworkspace-drift-other");
    assert_eq!(drift_word("something:new").get("code"), Some("something:new"));
    assert_eq!(missing_word("port:25").key, "azworkspace-missing-port");
    assert_eq!(missing_word("user:stalwart").get("what"), Some("stalwart"));
    assert_eq!(missing_word("new-kind").key, "azworkspace-missing-other");
}

#[test]
fn the_resume_point_is_the_first_step_whose_look_is_not_unchanged() {
    let done = CheckReport { state: Some(CheckState::Unchanged), ..CheckReport::default() };
    let needed = CheckReport { state: Some(CheckState::Needed), ..CheckReport::default() };
    let silent = CheckReport::default();
    let reports = vec![(StepId::Download, done.clone()), (StepId::Service, needed.clone()), (StepId::Configure, done.clone())];
    assert_eq!(resume_point(&reports), Some(StepId::Service));
    assert_eq!(resume_point(&[(StepId::Download, done.clone())]), None);
    assert_eq!(resume_point(&[(StepId::Download, silent)]), Some(StepId::Download), "no answer is not done");
    assert_eq!(resume_point(&[]), None);
}

#[test]
fn a_resumed_install_does_every_step_once_and_a_second_run_does_nothing() {
    let server = Server::new();
    let mut install = Install::default();
    let (first, _) = resume(&server, &mut install, false);
    let first = first.unwrap();
    assert!(first.drift.is_empty());
    assert_eq!(server.looked(), 4, "each step is looked at");
    assert_eq!(server.applied(), 5, "the four steps, and the read of the real server at the end");
    assert!(install.finished());
    let applied_before = server.applied();
    let (second, events) = resume(&server, &mut install, false);
    second.unwrap();
    assert_eq!(server.applied() - applied_before, 1, "only the read of the real server (verify) runs again");
    assert_eq!(server.looked(), 8);
    for step in [StepId::Download, StepId::Service, StepId::Configure, StepId::Firewall] {
        assert_eq!(install.status(step), &StepStatus::Done(StepState::Unchanged), "{step:?}");
        assert!(events.iter().any(|(s, e)| *s == step && *e == Event::Done(StepState::Unchanged)));
    }
}

#[test]
fn the_server_is_the_truth_not_the_saved_progress() {
    // the saved progress says everything is done; the server says nothing is
    let server = Server::new();
    let mut install = Install::default();
    for step in StepId::ALL {
        install.set(step, StepStatus::Done(StepState::Changed));
    }
    let (result, _) = resume(&server, &mut install, false);
    result.unwrap();
    assert_eq!(server.applied(), 5, "all four steps were done again because the look said needed");
    // and the other way: the saved progress says nothing is done, the server has it all
    let again = Server::new();
    for step in [StepId::Download, StepId::Service, StepId::Configure, StepId::Firewall] {
        again.done.lock().unwrap().insert(step);
    }
    let mut fresh = Install::default();
    resume(&again, &mut fresh, false).0.unwrap();
    assert_eq!(again.applied(), 1, "only verify");
    assert!(fresh.finished());
}

#[test]
fn drift_is_left_alone_until_the_user_presses_and_then_it_is_put_back() {
    let server = Server::new();
    for step in [StepId::Download, StepId::Service, StepId::Configure, StepId::Firewall] {
        server.done.lock().unwrap().insert(step);
    }
    server.drifted.lock().unwrap().insert(StepId::Service);
    let mut install = Install::default();
    let (result, _) = resume(&server, &mut install, false);
    let resumed = result.unwrap();
    assert_eq!(resumed.drift.len(), 1);
    assert_eq!(resumed.drift[0].0, StepId::Service);
    assert_eq!(resumed.drift[0].1.drift, vec!["file:/etc/stalwart/config.json"]);
    assert_eq!(install.status(StepId::Service), &StepStatus::Pending);
    assert_eq!(server.applied(), 1, "only verify ran: the app never fixes a difference by itself");
    // "Put it back"
    let (result, _) = resume(&server, &mut install, true);
    assert!(result.unwrap().drift.is_empty());
    assert_eq!(install.status(StepId::Service), &StepStatus::Done(StepState::Changed));
}

#[test]
fn a_difference_the_user_kept_is_not_drift_but_a_new_one_is() {
    let server = Server::new();
    for step in [StepId::Download, StepId::Service, StepId::Configure, StepId::Firewall] {
        server.done.lock().unwrap().insert(step);
    }
    server.drifted.lock().unwrap().insert(StepId::Service);
    let mut install = Install::default();
    install.accept_drift(StepId::Service, &["file:/etc/stalwart/config.json".to_string()]);
    let (result, _) = resume(&server, &mut install, false);
    assert!(result.unwrap().drift.is_empty());
    assert_eq!(install.status(StepId::Service), &StepStatus::Done(StepState::Unchanged));
    // the choice is forgotten with an empty list
    install.accept_drift(StepId::Service, &[]);
    assert!(install.accepted_for(StepId::Service).is_empty());
}

#[test]
fn a_look_that_prints_no_state_is_a_failure_and_never_unchanged() {
    let server = Server::new();
    *server.mute.lock().unwrap() = Some(StepId::Configure);
    let limits = Limits::default();
    let error = check_step(&server, &target(), &spec(), StepId::Configure, TRIPLE, &limits).unwrap_err();
    assert_eq!(error.key, "azworkspace-check-no-answer");
    let mut install = Install::default();
    let (result, events) = resume(&server, &mut install, false);
    assert_eq!(result.unwrap_err().key, "azworkspace-check-no-answer");
    assert!(matches!(install.status(StepId::Configure), StepStatus::Failed(_)));
    assert!(matches!(events.last(), Some((StepId::Configure, Event::Failed(_)))));
    assert_eq!(install.status(StepId::Firewall), &StepStatus::Pending, "the later steps wait");
}

#[test]
fn looking_at_the_install_gives_one_answer_per_step_even_when_one_fails() {
    let server = Server::new();
    *server.mute.lock().unwrap() = Some(StepId::Service);
    server.done.lock().unwrap().insert(StepId::Download);
    let answers = check_install(&server, &target(), &spec(), TRIPLE, &Limits::default());
    let steps: Vec<StepId> = answers.iter().map(|(s, _)| *s).collect();
    assert_eq!(steps, vec![StepId::Download, StepId::Service, StepId::Configure, StepId::Firewall]);
    assert!(answers[0].1.as_ref().unwrap().is_unchanged());
    assert!(answers[1].1.is_err());
    assert_eq!(answers[2].1.as_ref().unwrap().state, Some(CheckState::Needed));
    assert_eq!(server.applied(), 0, "a look changes nothing");
}

#[test]
fn applying_one_step_is_what_the_put_it_back_button_runs() {
    let server = Server::new();
    let state = apply_step(&server, &target(), &spec(), StepId::Firewall, TRIPLE, &Limits::default()).unwrap();
    assert_eq!(state, StepState::Changed);
    assert!(server.done.lock().unwrap().contains(&StepId::Firewall));
    assert_eq!(server.looked(), 0);
}

#[test]
fn a_blocked_host_stops_the_resume_before_any_look() {
    let server = Server::new();
    let mut host = good_host();
    host.checks.push(crate::checks::Check::new("blocker", Level::Fail, Words::new("azworkspace-check-unreachable")));
    let limits = Limits::default();
    let spec = spec();
    let target = target();
    let mut install = Install::default();
    let result = Resume { ssh: &server, target: &target, spec: &spec, host: &host, put_back: false, limits: &limits }.run(&mut install, &mut |_, _| {});
    assert_eq!(result.unwrap_err().key, "azworkspace-install-blocked");
    assert_eq!(server.looked() + server.applied(), 0);
}

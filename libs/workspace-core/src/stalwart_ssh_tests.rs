//! The install engine against a stand-in server: the order of the steps, what a failure leaves,
//! resuming, what is refused before anything runs, and that no secret leaves in a problem. The
//! stand-in answers with what the real server printed on a runner; no network, no process.

use std::{
    collections::HashSet,
    net::TcpListener,
    path::PathBuf,
    sync::Mutex,
    time::Duration,
};

use crate::{
    admin_model::{Install, StepStatus},
    checks::Level,
    limits::Limits,
    ssh::{HostKey, Output, SshTransport, Target},
    stalwart_plan::{parse_probe, Release, Secret, Spec, StepId, StepState, ACME_LETS_ENCRYPT},
    stalwart_ssh::{
        check_host, create_mailbox, enable_certificate, health, install, open_ports, restart, reveal_admin_secret, undo, Event, HostCheck, Reach, TcpReach,
    },
    words::{Outcome, Words},
};

const SECRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef";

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

fn target() -> Target {
    Target { host: "203.0.113.7".to_string(), port: 22, user: "root".to_string(), key_path: PathBuf::from("/keys/id"), known_hosts: PathBuf::from("/keys/known_hosts") }
}

fn spec() -> Spec {
    Spec::new("example.org", Release::default(), &Limits::default()).unwrap()
}

fn ok(stdout: &str) -> Outcome<Output> {
    Ok(Output { code: 0, stdout: stdout.to_string(), ..Output::default() })
}

fn failed(code: i32, stderr: &str) -> Outcome<Output> {
    Ok(Output { code, stderr: stderr.to_string(), ..Output::default() })
}

const RSA_LINE: &str = r#"{"selector":"v1-rsa-20261209","stage":"active","publicKey":"MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAxoifQE8pJ9KLIVa","domainId":"b","id":"k1"}"#;
const ED_LINE: &str = r#"{"selector":"v1-ed25519-20261209","stage":"active","publicKey":"e4EJRGw57q5WFRZ9L9ruOYs3qfbptpUx3HC8KIYjUxA=","domainId":"b","id":"k2"}"#;

const PROBE_OUTPUT: &str = "KERNEL=Linux\nARCH=x86_64\nOS=Debian GNU/Linux 12\nRAM_KB=2035000\nDISK_KB=31457280\nIPV4=203.0.113.7\nPRIVILEGE=root\nSYSTEMD=1\nPACKAGES=apt-get\nLISTEN=0.0.0.0:22 users:((\"sshd\",pid=1,fd=3))\nINSTALLED=\nSERVICE=inactive\n";

fn verify_output() -> String {
    let mut text = String::from("SERVICE=active\nREADY=200\nVERSION=stalwart 1.2.4\nDISK_PCT=20\nCERT_SELF=1\nCERT_FRESH=1\n");
    for port in [25, 587, 465, 993, 80, 443] {
        text.push_str(&format!("LISTEN=[::]:{port} users:((\"stalwart\",pid=1,fd=9))\n"));
    }
    text.push_str("DOMAIN={\"name\":\"example.org\",\"id\":\"b\"}\n");
    text.push_str(&format!("DKIM={RSA_LINE}\nDKIM={ED_LINE}\n"));
    text
}

/// The server of a good install: every step says "changed", the last one shows a healthy server.
fn good_server() -> Fake {
    Fake::new(|script| {
        if script.contains("READY=$CODE") {
            ok(&verify_output())
        } else {
            ok("AZ-STATE=changed\n")
        }
    })
}

fn good_host() -> HostCheck {
    let report = parse_probe(PROBE_OUTPUT, &Limits::default());
    let checks = crate::stalwart_plan::host_checks(&report);
    HostCheck { report, checks }
}

fn run_install(ssh: &Fake, install_state: &mut Install) -> (Outcome<crate::stalwart_ssh::Installed>, Vec<(StepId, Event)>) {
    let mut events = Vec::new();
    let result = install(ssh, &target(), &spec(), &good_host(), install_state, &Limits::default(), &mut |step, event| events.push((step, event.clone())));
    (result, events)
}

/// Which step a script belongs to, by what only that script holds.
fn step_of(script: &str) -> &'static str {
    if script.contains("TRIPLE=") {
        "download"
    } else if script.contains("useradd") {
        "service"
    } else if script.contains("apply --file") {
        "configure"
    } else if script.contains("PORTS=") {
        "firewall"
    } else if script.contains("READY=$CODE") {
        "verify"
    } else {
        "other"
    }
}

#[test]
fn a_good_install_runs_five_steps_in_order_and_reads_the_real_server_at_the_end() {
    let ssh = good_server();
    let mut state = Install::default();
    let (result, events) = run_install(&ssh, &mut state);
    let installed = result.unwrap();
    let order: Vec<&str> = ssh.calls().iter().map(|s| step_of(s)).collect();
    assert_eq!(order, vec!["download", "service", "configure", "firewall", "verify"]);
    assert!(state.finished());
    assert_eq!(state.version.as_deref(), Some("stalwart 1.2.4"));
    assert_eq!(installed.domain_id, "b");
    assert_eq!(installed.keys.len(), 2);
    assert_eq!(installed.version, "stalwart 1.2.4");
    assert!(installed.checks.iter().any(|c| c.id == "service" && c.level == Level::Ok));
    // each step is announced before and after, in order
    let shape: Vec<(StepId, &str)> = events
        .iter()
        .map(|(step, event)| (*step, match event { Event::Started => "started", Event::Done(_) => "done", Event::Failed(_) => "failed" }))
        .collect();
    assert_eq!(shape.len(), 10);
    assert_eq!(shape[0], (StepId::Download, "started"));
    assert_eq!(shape[1], (StepId::Download, "done"));
    assert_eq!(shape[9], (StepId::Verify, "done"));
}

#[test]
fn the_state_of_each_step_follows_what_the_script_said() {
    let ssh = Fake::new(|script| {
        if script.contains("READY=$CODE") {
            ok(&verify_output())
        } else if script.contains("TRIPLE=") {
            ok("VERSION=1.2.4\nAZ-STATE=unchanged\n")
        } else {
            ok("AZ-STATE=changed\n")
        }
    });
    let mut state = Install::default();
    run_install(&ssh, &mut state).0.unwrap();
    assert_eq!(state.status(StepId::Download), &StepStatus::Done(StepState::Unchanged));
    assert_eq!(state.status(StepId::Service), &StepStatus::Done(StepState::Changed));
    assert_eq!(state.status(StepId::Connect), &StepStatus::Done(StepState::Unchanged));
}

#[test]
fn a_step_that_fails_stops_the_install_and_the_later_steps_stay_pending() {
    let ssh = Fake::new(|script| if script.contains("TRIPLE=") { failed(21, "AZ-ERROR=checksum:stalwart.tar.gz\n") } else { ok("AZ-STATE=changed\n") });
    let mut state = Install::default();
    let (result, events) = run_install(&ssh, &mut state);
    let words = result.unwrap_err();
    assert_eq!((words.key.as_str(), words.get("file")), ("azworkspace-install-checksum", Some("stalwart.tar.gz")));
    assert_eq!(ssh.calls().len(), 1, "nothing after the failed step ran");
    assert_eq!(state.status(StepId::Download), &StepStatus::Failed(words.clone()));
    assert_eq!(state.status(StepId::Service), &StepStatus::Pending);
    assert_eq!(events.last().unwrap(), &(StepId::Download, Event::Failed(words)));
    assert_eq!(state.next_to_run(), Some(StepId::Download));
}

#[test]
fn a_new_start_goes_on_at_the_failed_step_and_does_not_repeat_the_done_ones() {
    let first = Fake::new(|script| if script.contains("apply --file") { failed(30, "AZ-ERROR=recovery-mode-not-up\n") } else if script.contains("READY=$CODE") { ok(&verify_output()) } else { ok("AZ-STATE=changed\n") });
    let mut state = Install::default();
    let words = run_install(&first, &mut state).0.unwrap_err();
    assert_eq!(words.key, "azworkspace-install-recovery");
    assert_eq!(first.calls().len(), 3);
    assert_eq!(state.next_to_run(), Some(StepId::Configure));
    // a stop and a new start: the failed step is tried again, download and service are not
    state.reset_unfinished();
    let second = good_server();
    let (result, _) = run_install(&second, &mut state);
    assert!(result.is_ok());
    let order: Vec<&str> = second.calls().iter().map(|s| step_of(s)).collect();
    assert_eq!(order, vec!["configure", "firewall", "verify"]);
}

#[test]
fn a_finished_install_asked_again_only_looks_at_the_server() {
    let ssh = good_server();
    let mut state = Install::default();
    run_install(&ssh, &mut state).0.unwrap();
    let again = good_server();
    run_install(&again, &mut state).0.unwrap();
    let order: Vec<&str> = again.calls().iter().map(|s| step_of(s)).collect();
    assert_eq!(order, vec!["verify"]);
}

#[test]
fn a_server_that_is_not_running_after_the_steps_is_a_failure_of_the_last_step() {
    let ssh = Fake::new(|script| {
        if script.contains("READY=$CODE") {
            ok(&verify_output().replace("SERVICE=active", "SERVICE=failed"))
        } else {
            ok("AZ-STATE=changed\n")
        }
    });
    let mut state = Install::default();
    let words = run_install(&ssh, &mut state).0.unwrap_err();
    assert_eq!((words.key.as_str(), words.get("state")), ("azworkspace-install-not-running", Some("failed")));
    assert!(matches!(state.status(StepId::Verify), StepStatus::Failed(_)));
    assert!(!state.finished());
}

#[test]
fn a_server_that_does_not_answer_is_not_ready_even_when_it_is_active() {
    let ssh = Fake::new(|script| if script.contains("READY=$CODE") { ok(&verify_output().replace("READY=200", "READY=503")) } else { ok("AZ-STATE=changed\n") });
    let words = run_install(&ssh, &mut Install::default()).0.unwrap_err();
    assert_eq!(words.key, "azworkspace-install-not-running");
}

#[test]
fn a_server_without_its_keys_is_not_a_finished_install() {
    let ssh = Fake::new(|script| {
        if script.contains("READY=$CODE") {
            ok(&verify_output().replace(&format!("DKIM={RSA_LINE}\n"), "").replace(&format!("DKIM={ED_LINE}\n"), ""))
        } else {
            ok("AZ-STATE=changed\n")
        }
    });
    assert_eq!(run_install(&ssh, &mut Install::default()).0.unwrap_err().key, "azworkspace-install-no-keys");
    // keys of another domain do not count
    let other = Fake::new(|script| {
        if script.contains("READY=$CODE") {
            ok(&verify_output().replace("\"domainId\":\"b\"", "\"domainId\":\"z\""))
        } else {
            ok("AZ-STATE=changed\n")
        }
    });
    assert_eq!(run_install(&other, &mut Install::default()).0.unwrap_err().key, "azworkspace-install-no-keys");
}

#[test]
fn a_host_with_a_blocker_is_refused_before_a_single_script_runs() {
    let ssh = good_server();
    let report = parse_probe(&PROBE_OUTPUT.replace("PRIVILEGE=root", "PRIVILEGE=none"), &Limits::default());
    let checks = crate::stalwart_plan::host_checks(&report);
    let host = HostCheck { report, checks };
    assert!(!host.can_install());
    let mut state = Install::default();
    let result = install(&ssh, &target(), &spec(), &host, &mut state, &Limits::default(), &mut |_, _| {});
    let words = result.unwrap_err();
    assert_eq!((words.key.as_str(), words.get("why")), ("azworkspace-install-blocked", Some("privilege")));
    assert!(ssh.calls().is_empty());
    assert_eq!(state.next_to_run(), Some(StepId::Connect), "the install did not begin");
}

#[test]
fn a_connection_that_breaks_in_a_step_is_recorded_as_that_step_failing() {
    let ssh = Fake::new(|script| if script.contains("useradd") { Err(Words::new("azworkspace-ssh-timeout").arg("host", "203.0.113.7")) } else { ok("AZ-STATE=changed\n") });
    let mut state = Install::default();
    let words = run_install(&ssh, &mut state).0.unwrap_err();
    assert_eq!(words.key, "azworkspace-ssh-timeout");
    assert_eq!(state.status(StepId::Service), &StepStatus::Failed(words));
    assert_eq!(state.status(StepId::Download), &StepStatus::Done(StepState::Changed));
}

#[test]
fn what_a_failed_command_printed_is_cut_to_a_line_and_never_carries_the_secret() {
    let noisy = format!("some\nlong\noutput\nlogin with {SECRET} failed\n");
    let ssh = Fake::new(move |script| if script.contains("useradd") { failed(1, &noisy) } else { ok("AZ-STATE=changed\n") });
    let mut state = Install::default();
    let words = run_install(&ssh, &mut state).0.unwrap_err();
    assert_eq!(words.key, "azworkspace-install-failed");
    assert_eq!((words.get("step"), words.get("code")), (Some("service"), Some("1")));
    assert_eq!(words.get("detail"), Some("login with *** failed"));
    let shown = format!("{words:?} {state:?}");
    assert!(!shown.contains(SECRET), "the secret is in {shown}");
}

#[test]
fn a_very_long_error_line_is_cut() {
    let ssh = Fake::new(|script| if script.contains("useradd") { failed(1, &"x".repeat(5000)) } else { ok("AZ-STATE=changed\n") });
    let words = run_install(&ssh, &mut Install::default()).0.unwrap_err();
    assert!(words.get("detail").unwrap().chars().count() <= 160);
}

#[test]
fn no_script_of_the_install_carries_a_secret_because_the_server_makes_its_own() {
    let ssh = good_server();
    run_install(&ssh, &mut Install::default()).0.unwrap();
    for call in ssh.calls() {
        for word in call.split(|c: char| !c.is_ascii_hexdigit()) {
            // the only long runs are the public hashes of the files
            assert!(word.len() < 32 || crate::stalwart_files::pinned().iter().any(|f| f.sha256 == word), "a script of the install holds {word}");
        }
    }
    let with_make: Vec<&str> = ssh.calls().iter().filter(|s| s.contains("make_secret")).map(|s| step_of(s)).collect();
    assert_eq!(with_make, vec!["service"], "only the service step makes a secret, on the server");
}

#[test]
fn the_host_check_reads_the_server_and_says_whether_the_install_can_go_on() {
    let ssh = Fake::new(|_| ok(PROBE_OUTPUT));
    let found = check_host(&ssh, &target(), &Limits::default()).unwrap();
    assert!(found.can_install());
    assert_eq!(found.report.ipv4, "203.0.113.7");
    assert_eq!(ssh.calls().len(), 1);
    let blocked = Fake::new(|_| ok(&PROBE_OUTPUT.replace("SYSTEMD=1", "SYSTEMD=0")));
    assert!(!check_host(&blocked, &target(), &Limits::default()).unwrap().can_install());
}

#[test]
fn a_host_check_that_cannot_connect_or_fails_says_why() {
    let down = Fake::new(|_| Err(Words::new("azworkspace-ssh-auth-failed").arg("host", "203.0.113.7").arg("user", "root")));
    assert_eq!(check_host(&down, &target(), &Limits::default()).unwrap_err().key, "azworkspace-ssh-auth-failed");
    let broken = Fake::new(|_| failed(2, "sh: 1: ss: not found\n"));
    let words = check_host(&broken, &target(), &Limits::default()).unwrap_err();
    assert_eq!((words.key.as_str(), words.get("step")), ("azworkspace-install-failed", Some("host-check")));
}

/// A reach stand-in: these ports answer.
struct Answers(HashSet<u16>);

impl Reach for Answers {
    fn can_connect(&self, _host: &str, port: u16) -> bool {
        self.0.contains(&port)
    }
}

#[test]
fn health_adds_what_this_computer_can_reach_and_a_closed_port_is_a_warning_never_a_failure() {
    let ssh = Fake::new(|_| ok(&verify_output()));
    let reach = Answers(HashSet::from([587, 465, 993, 443]));
    let result = health(&ssh, &target(), &spec(), &reach, &Limits::default()).unwrap();
    let find = |id: &str| result.checks.iter().find(|c| c.id == id).unwrap_or_else(|| panic!("no check {id}"));
    assert_eq!(find("reach-587").level, Level::Ok);
    assert_eq!(find("reach-25").level, Level::Warn, "many home networks block port 25");
    assert!(result.checks.iter().all(|c| c.id != "reach-80"));
    assert_eq!(result.report.domains, vec![("b".to_string(), "example.org".to_string())]);
}

#[test]
fn health_of_a_stopped_service_does_not_ask_the_ports_from_here() {
    let ssh = Fake::new(|_| ok("SERVICE=inactive\nREADY=000\n"));
    let result = health(&ssh, &target(), &spec(), &Answers(HashSet::new()), &Limits::default()).unwrap();
    assert!(result.checks.iter().all(|c| !c.id.starts_with("reach-")));
    assert!(result.checks.iter().any(|c| c.id == "service" && c.level == Level::Fail));
}

#[test]
fn a_mailbox_is_made_through_two_scripts_and_the_password_goes_in_the_second_only() {
    let password = Secret::new("a-long-password-for-anna");
    let ssh = Fake::new(|script| if script.contains("query Domain") { ok("DOMAIN={\"name\":\"example.org\",\"id\":\"b\"}\n") } else { ok("AZ-STATE=changed\n") });
    create_mailbox(&ssh, &target(), "Example.org", "anna", Some(&password), &Limits::default()).unwrap();
    let calls = ssh.calls();
    assert_eq!(calls.len(), 2);
    assert!(!calls[0].contains(password.expose()));
    assert!(calls[1].contains(password.expose()) && calls[1].contains("\"domainId\":\"b\""));
}

#[test]
fn a_mailbox_with_no_password_given_gets_the_one_the_server_made_and_nothing_is_made_here() {
    let ssh = Fake::new(|script| {
        if script.contains("query Domain") {
            ok("DOMAIN={\"name\":\"example.org\",\"id\":\"b\"}\n")
        } else {
            ok("AZ-SECRET=00112233445566778899aabbccddeeff00112233445566778899\nAZ-STATE=changed\n")
        }
    });
    let made = create_mailbox(&ssh, &target(), "example.org", "anna", None, &Limits::default()).unwrap().expect("the server's password comes back");
    assert_eq!(made.expose(), "00112233445566778899aabbccddeeff00112233445566778899");
    assert!(ssh.calls()[1].contains("make_secret") && !ssh.calls()[1].contains(made.expose()));
    // a password the user typed is not returned again
    let typed = Secret::new("typed-by-the-user");
    assert!(create_mailbox(&ssh, &target(), "example.org", "anna", Some(&typed), &Limits::default()).unwrap().is_none());
}

#[test]
fn the_administrators_secret_is_read_from_the_server_only_when_asked_for() {
    let ssh = Fake::new(|_| ok("AZ-SECRET=aa11bb22\n"));
    assert_eq!(reveal_admin_secret(&ssh, &target(), &Limits::default()).unwrap().expose(), "aa11bb22");
    assert!(ssh.calls()[0].contains("/etc/stalwart/cli.env"));
    let empty = Fake::new(|_| ok(""));
    assert_eq!(reveal_admin_secret(&empty, &target(), &Limits::default()).unwrap_err().key, "azworkspace-secret-missing");
}

#[test]
fn a_run_of_hexadecimal_digits_the_length_of_a_secret_is_blanked_in_what_a_server_said() {
    use crate::words::redact_hex_runs;
    assert_eq!(redact_hex_runs("login 0123456789abcdef0123456789abcdef0123 failed"), "login *** failed");
    assert_eq!(redact_hex_runs("checksum 0123456789abcdef"), "checksum 0123456789abcdef");
    assert_eq!(redact_hex_runs("deadbeef"), "deadbeef");
    assert_eq!(redact_hex_runs(""), "");
}

#[test]
fn a_mailbox_for_a_domain_the_server_does_not_have_is_refused_before_the_password_is_sent() {
    let password = Secret::new("a-long-password-for-anna");
    let ssh = Fake::new(|_| ok("DOMAIN={\"name\":\"other.org\",\"id\":\"c\"}\n"));
    let words = create_mailbox(&ssh, &target(), "example.org", "anna", Some(&password), &Limits::default()).unwrap_err();
    assert_eq!((words.key.as_str(), words.get("domain")), ("azworkspace-mail-no-domain", Some("example.org")));
    assert!(ssh.calls().iter().all(|c| !c.contains(password.expose())));
}

#[test]
fn a_mailbox_the_server_refuses_is_said_without_the_password() {
    let password = Secret::new("a-long-password-for-anna");
    let ssh = Fake::new(|script| {
        if script.contains("query Domain") {
            ok("DOMAIN={\"name\":\"example.org\",\"id\":\"b\"}\n")
        } else {
            failed(1, "error: password a-long-password-for-anna is too weak\n")
        }
    });
    let words = create_mailbox(&ssh, &target(), "example.org", "anna", Some(&password), &Limits::default()).unwrap_err();
    assert_eq!((words.key.as_str(), words.get("address")), ("azworkspace-mail-failed", Some("anna@example.org")));
    assert!(!format!("{words:?}").contains(password.expose()));
}

#[test]
fn the_certificate_is_asked_for_with_a_new_authority_or_the_one_the_server_has() {
    let none = Fake::new(|script| if script.contains("query Domain") { ok("DOMAIN={\"name\":\"example.org\",\"id\":\"b\"}\n") } else { ok("AZ-STATE=changed\n") });
    assert_eq!(enable_certificate(&none, &target(), &spec(), "postmaster@example.org", &Limits::default()).unwrap(), StepState::Changed);
    let plan = &none.calls()[1];
    assert!(plan.contains("\"object\":\"AcmeProvider\"") && plan.contains(ACME_LETS_ENCRYPT) && plan.contains("\"postmaster@example.org\":true"));
    assert!(plan.contains("\"acmeProviderId\":\"#acme\""));

    let known = Fake::new(|script| {
        if script.contains("query Domain") {
            ok(&format!("DOMAIN={{\"name\":\"example.org\",\"id\":\"b\"}}\nACME={{\"directory\":\"{ACME_LETS_ENCRYPT}\",\"id\":\"p1\"}}\n"))
        } else {
            ok("AZ-STATE=unchanged\n")
        }
    });
    assert_eq!(enable_certificate(&known, &target(), &spec(), "postmaster@example.org", &Limits::default()).unwrap(), StepState::Unchanged);
    let plan = &known.calls()[1];
    assert!(!plan.contains("\"object\":\"AcmeProvider\"") && plan.contains("\"acmeProviderId\":\"p1\""));

    let other = Fake::new(|script| {
        if script.contains("query Domain") {
            ok("ACME={\"directory\":\"https://acme.example.net/dir\",\"id\":\"p9\"}\n")
        } else {
            ok("AZ-STATE=changed\n")
        }
    });
    enable_certificate(&other, &target(), &spec(), "postmaster@example.org", &Limits::default()).unwrap();
    assert!(other.calls()[1].contains("\"object\":\"AcmeProvider\""), "a provider with another directory is not reused");
}

#[test]
fn restart_open_the_ports_and_undo_run_their_own_scripts() {
    let ssh = Fake::new(|_| ok("AZ-STATE=changed\n"));
    restart(&ssh, &target(), &Limits::default()).unwrap();
    assert_eq!(open_ports(&ssh, &target(), &spec(), &Limits::default()).unwrap(), StepState::Changed);
    undo(&ssh, &target(), &Limits::default()).unwrap();
    let calls = ssh.calls();
    assert!(calls[0].contains("systemctl restart stalwart.service"));
    assert!(calls[1].contains("PORTS="));
    assert!(calls[2].contains("systemctl disable stalwart.service") && !calls[2].contains("rm -rf"));
}

#[test]
fn a_failing_restart_is_an_error_with_the_exit_code() {
    let ssh = Fake::new(|_| failed(5, "Failed to restart stalwart.service: Unit not found.\n"));
    let words = restart(&ssh, &target(), &Limits::default()).unwrap_err();
    assert_eq!(words.key, "azworkspace-install-failed");
    assert_eq!(words.get("code"), Some("5"));
    assert!(words.get("detail").unwrap().contains("Unit not found"));
}

#[test]
fn tcp_reach_tells_an_open_port_from_a_closed_one() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let open = listener.local_addr().unwrap().port();
    let reach = TcpReach { timeout: Duration::from_secs(2) };
    assert!(reach.can_connect("127.0.0.1", open));
    drop(listener);
    assert!(!reach.can_connect("127.0.0.1", open));
    assert!(!reach.can_connect("not a host name", 25));
}

/// A transport that answers like the health script and says which key exchange it used.
struct WithKex(&'static str);

impl SshTransport for WithKex {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-failed"))
    }

    fn run(&self, _target: &Target, _script: &str, _timeout: Duration) -> Outcome<Output> {
        Ok(Output { code: 0, stdout: "SERVICE=inactive\nREADY=000\n".to_string(), kex: Some(self.0.to_string()), ..Output::default() })
    }
}

#[test]
fn the_health_says_which_key_exchange_was_used_and_a_weaker_one_is_a_warning() {
    let strong = health(&WithKex("mlkem768x25519-sha256"), &target(), &spec(), &Answers(HashSet::new()), &Limits::default()).unwrap();
    let row = strong.checks.iter().find(|c| c.id == "kex").unwrap();
    assert_eq!((row.level, row.words.key.as_str()), (Level::Ok, "azworkspace-check-kex-strong"));
    let weak = health(&WithKex("curve25519-sha256"), &target(), &spec(), &Answers(HashSet::new()), &Limits::default()).unwrap();
    let row = weak.checks.iter().find(|c| c.id == "kex").unwrap();
    assert_eq!((row.level, row.words.key.as_str(), row.words.get("kex")), (Level::Warn, "azworkspace-check-kex-weak", Some("curve25519-sha256")));
    // a transport that cannot tell adds no row
    let unknown = Fake::new(|_| ok("SERVICE=inactive\nREADY=000\n"));
    assert!(health(&unknown, &target(), &spec(), &Answers(HashSet::new()), &Limits::default()).unwrap().checks.iter().all(|c| c.id != "kex"));
}

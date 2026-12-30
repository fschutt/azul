//! The connection to a server: what may reach `ssh`, what a failure says, the host key that is
//! confirmed and pinned, and the real `OpenSsh` transport driven against stand-in programs (a
//! shell script for `ssh` and for `ssh-keyscan`; no network, no server).

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

use azul_storage::testing::TempDir;

use crate::{
    limits::Limits,
    ssh::{
        check_host_key, classify_ssh_failure, known_host_name, let_in, option_value, pin, pinned_fingerprints, plain_lines, unpin, valid_host, valid_user, validate,
        HostKey, HostKeyRecord, HostTrust, LetIn, OpenSsh, Output, PolicySsh, SshTransport, Target,
    },
    ssh_keys::{fingerprint_of_line, generate},
    words::{Outcome, Words},
};

fn target(dir: &TempDir) -> Target {
    Target {
        host: "mail.example.org".to_string(),
        port: 22,
        user: "root".to_string(),
        key_path: dir.path().join("id"),
        known_hosts: dir.path().join("known_hosts"),
    }
}

/// A host key line as `ssh-keyscan` prints it, of a key made now.
fn scanned_line(host: &str) -> String {
    let pair = generate("host").unwrap();
    let mut parts = pair.public_line.split_whitespace();
    let (algorithm, blob) = (parts.next().unwrap(), parts.next().unwrap());
    format!("{host} {algorithm} {blob}")
}

fn host_key(host: &str) -> HostKey {
    let line = scanned_line(host);
    HostKey {
        algorithm: line.split_whitespace().nth(1).unwrap().to_string(),
        fingerprint: crate::ssh_keys::fingerprint_of_line(&line).unwrap(),
        line,
    }
}

/// A transport that shows one key and never runs a command.
struct Shows(Mutex<Option<HostKey>>);

impl SshTransport for Shows {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        self.0.lock().unwrap().clone().ok_or_else(|| Words::new("azworkspace-ssh-unreachable"))
    }

    fn run(&self, _target: &Target, _script: &str, _timeout: Duration) -> Outcome<Output> {
        Err(Words::new("azworkspace-ssh-failed"))
    }
}

#[test]
fn only_a_name_or_an_address_may_be_given_to_ssh_as_the_host() {
    let limits = Limits::default();
    for good in ["mail.example.org", "192.0.2.10", "2001:db8::1", "my_vm-1", "localhost"] {
        assert!(valid_host(good, &limits), "{good}");
    }
    for bad in ["", "-oProxyCommand=touch x", "host name", "host;reboot", "a@b", "host\n", "$(id)", "ho`st`"] {
        assert!(!valid_host(bad, &limits), "{bad:?}");
    }
    assert!(!valid_host(&"a".repeat(254), &limits));
}

#[test]
fn only_a_plain_user_name_may_be_given_to_ssh() {
    let limits = Limits::default();
    for good in ["root", "ubuntu", "felix.schutt", "deploy-1", "svc_mail"] {
        assert!(valid_user(good, &limits), "{good}");
    }
    for bad in ["", "-l", "a b", "a@b", "root;id", "x\n", &"u".repeat(33)] {
        assert!(!valid_user(bad, &limits), "{bad:?}");
    }
}

#[test]
fn a_target_is_checked_before_any_process_starts() {
    let dir = TempDir::new("ssh-validate");
    let limits = Limits::default();
    assert!(validate(&target(&dir), &limits).is_ok());
    let bad_host = Target { host: "-oProxyCommand=x".to_string(), ..target(&dir) };
    assert_eq!(validate(&bad_host, &limits).unwrap_err().key, "azworkspace-ssh-host-invalid");
    let bad_user = Target { user: "a b".to_string(), ..target(&dir) };
    assert_eq!(validate(&bad_user, &limits).unwrap_err().key, "azworkspace-ssh-user-invalid");
    let bad_port = Target { port: 0, ..target(&dir) };
    assert_eq!(validate(&bad_port, &limits).unwrap_err().key, "azworkspace-ssh-port-invalid");
}

#[test]
fn what_ssh_says_when_it_cannot_run_the_command_becomes_words() {
    let dir = TempDir::new("ssh-classify");
    let target = target(&dir);
    let cases = [
        ("root@mail.example.org: Permission denied (publickey).", "azworkspace-ssh-auth-failed"),
        ("Host key verification failed.", "azworkspace-ssh-host-key-changed"),
        ("@@@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @@@", "azworkspace-ssh-host-key-changed"),
        ("ssh: connect to host mail.example.org port 22: Connection refused", "azworkspace-ssh-refused"),
        ("ssh: connect to host mail.example.org port 22: Connection timed out", "azworkspace-ssh-unreachable"),
        ("ssh: Could not resolve hostname mail.example.org: Name or service not known", "azworkspace-ssh-no-such-host"),
        ("ssh: connect to host 10.0.0.9 port 22: No route to host", "azworkspace-ssh-unreachable"),
        ("Load key \"/keys/id\": invalid format", "azworkspace-ssh-key-unusable"),
        ("something nobody planned for", "azworkspace-ssh-failed"),
    ];
    for (said, key) in cases {
        let words = classify_ssh_failure(said, &target);
        assert_eq!(words.key, key, "{said}");
        assert_eq!(words.get("host"), Some("mail.example.org"));
    }
}

#[test]
fn the_name_a_known_hosts_line_uses_depends_on_the_port() {
    assert_eq!(known_host_name("mail.example.org", 22), "mail.example.org");
    assert_eq!(known_host_name("mail.example.org", 2222), "[mail.example.org]:2222");
}

#[test]
fn a_server_never_seen_is_new_and_asks_for_a_confirmation() {
    let dir = TempDir::new("ssh-new");
    let key = host_key("mail.example.org");
    let shows = Shows(Mutex::new(Some(key.clone())));
    let trust = check_host_key(&shows, &dir.path().join("known_hosts"), "mail.example.org", 22).unwrap();
    assert_eq!(trust, HostTrust::New(key));
}

#[test]
fn a_confirmed_key_is_pinned_once_and_recognised_afterwards() {
    let dir = TempDir::new("ssh-pin");
    let known = dir.path().join("known_hosts");
    let key = host_key("mail.example.org");
    pin(&known, &key).unwrap();
    pin(&known, &key).unwrap();
    let text = fs::read_to_string(&known).unwrap();
    assert_eq!(text.lines().count(), 1, "pinned twice: {text}");
    assert_eq!(pinned_fingerprints(&known, "mail.example.org", 22), Ok(vec![key.fingerprint.clone()]));
    let shows = Shows(Mutex::new(Some(key.clone())));
    let trust = check_host_key(&shows, &known, "mail.example.org", 22).unwrap();
    assert_eq!(trust, HostTrust::Pinned { fingerprint: key.fingerprint });
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&known).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "known_hosts is for its owner only");
    }
}

#[test]
fn another_key_than_the_confirmed_one_is_a_red_line_never_a_silent_accept() {
    let dir = TempDir::new("ssh-changed");
    let known = dir.path().join("known_hosts");
    let first = host_key("mail.example.org");
    pin(&known, &first).unwrap();
    let second = host_key("mail.example.org");
    let shows = Shows(Mutex::new(Some(second.clone())));
    match check_host_key(&shows, &known, "mail.example.org", 22).unwrap() {
        HostTrust::Changed { pinned, seen } => {
            assert_eq!(pinned, vec![first.fingerprint]);
            assert_eq!(seen, second);
        }
        other => panic!("expected Changed, got {other:?}"),
    }
}

#[test]
fn a_key_pinned_for_one_server_does_not_vouch_for_another() {
    let dir = TempDir::new("ssh-other-host");
    let known = dir.path().join("known_hosts");
    pin(&known, &host_key("mail.example.org")).unwrap();
    let other = host_key("other.example.org");
    let shows = Shows(Mutex::new(Some(other.clone())));
    let trust = check_host_key(&shows, &known, "other.example.org", 22).unwrap();
    assert_eq!(trust, HostTrust::New(other));
    // and the same name on another port is another server
    assert_eq!(pinned_fingerprints(&known, "mail.example.org", 2222), Ok(Vec::new()));
}

#[test]
fn known_servers_that_cannot_be_read_are_not_forgotten() {
    let dir = TempDir::new("ssh-unread");
    let known = dir.path().join("known_hosts");
    let key = host_key("mail.example.org");
    // bytes that are not UTF-8, as after a disk error
    let damaged = [b"mail.example.org ssh-ed25519 ".as_slice(), &[0xff, 0xfe, b'\n']].concat();
    fs::write(&known, &damaged).unwrap();
    let shows = Shows(Mutex::new(Some(key.clone())));
    let unread = "azworkspace-ssh-known-hosts-unread";
    assert_eq!(check_host_key(&shows, &known, "mail.example.org", 22).unwrap_err().key, unread, "not a new server");
    assert_eq!(pin(&known, &key).unwrap_err().key, unread);
    assert_eq!(unpin(&known, "mail.example.org", 22).unwrap_err().key, unread);
    assert_eq!(fs::read(&known).unwrap(), damaged, "the file stays as it is");
}

#[test]
fn a_server_that_cannot_be_reached_is_an_error_not_a_new_key() {
    let dir = TempDir::new("ssh-down");
    let shows = Shows(Mutex::new(None));
    let error = check_host_key(&shows, &dir.path().join("known_hosts"), "mail.example.org", 22).unwrap_err();
    assert_eq!(error.key, "azworkspace-ssh-unreachable");
}

#[test]
fn the_arguments_of_a_connection_pin_the_host_and_never_carry_the_script_or_a_password() {
    let dir = TempDir::new("ssh-args");
    let target = target(&dir);
    let args = OpenSsh::default().arguments(&target);
    let joined = args.join(" ");
    for wanted in [
        "BatchMode=yes",
        "StrictHostKeyChecking=yes",
        "IdentitiesOnly=yes",
        "PasswordAuthentication=no",
        "KbdInteractiveAuthentication=no",
        "HostKeyAlias=mail.example.org",
        "ControlMaster=no",
        "ControlPath=none",
        "FingerprintHash=sha256",
    ] {
        assert!(joined.contains(wanted), "{wanted} missing from {joined}");
    }
    assert!(joined.contains(&format!("UserKnownHostsFile={}", target.known_hosts.display())));
    assert!(joined.contains("-p 22"));
    assert!(args.contains(&"root@mail.example.org".to_string()));
    // the command is the shell that reads the script from the standard input
    assert_eq!(args.last().map(String::as_str), Some("sh -s"));
}

/// A stand-in program: a shell script in `dir` that is executable.
#[cfg(unix)]
fn program(dir: &TempDir, name: &str, body: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let path: PathBuf = dir.path().join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path.display().to_string()
}

#[cfg(unix)]
fn with_programs(ssh: String, keyscan: String) -> OpenSsh {
    OpenSsh { ssh, scp: "unused".to_string(), keyscan, limits: Limits::default() }
}

#[cfg(unix)]
#[test]
fn a_command_is_sent_on_the_standard_input_and_its_exit_code_is_data() {
    let dir = TempDir::new("ssh-run");
    // the stand-in prints what it was sent and ends with a code of its own
    let ssh = program(&dir, "ssh", "cat\necho 'a problem' >&2\nexit 3");
    let transport = with_programs(ssh, "unused".to_string());
    let output = transport.run(&target(&dir), "echo hello\n", Duration::from_secs(10)).unwrap();
    assert_eq!(output.code, 3);
    assert_eq!(output.stdout, "echo hello\n");
    assert_eq!(output.stderr, "a problem\n");
    assert!(!output.truncated);
}

/// The key opens only the program for orders: it answers what it got with a line of its own, and with the code 0.
#[cfg(unix)]
#[test]
fn a_script_that_met_the_program_for_orders_did_not_run() {
    let dir = TempDir::new("ssh-only-orders");
    let ssh = program(&dir, "ssh", "cat >/dev/null\necho 'Welcome'\necho 'AZANSWER1 {\"refused\":{\"unreadable\":\"envelope\"}}'");
    let transport = with_programs(ssh, "unused".to_string());
    let error = transport.run(&target(&dir), "true", Duration::from_secs(10)).unwrap_err();
    assert_eq!((error.key.as_str(), error.get("host")), ("azworkspace-ssh-only-orders", Some("mail.example.org")));
}

#[cfg(unix)]
#[test]
fn exit_code_255_is_ssh_itself_failing_and_becomes_words() {
    let dir = TempDir::new("ssh-255");
    let ssh = program(&dir, "ssh", "cat >/dev/null\necho 'root@mail.example.org: Permission denied (publickey).' >&2\nexit 255");
    let transport = with_programs(ssh, "unused".to_string());
    let error = transport.run(&target(&dir), "true", Duration::from_secs(10)).unwrap_err();
    assert_eq!(error.key, "azworkspace-ssh-auth-failed");
    assert_eq!(error.get("user"), Some("root"));
}

#[cfg(unix)]
#[test]
fn a_command_that_runs_too_long_is_stopped_and_says_so() {
    let dir = TempDir::new("ssh-slow");
    let ssh = program(&dir, "ssh", "exec sleep 30");
    let transport = with_programs(ssh, "unused".to_string());
    let started = std::time::Instant::now();
    let error = transport.run(&target(&dir), "true", Duration::from_millis(300)).unwrap_err();
    assert_eq!(error.key, "azworkspace-ssh-timeout");
    assert!(started.elapsed() < Duration::from_secs(10), "the process was not stopped");
}

#[cfg(unix)]
#[test]
fn an_answer_over_the_cap_is_cut_and_the_command_is_not_blocked() {
    let dir = TempDir::new("ssh-big");
    let ssh = program(&dir, "ssh", "cat >/dev/null\nhead -c 300000 /dev/zero | tr '\\0' 'x'");
    let limits = Limits { command_output_bytes: 1000, ..Limits::default() };
    let transport = OpenSsh { ssh, scp: "unused".to_string(), keyscan: "unused".to_string(), limits };
    let output = transport.run(&target(&dir), "true", Duration::from_secs(10)).unwrap();
    assert_eq!(output.code, 0);
    assert_eq!(output.stdout.len(), 1000);
    assert!(output.truncated);
}

#[cfg(unix)]
#[test]
fn a_missing_ssh_program_is_said_plainly() {
    let dir = TempDir::new("ssh-missing");
    let transport = with_programs(dir.path().join("no-such-ssh").display().to_string(), "unused".to_string());
    let error = transport.run(&target(&dir), "true", Duration::from_secs(5)).unwrap_err();
    assert_eq!(error.key, "azworkspace-ssh-no-client");
}

#[cfg(unix)]
#[test]
fn a_target_with_an_option_for_a_host_never_starts_a_process() {
    let dir = TempDir::new("ssh-inject");
    let marker = dir.path().join("started");
    let ssh = program(&dir, "ssh", &format!("touch {}", marker.display()));
    let transport = with_programs(ssh, "unused".to_string());
    let bad = Target { host: "-oProxyCommand=touch".to_string(), ..target(&dir) };
    assert!(transport.run(&bad, "true", Duration::from_secs(5)).is_err());
    assert!(!marker.exists(), "ssh was started with an option as the host");
}

#[cfg(unix)]
#[test]
fn the_host_key_is_read_from_ssh_keyscan_and_ed25519_comes_first() {
    let dir = TempDir::new("ssh-scan");
    let rsa = "mail.example.org ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAAAgQC7";
    let ed = scanned_line("mail.example.org");
    // a comment line, then an RSA key, then the Ed25519 one
    let keyscan = program(&dir, "ssh-keyscan", &format!("echo '# mail.example.org:22 SSH-2.0-OpenSSH'\necho '{rsa}'\necho '{ed}'"));
    let transport = with_programs("unused".to_string(), keyscan);
    let key = transport.scan_host_key("mail.example.org", 22).unwrap();
    assert_eq!(key.algorithm, "ssh-ed25519");
    assert_eq!(key.line, ed);
    assert!(key.fingerprint.starts_with("SHA256:"));
}

/// Each kind is a connection on which nobody signs in, and a server that counts those hangs up after some of them.
#[cfg(unix)]
#[test]
fn a_known_server_is_asked_for_the_confirmed_kind_of_key_alone() {
    let dir = TempDir::new("ssh-scan-kinds");
    let (asked, known) = (dir.path().join("asked"), dir.path().join("known_hosts"));
    let ed = scanned_line("mail.example.org");
    let says = |answer: &str| with_programs("unused".to_string(), program(&dir, "ssh-keyscan", &format!("echo \"$6\" >> '{}'\necho '# mail.example.org:22 SSH-2.0-OpenSSH' >&2\n{answer}", asked.display())));
    let took = || {
        let text = fs::read_to_string(&asked).unwrap_or_default();
        fs::write(&asked, "").unwrap();
        text
    };
    let shows = says(&format!("echo '{ed}'"));
    let HostTrust::New(key) = check_host_key(&shows, &known, "mail.example.org", 22).unwrap() else { panic!("nobody confirmed it yet") };
    assert_eq!(took(), "ed25519,ecdsa,rsa\n");
    pin(&known, &key).unwrap();
    assert_eq!(check_host_key(&shows, &known, "mail.example.org", 22), Ok(HostTrust::Pinned { fingerprint: key.fingerprint.clone() }));
    // A tool hands its transport on in a box.
    let boxed: Box<dyn SshTransport> = Box::new(shows);
    assert_eq!(check_host_key(&boxed, &known, "mail.example.org", 22), Ok(HostTrust::Pinned { fingerprint: key.fingerprint }));
    assert_eq!(took(), "ed25519\ned25519\n");
    // The server answers and has another kind now: that is a change, and no server that cannot be reached.
    let rsa = "mail.example.org ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAAAgQC7";
    let changed = says(&format!("case \"$6\" in *rsa*) echo '{rsa}' ;; esac"));
    assert!(matches!(check_host_key(&changed, &known, "mail.example.org", 22), Ok(HostTrust::Changed { seen, .. }) if seen.algorithm == "ssh-rsa"));
    assert_eq!(took(), "ed25519\ned25519,ecdsa,rsa\n");
}

#[cfg(unix)]
#[test]
fn a_host_that_shows_no_key_is_unreachable() {
    let dir = TempDir::new("ssh-scan-none");
    let keyscan = program(&dir, "ssh-keyscan", "exit 0");
    let transport = with_programs("unused".to_string(), keyscan);
    assert_eq!(transport.scan_host_key("mail.example.org", 22).unwrap_err().key, "azworkspace-ssh-unreachable");
}

#[cfg(unix)]
#[test]
fn a_host_with_an_option_for_a_name_is_not_scanned() {
    let dir = TempDir::new("ssh-scan-inject");
    let marker = dir.path().join("started");
    let keyscan = program(&dir, "ssh-keyscan", &format!("touch {}", marker.display()));
    let transport = with_programs("unused".to_string(), keyscan);
    assert_eq!(transport.scan_host_key("-f/etc/passwd", 22).unwrap_err().key, "azworkspace-ssh-host-invalid");
    assert!(!marker.exists());
}

#[test]
fn a_server_that_offers_no_strong_exchange_is_a_refusal_that_says_what_it_offers() {
    let dir = TempDir::new("ssh-kex-words");
    let stderr = "Unable to negotiate with 203.0.113.7 port 22: no matching key exchange method found. Their offer: diffie-hellman-group14-sha1,curve25519-sha256\n";
    let words = classify_ssh_failure(stderr, &target(&dir));
    assert_eq!(words.key, "azworkspace-ssh-kex-refused");
    assert_eq!(words.get("offer"), Some("diffie-hellman-group14-sha1, curve25519-sha256"));
    assert_eq!(classify_ssh_failure("command-line line 0: Bad SSH2 KexAlgorithms 'x'.", &target(&dir)).key, "azworkspace-ssh-local-no-pq-kex");
}

#[test]
fn the_arguments_carry_the_exchange_list_and_a_log_file_only_when_asked() {
    let dir = TempDir::new("ssh-kex-args");
    let target = target(&dir);
    let plain = OpenSsh::default().arguments(&target).join(" ");
    assert!(!plain.contains("KexAlgorithms") && !plain.contains("-E "), "{plain}");
    assert!(plain.contains("LogLevel=ERROR"));
    let list = crate::policy::KexList { names: vec!["mlkem768x25519-sha256".to_string()], then_default: false };
    let log = dir.path().join("ssh.log");
    let args = OpenSsh::default().arguments_with(&target, Some(&list), Some(log.as_path()));
    let joined = args.join(" ");
    assert!(joined.contains("-o KexAlgorithms=mlkem768x25519-sha256"), "{joined}");
    assert!(joined.contains(&format!("-E {}", log.display())) && joined.contains("LogLevel=DEBUG1"), "{joined}");
    assert_eq!(args.last().map(String::as_str), Some("sh -s"), "the command stays last");
}

/// A stand-in `ssh` that knows two exchanges, writes the arguments it got to a file and the exchange
/// it "used" to the log file it was given.
#[cfg(unix)]
fn fake_ssh_with_kex(dir: &TempDir, known: &[&str], used: &str) -> OpenSsh {
    let listing: String = known.iter().map(|k| format!("echo {k}\n")).collect();
    let body = format!(
        "if [ \"$1\" = \"-Q\" ]; then\n{listing}exit 0\nfi\necho \"$@\" > '{args}'\nLOG=''\nwhile [ $# -gt 0 ]; do if [ \"$1\" = \"-E\" ]; then LOG=\"$2\"; fi; shift; done\n[ -n \"$LOG\" ] && echo 'debug1: kex: algorithm: {used}' > \"$LOG\"\ncat >/dev/null\necho AZ-STATE=unchanged",
        args = dir.path().join("args.txt").display()
    );
    let ssh = program(dir, "ssh", &body);
    with_programs(ssh, "unused".to_string())
}

#[cfg(unix)]
#[test]
fn the_policy_transport_offers_the_strong_exchanges_this_ssh_knows_and_reports_the_one_used() {
    let dir = TempDir::new("ssh-policy");
    let ssh = fake_ssh_with_kex(&dir, &["curve25519-sha256", "mlkem768x25519-sha256"], "mlkem768x25519-sha256");
    let transport = PolicySsh::new(ssh, None, 0).unwrap();
    let output = transport.run(&target(&dir), "true\n", Duration::from_secs(10)).unwrap();
    assert_eq!(output.kex.as_deref(), Some("mlkem768x25519-sha256"));
    assert_eq!(output.stdout.trim(), "AZ-STATE=unchanged");
    let args = fs::read_to_string(dir.path().join("args.txt")).unwrap();
    assert!(args.contains("KexAlgorithms=mlkem768x25519-sha256") && !args.contains("curve25519-sha256"), "{args}");
    // ssh's log is not kept
    let left: Vec<String> = fs::read_dir(dir.path()).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("ssh-") && n.ends_with(".log")).collect();
    assert!(left.is_empty(), "{left:?}");
}

#[cfg(unix)]
#[test]
fn an_ssh_without_a_strong_exchange_is_refused_before_anything_runs_unless_an_exception_holds() {
    let dir = TempDir::new("ssh-policy-old");
    let old = || fake_ssh_with_kex(&dir, &["curve25519-sha256"], "curve25519-sha256");
    assert_eq!(PolicySsh::new(old(), None, 0).unwrap_err().key, "azworkspace-ssh-local-no-pq-kex");
    let rule = crate::policy::peer_rule("203.0.113.7", &[], "old box", "anna", 0, &Limits::default()).unwrap();
    let transport = PolicySsh::new(old(), Some(&rule), 1).unwrap();
    let output = transport.run(&target(&dir), "true\n", Duration::from_secs(10)).unwrap();
    assert_eq!(output.kex.as_deref(), Some("curve25519-sha256"), "the weaker exchange is named in the answer so it can be shown and logged");
}

#[cfg(unix)]
#[test]
fn an_error_that_ssh_writes_into_its_log_is_read_like_one_on_the_standard_error() {
    // with `-E FILE`, ssh writes its own errors into FILE: a refused exchange must still be said as one
    let dir = TempDir::new("ssh-policy-log-error");
    let body = "if [ \"$1\" = \"-Q\" ]; then\necho mlkem768x25519-sha256\nexit 0\nfi\nLOG=''\nwhile [ $# -gt 0 ]; do if [ \"$1\" = \"-E\" ]; then LOG=\"$2\"; fi; shift; done\ncat >/dev/null\nprintf 'debug1: Connecting to 203.0.113.7 port 22.\\nUnable to negotiate with 203.0.113.7 port 22: no matching key exchange method found. Their offer: curve25519-sha256\\n' > \"$LOG\"\nexit 255";
    let ssh = with_programs(program(&dir, "ssh", body), "unused".to_string());
    let transport = PolicySsh::new(ssh, None, 0).unwrap();
    let error = transport.run(&target(&dir), "true\n", Duration::from_secs(10)).unwrap_err();
    assert_eq!(error.key, "azworkspace-ssh-kex-refused");
    assert_eq!(error.get("offer"), Some("curve25519-sha256"));
    // the debug lines of the log are no part of what is classified
    assert_eq!(crate::ssh::with_log_errors("", Some("debug1: Connection timed out in a debug line\n")), "");
}

#[test]
fn a_host_key_record_holds_both_fingerprints_and_a_key_matches_only_when_both_do() {
    let key = host_key("mail.example.org");
    let record = HostKeyRecord::from_host_key(&key).unwrap();
    assert_eq!(record.sha256, key.fingerprint);
    assert!(record.sha384.starts_with("SHA384:") && record.sha384.len() > 60);
    assert_eq!((record.header.magic.as_str(), record.header.fmt_ver), ("AZX7", 1));
    assert_eq!(record.header.key_id.len(), 32);
    assert!(record.matches(&key));
    let other = host_key("mail.example.org");
    assert!(!record.matches(&other));
    let mut half = record.clone();
    half.sha384 = "SHA384:AAAA".to_string();
    assert!(!half.matches(&key), "the second fingerprint counts as much as the first");
    let wrong_algorithm = HostKey { algorithm: "ssh-rsa".to_string(), ..key };
    assert!(!record.matches(&wrong_algorithm));
}

#[test]
fn what_a_server_prints_keeps_its_lines_and_loses_the_escape_codes_and_the_marks_that_turn_text_around() {
    let printed = "AZ-LINE=\u{1b}[2Jdone\r\nLOG=\u{202e}drowssap\u{200b}\nPLAIN=ok\tvalue\n";
    let shown = plain_lines(printed);
    assert_eq!(shown, "AZ-LINE=[2Jdone\nLOG=drowssap\nPLAIN=ok\tvalue\n");
    assert_eq!(crate::stalwart_plan::values(&shown, "AZ-LINE", 400), vec!["[2Jdone"]);
    assert_eq!(crate::stalwart_plan::values(&shown, "LOG", 400), vec!["drowssap"]);
    assert_eq!(plain_lines("a\u{7}b\u{0}c\u{9b}d"), "abcd");
    assert_eq!(plain_lines("\u{e4}\u{4e2d}\u{1f600} ok"), "\u{e4}\u{4e2d}\u{1f600} ok", "letters of other scripts stay");
}

#[test]
fn a_known_hosts_path_with_a_space_is_one_file_for_ssh_and_a_changed_key_names_the_file() {
    let dir = TempDir::new("ssh-space");
    let mut target = target(&dir);
    target.known_hosts = dir.path().join("Mary Ann").join("known_hosts");
    let args = OpenSsh::default().arguments(&target);
    let option = args.iter().find(|arg| arg.starts_with("UserKnownHostsFile=")).unwrap();
    assert_eq!(option, &format!("UserKnownHostsFile=\"{}\"", target.known_hosts.display()), "the path is one word of the list of files");
    // A path without white space is written as it was.
    let plain = OpenSsh::default().arguments(&self::target(&dir));
    assert!(plain.iter().any(|arg| arg == &format!("UserKnownHostsFile={}", dir.path().join("known_hosts").display())), "{plain:?}");
    assert_eq!(option_value("/a b/c"), "\"/a b/c\"");
    assert_eq!(option_value("/a/b"), "/a/b");
    assert_eq!(option_value("/a\"b/c d"), "\"/a\\\"b/c d\"");
    assert_eq!(option_value("C:\\Users\\Mary Ann\\h"), "\"C:\\\\Users\\\\Mary Ann\\\\h\"");
    assert_eq!(option_value("/home/100%/known_hosts"), "/home/100%%/known_hosts", "a % is not a token of ssh");
    assert_eq!(option_value("/home/a b/%h"), "\"/home/a b/%%h\"");
    let words = classify_ssh_failure("Host key verification failed.", &target);
    assert_eq!(words.key, "azworkspace-ssh-host-key-changed");
    assert_eq!(words.get("known_hosts"), Some(target.known_hosts.display().to_string().as_str()));
}

/// A server that shows two keys, the best one first.
struct TwoKeys;

impl SshTransport for TwoKeys {
    fn scan_host_key(&self, host: &str, port: u16) -> Outcome<HostKey> {
        self.scan_host_keys(host, port).map(|mut keys| keys.remove(0))
    }

    fn scan_host_keys(&self, _host: &str, _port: u16) -> Outcome<Vec<HostKey>> {
        let key = |algorithm: &str, body: &str| {
            let line = format!("box {algorithm} {body}");
            HostKey { fingerprint: fingerprint_of_line(&line).unwrap(), algorithm: algorithm.to_string(), line }
        };
        Ok(vec![key("ssh-ed25519", "AAAAC3NzaC1lZDI1NTE5AAAAIKRXV5SCpECPszp/IH5lbzyilMVsbssgYt9YU48KgmmD"), key("ssh-rsa", "AAAAB3NzaC1yc2EAAAADAQABAAAAgQ==")])
    }

    fn run(&self, _: &Target, _: &str, _: Duration) -> Outcome<Output> {
        unreachable!("only the key is read")
    }

    fn copy_file(&self, _: &Target, _: &Path, _: &str, _: Duration) -> Outcome<()> {
        unreachable!("only the key is read")
    }
}

#[test]
fn a_confirmed_key_counts_although_the_server_has_a_better_one() {
    let dir = TempDir::new("ssh-two-keys");
    let known = dir.path().join("known_hosts");
    let keys = TwoKeys.scan_host_keys("box", 22).unwrap();
    assert_eq!(check_host_key(&TwoKeys, &known, "box", 22), Ok(HostTrust::New(keys[0].clone())), "a new server is asked about by its best key");
    pin(&known, &keys[1]).unwrap();
    assert_eq!(check_host_key(&TwoKeys, &known, "box", 22), Ok(HostTrust::Pinned { fingerprint: keys[1].fingerprint.clone() }));
    fs::write(&known, "box ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\n").unwrap();
    assert!(matches!(check_host_key(&TwoKeys, &known, "box", 22), Ok(HostTrust::Changed { .. })), "none of its keys was confirmed");
}

#[test]
fn the_log_says_which_key_the_server_let_in() {
    let (new, old) = (generate("new").unwrap(), generate("old").unwrap());
    let accepts = |key: &crate::ssh_keys::KeyPair| format!("debug1: Offering public key: /h/.ssh/k ED25519 {0} explicit\r\ndebug1: Server accepts key: /h/.ssh/k ED25519 {0} explicit\r\n", key.fingerprint);
    let signed_in = "Authenticated to web ([203.0.113.7]:22) using \"publickey\".\r\n";
    let said = let_in(&format!("OpenSSH_9.9p2\r\n{}{signed_in}", accepts(&new)));
    assert_eq!(said, LetIn::Key(new.fingerprint.clone()));
    assert!(said.is_of(&new.public_line) && !said.is_of(&old.public_line));
    // the config names the old key too, and that one opened the server
    let other = let_in(&format!("{}{}{signed_in}", accepts(&new), accepts(&old)));
    assert!(other.is_of(&old.public_line) && !other.is_of(&new.public_line));
    // what the server writes after the sign-in proves nothing, and neither does a log without one
    assert!(!let_in(&format!("{}{signed_in}{}", accepts(&old), accepts(&new))).is_of(&new.public_line));
    assert_eq!((let_in(&accepts(&new)), let_in(signed_in), let_in("")), (LetIn::NotSaid, LetIn::NotSaid, LetIn::NotSaid));
    assert!(LetIn::OnlyKey.is_of(&new.public_line) && !LetIn::NotSaid.is_of(&new.public_line));
}

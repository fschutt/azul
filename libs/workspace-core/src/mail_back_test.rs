//! The batches go over one by one, are sent again when the line breaks, and the copy program runs again after
//! each one, whatever happened. The script runs for real in `sh` with stand-ins for the programs of the system.

use std::{cell::RefCell, path::PathBuf, sync::Mutex};

use super::*;
use crate::{
    mail_admin::mail_admin_test::{table, ADMIN},
    ssh::{HostKey, Output},
};

struct List(Vec<Option<Batch>>, u64);

impl List {
    fn of(batches: &[(&[u8], u64)]) -> List {
        let total = batches.iter().map(|(_, n)| n).sum();
        List(batches.iter().rev().map(|(b, n)| Some(Batch { frames: b.to_vec(), messages: *n })).collect(), total)
    }
}

impl Copies for List {
    fn total(&self) -> u64 {
        self.1
    }

    fn next_batch(&mut self) -> Outcome<Option<Batch>> {
        Ok(self.0.pop().flatten())
    }
}

fn target() -> Target {
    Target { host: "203.0.113.7".to_string(), port: 22, user: "root".to_string(), key_path: PathBuf::from("/keys/id"), known_hosts: PathBuf::from("/keys/known_hosts") }
}

/// Answers in turn; `None`: the connection breaks.
struct Answers(Mutex<Vec<Option<Output>>>, Mutex<Vec<String>>);

impl Answers {
    fn new(answers: &[Option<&str>]) -> Answers {
        Answers(Mutex::new(answers.iter().rev().map(|a| a.map(|text| Output { stdout: text.to_string(), ..Output::default() })).collect()), Mutex::new(Vec::new()))
    }
}

impl SshTransport for Answers {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-unreachable"))
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        self.1.lock().unwrap().push(script.to_string());
        self.0.lock().unwrap().pop().flatten().ok_or_else(|| Words::new("azworkspace-ssh-unreachable"))
    }
}

const ANNA: &str = "anna@example.org";

#[test]
fn the_counts_of_the_batches_add_up_and_a_broken_line_sends_the_batch_again() {
    let server = Answers::new(&[Some("RESTORED=2\nPRESENT=0\nFAILED=0\n"), None, Some("RESTORED=1\nPRESENT=1\nFAILED=0\n")]);
    let seen = RefCell::new(Vec::new());
    let done = bring_back(&server, &target(), ANNA, &mut List::of(&[(b"one", 2), (b"two", 2)]), &Limits::default(), &mut |back, total| {
        seen.borrow_mut().push((back.done(), total));
        true
    });
    assert_eq!(done, Ok(Back { restored: 3, present: 1, failed: 0 }));
    assert_eq!(seen.into_inner(), [(2, 4), (4, 4)]);
    let scripts = server.1.lock().unwrap();
    assert_eq!(scripts.len(), 3);
    assert_eq!(scripts[1], scripts[2], "the batch that broke is the one sent again");
}

#[test]
fn a_line_that_stays_broken_a_server_that_refuses_and_a_person_who_stops_end_it() {
    let limits = Limits::default();
    let run = |answers: &[Option<&str>], go_on: bool| bring_back(&Answers::new(answers), &target(), ANNA, &mut List::of(&[(b"one", 1), (b"two", 1)]), &limits, &mut |_, _| go_on);
    assert_eq!(run(&[None, None, None], true).unwrap_err().key, "azworkspace-ssh-unreachable");
    assert_eq!(run(&[Some("AZ-ERROR=mailbox-unknown\n")], true).unwrap_err().key, "azworkspace-back-no-rule");
    assert_eq!(run(&[Some("AZ-ERROR=jmap-denied:ab12cd34\n")], true).unwrap_err().key, "azworkspace-back-password");
    assert_eq!(run(&[Some("")], true).unwrap_err().key, "azworkspace-back-failed", "no count is no success");
    assert_eq!(run(&[Some("RESTORED=1\nPRESENT=0\nFAILED=0\n")], false).map(|b| b.restored), Ok(1));
    // the messages are back and the copy program is not: that is said
    let down = Answers::new(&[Some("RESTORED=1\nPRESENT=0\nFAILED=0\n")]);
    if let Some(Some(output)) = down.0.lock().unwrap().last_mut() {
        output.stderr = "AZ-ERROR=not-started\n".to_string();
    }
    let done = bring_back(&down, &target(), ANNA, &mut List::of(&[(b"one", 1)]), &limits, &mut |_, _| true);
    assert_eq!(done.unwrap_err().key, "azworkspace-back-not-started");
}

#[test]
fn an_address_that_could_leave_the_script_is_refused() {
    for bad in ["a'b@example.org", "a b@example.org", "anna", "a@b@c", "$(id)@example.org", "a\n@example.org"] {
        assert!(batch_script(bad, b"x").is_none(), "{bad}");
    }
    assert!(batch_script("anna.b+c@example.org", b"x").is_some());
}

#[cfg(unix)]
#[test]
fn the_script_hands_over_the_bytes_and_starts_the_program_again_even_when_it_fails() {
    use std::{fs, io::Write, os::unix::fs::PermissionsExt, process::{Command, Stdio}};
    let root = std::env::temp_dir().join(format!("azworkspace-back-{}", std::process::id()));
    fs::create_dir_all(root.join("bin")).unwrap();
    fs::create_dir_all(root.join("etc/azlin/mailboxes")).unwrap();
    let r = root.display().to_string();
    let program = |name: &str, text: &str| {
        fs::write(root.join("bin").join(name), format!("#!/bin/sh\n{text}")).unwrap();
        fs::set_permissions(root.join("bin").join(name), fs::Permissions::from_mode(0o755)).unwrap();
    };
    program("id", "echo 0\n");
    program("systemctl", &format!("echo \"$*\" >> {r}/calls\nif [ \"$1\" = is-enabled ]; then cat {r}/state; fi\n"));
    program("runuser", "shift 3\nexec \"$@\"\n");
    program("azdrive", &format!("echo \"azdrive $*\" >> {r}/calls\ncat > {r}/got\nif [ -e {r}/fail ]; then exit 1; fi\nprintf 'RESTORED=1\\nPRESENT=0\\nFAILED=0\\n'\n"));
    let frames: Vec<u8> = (0..5000u32).map(|i| (i * 31) as u8).collect();
    if !std::path::Path::new("/usr/bin/flock").exists() {
        program("flock", "while [ \"$1\" != sh ]; do shift; done\nexec \"$@\"\n");
    }
    // `cut`: how many bytes of the end do not arrive
    let run_part = |cut: usize| {
        let _ = fs::remove_file(root.join("calls"));
        let script = batch_script(ANNA, &frames).unwrap().replace("/etc/azlin", &format!("{r}/etc/azlin")).replace("/run/azlin", &format!("{r}/azlin")).replace(BIN_DIR, &format!("{r}/bin"));
        let script = &script[..script.len() - cut.min(script.len() - 200)];
        let mut child = Command::new("sh").arg("-s").env("PATH", format!("{r}/bin:{}", std::env::var("PATH").unwrap())).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        (out.status.code(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned(), fs::read_to_string(root.join("calls")).unwrap_or_default())
    };
    let run = || run_part(0);
    fs::write(root.join("state"), "enabled\n").unwrap();
    // no password of the mailbox: nothing is stopped
    let (code, _, err, calls) = run();
    assert!(code == Some(27) && err.contains("AZ-ERROR=password-missing") && !calls.contains("stop"), "{err} {calls}");
    fs::write(root.join("etc/azlin/mailboxes").join(format!("{ANNA}.secret")), "pw").unwrap();
    let (code, out, err, calls) = run();
    assert_eq!((code, out.as_str()), (Some(0), "RESTORED=1\nPRESENT=0\nFAILED=0\n"), "{err}");
    assert_eq!(fs::read(root.join("got")).unwrap(), frames, "every byte arrives");
    let order: Vec<&str> = calls.lines().collect();
    assert_eq!(
        order,
        ["stop azlin-deliver.service", "azdrive deliver restore --mailbox anna@example.org", "is-enabled azlin-deliver.service", "reset-failed azlin-deliver.service", "start azlin-deliver.service"],
        "the count of starts begins anew: many batches in a few seconds are not refused by systemd"
    );
    // the program fails: the unit runs again all the same
    fs::write(root.join("fail"), "").unwrap();
    let (_, _, _, calls) = run();
    assert_eq!(calls.lines().last(), Some("start azlin-deliver.service"));
    // a batch that did not arrive whole does nothing at all: the copy is not even stopped
    for cut in [3, 7, 9, 25, 3000, usize::MAX] {
        assert_eq!(run_part(cut).3, "", "{cut} bytes are missing");
    }
    // a server without an upload key has the unit switched off: it is not started
    fs::write(root.join("state"), "disabled\n").unwrap();
    let (_, _, _, calls) = run();
    assert!(!calls.lines().any(|l| l.starts_with("start ")), "{calls}");
    let _ = fs::remove_dir_all(&root);
}

/// The mail program takes no more uploads in this hour: its limits are raised once, the same batch is sent again,
/// and the limits are put back, also when a later batch fails.
#[test]
fn a_quota_raises_the_limits_once_and_puts_them_back() {
    let quota = Some("AZ-ERROR=jmap-quota:ab12cd34\n");
    let run = |answers: &[Option<&str>]| {
        let server = Answers::new(answers);
        let done = bring_back(&server, &target(), ANNA, &mut List::of(&[(b"one", 2), (b"two", 2)]), &Limits::default(), &mut |_, _| true);
        let kinds: Vec<&str> = server.1.lock().unwrap().iter().map(|s| if *s == limits_script(true) { "open" } else if *s == limits_script(false) { "close" } else if s.contains("b25l") { "one" } else { "two" }).collect();
        (done, kinds)
    };
    let (done, kinds) = run(&[quota, Some("AZ-LIMITS=open\n"), Some("RESTORED=1\nPRESENT=1\nFAILED=0\n"), Some("RESTORED=2\nPRESENT=0\nFAILED=0\n"), Some("AZ-LIMITS=closed\n")]);
    assert_eq!(done, Ok(Back { restored: 3, present: 1, failed: 0 }));
    assert_eq!(kinds, ["one", "open", "one", "two", "close"]);
    let (done, kinds) = run(&[quota, Some("AZ-LIMITS=open\n"), Some("RESTORED=2\nPRESENT=0\nFAILED=0\n"), quota, Some("AZ-LIMITS=closed\n")]);
    assert_eq!(done.unwrap_err().key, "azworkspace-back-quota");
    assert_eq!(kinds, ["one", "open", "one", "two", "close"]);
    let (done, kinds) = run(&[quota, Some("AZ-ERROR\n"), Some("AZ-LIMITS=closed\n")]);
    assert_eq!((done.unwrap_err().key.as_str(), &kinds[..]), ("azworkspace-back-quota", &["one", "open", "close"][..]));
}

/// The limits script runs for real in `sh`: the limits from before come back, whatever happens in between.
#[cfg(unix)]
#[test]
fn the_limits_from_before_come_back() {
    use std::{fs, io::Write, os::unix::fs::PermissionsExt, process::{Command, Stdio}};
    let root = std::env::temp_dir().join(format!("azworkspace-limits-{}", std::process::id()));
    for folder in ["bin", "etc/azlin", "etc/stalwart", "opt/stalwart/bin"] {
        fs::create_dir_all(root.join(folder)).unwrap();
    }
    let r = root.display().to_string();
    let program = |path: &str, text: &str| {
        fs::write(root.join(path), format!("#!/bin/sh\n{text}")).unwrap();
        fs::set_permissions(root.join(path), fs::Permissions::from_mode(0o755)).unwrap();
    };
    fs::write(root.join("etc/stalwart/cli.env"), "STALWART_URL=x\nSTALWART_USER=x\nSTALWART_PASSWORD=x\n").unwrap();
    program("bin/id", "echo 0\n");
    fs::write(root.join("tcp"), table(&[(ADMIN, 0)])).unwrap();
    program("bin/curl", "exit 0\n");
    program("bin/systemctl", &format!("echo \"$*\" >> {r}/calls\n"));
    // `get` prints what the last `update` set
    program("opt/stalwart/bin/stalwart-cli", &format!("shift\ncase \"$1\" in get) cat {r}/jmap ;; update) printf '%s\\n' \"$4\" > {r}/jmap ;; esac\n"));
    if !std::path::Path::new("/usr/bin/flock").exists() {
        program("bin/flock", "while [ \"$1\" != sh ]; do shift; done\nexec \"$@\"\n");
    }
    let run = |open: bool| {
        let script = limits_script(open).replace("/proc/net/tcp", &format!("{r}/tcp")).replace("/etc/", &format!("{r}/etc/")).replace("/opt/", &format!("{r}/opt/")).replace("/run/azlin", &format!("{r}/azlin"));
        let mut child = Command::new("sh").arg("-s").env("PATH", format!("{r}/bin:{}", std::env::var("PATH").unwrap())).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let now = || -> serde_json::Value { serde_json::from_str(&fs::read_to_string(root.join("jmap")).unwrap()).unwrap() };
    let restarts = || fs::read_to_string(root.join("calls")).unwrap_or_default().lines().count();
    fs::write(root.join("jmap"), "{\n  \"maxUploadCount\": 1000,\n  \"maxUploadSize\": 50000000,\n  \"uploadQuota\": 50000000\n}\n").unwrap();
    assert_eq!(run(false), "AZ-LIMITS=closed\n");
    assert_eq!(restarts(), 0, "nothing was raised, so nothing is done");
    for _ in 0..2 {
        assert_eq!(run(true), "AZ-LIMITS=open\n");
        assert_eq!((now()["maxUploadCount"].as_u64(), now()["uploadQuota"].as_u64()), (Some(OPEN_UPLOADS), Some(OPEN_BYTES)));
    }
    assert_eq!(restarts(), 1, "raised already: no second restart, and the limits from before are not overwritten");
    assert_eq!(run(false), "AZ-LIMITS=closed\n");
    assert_eq!(now(), serde_json::json!({ "maxUploadCount": 1000, "uploadQuota": 50_000_000 }));
    assert_eq!(restarts(), 2);
    assert!(!root.join("etc/azlin/jmap-limits.json").exists());
    let _ = fs::remove_dir_all(&root);
}

//! The port 25 look of the Email section: the script that runs on the server is run here with
//! `sh`, `bash`, `timeout` and `getent`, as the server runs it, against listeners on the loopback
//! that greet, refuse or stay silent. The script must read the greeting and send nothing. Nothing
//! leaves the machine. The tests need the tools of a Linux server and are skipped where they are not.

#[path = "../../../scripts/ci/leave_out.rs"]
mod leave_out;

use leave_out::{leave_out, Needs};
use std::{
    io::{Read, Write},
    net::TcpListener,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use azworkspace_core::{
    limits::Limits,
    port25_probe::{parse_port25, port25_script_timed, HostResult, Port25Verdict},
};

/// This computer by two names. The script asks first whether a host has a name (`getent hosts`), and the hosts file of a Linux system names these two.
/// 127.0.0.2 has a name on some systems only; on the others the script says "noname" and never tries the port.
static TWO_HOSTS: [&str; 2] = ["127.0.0.1", "localhost"];

fn tools() -> bool {
    let missing: Vec<&str> = ["bash", "timeout", "getent"].into_iter().filter(|t| !Command::new("sh").arg("-c").arg(format!("command -v {t} >/dev/null")).status().is_ok_and(|s| s.success())).collect();
    if !missing.is_empty() {
        leave_out(Needs::ServerTools, &missing.join(" "));
    }
    missing.is_empty()
}

fn run_script(script: &str) -> String {
    let mut child = Command::new("sh").arg("-s").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
    String::from_utf8_lossy(&child.wait_with_output().unwrap().stdout).into_owned()
}

/// A listener that answers `connections` connections with `greeting` (nothing when `None`), and
/// keeps what the client sent.
fn listener(greeting: Option<&'static str>, connections: usize) -> (u16, Arc<Mutex<Vec<u8>>>) {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = socket.local_addr().unwrap().port();
    let received = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&received);
    thread::spawn(move || {
        for _ in 0..connections {
            let Ok((mut stream, _)) = socket.accept() else { return };
            if let Some(text) = greeting {
                let _ = stream.write_all(text.as_bytes());
            }
            stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut buffer = [0_u8; 256];
            while let Ok(n) = stream.read(&mut buffer) {
                if n == 0 {
                    break;
                }
                kept.lock().unwrap().extend_from_slice(&buffer[..n]);
            }
        }
    });
    (port, received)
}

fn probe(hosts: &[&str], port: u16, greeting_seconds: u32) -> azworkspace_core::port25_probe::Port25 {
    let script = port25_script_timed(hosts, port, greeting_seconds + 3, greeting_seconds).unwrap();
    parse_port25(&run_script(&script), &Limits::default())
}

#[test]
fn a_host_that_greets_is_read_and_nothing_is_sent_to_it() {
    if !tools() {
        return;
    }
    let (port, received) = listener(Some("220 mx.example ESMTP ready\r\n"), 1);
    let answer = probe(&["127.0.0.1"], port, 2);
    assert_eq!(answer.hosts, vec![("127.0.0.1".to_string(), HostResult::Greeted(220))]);
    assert_eq!(answer.verdict(), Port25Verdict::Open);
    thread::sleep(Duration::from_millis(300));
    assert!(received.lock().unwrap().is_empty(), "the probe wrote {:?} to the mail host", String::from_utf8_lossy(&received.lock().unwrap()));
}

#[test]
fn a_host_that_refuses_us_by_a_greeting_has_still_shown_the_way_is_open() {
    if !tools() {
        return;
    }
    let (port, _received) = listener(Some("554 5.7.1 go away\r\n"), 1);
    let answer = probe(&["127.0.0.1"], port, 2);
    assert_eq!(answer.hosts[0].1, HostResult::Greeted(554));
    assert_eq!(answer.verdict(), Port25Verdict::Open);
}

#[test]
fn a_closed_port_is_refused_and_two_of_them_are_shut() {
    if !tools() {
        return;
    }
    let answer = probe(&TWO_HOSTS, azul_testroom::CLOSED_PORT, 2);
    assert!(answer.hosts.iter().all(|(_, r)| *r == HostResult::Refused), "{answer:?}");
    assert_eq!(answer.verdict(), Port25Verdict::Shut);
}

#[test]
fn a_connection_that_opens_and_never_greets_is_silent() {
    if !tools() {
        return;
    }
    let (port, _received) = listener(None, 2);
    let answer = probe(&TWO_HOSTS, port, 1);
    assert!(answer.hosts.iter().all(|(_, r)| *r == HostResult::Silent), "{answer:?}");
    assert_eq!(answer.verdict(), Port25Verdict::Shut);
}

#[test]
fn a_name_that_does_not_resolve_is_no_answer_about_the_port() {
    if !tools() {
        return;
    }
    let answer = probe(&["no-such-host.invalid", "also-missing.invalid"], 25, 1);
    assert!(answer.hosts.iter().all(|(_, r)| *r == HostResult::NoName), "{answer:?}");
    assert_eq!(answer.verdict(), Port25Verdict::Unclear);
}

#[test]
fn one_host_that_greets_among_hosts_that_do_not_is_open() {
    if !tools() {
        return;
    }
    let (port, _received) = listener(Some("220 hi\r\n"), 3);
    let answer = probe(&["127.0.0.1", "no-such-host.invalid"], port, 2);
    assert_eq!(answer.verdict(), Port25Verdict::Open);
    assert_eq!(answer.hosts[1].1, HostResult::NoName);
}

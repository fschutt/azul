//! The relay simulator on its own (the dialogue, the codes) and the app's "Test the relay" look
//! against it: the script that runs on the server is run here with `sh`, `bash` and `timeout`, as
//! the server runs it. The simulator speaks no TLS, so the look runs in its plain mode.

#[path = "../../../scripts/ci/leave_out.rs"]
mod leave_out;

use leave_out::{leave_out, Needs};
use super::*;

use std::process::{Command, Stdio};

use azworkspace_core::{
    limits::Limits,
    mail_relay_probe::{explain_reply, parse_probe, probe_script, ProbeMode, RelayVerdict},
    stalwart_plan::Secret,
};

const USER: &str = "relay-user";
const PASS: &str = "very-s3cret-pw";

fn tools() -> bool {
    let missing: Vec<&str> = ["bash", "timeout", "base64"].into_iter().filter(|t| !Command::new("sh").arg("-c").arg(format!("command -v {t} >/dev/null")).status().is_ok_and(|s| s.success())).collect();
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

/// The look the app asks the server for, against `port` on the loopback.
fn look(port: u16, login: Option<(&str, &str)>) -> RelayVerdict {
    let secret = login.map(|(_, p)| Secret::new(p));
    let script = probe_script("127.0.0.1", port, ProbeMode::Plain, login.zip(secret.as_ref()).map(|((u, _), s)| (u, s))).unwrap();
    parse_probe(&run_script(&script), &Limits::default()).verdict(ProbeMode::Plain)
}

struct Client {
    reader: BufReader<TcpStream>,
    out: TcpStream,
}

impl Client {
    fn connect(sim: &SmtpRelaySim) -> (Client, String) {
        let stream = TcpStream::connect(sim.addr()).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut c = Client { reader: BufReader::new(stream.try_clone().unwrap()), out: stream };
        let greeting = c.reply();
        (c, greeting)
    }

    /// One whole reply (all its lines, joined by `\n`).
    fn reply(&mut self) -> String {
        let mut all = Vec::new();
        loop {
            let mut line = String::new();
            if self.reader.read_line(&mut line).unwrap() == 0 {
                break;
            }
            let line = line.trim_end().to_string();
            let last = line.len() < 4 || line.as_bytes()[3] == b' ';
            all.push(line);
            if last {
                break;
            }
        }
        all.join("\n")
    }

    fn send(&mut self, line: &str) -> String {
        self.out.write_all(format!("{line}\r\n").as_bytes()).unwrap();
        self.reply()
    }

    fn login(&mut self) -> String {
        self.send("EHLO client.test");
        self.send(&format!("AUTH PLAIN {}", STANDARD.encode(format!("\0{USER}\0{PASS}"))))
    }
}

#[test]
fn the_relay_greets_lists_what_it_offers_and_takes_a_login() {
    let sim = SmtpRelaySim::start(USER, PASS);
    let (mut c, greeting) = Client::connect(&sim);
    assert!(greeting.starts_with("220 "));
    let list = c.send("EHLO client.test");
    assert!(list.contains("250-STARTTLS") && list.contains("250-AUTH PLAIN LOGIN") && list.ends_with("250 8BITMIME"), "{list}");
    assert!(c.send(&format!("AUTH PLAIN {}", STANDARD.encode(format!("\0{USER}\0{PASS}")))).starts_with("235"));
    assert!(c.send("QUIT").starts_with("221"));
    assert_eq!(sim.logins(), vec![(USER.to_string(), true)]);
}

#[test]
fn the_list_can_leave_out_starttls_and_auth() {
    let sim = SmtpRelaySim::start(USER, PASS);
    sim.offer_starttls(false);
    sim.offer_auth(false);
    let (mut c, _) = Client::connect(&sim);
    let list = c.send("EHLO client.test");
    assert!(!list.contains("STARTTLS") && !list.contains("AUTH"), "{list}");
}

#[test]
fn a_wrong_password_is_535_a_busy_login_is_454_and_login_works_in_both_forms() {
    let sim = SmtpRelaySim::start(USER, PASS);
    let (mut c, _) = Client::connect(&sim);
    c.send("EHLO client.test");
    assert!(c.send(&format!("AUTH PLAIN {}", STANDARD.encode(format!("\0{USER}\0wrong")))).starts_with("535"));
    // the continuation form of PLAIN, and LOGIN
    assert!(c.send("AUTH PLAIN").starts_with("334"));
    assert!(c.send(&STANDARD.encode(format!("\0{USER}\0{PASS}"))).starts_with("235"));
    let (mut d, _) = Client::connect(&sim);
    d.send("EHLO client.test");
    assert!(d.send("AUTH LOGIN").starts_with("334 VXNlcm5hbWU6"));
    assert!(d.send(&STANDARD.encode(USER)).starts_with("334 UGFzc3dvcmQ6"));
    assert!(d.send(&STANDARD.encode(PASS)).starts_with("235"));
    sim.auth_busy(true);
    let (mut e, _) = Client::connect(&sim);
    assert!(e.login().starts_with("454"));
    assert_eq!(sim.logins().iter().filter(|(_, ok)| *ok).count(), 2);
}

#[test]
fn a_mail_needs_the_login_first_and_a_message_is_taken_after_it() {
    let sim = SmtpRelaySim::start(USER, PASS);
    let (mut c, _) = Client::connect(&sim);
    c.send("EHLO client.test");
    assert!(c.send("MAIL FROM:<a@example.org>").starts_with("530"), "no mail before the login");
    assert!(!sim.saw_mail());
    assert!(c.login().starts_with("235"));
    assert!(c.send("RCPT TO:<b@example.net>").starts_with("503"), "MAIL comes first");
    assert!(c.send("MAIL FROM:<a@example.org>").starts_with("250"));
    assert!(c.send("RCPT TO:<b@example.net>").starts_with("250"));
    assert!(c.send("DATA").starts_with("354"));
    c.out.write_all(b"Subject: x\r\n\r\nhello\r\n.\r\n").unwrap();
    assert!(c.reply().starts_with("250"));
    let events = sim.events();
    assert!(events.contains(&Event::MailFrom("<a@example.org>".to_string())));
    assert!(events.contains(&Event::RcptTo("<b@example.net>".to_string(), 250)));
    assert!(events.iter().any(|e| matches!(e, Event::Data(n) if *n > 10)));
    assert!(sim.saw_mail());
}

#[test]
fn a_deferral_at_the_recipient_is_explained_as_a_delay_and_a_refusal_by_what_it_says() {
    let sim = SmtpRelaySim::start(USER, PASS);
    sim.recipients(Rcpt::Defer(451, "4.7.1 Try again later, the sender is being throttled".to_string()));
    let (mut c, _) = Client::connect(&sim);
    c.login();
    c.send("MAIL FROM:<a@example.org>");
    let answer = c.send("RCPT TO:<b@example.net>");
    assert!(answer.starts_with("451"), "{answer}");
    let (code, text) = (answer[..3].parse::<u16>().unwrap(), &answer[4..]);
    assert_eq!(explain_reply(code, text).key, "azworkspace-relay-reply-delay");
    assert!(sim.events().contains(&Event::RcptTo("<b@example.net>".to_string(), 451)));
    sim.recipients(Rcpt::Refuse(554, "5.7.1 Sender address is not verified".to_string()));
    let (mut d, _) = Client::connect(&sim);
    d.login();
    d.send("MAIL FROM:<a@example.org>");
    let refused = d.send("RCPT TO:<b@example.net>");
    assert_eq!(explain_reply(refused[..3].parse().unwrap(), &refused[4..]).key, "azworkspace-relay-reply-sender");
    // a wrong login answer from the same relay maps to the login words
    let (mut e, _) = Client::connect(&sim);
    e.send("EHLO client.test");
    let bad = e.send(&format!("AUTH PLAIN {}", STANDARD.encode(format!("\0{USER}\0wrong"))));
    assert_eq!(explain_reply(bad[..3].parse().unwrap(), &bad[4..]).key, "azworkspace-relay-reply-login");
}

#[test]
fn starttls_is_advertised_but_this_relay_has_no_tls_to_start() {
    let sim = SmtpRelaySim::start(USER, PASS);
    let (mut c, _) = Client::connect(&sim);
    c.send("EHLO client.test");
    assert!(c.send("STARTTLS").starts_with("454"));
}

#[test]
fn the_look_with_the_right_login_is_ready_and_no_mail_is_started() {
    if !tools() {
        return;
    }
    let sim = SmtpRelaySim::start(USER, PASS);
    assert_eq!(look(sim.port(), Some((USER, PASS))), RelayVerdict::Ready);
    assert_eq!(sim.logins(), vec![(USER.to_string(), true)]);
    assert!(!sim.saw_mail(), "a look sends no mail");
    let events = sim.events();
    assert_eq!(events.first(), Some(&Event::Connected));
    assert!(events.contains(&Event::Ehlo("azlin-probe".to_string())) && events.last() == Some(&Event::Quit));
}

#[test]
fn the_look_with_a_wrong_password_says_so_and_the_password_is_not_kept() {
    if !tools() {
        return;
    }
    let sim = SmtpRelaySim::start(USER, PASS);
    assert_eq!(look(sim.port(), Some((USER, "not-the-password"))), RelayVerdict::WrongPassword);
    assert_eq!(sim.logins(), vec![(USER.to_string(), false)]);
    assert!(!format!("{:?}", sim.events()).contains("not-the-password"));
}

#[test]
fn the_look_at_a_busy_login_is_try_later_and_at_a_relay_with_no_login_is_no_login() {
    if !tools() {
        return;
    }
    let sim = SmtpRelaySim::start(USER, PASS);
    sim.auth_busy(true);
    assert_eq!(look(sim.port(), Some((USER, PASS))), RelayVerdict::TryLater);
    sim.auth_busy(false);
    sim.offer_auth(false);
    assert_eq!(look(sim.port(), Some((USER, PASS))), RelayVerdict::NoLogin);
    // only the busy attempt reached the relay; a relay that offers no login is never asked for one
    assert_eq!(sim.logins(), vec![(USER.to_string(), false)]);
}

#[test]
fn the_look_without_a_login_asks_only_what_the_relay_offers() {
    if !tools() {
        return;
    }
    let sim = SmtpRelaySim::start(USER, PASS);
    assert_eq!(look(sim.port(), None), RelayVerdict::Ready);
    assert!(sim.logins().is_empty());
}

#[test]
fn a_busy_or_unwilling_greeting_and_a_closed_port_each_have_their_verdict() {
    if !tools() {
        return;
    }
    let sim = SmtpRelaySim::start(USER, PASS);
    sim.greeting(421);
    assert_eq!(look(sim.port(), Some((USER, PASS))), RelayVerdict::TryLater);
    sim.greeting(554);
    assert_eq!(look(sim.port(), Some((USER, PASS))), RelayVerdict::NotSmtp);
    assert!(sim.logins().is_empty(), "no login is sent to a relay that did not greet");
    let closed = SmtpRelaySim::closed_port();
    assert_eq!(look(closed.port(), Some((USER, PASS))), RelayVerdict::PortBlocked);
}

#[cfg(target_os = "linux")]
#[test]
fn the_secret_is_in_no_process_list_while_the_look_runs() {
    if !tools() {
        return;
    }
    let sim = SmtpRelaySim::start(USER, PASS);
    sim.banner_delay_ms(1500);
    let script = probe_script("127.0.0.1", sim.port(), ProbeMode::Plain, Some((USER, &Secret::new(PASS)))).unwrap();
    let mut child = Command::new("sh").arg("-s").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let (mut running, mut leaked) = (0, 0);
    for entry in std::fs::read_dir("/proc").unwrap().flatten() {
        let Ok(cmd) = std::fs::read(entry.path().join("cmdline")) else { continue };
        let has = |needle: &[u8]| cmd.windows(needle.len()).any(|w| w == needle);
        if has(b"timeout") && has(b"bash") {
            running += 1;
        }
        if has(PASS.as_bytes()) || has(USER.as_bytes()) && has(b"AUTH") {
            leaked += 1;
        }
    }
    assert!(running >= 1, "the look was not running when the process list was read");
    assert_eq!(leaked, 0, "the secret is in the text of the script, not in a command line");
    let out = String::from_utf8_lossy(&child.wait_with_output().unwrap().stdout).into_owned();
    assert!(out.contains("AZ-RELAY=auth=ok"), "{out}");
}

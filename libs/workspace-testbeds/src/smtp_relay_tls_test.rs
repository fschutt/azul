//! The relay simulator with TLS: STARTTLS and TLS from the first byte are done for real, a login waits
//! for the handshake, a client that refuses the certificate never reaches the login, and the app's
//! "Test the relay" look (the script that runs on the server, with `openssl s_client`) reads the
//! verdict it should for each of these. The look runs here with `bash`, `timeout`, `base64` and
//! `openssl`, as the server runs it; `SSL_CERT_FILE` names the authority the look trusts.

#[path = "../../../scripts/ci/leave_out.rs"]
mod leave_out;

use leave_out::{leave_out, Needs};
use super::*;

use std::{
    net::{IpAddr, Ipv4Addr},
    path::Path,
    process::{Command, Stdio},
};

use azul_storage::testing::TempDir;
use azworkspace_core::{
    limits::Limits,
    mail_relay_probe::{parse_probe, probe_script, ProbeMode, RelayVerdict},
    stalwart_plan::Secret,
};
use rustls::{pki_types::ServerName, ClientConfig, ClientConnection};

use crate::test_cert::{client_config_trusting_nobody, TestPki};

const USER: &str = "relay-user";
const PASS: &str = "very-s3cret-pw";

/// The client side of a connection: in the clear, or inside TLS.
enum Side {
    Plain(TcpStream),
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
}

impl Read for Side {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Side::Plain(stream) => stream.read(buf),
            Side::Tls(stream) => stream.read(buf),
        }
    }
}

impl Write for Side {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Side::Plain(stream) => stream.write(buf),
            Side::Tls(stream) => stream.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Side::Plain(stream) => stream.flush(),
            Side::Tls(stream) => stream.flush(),
        }
    }
}

struct Client {
    reader: BufReader<Side>,
}

fn loopback() -> ServerName<'static> {
    ServerName::from(IpAddr::V4(Ipv4Addr::LOCALHOST))
}

impl Client {
    fn connect(sim: &SmtpRelaySim) -> (Client, String) {
        let stream = TcpStream::connect(sim.addr()).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut client = Client { reader: BufReader::new(Side::Plain(stream)) };
        let greeting = client.reply();
        (client, greeting)
    }

    /// TLS from the first byte: the greeting is read through the handshake.
    fn connect_tls(sim: &SmtpRelaySim, config: Arc<ClientConfig>) -> (Client, String) {
        let stream = TcpStream::connect(sim.addr()).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let connection = ClientConnection::new(config, loopback()).unwrap();
        let mut client = Client { reader: BufReader::new(Side::Tls(Box::new(StreamOwned::new(connection, stream)))) };
        let greeting = client.reply();
        (client, greeting)
    }

    /// One whole reply (all its lines, joined by `\n`); empty at the end of the stream or on an error.
    fn reply(&mut self) -> String {
        let mut all = Vec::new();
        loop {
            let mut line = String::new();
            if !matches!(self.reader.read_line(&mut line), Ok(n) if n > 0) {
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

    fn send(&mut self, text: &str) -> std::io::Result<()> {
        let out = self.reader.get_mut();
        out.write_all(format!("{text}\r\n").as_bytes())?;
        out.flush()
    }

    fn say(&mut self, text: &str) -> String {
        self.send(text).unwrap();
        self.reply()
    }

    /// The same connection inside TLS, after the relay said `220` to STARTTLS.
    fn upgrade(self, config: Arc<ClientConfig>) -> Client {
        let Side::Plain(stream) = self.reader.into_inner() else { panic!("already inside TLS") };
        let connection = ClientConnection::new(config, loopback()).unwrap();
        Client { reader: BufReader::new(Side::Tls(Box::new(StreamOwned::new(connection, stream)))) }
    }
}

/// The events of `sim` once they have stopped growing (the relay's thread is not ours).
fn settled(sim: &SmtpRelaySim) -> Vec<Event> {
    let mut last = sim.events();
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(100));
        let now = sim.events();
        if now == last {
            return now;
        }
        last = now;
    }
    last
}

fn plain_token() -> String {
    STANDARD.encode(format!("\0{USER}\0{PASS}"))
}

#[test]
fn starttls_is_done_for_real_the_login_waits_for_it_and_the_dialogue_starts_again() {
    let pki = TestPki::new(&["127.0.0.1"]).expect("certificates");
    let sim = SmtpRelaySim::start(USER, PASS);
    sim.enable_tls(pki.server_config().expect("the server config"));
    let (mut client, greeting) = Client::connect(&sim);
    assert!(greeting.starts_with("220"), "{greeting}");
    let before = client.say("EHLO test.example");
    assert!(before.contains("STARTTLS") && !before.contains("AUTH"), "the login is not offered in the clear: {before}");
    assert!(client.say(&format!("AUTH PLAIN {}", plain_token())).starts_with("530"), "a login before the handshake is refused");
    assert!(client.say("STARTTLS").starts_with("220"));
    let mut client = client.upgrade(pki.client_config().expect("the client config"));
    let after = client.say("EHLO test.example");
    assert!(after.contains("AUTH") && !after.contains("STARTTLS"), "inside TLS the list names the login and no STARTTLS: {after}");
    assert!(client.say("MAIL FROM:<a@example.org>").starts_with("530"), "the login of the first part is forgotten, and a mail needs one");
    assert!(client.say(&format!("AUTH PLAIN {}", plain_token())).starts_with("235"));
    assert!(client.say("MAIL FROM:<a@example.org>").starts_with("250"));
    assert!(client.say("RCPT TO:<b@example.net>").starts_with("250"));
    assert!(client.say("DATA").starts_with("354"));
    assert!(client.say("Subject: x\r\n\r\nhello\r\n.").starts_with("250"));
    assert!(client.say("QUIT").starts_with("221"));
    let events = settled(&sim);
    let names: Vec<&str> = events
        .iter()
        .map(|e| match e {
            Event::Connected => "connected",
            Event::Ehlo(_) => "ehlo",
            Event::StartTls => "starttls",
            Event::TlsEstablished => "tls",
            Event::Auth { ok: true, .. } => "auth-ok",
            Event::Auth { ok: false, .. } => "auth-bad",
            Event::MailFrom(_) => "mail",
            Event::RcptTo(..) => "rcpt",
            Event::Data(_) => "data",
            Event::Quit => "quit",
        })
        .collect();
    assert_eq!(names, ["connected", "ehlo", "starttls", "tls", "ehlo", "auth-ok", "mail", "rcpt", "data", "quit"], "{events:?}");
}

#[test]
fn a_client_that_refuses_the_certificate_never_reaches_the_login_or_the_mail() {
    let pki = TestPki::new(&["127.0.0.1"]).expect("certificates");
    let sim = SmtpRelaySim::start(USER, PASS);
    sim.enable_tls(pki.server_config().expect("the server config"));
    let (mut client, _) = Client::connect(&sim);
    client.say("EHLO test.example");
    assert!(client.say("STARTTLS").starts_with("220"));
    let mut client = client.upgrade(client_config_trusting_nobody().expect("a client"));
    let failed = client.send("EHLO again.example");
    let answer = if failed.is_ok() { client.reply() } else { String::new() };
    assert!(answer.is_empty(), "the handshake ended in an error, so nothing was answered: {answer:?}");
    let events = settled(&sim);
    assert!(events.contains(&Event::StartTls), "{events:?}");
    assert!(!events.contains(&Event::TlsEstablished), "{events:?}");
    assert!(sim.logins().is_empty() && !sim.saw_mail(), "{events:?}");
}

#[test]
fn tls_from_the_first_byte_greets_inside_the_handshake() {
    let pki = TestPki::new(&["127.0.0.1"]).expect("certificates");
    let sim = SmtpRelaySim::start(USER, PASS);
    sim.enable_tls(pki.server_config().expect("the server config"));
    sim.implicit_tls(true);
    let (mut client, greeting) = Client::connect_tls(&sim, pki.client_config().expect("the client config"));
    assert!(greeting.starts_with("220"), "{greeting}");
    let list = client.say("EHLO test.example");
    assert!(list.contains("AUTH") && !list.contains("STARTTLS"), "{list}");
    assert!(client.say(&format!("AUTH PLAIN {}", plain_token())).starts_with("235"));
    let events = settled(&sim);
    assert_eq!(events[..2], [Event::Connected, Event::TlsEstablished], "{events:?}");
    // a client that does not speak TLS gets no SMTP answer: the relay may close the connection or send
    // an alert of the TLS layer first, and which one comes first is a matter of timing
    let (mut stranger, greeting) = Client::connect(&sim);
    assert!(!greeting.starts_with("220"), "{greeting:?}");
    let answer = if stranger.send("EHLO test.example").is_err() { String::new() } else { stranger.reply() };
    assert!(!answer.starts_with('2') && !answer.contains("test.example"), "{answer:?}");
}

// ---- the app's look at the relay, over TLS ----
//
// Read from the real thing: the look is the script of `mail_relay_probe`, run with `sh -s` as the SSH
// session runs it, against `openssl s_client` of OpenSSL 3.0.2 (ubuntu-22.04 of the CI runner). That
// program prints no greeting of a relay in STARTTLS mode, shows the certificate check as
// `Verification: OK` and `Verify return code: 0 (ok)`, and sends STARTTLS even to a relay that does
// not list it. The script reads the greeting and the list itself, in the clear, before it asks for TLS.

fn tools() -> bool {
    let missing: Vec<&str> = ["bash", "timeout", "base64", "openssl"].into_iter().filter(|t| !Command::new("sh").arg("-c").arg(format!("command -v {t} >/dev/null")).status().is_ok_and(|s| s.success())).collect();
    if !missing.is_empty() {
        leave_out(Needs::ServerTools, &missing.join(" "));
    }
    missing.is_empty()
}

/// What the look said: the verdict and the lines of the script that it was read from.
struct Looked {
    verdict: RelayVerdict,
    lines: String,
}

/// Runs the look the way the server does (the script on the standard input of `sh`), with the
/// authorities of `trusted` in the file `SSL_CERT_FILE`.
fn look_at(host: &str, port: u16, mode: ProbeMode, password: &str, trusted: &Path) -> Looked {
    let secret = Secret::new(password);
    let script = probe_script(host, port, mode, Some((USER, &secret))).unwrap();
    let mut child = Command::new("sh")
        .arg("-s")
        .env("SSL_CERT_FILE", trusted)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
    let out = String::from_utf8_lossy(&child.wait_with_output().unwrap().stdout).into_owned();
    Looked { verdict: parse_probe(&out, &Limits::default()).verdict(mode), lines: out }
}

fn look(port: u16, mode: ProbeMode, password: &str, trusted: &Path) -> Looked {
    look_at("127.0.0.1", port, mode, password, trusted)
}

fn says(looked: &Looked, want: RelayVerdict) {
    assert_eq!(looked.verdict, want, "the script said:\n{}", looked.lines);
}

/// A file with the authority in it, which `SSL_CERT_FILE` can name.
fn trusting(dir: &TempDir, pki: &TestPki) -> std::path::PathBuf {
    let trusted = dir.path().join("trusted.pem");
    std::fs::write(&trusted, &pki.ca_pem).unwrap();
    trusted
}

#[test]
fn the_look_over_starttls_says_ready_for_a_trusted_certificate_and_a_right_login() {
    if !tools() {
        return;
    }
    let pki = TestPki::new(&["127.0.0.1"]).expect("certificates");
    let dir = TempDir::new("relay-tls-look");
    let trusted = trusting(&dir, &pki);
    let sim = SmtpRelaySim::start(USER, PASS);
    sim.enable_tls(pki.server_config().expect("the server config"));
    let ready = look(sim.port(), ProbeMode::Starttls, PASS, &trusted);
    says(&ready, RelayVerdict::Ready);
    for line in ["AZ-RELAY=banner=220", "AZ-RELAY=starttls=offered", "AZ-RELAY=tls=ok", "AZ-RELAY=code=235", "AZ-RELAY=auth=ok"] {
        assert!(ready.lines.lines().any(|l| l == line), "{line} is missing:\n{}", ready.lines);
    }
    says(&look(sim.port(), ProbeMode::Starttls, "not-the-password", &trusted), RelayVerdict::WrongPassword);
    assert!(!sim.saw_mail(), "a look sends no mail");
    sim.implicit_tls(true);
    let ready = look(sim.port(), ProbeMode::Implicit, PASS, &trusted);
    says(&ready, RelayVerdict::Ready);
    assert!(ready.lines.lines().any(|l| l == "AZ-RELAY=banner=220"), "the greeting is read over TLS:\n{}", ready.lines);
    says(&look(sim.port(), ProbeMode::Implicit, "not-the-password", &trusted), RelayVerdict::WrongPassword);
    assert!(!sim.saw_mail(), "a look sends no mail");
}

#[test]
fn the_look_refuses_a_certificate_that_is_not_trusted_and_never_tries_the_login() {
    if !tools() {
        return;
    }
    let pki = TestPki::new(&["127.0.0.1"]).expect("certificates");
    let dir = TempDir::new("relay-tls-untrusted");
    // a file that holds no authority at all, so that nothing the relay shows is trusted
    let nothing = dir.path().join("nothing.pem");
    std::fs::write(&nothing, "").unwrap();
    let sim = SmtpRelaySim::start(USER, PASS);
    sim.enable_tls(pki.server_config().expect("the server config"));
    says(&look(sim.port(), ProbeMode::Starttls, PASS, &nothing), RelayVerdict::TlsFailed);
    sim.implicit_tls(true);
    says(&look(sim.port(), ProbeMode::Implicit, PASS, &nothing), RelayVerdict::TlsFailed);
    let events = settled(&sim);
    assert!(sim.logins().is_empty(), "the secret did not leave: {events:?}");
    assert!(!sim.saw_mail());
}

#[test]
fn the_look_refuses_a_certificate_that_was_made_for_another_name() {
    if !tools() {
        return;
    }
    let dir = TempDir::new("relay-tls-names");
    // the authority is trusted, the certificate is for a name that is not the one that was asked for
    let elsewhere = TestPki::new(&["mail.example.org"]).expect("certificates");
    let trusted = trusting(&dir, &elsewhere);
    let sim = SmtpRelaySim::start(USER, PASS);
    sim.enable_tls(elsewhere.server_config().expect("the server config"));
    says(&look(sim.port(), ProbeMode::Starttls, PASS, &trusted), RelayVerdict::TlsFailed);
    sim.implicit_tls(true);
    says(&look(sim.port(), ProbeMode::Implicit, PASS, &trusted), RelayVerdict::TlsFailed);
    assert!(sim.logins().is_empty(), "the secret did not leave: {:?}", settled(&sim));
    // the same authority, a certificate for the name that is asked for: a word and an address
    let right = TestPki::new(&["localhost", "127.0.0.1"]).expect("certificates");
    let trusted = trusting(&dir, &right);
    let sim = SmtpRelaySim::start(USER, PASS);
    sim.enable_tls(right.server_config().expect("the server config"));
    says(&look_at("localhost", sim.port(), ProbeMode::Starttls, PASS, &trusted), RelayVerdict::Ready);
    says(&look_at("127.0.0.1", sim.port(), ProbeMode::Starttls, PASS, &trusted), RelayVerdict::Ready);
    // a certificate for the address only does not hold for the word
    let address_only = TestPki::new(&["127.0.0.1"]).expect("certificates");
    let trusted = trusting(&dir, &address_only);
    let sim = SmtpRelaySim::start(USER, PASS);
    sim.enable_tls(address_only.server_config().expect("the server config"));
    says(&look_at("localhost", sim.port(), ProbeMode::Starttls, PASS, &trusted), RelayVerdict::TlsFailed);
    assert!(sim.logins().is_empty(), "the secret did not leave: {:?}", settled(&sim));
}

#[test]
fn the_look_over_starttls_says_so_when_the_relay_offers_no_protection_or_nothing_listens() {
    if !tools() {
        return;
    }
    let pki = TestPki::new(&["127.0.0.1"]).expect("certificates");
    let dir = TempDir::new("relay-tls-nothing-offered");
    let trusted = trusting(&dir, &pki);
    let sim = SmtpRelaySim::start(USER, PASS);
    sim.enable_tls(pki.server_config().expect("the server config"));
    sim.offer_starttls(false);
    let no_tls = look(sim.port(), ProbeMode::Starttls, PASS, &trusted);
    says(&no_tls, RelayVerdict::NoTls);
    assert!(no_tls.lines.lines().any(|l| l == "AZ-RELAY=starttls=not-offered"), "{}", no_tls.lines);
    assert!(sim.logins().is_empty(), "the secret was not sent in the clear: {:?}", settled(&sim));
    assert!(!settled(&sim).contains(&Event::StartTls), "the look did not ask for TLS of a relay that does not offer it");
    // a relay with no TLS at all, on the plain simulator: it lists a login in the clear, which is not used
    let plain = SmtpRelaySim::start(USER, PASS);
    plain.offer_starttls(false);
    says(&look(plain.port(), ProbeMode::Starttls, PASS, &trusted), RelayVerdict::NoTls);
    assert!(plain.logins().is_empty());
    let closed = SmtpRelaySim::closed_port().port();
    says(&look(closed, ProbeMode::Starttls, PASS, &trusted), RelayVerdict::PortBlocked);
    says(&look(closed, ProbeMode::Implicit, PASS, &trusted), RelayVerdict::PortBlocked);
}

#[test]
fn a_relay_that_lists_starttls_and_then_refuses_it_is_a_failed_handshake_and_nothing_is_sent() {
    if !tools() {
        return;
    }
    let pki = TestPki::new(&["127.0.0.1"]).expect("certificates");
    let dir = TempDir::new("relay-tls-refuses");
    let trusted = trusting(&dir, &pki);
    // no TLS configured, but the list names STARTTLS: the command gets `454 TLS not available`
    let sim = SmtpRelaySim::start(USER, PASS);
    sim.offer_starttls(true);
    says(&look(sim.port(), ProbeMode::Starttls, PASS, &trusted), RelayVerdict::TlsFailed);
    assert!(sim.logins().is_empty(), "the secret was not sent in the clear: {:?}", settled(&sim));
    assert!(!sim.saw_mail());
}

#[test]
fn a_relay_that_does_not_list_starttls_refuses_the_command_too() {
    let pki = TestPki::new(&["127.0.0.1"]).expect("certificates");
    let sim = SmtpRelaySim::start(USER, PASS);
    sim.enable_tls(pki.server_config().expect("the server config"));
    sim.offer_starttls(false);
    let (mut client, greeting) = Client::connect(&sim);
    assert!(greeting.starts_with("220"), "{greeting}");
    let list = client.say("EHLO test.example");
    assert!(!list.contains("STARTTLS") && !list.contains("AUTH"), "{list}");
    assert!(client.say("STARTTLS").starts_with("502"), "a relay that did not list it does not start it");
    assert!(!settled(&sim).contains(&Event::StartTls));
}

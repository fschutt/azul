//! One look at the reputation of a mail server: what it asks, what it asks from where, and what it
//! says when the server cannot be asked. The server is a stand-in that writes the scripts down.

use std::{path::PathBuf, sync::Mutex};

use super::*;
use crate::{
    dns::{Kind, StaticDns},
    rep_dmarc_server::{BEGIN, END},
    rep_dnsbl::BlStatus,
    ssh::{HostKey, Output},
    words::Outcome,
};

const IP: &str = "203.0.113.7";
const DOMAIN: &str = "example.org";

/// What the stand-in does with the script.
enum Mood {
    /// Answers every list with nothing, counts some mail, and has no DMARC report.
    Quiet,
    /// The server cannot be reached.
    Down,
    /// The script ends with an error.
    Exit(i32),
    /// Like Quiet, but the tool of the reports failed.
    NoReports,
    /// Like Quiet, with one DMARC report of the domain.
    OneReport,
}

struct Server {
    mood: Mood,
    scripts: Mutex<Vec<String>>,
}

impl Server {
    fn new(mood: Mood) -> Server {
        Server { mood, scripts: Mutex::new(Vec::new()) }
    }

    fn scripts(&self) -> Vec<String> {
        self.scripts.lock().expect("the list").clone()
    }
}

fn report() -> String {
    format!(
        r#"{{"version":1.0,"orgName":"google.com","email":"noreply@google.com","reportId":"r1","dateRangeStart":"2026-12-08T00:00:00Z","dateRangeEnd":"2026-12-08T23:59:59Z","policyDomain":"{DOMAIN}","policyAdkim":"relaxed","policyAspf":"relaxed","policyDisposition":"none","records":[{{"sourceIp":"{IP}","count":10,"evaluatedDisposition":"none","evaluatedDkim":"pass","evaluatedSpf":"pass"}}]}}"#
    )
}

impl SshTransport for Server {
    fn scan_host_key(&self, host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-unreachable").arg("host", host))
    }

    fn run(&self, target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        self.scripts.lock().expect("the list").push(script.to_string());
        match self.mood {
            Mood::Down => return Err(Words::new("azworkspace-ssh-unreachable").arg("host", &target.host)),
            Mood::Exit(code) => return Ok(Output { code, ..Output::default() }),
            Mood::Quiet | Mood::NoReports | Mood::OneReport => {}
        }
        let mut text = String::new();
        for line in script.lines().filter_map(|l| l.strip_prefix("look ")) {
            let id = line.split(' ').next().unwrap_or_default().trim_matches('\'');
            text.push_str(&format!("AZ-DNSBL={id}={}\n", if id.ends_with("-test") { "127.0.0.2" } else { "" }));
        }
        text.push_str("AZ-DELIVERY=120 6 5 2\n");
        match self.mood {
            Mood::NoReports => text.push_str("AZ-DMARC-QUERY=failed\n"),
            Mood::OneReport => text.push_str(&format!("AZ-DMARC-QUERY=ok\n{BEGIN}\n{}\n\n{END}\n", report())),
            _ => text.push_str("AZ-DMARC-QUERY=ok\n"),
        }
        Ok(Output { stdout: text, ..Output::default() })
    }
}

fn target() -> Target {
    Target { host: IP.to_string(), port: 22, user: "root".to_string(), key_path: PathBuf::from("/keys/mail.key"), known_hosts: PathBuf::from("/keys/known_hosts") }
}

fn dns() -> StaticDns {
    StaticDns::new().with("7.113.0.203.in-addr.arpa", Kind::Ptr, &["mail.example.org."]).with("mail.example.org", Kind::A, &[IP])
}

fn limits() -> Limits {
    Limits::default()
}

fn found(server: &Server, dns: &StaticDns, ip: Option<&str>, relay: bool) -> Found {
    look(server, dns, &target(), DOMAIN, ip.map(str::to_string), relay, &limits())
}

#[test]
fn a_look_asks_the_server_once_for_the_lists_the_mail_and_the_reports() {
    let server = Server::new(Mood::Quiet);
    let seen = found(&server, &dns(), Some(IP), false);
    let scripts = server.scripts();
    assert_eq!(scripts.len(), 1, "one call");
    for needle in ["AZ-DNSBL=", "AZ-DELIVERY=", "AZ-DMARC-QUERY"] {
        assert!(scripts[0].contains(needle), "{needle}");
    }
    assert_eq!(seen.ip.as_deref(), Some(IP));
    assert_eq!(seen.rdns, Some(Rdns::Confirmed("mail.example.org".to_string())));
    assert_eq!(seen.lists.len(), DNSBLS.len());
    assert!(seen.lists.iter().all(|l| l.status == BlStatus::Clear), "{:?}", seen.lists);
    assert_eq!(seen.delivery, Some(Delivery { delivered: 120, plain: 6, deferred: 5, bounced: 2 }));
    assert_eq!(seen.dmarc.as_ref().map(|r| (r.asked, r.reports.len())), Some((true, 0)));
    assert_eq!(seen.server, None);
}

#[test]
fn with_a_relay_the_reverse_name_is_not_asked_and_only_the_lists_about_the_domain_are() {
    let server = Server::new(Mood::Quiet);
    let seen = found(&server, &dns(), Some(IP), true);
    assert_eq!(seen.rdns, None);
    assert!(!seen.lists.is_empty());
    assert!(seen.lists.iter().all(|l| l.target == rep_dnsbl::Target::Domain), "{:?}", seen.lists);
    assert!(lists_for(true).iter().all(|l| l.target == rep_dnsbl::Target::Domain));
    assert_eq!(lists_for(false).len(), DNSBLS.len());
    assert!(lists_for(true).len() < DNSBLS.len());
}

#[test]
fn a_server_that_cannot_be_reached_leaves_the_lists_empty_and_says_why() {
    let server = Server::new(Mood::Down);
    let seen = found(&server, &dns(), Some(IP), false);
    assert_eq!(seen.server.as_ref().map(|w| w.key.as_str()), Some("azworkspace-ssh-unreachable"));
    assert!(seen.lists.is_empty());
    assert_eq!(seen.delivery, None);
    assert_eq!(seen.dmarc, None);
    assert_eq!(seen.rdns, Some(Rdns::Confirmed("mail.example.org".to_string())), "the reverse name does not need the server");
}

#[test]
fn a_script_that_ends_with_an_error_is_told_in_words_and_nothing_is_made_up() {
    let server = Server::new(Mood::Exit(2));
    let seen = found(&server, &dns(), Some(IP), false);
    assert_eq!(seen.server.as_ref().map(|w| w.key.as_str()), Some("azworkspace-rep-look-failed"));
    assert!(seen.lists.is_empty() && seen.delivery.is_none() && seen.dmarc.is_none());
}

#[test]
fn a_tool_for_the_reports_that_fails_leaves_the_rest_of_the_look_alone() {
    let server = Server::new(Mood::NoReports);
    let seen = found(&server, &dns(), Some(IP), false);
    assert_eq!(seen.dmarc, None, "nothing is said about the reports, not even none yet");
    assert_eq!(seen.lists.len(), DNSBLS.len());
    assert!(seen.delivery.is_some());
    assert_eq!(seen.server, None);
}

#[test]
fn a_report_of_the_domain_that_the_server_has_read_is_in_the_look() {
    let server = Server::new(Mood::OneReport);
    let seen = found(&server, &dns(), Some(IP), false);
    let read = seen.dmarc.expect("the reports were asked for");
    assert!(read.asked);
    assert_eq!(read.reports.len(), 1);
    assert_eq!(read.unreadable, 0);
}

#[test]
fn a_server_with_no_address_has_no_reverse_name_and_the_domain_is_still_looked_at() {
    let server = Server::new(Mood::Quiet);
    let seen = found(&server, &dns(), None, false);
    assert_eq!(seen.ip, None);
    assert_eq!(seen.rdns, None);
    assert_eq!(server.scripts().len(), 1);
    assert!(seen.delivery.is_some());
    assert_eq!(seen.dmarc.as_ref().map(|r| r.asked), Some(true));
}

#[test]
fn the_look_holds_no_secret_in_its_script() {
    let server = Server::new(Mood::Quiet);
    let _ = found(&server, &dns(), Some(IP), false);
    for script in server.scripts() {
        for text in ["STALWART_PASSWORD=", "secret", "token", "--password", "--secret"] {
            assert!(!script.to_ascii_lowercase().contains(&text.to_ascii_lowercase()), "{text}");
        }
    }
}

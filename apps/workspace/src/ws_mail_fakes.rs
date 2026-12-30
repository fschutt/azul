//! The stand-ins of the Sending tab for a sample run, the scenes and the tests: what the server
//! says about port 25 and a relay, and what the support APIs of Linode, Vultr and
//! OVHcloud answer to a ticket. Nothing here reaches a real provider or a real relay.

use azul_storage::transport::{HttpCall, HttpReply};
use azworkspace_core::{
    dns::{Kind, StaticDns},
    server_orders::{
        watch::{Deliveries, DnsName, Knock, Reports, Reputation, Sender},
        Seen,
    },
};

/// What the sample server says about outgoing port 25.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Port25Sample {
    /// Every host greeted: the port is open.
    Open,
    /// No host answered: the provider keeps the port shut.
    #[default]
    Shut,
    /// One host did not resolve and one answered: not enough to tell.
    Unclear,
    /// The server cannot be reached: the look has no answer at all.
    Down,
}

/// What `hosts` mail servers do when the sample server calls them. `None`: the server is down.
pub(crate) fn knocked(sample: Port25Sample, hosts: usize) -> Option<Vec<Knock>> {
    let one = |at: usize| match sample {
        Port25Sample::Open => Some(Knock::Greeted { code: 220 }),
        Port25Sample::Shut => Some(if at % 2 == 0 { Knock::TimedOut } else { Knock::Refused }),
        Port25Sample::Unclear => Some(if at == 0 { Knock::TimedOut } else { Knock::NoName }),
        Port25Sample::Down => None,
    };
    (0..hosts).map(one).collect()
}

/// What the sample server says about the look at a relay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum RelaySample {
    /// The relay answers, protects the connection and accepts the login.
    #[default]
    Ready,
    /// The server cannot connect: the port is shut.
    Blocked,
    /// The relay refuses the login.
    WrongPassword,
    /// The relay does not offer to protect the connection.
    NoTls,
    /// The server cannot be reached: the look has no answer at all.
    Down,
}

/// The answer of the look at a relay, or `None` when `script` is not that look or the server is down.
pub(crate) fn relay_look_answer(sample: RelaySample, script: &str) -> Option<String> {
    if !script.contains("AZPROBE") {
        return None;
    }
    let lines: &[&str] = match sample {
        RelaySample::Ready => &["started", "connect=ok", "banner=220", "starttls=offered", "tls=ok", "auth=ok", "code=235"],
        RelaySample::Blocked => &["started", "connect=failed"],
        RelaySample::WrongPassword => &["started", "connect=ok", "banner=220", "starttls=offered", "tls=ok", "auth=refused", "code=535"],
        RelaySample::NoTls => &["started", "connect=ok", "banner=220", "starttls=not-offered"],
        RelaySample::Down => return None,
    };
    Some(lines.iter().map(|line| format!("AZ-RELAY={line}\n")).collect())
}

// ---- the reputation panel ----
//
// The sample world answers by the address of the server, as the real one does: the sample server has
// `IP_GOOD`; a scene moves it to another address to show another picture. The reverse names come from
// the DNS of this computer, the block lists and the log from the server.

/// Nothing to find: the reverse name is confirmed, no list names the address, the mail is delivered.
pub(crate) const IP_GOOD: &str = "203.0.113.7";
/// The address has no reverse name.
pub(crate) const IP_NO_RDNS: &str = "203.0.113.8";
/// Spamhaus lists the address and many mails bounce.
pub(crate) const IP_LISTED: &str = "203.0.113.9";
/// The reverse name does not give the address back, SpamCop refuses the question, the server is too
/// new for a rate, and its DMARC reports cannot be read.
pub(crate) const IP_UNSURE: &str = "203.0.113.10";
/// The reverse name is fine, the lists are clear, and a part of the mail that passes DMARC is sent by
/// another address.
pub(crate) const IP_DMARC: &str = "203.0.113.11";
/// The reverse name is fine, but the server does not answer.
pub(crate) const IP_DOWN: &str = "203.0.113.99";
/// An address that sends mail as the sample domain and is not the server.
pub(crate) const FOREIGN_SENDER: &str = "198.51.100.23";

/// The reverse names of the sample addresses, and the addresses of those names.
pub(crate) fn sample_reverse_dns() -> StaticDns {
    let ptr = |ip: &str| format!("{}.in-addr.arpa", azworkspace_core::rep_dnsbl::reversed(ip).unwrap_or_default());
    // the same company, three addresses of the one mail host
    StaticDns::new()
        .with(&ptr(IP_GOOD), Kind::Ptr, &["mail.example.org"])
        .with(&ptr(IP_LISTED), Kind::Ptr, &["mail.example.org"])
        .with(&ptr(IP_DOWN), Kind::Ptr, &["mail.example.org"])
        .with(&ptr(IP_DMARC), Kind::Ptr, &["mail.example.org"])
        .with("mail.example.org", Kind::A, &[IP_GOOD, IP_LISTED, IP_DOWN, IP_DMARC])
        .with(&ptr(IP_UNSURE), Kind::Ptr, &["old-host.example.net"])
        .with("old-host.example.net", Kind::A, &["203.0.113.250"])
}

/// What the sample server at `host` says about the mail of its domain, or `None` when it does not answer. The server of the unsure address
/// cannot read its reports, the new one has no report yet, the listed one passes everything, the address that has other senders fails a part, and
/// the rest pass.
pub(crate) fn reputation(host: &str, names: &[DnsName]) -> Option<Reputation> {
    if host == IP_DOWN {
        return None;
    }
    // every list answers its test entry; the subject is named by one list at most
    let answer = |name: &DnsName| {
        let name = name.as_str();
        let last = if name.starts_with("2.0.0.127.") || name.starts_with("test.") {
            [127, 0, 0, 2]
        } else if host == IP_LISTED && name.ends_with(".zen.spamhaus.org") {
            [127, 0, 0, 4]
        } else if host == IP_UNSURE && name.ends_with(".bl.spamcop.net") {
            [127, 255, 255, 254]
        } else {
            return Seen::Known(Vec::new());
        };
        Seen::Known(vec![last.into()])
    };
    let (delivered, plain, deferred, bounced) = match host {
        IP_LISTED => (80, 4, 6, 20),
        IP_UNSURE => (7, 0, 0, 1),
        _ => (120, 6, 5, 2),
    };
    let reports = match host {
        IP_UNSURE => Seen::NotKnown,
        IP_NO_RDNS => Seen::Known(Reports::default()),
        IP_LISTED => Seen::Known(sample_reports(1, &[(IP_LISTED, 80, 80)])),
        IP_DMARC => Seen::Known(sample_reports(1, &[(IP_DMARC, 40, 40), (FOREIGN_SENDER, 25, 0)])),
        _ => Seen::Known(sample_reports(2, &[(host, 150, 150)])),
    };
    Some(Reputation { names: names.iter().map(answer).collect(), deliveries: Seen::Known(Deliveries { delivered, plain, deferred, bounced }), reports })
}

/// So many reports with these senders: the address, its messages, and how many of them passed. A server that has a name and no address is not in them.
fn sample_reports(reports: usize, rows: &[(&str, u64, u64)]) -> Reports {
    let sender = |(address, messages, passed): &(&str, u64, u64)| Some(Sender { address: address.parse().ok()?, messages: *messages, passed: *passed });
    Reports {
        reports,
        unreadable: 0,
        messages: rows.iter().map(|(_, messages, _)| messages).sum(),
        passed: rows.iter().map(|(_, _, passed)| passed).sum(),
        senders: rows.iter().filter_map(sender).collect(),
    }
}

/// The number of the ticket a sample provider gives.
pub(crate) const SAMPLE_TICKET: &str = "7421893";

/// The answer of a support API of a sample run, or `None` when `call` is not for one. Every key is
/// accepted: no real key is in a sample run, and nothing leaves this computer.
pub(crate) fn ticket_answer(call: &HttpCall) -> Option<HttpReply> {
    let url = call.url.as_str();
    let json = |status: u16, body: String| HttpReply { status, headers: vec![("Content-Type".to_string(), "application/json".to_string())], body: body.into_bytes() };
    if url.ends_with("api.linode.com/v4/support/tickets") {
        return Some(json(200, format!("{{\"id\":{SAMPLE_TICKET},\"status\":\"new\"}}")));
    }
    if url.ends_with("api.vultr.com/v2/tickets") {
        return Some(json(201, format!("{{\"ticket\":{{\"id\":\"{SAMPLE_TICKET}\"}}}}")));
    }
    if url.contains(".api.ovh.com/v1/auth/time") || url.contains("api.us.ovhcloud.com/v1/auth/time") {
        return Some(json(200, azul_appkit::update::unix_now().to_string()));
    }
    if url.ends_with("/v1/support/tickets/create") && (url.contains(".api.ovh.com") || url.contains("api.us.ovhcloud.com")) {
        return Some(json(200, format!("{{\"ticketId\":9,\"ticketNumber\":{SAMPLE_TICKET},\"messageId\":1}}")));
    }
    None
}

#[cfg(test)]
#[path = "ws_mail_fakes_test.rs"]
mod ws_mail_fakes_test;

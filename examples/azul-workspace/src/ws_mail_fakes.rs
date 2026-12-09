//! The stand-ins of the Sending tab for a sample run, the scenes and the tests: what the server
//! prints for the look at port 25 and at a relay, and what the support APIs of Linode, Vultr and
//! OVHcloud answer to a ticket. Nothing here reaches a real provider or a real relay.

use azul_storage::transport::{HttpCall, HttpReply};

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

/// The answer of the look at port 25, or `None` when `script` is not that look or the server is down.
pub(crate) fn port25_answer(sample: Port25Sample, script: &str) -> Option<String> {
    if !script.contains("AZ-P25=") || sample == Port25Sample::Down {
        return None;
    }
    let hosts = azworkspace_core::port25_probe::HOSTS;
    let mut text = String::new();
    for (i, host) in hosts.iter().enumerate() {
        let result = match sample {
            Port25Sample::Open => "greeted:220".to_string(),
            Port25Sample::Shut => (if i % 2 == 0 { "timeout" } else { "refused" }).to_string(),
            Port25Sample::Unclear | Port25Sample::Down => (if i == 0 { "timeout" } else { "noname" }).to_string(),
        };
        text.push_str(&format!("AZ-P25={host}={result}\n"));
    }
    Some(text)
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

/// Whether `script` puts a relay plan on the server (the sample server accepts it).
pub(crate) fn is_relay_plan(script: &str) -> bool {
    script.contains("MtaOutboundStrategy")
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

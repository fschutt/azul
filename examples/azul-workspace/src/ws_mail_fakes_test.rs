//! The stand-ins of the Sending tab: what the sample server prints for the look at port 25 reads
//! back as the verdict it stands for, and the sample support APIs answer only the three calls that
//! the app makes.

use std::time::Duration;

use azul_storage::transport::{CallLimits, ExpectedBody, HttpCall, Method, RequestTimeout};
use azworkspace_core::{
    limits::Limits,
    mail_relay_probe::{parse_probe, ProbeMode, RelayVerdict},
    port25_probe::{self, Port25Verdict},
};

use super::*;

fn call(method: Method, url: &str) -> HttpCall {
    HttpCall {
        method,
        url: url.to_string(),
        headers: Vec::new(),
        body: Vec::new(),
        content_type: String::new(),
        limits: CallLimits { timeout: RequestTimeout::Overall(Duration::from_secs(10)), answer: ExpectedBody::Json { max: 4096 } },
    }
}

fn verdict_of(sample: Port25Sample) -> Option<Port25Verdict> {
    let script = port25_probe::port25_script(&port25_probe::HOSTS, port25_probe::SMTP_PORT)?;
    let answer = port25_answer(sample, &script)?;
    Some(port25_probe::parse_port25(&answer, &Limits::default()).verdict())
}

#[test]
fn every_sample_of_the_look_reads_back_as_the_verdict_it_stands_for() {
    assert_eq!(verdict_of(Port25Sample::Open), Some(Port25Verdict::Open));
    assert_eq!(verdict_of(Port25Sample::Shut), Some(Port25Verdict::Shut));
    assert_eq!(verdict_of(Port25Sample::Unclear), Some(Port25Verdict::Unclear));
}

#[test]
fn a_server_that_is_down_and_a_script_that_is_not_the_look_have_no_answer() {
    assert_eq!(verdict_of(Port25Sample::Down), None);
    assert!(port25_answer(Port25Sample::Open, "echo hello").is_none());
    assert_eq!(Port25Sample::default(), Port25Sample::Shut);
}

#[test]
fn the_sample_linode_and_vultr_answer_with_the_number_of_the_ticket() {
    let linode = ticket_answer(&call(Method::Post, "https://api.linode.com/v4/support/tickets")).expect("an answer");
    assert_eq!(linode.status, 200);
    assert!(String::from_utf8_lossy(&linode.body).contains(SAMPLE_TICKET));
    let vultr = ticket_answer(&call(Method::Post, "https://api.vultr.com/v2/tickets")).expect("an answer");
    assert_eq!(vultr.status, 201);
    assert!(String::from_utf8_lossy(&vultr.body).contains(SAMPLE_TICKET));
}

#[test]
fn the_sample_ovhcloud_answers_its_clock_and_the_ticket_in_all_three_regions() {
    for base in ["https://eu.api.ovh.com/v1", "https://ca.api.ovh.com/v1", "https://api.us.ovhcloud.com/v1"] {
        let time = ticket_answer(&call(Method::Get, &format!("{base}/auth/time"))).expect("a clock");
        assert!(String::from_utf8_lossy(&time.body).trim().parse::<u64>().is_ok(), "{base}");
        let made = ticket_answer(&call(Method::Post, &format!("{base}/support/tickets/create"))).expect("a ticket");
        assert!(String::from_utf8_lossy(&made.body).contains(SAMPLE_TICKET), "{base}");
    }
}

#[test]
fn any_other_address_has_no_sample_answer_so_nothing_reaches_another_service() {
    for url in [
        "https://api.linode.com/v4/linode/instances",
        "https://api.vultr.com/v2/instances",
        "https://example.org/v1/support/tickets/create",
        "https://api.cloudflare.com/client/v4/zones",
        "",
    ] {
        assert!(ticket_answer(&call(Method::Post, url)).is_none(), "{url}");
    }
}

#[test]
fn every_sample_of_the_look_at_a_relay_reads_back_as_the_verdict_it_stands_for() {
    let look = "timeout 30 bash <<'AZPROBE'\nHOST=smtp.example.net\nAZPROBE\n";
    for (sample, expected) in [
        (RelaySample::Ready, RelayVerdict::Ready),
        (RelaySample::Blocked, RelayVerdict::PortBlocked),
        (RelaySample::WrongPassword, RelayVerdict::WrongPassword),
        (RelaySample::NoTls, RelayVerdict::NoTls),
    ] {
        let answer = relay_look_answer(sample, look).expect("an answer");
        assert_eq!(parse_probe(&answer, &Limits::default()).verdict(ProbeMode::Starttls), expected, "{sample:?}");
    }
}

#[test]
fn a_relay_look_of_a_server_that_is_down_and_a_script_that_is_not_the_look_have_no_answer() {
    assert_eq!(relay_look_answer(RelaySample::Down, "AZPROBE"), None);
    assert_eq!(relay_look_answer(RelaySample::Ready, "echo hello"), None);
    assert_eq!(RelaySample::default(), RelaySample::Ready);
}

#[test]
fn only_a_script_with_the_outbound_strategy_is_taken_for_a_relay_plan() {
    assert!(is_relay_plan("cli apply\n{\"object\":\"MtaOutboundStrategy\"}"));
    assert!(!is_relay_plan("cli apply\n{\"object\":\"Domain\"}"));
}

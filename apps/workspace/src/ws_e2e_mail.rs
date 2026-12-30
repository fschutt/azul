//! The scenes of the Sending tab of Mail: the sample workspace with a mail server that has its key,
//! and a sample server that says what a look at port 25 finds. A scene never reaches a provider: the
//! ticket calls are answered by `ws_mail_fakes`, and the keys are made up.
//!
//! | scene | what it shows |
//! |---|---|
//! | `mail-sending` | the tab before the first look |
//! | `mail-sending-open` | the port is open |
//! | `mail-sending-shut` | the port is shut: the list of providers |
//! | `mail-sending-unclear` | not enough answers to tell |
//! | `mail-sending-failed` | the server could not be reached |
//! | `mail-sending-linode` | shut, Linode picked: what they ask, the ticket text, the buttons |
//! | `mail-sending-hetzner` | shut, Hetzner picked: a provider without a ticket call |
//! | `mail-sending-filed` | after "I sent it" |
//! | `sheet-ticket-key` | "Send ticket", no key saved yet |
//! | `sheet-ticket-key-ovh` | the same for OVHcloud: the three values |
//! | `sheet-ticket-preview` | the preview of what is sent, with a saved key |
//! | `sheet-ticket-sent` | the answer after the press |
//! | `sheet-ticket-failed` | the provider cannot be reached: the ticket may or may not have arrived |
//! | `mail-relay` | the port is open and no domain has a relay: "Outgoing mail" says it sends directly |
//! | `mail-relay-on` | Mailgun is switched on for the domain: the check list, the include to copy, the buttons |
//! | `sheet-relay` | "Set up relay": the list of the services |
//! | `sheet-relay-mailgun` | Mailgun chosen, with the login typed |
//! | `sheet-relay-own` | "My own relay" chosen, with the login typed |
//! | `sheet-relay-ready` | the test says the relay is ready |
//! | `sheet-relay-blocked` | the test says the server cannot reach the relay |
//! | `sheet-relay-no-tls` | the test says the relay does not offer to protect the connection |
//! | `sheet-relay-wrong` | the test says the relay refuses the login |
//! | `sheet-relay-failed` | the server cannot be reached: nothing was tested |
//! | `mail-reputation` | the Reputation tab before a look: the DNS rows, "not checked yet" and the two explain cards |
//! | `mail-reputation-good` | the look found nothing wrong: reverse name, block lists and delivery are fine |
//! | `mail-reputation-listed` | Spamhaus lists the address, many mails bounce, SPF is missing |
//! | `mail-reputation-no-rdns` | the address has no reverse name |
//! | `mail-reputation-unsure` | the reverse name does not match, a list refuses the question, the server is too new for a rate, its DMARC reports cannot be read |
//! | `mail-reputation-relay` | the domain sends through a relay: the address checks are left out |
//! | `mail-reputation-down` | the server cannot be asked: the page says so |
//! | `mail-reputation-dmarc` | the reports of the server say that a part of the mail that passes DMARC is sent by another address |

use std::sync::Arc;

use azworkspace_core::{
    admin_model,
    dns_records::{Role, State},
    port25_ticket,
    vm::unblock,
};

use crate::{
    ws::Ws,
    ws_e2e::{made_key, press, reset},
    ws_fakes::{Offline, SampleDoor, SampleSsh},
    ws_mail_fakes::{self, Port25Sample, RelaySample},
    ws_mail_relay::{self, RelayAct},
    ws_mail_reputation::{self, RepAct},
    ws_mail_work::MailField,
    ws_nav::Section,
    ws_port25::{self, Port25Act},
};

/// The scenes this file makes.
static SCENES: &[&str] = &[
    "mail-sending",
    "mail-sending-open",
    "mail-sending-shut",
    "mail-sending-unclear",
    "mail-sending-failed",
    "mail-sending-linode",
    "mail-sending-hetzner",
    "mail-sending-filed",
    "sheet-ticket-key",
    "sheet-ticket-key-ovh",
    "sheet-ticket-preview",
    "sheet-ticket-sent",
    "sheet-ticket-failed",
    "mail-relay",
    "mail-relay-on",
    "sheet-relay",
    "sheet-relay-mailgun",
    "sheet-relay-own",
    "sheet-relay-ready",
    "sheet-relay-blocked",
    "sheet-relay-no-tls",
    "sheet-relay-wrong",
    "sheet-relay-failed",
    "mail-reputation",
    "mail-reputation-good",
    "mail-reputation-listed",
    "mail-reputation-no-rdns",
    "mail-reputation-unsure",
    "mail-reputation-relay",
    "mail-reputation-down",
    "mail-reputation-dmarc",
];

/// The key a scene saves: made up, and in the keyring of the sample run only.
const SAMPLE_TOKEN: &str = "sample-ticket-key-0000000000";

/// The name in the ticket of a scene: the owner of the sample workspace.
const SAMPLE_CONTACT: &str = "Anna Example";

/// The key and the user name a relay scene types: made up.
const SAMPLE_RELAY_KEY: &str = "sample-relay-key-0000000000";
const SAMPLE_RELAY_USER: &str = "postmaster@mg.example.org";

/// The domain of the sample workspace.
const SAMPLE_DOMAIN: &str = "example.org";

/// Whether `name` is one of them.
pub(crate) fn is_scene(name: &str) -> bool {
    SCENES.contains(&name)
}

/// The sample workspace on the Sending tab, with a server that answers `sample`.
fn start(ws: &mut Ws, sample: Port25Sample) {
    start_with(ws, sample, RelaySample::Ready);
}

/// The same, and the server says `relay` about the look at a relay.
fn start_with(ws: &mut Ws, sample: Port25Sample, relay: RelaySample) {
    reset(ws, admin_model::sample());
    if let Some(server) = ws.workspace.servers.first_mut() {
        server.key = Some(made_key());
    }
    ws.services.ssh = Arc::new(SampleSsh::with_relay(relay));
    ws.services.door = Arc::new(SampleDoor::with_port25(sample));
    // the name a provider like Linode asks for in the ticket
    ws.drafts.mail.set(MailField::ContactName, SAMPLE_CONTACT);
    ws.open_section(Section::Mail);
    ws.tab = Section::Mail.views().iter().position(|v| *v == crate::ws_nav::View::Sending).unwrap_or(0);
}

fn look(ws: &mut Ws) {
    press(ws, ws_port25::act(Port25Act::Probe));
}

fn pick(ws: &mut Ws, id: &str) {
    press(ws, ws_port25::act(Port25Act::Provider(Some(id.to_string()))));
}

/// Saves the made-up key of `id` in the keyring of the sample run.
fn save_key(ws: &mut Ws, id: &str) {
    let Some(entry) = unblock::of(id) else { return };
    let key = if id == "ovhcloud" { port25_ticket::ovh_key("sample-app-key", "sample-app-secret", "sample-consumer-key", "eu") } else { port25_ticket::token_key(SAMPLE_TOKEN) };
    if let Ok(key) = key {
        let _saved = port25_ticket::save_key(entry, &key, ws.services.keyring.as_ref());
    }
}

/// The sample workspace on the Reputation tab: the server has the address `ip`, every DNS row is
/// found and SPF is in the state `spf`.
fn start_reputation(ws: &mut Ws, ip: &str, spf: State) {
    reset(ws, admin_model::sample());
    if let Some(server) = ws.workspace.servers.first_mut() {
        server.key = Some(made_key());
        server.host = ip.to_string();
        server.ipv4 = Some(ip.to_string());
    }
    for domain in &mut ws.workspace.domains {
        for record in &mut domain.records {
            record.state = if record.role == Role::Spf { spf.clone() } else { State::Found };
        }
    }
    ws.open_section(Section::Mail);
    ws.tab = Section::Mail.views().iter().position(|v| *v == crate::ws_nav::View::Reputation).unwrap_or(0);
}

fn check_reputation(ws: &mut Ws) {
    press(ws, ws_mail_reputation::act(RepAct::Check(SAMPLE_DOMAIN.to_string())));
}

fn relay(ws: &mut Ws, act: RelayAct) {
    press(ws, ws_mail_relay::act(act));
}

/// Opens the sheet, chooses a service (`None`: "My own relay") and types the login.
fn relay_form(ws: &mut Ws, choice: Option<&str>) {
    relay(ws, RelayAct::Open(SAMPLE_DOMAIN.to_string()));
    relay(ws, RelayAct::Pick(choice.map(str::to_string)));
    if choice.is_none() {
        ws.drafts.mail.set(MailField::RelayHost, "smtp.example.net");
    }
    ws.drafts.mail.set(MailField::RelayUser, if choice.is_none() { "sender" } else { SAMPLE_RELAY_USER });
    ws.drafts.mail.set(MailField::RelaySecret, SAMPLE_RELAY_KEY);
}

/// Puts the window into the scene `name`.
pub(crate) fn scene(ws: &mut Ws, name: &str) -> Result<(), String> {
    match name {
        "mail-sending" => start(ws, Port25Sample::Shut),
        "mail-sending-open" => {
            start(ws, Port25Sample::Open);
            look(ws);
        }
        "mail-sending-shut" => {
            start(ws, Port25Sample::Shut);
            look(ws);
        }
        "mail-sending-unclear" => {
            start(ws, Port25Sample::Unclear);
            look(ws);
        }
        "mail-sending-failed" => {
            start(ws, Port25Sample::Down);
            look(ws);
        }
        "mail-sending-linode" | "mail-sending-hetzner" | "mail-sending-filed" => {
            start(ws, Port25Sample::Shut);
            look(ws);
            pick(ws, if name == "mail-sending-hetzner" { "hetzner" } else { "linode" });
            if name == "mail-sending-filed" {
                press(ws, ws_port25::act(Port25Act::Filed));
            }
        }
        "sheet-ticket-key" | "sheet-ticket-key-ovh" | "sheet-ticket-preview" | "sheet-ticket-sent" | "sheet-ticket-failed" => {
            let id = if name == "sheet-ticket-key-ovh" { "ovhcloud" } else { "linode" };
            start(ws, Port25Sample::Shut);
            look(ws);
            pick(ws, id);
            if matches!(name, "sheet-ticket-preview" | "sheet-ticket-sent" | "sheet-ticket-failed") {
                save_key(ws, id);
            }
            if name == "sheet-ticket-failed" {
                ws.services.http = Arc::new(Offline);
            }
            press(ws, ws_port25::act(Port25Act::OpenTicket));
            if matches!(name, "sheet-ticket-sent" | "sheet-ticket-failed") {
                press(ws, ws_port25::act(Port25Act::Send));
            }
        }
        "mail-relay" => {
            start(ws, Port25Sample::Open);
            look(ws);
        }
        "mail-relay-on" => {
            start(ws, Port25Sample::Open);
            look(ws);
            relay_form(ws, Some("mailgun"));
            relay(ws, RelayAct::SwitchOn);
        }
        "sheet-relay" => {
            start(ws, Port25Sample::Open);
            relay(ws, RelayAct::Open(SAMPLE_DOMAIN.to_string()));
        }
        "sheet-relay-mailgun" | "sheet-relay-own" | "sheet-relay-ready" | "sheet-relay-blocked" | "sheet-relay-no-tls" | "sheet-relay-wrong" | "sheet-relay-failed" => {
            let (sample, own) = match name {
                "sheet-relay-blocked" => (RelaySample::Blocked, true),
                "sheet-relay-no-tls" => (RelaySample::NoTls, true),
                "sheet-relay-wrong" => (RelaySample::WrongPassword, false),
                "sheet-relay-failed" => (RelaySample::Down, false),
                "sheet-relay-own" => (RelaySample::Ready, true),
                _ => (RelaySample::Ready, false),
            };
            start_with(ws, Port25Sample::Open, sample);
            relay_form(ws, if own { None } else { Some("mailgun") });
            if matches!(name, "sheet-relay-ready" | "sheet-relay-blocked" | "sheet-relay-no-tls" | "sheet-relay-wrong" | "sheet-relay-failed") {
                relay(ws, RelayAct::Test);
            }
        }
        "mail-reputation" => start_reputation(ws, ws_mail_fakes::IP_GOOD, State::Found),
        "mail-reputation-good" => {
            start_reputation(ws, ws_mail_fakes::IP_GOOD, State::Found);
            check_reputation(ws);
        }
        "mail-reputation-listed" => {
            start_reputation(ws, ws_mail_fakes::IP_LISTED, State::Missing);
            check_reputation(ws);
        }
        "mail-reputation-no-rdns" => {
            start_reputation(ws, ws_mail_fakes::IP_NO_RDNS, State::Found);
            check_reputation(ws);
        }
        "mail-reputation-unsure" => {
            start_reputation(ws, ws_mail_fakes::IP_UNSURE, State::Found);
            check_reputation(ws);
        }
        "mail-reputation-relay" => {
            start_reputation(ws, ws_mail_fakes::IP_GOOD, State::Found);
            relay_form(ws, Some("mailgun"));
            relay(ws, RelayAct::SwitchOn);
            check_reputation(ws);
        }
        "mail-reputation-down" => {
            start_reputation(ws, ws_mail_fakes::IP_DOWN, State::Found);
            check_reputation(ws);
        }
        "mail-reputation-dmarc" => {
            start_reputation(ws, ws_mail_fakes::IP_DMARC, State::Found);
            check_reputation(ws);
        }
        other => return Err(format!("no scene named {other}")),
    }
    ws.notice = None;
    Ok(())
}

#[cfg(test)]
#[path = "ws_e2e_mail_test.rs"]
mod ws_e2e_mail_test;

#[cfg(test)]
#[path = "ws_e2e_mail_more_test.rs"]
mod ws_e2e_mail_more_test;

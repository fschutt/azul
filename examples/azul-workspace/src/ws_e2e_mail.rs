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
//! | `mail-sending-filed` | after "I filed it" |
//! | `sheet-ticket-key` | "Send this ticket for me", no key saved yet |
//! | `sheet-ticket-key-ovh` | the same for OVHcloud: the three values |
//! | `sheet-ticket-preview` | the preview of what is sent, with a saved key |
//! | `sheet-ticket-sent` | the answer after the press |
//! | `sheet-ticket-failed` | the provider cannot be reached: the ticket may or may not have arrived |

use std::sync::Arc;

use azworkspace_core::{admin_model, port25_ticket, vm::unblock};

use crate::{
    ws::Ws,
    ws_e2e::{made_key, press, reset},
    ws_fakes::{Offline, SampleSsh},
    ws_mail_fakes::Port25Sample,
    ws_mail_work::MailField,
    ws_nav::Section,
    ws_port25::{self, Port25Act},
};

/// The scenes this file makes.
const SCENES: [&str; 13] = [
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
];

/// The key a scene saves: made up, and in the keyring of the sample run only.
const SAMPLE_TOKEN: &str = "sample-ticket-key-0000000000";

/// The name in the ticket of a scene: the owner of the sample workspace.
const SAMPLE_CONTACT: &str = "Anna Example";

/// Whether `name` is one of them.
pub(crate) fn is_scene(name: &str) -> bool {
    SCENES.contains(&name)
}

/// The sample workspace on the Sending tab, with a server that answers `sample`.
fn start(ws: &mut Ws, sample: Port25Sample) {
    reset(ws, admin_model::sample());
    if let Some(server) = ws.workspace.servers.first_mut() {
        server.key = Some(made_key());
    }
    ws.services.ssh = Arc::new(SampleSsh::with_port25(sample));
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
        other => return Err(format!("no scene named {other}")),
    }
    ws.notice = None;
    Ok(())
}

#[cfg(test)]
#[path = "ws_e2e_mail_test.rs"]
mod ws_e2e_mail_test;

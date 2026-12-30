//! The scenes of the copy to the drive (the card on the Sync tab of Mail and its two sheets): what
//! to give, the inputs kept, the steps that stop before the names, the steps done, a step that
//! failed, a member who may not press, and the sheets. The scenes of the other sections are in
//! `ws_e2e`.
//!
//! The server of a scene is the sample server (`ws_fakes::SampleDoor`): it takes the orders for the
//! program and the drive as a server would, and nothing leaves this computer. The line
//! that the scenes paste is one of a server of nobody.

use std::sync::Arc;

use azworkspace_core::{
    admin_model::{self, StepStatus, StorageAnswer},
    stalwart_plan::{StepId, StepState},
    words::Words,
};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_drive::{act, DriveAct, DriveSheet},
    ws_e2e::{made_key, press, reset},
    ws_fakes::{SampleDoor, SyncSample},
    ws_nav::Section,
    ws_sync::SyncAct,
};

/// The scenes this file makes.
static SCENES: &[&str] = &[
    "drive-need",
    "drive-set",
    "drive-waiting",
    "drive-done",
    "drive-failed",
    "drive-limited",
    "sheet-drive",
    "sheet-drive-refused",
    "sheet-drive-change",
    "sheet-drive-remove",
    "drive-key",
    "sheet-drive-command",
    "drive-key-refused",
    "sheet-drive-take-key",
    "sheet-drive-bring-back",
    "drive-back",
];

/// A line of `azdrive cloud mail-server` for a server of nobody. Its number in the team ends with the digits of `last`, and with `[0xde, 0xad]` the
/// storage of the sample does not let it in.
pub(crate) fn line_of_nobody(last: [u8; 2]) -> String {
    let mut member = [0x44; 16];
    member[14..].copy_from_slice(&last);
    azlin_deliver::setup::SetUp::of_nobody(member).and_then(|set_up| set_up.to_line()).map(|line| line.to_string()).unwrap_or_default()
}

/// Pastes such a line and presses "Save".
pub(crate) fn paste(ws: &mut Ws, last: [u8; 2]) {
    press(ws, act(DriveAct::Sheet(DriveSheet::Form)));
    ws.drafts.drive.line.0 = line_of_nobody(last);
    press(ws, act(DriveAct::Save));
}

/// The number of the first server ends with these digits.
const FIRST: [u8; 2] = [0x7a, 0x4e];

/// Whether `name` is one of them.
pub(crate) fn is_scene(name: &str) -> bool {
    SCENES.contains(&name)
}

/// The window on the Sync tab of the sample workspace: a drive is chosen, and the copy program
/// is not on the server (`running`: it is).
fn start(ws: &mut Ws, running: bool) {
    reset(ws, admin_model::sample());
    if let Some(server) = ws.workspace.servers.first_mut() {
        server.key = Some(made_key());
    }
    ws.workspace.onboarding.storage = StorageAnswer { skipped: false, server: "storage.example.org".to_string(), drive: "team-drive".to_string() };
    ws.services.door = Arc::new(SampleDoor::with_sync(if running { SyncSample::Running } else { SyncSample::Missing }));
    // a scene before this one may have put lines into the sample DNS: this one starts with none
    ws.services.sample_dns = Some(0);
    ws.open_section(Section::Mail);
    ws.tab = 3;
    press(ws, Act::Sync(SyncAct::Look));
}

/// Types the form as a person would and presses "Save".
fn fill(ws: &mut Ws) {
    press(ws, act(DriveAct::Sheet(DriveSheet::Form)));
    ws.drafts.drive.line.0 = line_of_nobody(FIRST);
    ws.drafts.drive.folder = "/home/anna/AzDrive/team".to_string();
    press(ws, act(DriveAct::Save));
}

/// The steps with the DNS records in place.
fn run(ws: &mut Ws) {
    ws.services.sample_dns = Some(ws.workspace.domains.iter().map(|d| d.records.len()).max().unwrap_or(0));
    press(ws, act(DriveAct::Run));
}

/// The steps done, on a server that has its key.
fn set_up(ws: &mut Ws) {
    start(ws, true);
    fill(ws);
    run(ws);
}

/// The drive of a team from before, whose bucket has the old copies.
fn with_a_bucket(ws: &mut Ws) {
    ws.workspace.drive.bucket = "mail-drops".to_string();
    ws.workspace.drive.region = "auto".to_string();
}

/// The person with this part before the `@`.
fn person<'a>(ws: &'a Ws, local: &str) -> Option<&'a azworkspace_core::admin_model::Person> {
    ws.workspace.people.iter().find(|p| p.mail.as_ref().is_some_and(|mail| mail.local_part == local))
}

/// Puts the window into the scene `name`.
pub(crate) fn scene(ws: &mut Ws, name: &str) -> Result<(), String> {
    match name {
        "drive-need" => start(ws, false),
        "drive-set" => {
            start(ws, false);
            fill(ws);
        }
        "drive-waiting" => {
            // the sample DNS holds none of the lines: the steps stop before the names
            start(ws, false);
            fill(ws);
            press(ws, act(DriveAct::Run));
        }
        "drive-done" => {
            // the window was locked after "Save", and the key of the line went with it: the steps are done, the key is not there
            start(ws, true);
            fill(ws);
            ws.drive_ui.held = None;
            run(ws);
        }
        "drive-key" => set_up(ws),
        "sheet-drive-command" => {
            start(ws, false);
            press(ws, act(DriveAct::Sheet(DriveSheet::Form)));
            press(ws, act(DriveAct::AskSender));
        }
        "drive-key-refused" => {
            // a second line, and the storage does not let the server in with it: the key from before stays
            set_up(ws);
            paste(ws, [0xde, 0xad]);
            press(ws, act(DriveAct::Run));
        }
        "sheet-drive-take-key" => {
            set_up(ws);
            press(ws, act(DriveAct::Sheet(DriveSheet::TakeKey)));
        }
        "drive-failed" => {
            start(ws, false);
            fill(ws);
            if let Some(server) = ws.workspace.servers.first_mut() {
                server.install.set(StepId::Deliver, StepStatus::Done(StepState::Changed));
                server.install.set(StepId::Names, StepStatus::Done(StepState::Unchanged));
                server.install.set(StepId::Drive, StepStatus::Failed(Words::new("azworkspace-install-failed").arg("step", "drive").arg("code", 1).arg("detail", "no space left on device")));
            }
        }
        "drive-limited" => {
            // a member of the workspace: every button is there and dim, and one line says why
            start(ws, false);
            fill(ws);
            ws.groups_ui.actor = person(ws, "ben").map(|p| p.id.clone());
        }
        "sheet-drive" => {
            start(ws, false);
            press(ws, act(DriveAct::Sheet(DriveSheet::Form)));
        }
        "sheet-drive-refused" => {
            start(ws, false);
            press(ws, act(DriveAct::Sheet(DriveSheet::Form)));
            // a text that is not such a line: refused, and nothing is kept
            ws.drafts.drive.line.0 = "hello".to_string();
            press(ws, act(DriveAct::Save));
        }
        "sheet-drive-change" => {
            start(ws, false);
            fill(ws);
            press(ws, act(DriveAct::Sheet(DriveSheet::Form)));
        }
        "sheet-drive-remove" => {
            start(ws, false);
            fill(ws);
            press(ws, act(DriveAct::Sheet(DriveSheet::Remove)));
        }
        "sheet-drive-bring-back" => {
            set_up(ws);
            with_a_bucket(ws);
            let anna = person(ws, "anna").and_then(azworkspace_core::admin_model::Person::address).unwrap_or_default();
            press(ws, act(DriveAct::AskBack(anna)));
        }
        "drive-back" => {
            set_up(ws);
            with_a_bucket(ws);
            let anna = person(ws, "anna").and_then(azworkspace_core::admin_model::Person::address).unwrap_or_default();
            press(ws, act(DriveAct::AskBack(anna)));
            press(ws, act(DriveAct::BringBack));
        }
        other => return Err(format!("no scene named {other} among the scenes of the copy to the drive")),
    }
    Ok(())
}

#[cfg(test)]
#[path = "ws_e2e_drive_test.rs"]
mod ws_e2e_drive_test;

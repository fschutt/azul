//! The scenes of the copy to the drive (the card on the Sync tab of Mail and its two sheets): what
//! to give, the inputs kept, the steps that stop before the names, the steps done, a step that
//! failed, a member who may not press, and the sheets. The scenes of the other sections are in
//! `ws_e2e`.
//!
//! The server of a scene is the sample server (`ws_fakes::SampleSsh`): it answers the look at the
//! host, the programs and the link as a server would, and nothing leaves this computer. The drop
//! key the scenes type is made up.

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
    ws_fakes::{SampleSsh, SyncSample},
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
    "sheet-drive-upload-key",
    "drive-key-wide",
    "sheet-drive-take-key",
    "sheet-drive-bring-back",
    "drive-back",
];

/// A drop key that is made up: the digits and letters of a counter, no key of anybody.
pub(crate) const MADE_UP_KEY: &str = r#"{"suite":5,"key_id":"0123456789abcdef0123456789abcdef","public":"QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo="}"#;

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
    ws.services.ssh = Arc::new(SampleSsh::with_sync(if running { SyncSample::Running } else { SyncSample::Missing }));
    // a scene before this one may have put lines into the sample DNS: this one starts with none
    ws.services.sample_dns = Some(0);
    ws.open_section(Section::Mail);
    ws.tab = 3;
    press(ws, Act::Sync(SyncAct::Look));
}

/// Types the form as a person would and presses "Save".
fn fill(ws: &mut Ws) {
    press(ws, act(DriveAct::Sheet(DriveSheet::Form)));
    ws.drafts.drive.bucket = "mail-drops".to_string();
    ws.drafts.drive.region = "auto".to_string();
    ws.drafts.drive.key = MADE_UP_KEY.to_string();
    ws.drafts.drive.folder = "/home/anna/AzDrive/team".to_string();
    press(ws, act(DriveAct::Save));
}

/// The steps done, on a server that has no upload key yet.
fn set_up(ws: &mut Ws) {
    start(ws, true);
    fill(ws);
    ws.services.sample_dns = Some(ws.workspace.domains.iter().map(|d| d.records.len()).max().unwrap_or(0));
    press(ws, act(DriveAct::Run));
}

/// Types an upload key that is made up and puts it on the sample server.
fn give_key(ws: &mut Ws, id: &str) {
    press(ws, act(DriveAct::Sheet(DriveSheet::UploadKey)));
    ws.drafts.drive.upload_id = id.to_string();
    ws.drafts.drive.upload_secret = azul_crypto::SecretText::new("made-up-and-no-key-of-anybody");
    press(ws, act(DriveAct::GiveKey));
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
        "drive-done" => set_up(ws),
        "drive-key" => {
            set_up(ws);
            give_key(ws, "AZKSAMPLE7Q4M");
        }
        "sheet-drive-upload-key" => {
            set_up(ws);
            press(ws, act(DriveAct::Sheet(DriveSheet::UploadKey)));
        }
        "drive-key-wide" => {
            // the server found that the key can read the drive: it is off the server again
            set_up(ws);
            give_key(ws, "AZKSAMPLEWIDE");
        }
        "sheet-drive-take-key" => {
            set_up(ws);
            give_key(ws, "AZKSAMPLE7Q4M");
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
            ws.drafts.drive.bucket = "mail-drops".to_string();
            // a text that is no key: refused, and nothing is kept
            ws.drafts.drive.key = "hello".to_string();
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
            give_key(ws, "AZKSAMPLE7Q4M");
            let anna = person(ws, "anna").and_then(azworkspace_core::admin_model::Person::address).unwrap_or_default();
            press(ws, act(DriveAct::AskBack(anna)));
        }
        "drive-back" => {
            set_up(ws);
            give_key(ws, "AZKSAMPLE7Q4M");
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

//! `azdrive cloud sync <folder>`: one pass of the sync that AzDrive runs, between a folder of this computer and
//! the whole drive, through the encryption and the drive index.
//!
//! Only a TEST build (the feature `test-hooks`) has it. `azctl test native` starts it as the computers of a
//! person, and ends it in the middle. A shipped `azdrive` refuses `cloud sync`, as before. A test build carries
//! the marker that `scripts/check_no_test_hooks.py` finds, so none is released.
//!
//! ```text
//! azdrive cloud --json --state-dir /tmp/anna/state sync /tmp/anna/folder
//! {"ok": true, "up": 45, "moved": 0, "down": 0, "deleted_here": 0, "deleted_there": 0, "left": []}
//! ```
//!
//! `ok` is true when the pass has done everything: each file of the folder is on the drive, and each of the
//! drive is in the folder. Otherwise `left` says what waits, and the program ends with 1.

use std::{
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc},
};

use anyhow::{anyhow, bail, Result};
use azcloud_kit::{
    settings::Settings,
    state::StateDir,
    sync::{
        session::{AutoDownload, SyncSession, SyncSetup},
        SyncReport,
    },
};
use serde_json::json;

use super::{
    args::Args,
    files::{drive_of, encrypted_account},
    Net, Output, Why,
};

/// The folder that the command names.
pub(super) fn folder_to_sync(state: &StateDir, args: &Args) -> Result<PathBuf> {
    let [folder] = args.rest() else {
        bail!("azdrive cloud sync <folder>");
    };
    let folder = std::path::absolute(folder)?;
    if state.overlaps(&folder) {
        bail!(
            "{} holds the state folder of this device or lies in it: its keys would go to the drive",
            folder.display()
        );
    }
    Ok(folder)
}

pub(super) fn cmd_sync(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    let account = encrypted_account(settings, net, args)?;
    let state = account.state();
    let folder = folder_to_sync(state, args)?;
    let record = account.record();
    let mut setup = SyncSetup::new(&record.id, "", &folder);
    setup.auto_download = AutoDownload::Everything;
    let (pairing, restore) = (setup.state_dir(&state.sync_dir()), record.restore.clone());
    let device = state.device(args.value("--device-name"))?.name;
    let drive = Arc::new(drive_of(&account, args)?);
    one_pass(SyncSession::named(setup, pairing, &device, drive).with_restore(restore), &folder)
}

/// Runs one pass, and says what it has done and what is left.
pub(super) fn one_pass(session: SyncSession, folder: &Path) -> Result<Output> {
    let pass = session.pass(&AtomicBool::new(false), &mut |_| {})?;
    let report = pass
        .report
        .as_ref()
        .ok_or_else(|| anyhow!("the pass gave no report"))?;
    Ok(said(folder, report, &left(&pass.held, report)))
}

/// Everything that the pass did not do, one line for each. `held`: the files that wait for another network
/// ([`Pass::held`](azcloud_kit::sync::session::Pass::held)).
fn left(held: &[String], report: &SyncReport) -> Vec<String> {
    let mut left: Vec<String> = Vec::new();
    left.extend(report.refused.iter().cloned());
    left.extend(report.errors.iter().cloned());
    left.extend(
        report
            .skipped
            .iter()
            .map(|(key, why)| format!("{key} was skipped: {why}")),
    );
    left.extend(
        report
            .held
            .iter()
            .map(|conflict| format!("a conflict waits for an answer: {conflict:?}")),
    );
    left.extend(
        report
            .conflicts
            .iter()
            .map(|copy| format!("a conflict: {copy}")),
    );
    left.extend(
        report
            .changed_during_sync
            .iter()
            .map(|key| format!("{key} changed meanwhile")),
    );
    left.extend(
        report
            .newer_format
            .iter()
            .map(|what| format!("the drive uses {what}, which this version does not know")),
    );
    left.extend(
        report
            .cloud_only
            .iter()
            .map(|key| format!("{key} is on the drive only")),
    );
    left.extend(
        held.iter()
            .chain(&report.held_back)
            .map(|key| format!("{key} waits")),
    );
    left.extend(
        report
            .mass_delete
            .iter()
            .map(|question| format!("a question about many deletions waits: {question:?}")),
    );
    left.extend(
        report
            .paused
            .iter()
            .map(|pause| format!("the uploads are paused: {pause:?}")),
    );
    if report.cancelled {
        left.push(String::from("the pass was stopped"));
    }
    left
}

fn said(folder: &Path, report: &SyncReport, left: &[String]) -> Output {
    let mut value = json!({
        "ok": left.is_empty(),
        "up": report.files_up,
        "moved": report.files_moved,
        "down": report.files_down,
        "deleted_here": report.deleted_here,
        "deleted_there": report.deleted_there,
        "left": left,
    });
    if !left.is_empty() {
        value["why"] = json!(Why::Unfinished);
    }
    let mut text = format!(
        "{}: {} files up, {} down, {} deleted here, {} on the drive\n",
        folder.display(),
        report.files_up,
        report.files_down,
        report.deleted_here,
        report.deleted_there
    );
    for line in left {
        text.push_str(&format!("not done: {line}\n"));
    }
    (value, text)
}

#[cfg(test)]
#[path = "folder_test.rs"]
mod folder_test;

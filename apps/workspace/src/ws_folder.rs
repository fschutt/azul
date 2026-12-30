//! The question for a folder that several people write to. Three pages need one: Groups (the groups file), Requests, and the sheet that shares
//! the workspace. All three ask with the same words, and a folder that one of them has already is one press away in the others: with
//! `//server/company` under Groups, the page Requests offers "company".

use std::path::Path;

use azul::prelude::*;
use azul_appkit::pieces;
use azworkspace_core::{
    team_file::Place,
    words::{Outcome, Words},
};

use crate::{
    ws::{Field, Ws},
    ws_actions::{Act, PathKind},
    ws_groups_ui::chip,
    ws_look::path_field,
};

/// The longest path of a folder.
pub(crate) const FOLDER_MAX: usize = 1024;

/// The folders that the workspace uses on this computer, each one once.
pub(crate) fn known(ws: &Ws) -> Vec<String> {
    let shared_in = ws.team.file.as_ref().and_then(|file| match &file.place {
        Place::Folder(path) => Some(path.as_str()),
        Place::Drive(_) => None,
    });
    let requests = ws.requests_ui.me.as_ref().map(|me| me.folder.as_str());
    let mut folders: Vec<String> = Vec::new();
    for folder in [Some(ws.workspace.folder.as_str()), shared_in, requests].into_iter().flatten() {
        if !folder.is_empty() && !folders.iter().any(|one| one == folder) {
            folders.push(folder.to_string());
        }
    }
    folders
}

/// The last part of the path: "company" for `//server/company`.
fn name_of(folder: &str) -> String {
    Path::new(folder).file_name().map_or_else(|| folder.to_string(), |name| name.to_string_lossy().into_owned())
}

/// The question: a button for each folder of `known`, and the field with the dialog of the system beside it.
pub(crate) fn question(app: &RefAny, known: &[String], which: Field, value: &str, id: &str) -> Vec<Dom> {
    let mut rows = Vec::new();
    if !known.is_empty() {
        let chips = known.iter().enumerate().map(|(at, folder)| chip(app, &name_of(folder), &format!("{id}-known-{at}"), Act::TakeFolder(which.clone(), folder.clone()), value.trim() == folder)).collect();
        rows.push(pieces::flex_row("gap: 8px; flex-wrap: wrap;", chips));
    }
    rows.push(path_field(app, which, value, "azworkspace-folder", "azworkspace-folder-placeholder", id, PathKind::Folder));
    rows
}

/// The folder as it was typed, when it is one of this computer. A sample run does not look at the disk.
pub(crate) fn checked(ws: &Ws, typed: &str) -> Outcome<String> {
    let folder = typed.trim();
    if folder.is_empty() || folder.chars().count() > FOLDER_MAX || folder.chars().any(char::is_control) {
        return Err(Words::new("azworkspace-folder-bad"));
    }
    if ws.services.sample_dns.is_none() && !Path::new(folder).is_dir() {
        return Err(Words::new("azworkspace-folder-missing").arg("folder", folder));
    }
    Ok(folder.to_string())
}

#[cfg(test)]
#[path = "ws_folder_test.rs"]
mod ws_folder_test;

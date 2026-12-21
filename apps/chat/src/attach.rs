//! How a file picked for a message is shared: a file inside the team drive's folder by its link (AzDrive has it for everyone who is
//! in the conversation and is signed in), any other file inside the message when it is small enough, else not at all. No window.

use std::path::{Component, Path};

use azul_chat_core::limits;
use azul_room_core::entry::Attachment;

/// What becomes of a picked file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Plan {
    /// Shared by its place in the team drive (`/`-separated, relative to the drive's folder).
    Link(String),
    /// Sent inside the message.
    Inline,
    /// Neither: it is too big to be copied into a message and lies outside the team drive.
    TooBig,
}

/// The plan for the file at `path` of `size` bytes, with the team drive's folder `drive_dir` (none: no team drive is set up).
pub(crate) fn plan(path: &Path, size: u64, drive_dir: Option<&Path>) -> Plan {
    if let Some(key) = drive_dir.and_then(|dir| key_in(dir, path)) {
        return Plan::Link(key);
    }
    if limits::fits_inline(size) {
        Plan::Inline
    } else {
        Plan::TooBig
    }
}

/// The key of `path` in the drive that lives in `dir`: its parts below `dir` joined by `/`. None for a file outside `dir`, the folder
/// itself, or a path with a part that is no plain name (`..`).
pub(crate) fn key_in(dir: &Path, path: &Path) -> Option<String> {
    let below = path.strip_prefix(dir).ok()?;
    let mut parts = Vec::new();
    for component in below.components() {
        match component {
            Component::Normal(name) => parts.push(name.to_str()?.to_string()),
            _ => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// The attachment a link into the team drive makes: its name is the last part of the key.
pub(crate) fn link_attachment(key: &str, size: u64) -> Attachment {
    let name = key.rsplit('/').next().unwrap_or(key).to_string();
    Attachment { name, size, link: key.to_string(), ..Attachment::default() }
}

/// The name a received file is saved under: its last part, without what no file name may hold (the sender chose the name).
pub(crate) fn save_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let clean: String = last.chars().map(|c| if c.is_control() || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c }).collect();
    let clean = clean.trim().trim_start_matches('.');
    if clean.is_empty() {
        String::from("file")
    } else {
        clean.to_string()
    }
}

#[cfg(test)]
#[path = "attach_test.rs"]
mod attach_test;

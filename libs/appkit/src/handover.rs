//! Handing a file to the system's share sheet (feature `azul`): the end of a phone's Export. A phone has no save dialog
//! (`FileDialog::save_bytes` answers false there), so an app writes the file into its own folder and offers it to the system's sheet -
//! Android's chooser, iOS's activity view - from which the person saves it to Files, mails it or sends it on. A desktop has no sheet
//! ([`can_share`] says so, and the app keeps its save dialog).
//!
//! The engine's answer is never silent (`ShareStatus`); [`Handed`] is it as plain data, in three cases an app tells apart: the sheet is up
//! (nothing to say), the platform has none (say where the file is, as before), the platform has one and it could not be shown (say why).
//! Every app that exports through a sheet calls [`hand_file`] and nothing else of the share API.

use std::path::Path;

use azul::{
    callbacks::CallbackInfo,
    dialog::{ShareRequest, ShareStatus},
    str::String as AzString,
};

/// What became of a request to the share sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Handed {
    /// The system's sheet is showing.
    Shown,
    /// The platform has no sheet (a desktop, a build without a backend): nothing was started. The reason is the engine's.
    Unavailable(String),
    /// The platform has a sheet and the request did not reach it: no app can take the file, it is over the limits or the system refused. The
    /// reason is for the person.
    Problem(String),
}

impl Handed {
    /// One word for a log line (`shown`, `unavailable`, `problem`).
    #[must_use]
    pub const fn word(&self) -> &'static str {
        match self {
            Self::Shown => "shown",
            Self::Unavailable(_) => "unavailable",
            Self::Problem(_) => "problem",
        }
    }

    /// Whether the sheet is showing.
    #[must_use]
    pub const fn is_shown(&self) -> bool {
        matches!(self, Self::Shown)
    }

    /// The reason to tell the person, where the platform has a sheet and could not show it.
    #[must_use]
    pub fn problem(&self) -> Option<&str> {
        match self {
            Self::Problem(why) => Some(why.as_str()),
            _ => None,
        }
    }
}

/// The engine's answer as a [`Handed`].
#[must_use]
pub fn handed(status: ShareStatus) -> Handed {
    match status {
        ShareStatus::Shown => Handed::Shown,
        ShareStatus::Unsupported(why) => Handed::Unavailable(why.as_str().to_string()),
        ShareStatus::Failed(why) | ShareStatus::Refused(why) => Handed::Problem(why.as_str().to_string()),
    }
}

/// Whether the platform can show a share sheet now: what a Share button asks before it shows itself.
#[must_use]
pub fn can_share(info: &CallbackInfo) -> bool {
    info.can_share()
}

/// Hands the file at `path` (a file this process can read: the app's own copy) to the share sheet, `title` its title. Call it from the
/// callback of the person's tap, or of the job that finished writing the file the tap asked for.
#[must_use]
pub fn hand_file(info: &mut CallbackInfo, path: &Path, title: &str) -> Handed {
    let request = ShareRequest::file(AzString::from(path.to_string_lossy().into_owned())).with_title(AzString::from(title));
    handed(info.share(request))
}

#[cfg(test)]
#[path = "handover_test.rs"]
mod handover_test;

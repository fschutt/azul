//! The ids of the import window's elements, for scripts and scenarios.

use azul::str::String as AzString;

pub const WINDOW: &str = "azlin-import";
pub const CHOOSE_FILE: &str = "__azimport_choose_file";
pub const CHOOSE_FOLDER: &str = "__azimport_choose_folder";
pub const FROM_DRAIN: &str = "__azimport_from_drain";
pub const COPIES: &str = "__azimport_copies";
pub const IMPORT: &str = "__azimport_import";
pub const CANCEL: &str = "__azimport_cancel";
pub const STOP: &str = "__azimport_stop";
pub const UNDO: &str = "__azimport_undo";
pub const UNDO_YES: &str = "__azimport_undo_yes";
pub const REPORT: &str = "__azimport_report";
pub const BACK: &str = "__azimport_back";
pub const COUNTS: &str = "__azimport_counts";
pub const LEFT: &str = "__azimport_left";
pub const NOTICE: &str = "__azimport_notice";
pub const EARLIER: &str = "__azimport_earlier";

#[must_use]
pub fn id(name: &str) -> AzString {
    AzString::from(name)
}

/// The Undo button of the past import `n` of the list.
#[must_use]
pub fn earlier(n: usize) -> AzString {
    AzString::from(format!("{EARLIER}_{n}"))
}

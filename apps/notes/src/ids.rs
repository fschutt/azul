//! Every DOM id AzNotes names, once, with the app's prefix (`__aznotes_`, as
//! the widgets' `__azul_`): user ruling 2026-10-02. Each is a `const AzString`
//! (`AzString::from_const_str` borrows the static bytes: no allocation, no
//! second copy); `.with_id(X)` takes it as it is.

use azul::str::String as AzString;

/// The editing host of the open note; its blocks are `__aznotes_note-body-<index>`.
pub const FOOTER: AzString = AzString::from_const_str("__aznotes_footer");
/// The band of the Home tab: the place, the page's title, the buttons and the bar.
pub const BAND: AzString = AzString::from_const_str("__aznotes_band");
pub const FRAME: AzString = AzString::from_const_str("__aznotes_frame");
pub const NOTE_BODY: AzString = AzString::from_const_str("__aznotes_note-body");
/// The read-only host of a printed note or a version.
pub const NOTE_PRINT: AzString = AzString::from_const_str("__aznotes_note-print");
/// A version of the history: `__aznotes_version-<index>`.
pub const RIBBON: AzString = AzString::from_const_str("__aznotes_ribbon");
pub const SEARCH: AzString = AzString::from_const_str("__aznotes_search");
pub const SIDEBAR: AzString = AzString::from_const_str("__aznotes_sidebar");
pub const VERSION_PREFIX: AzString = AzString::from_const_str("__aznotes_version-");

pub const ABOUT: AzString = AzString::from_const_str("__aznotes_about");
pub const DELETE_FOREVER: AzString = AzString::from_const_str("__aznotes_delete-forever");
pub const EDITOR_PANE: AzString = AzString::from_const_str("__aznotes_editor-pane");
pub const HISTORY: AzString = AzString::from_const_str("__aznotes_history");
pub const HISTORY_CLOSE: AzString = AzString::from_const_str("__aznotes_history-close");
pub const HISTORY_CHANGES: AzString = AzString::from_const_str("__aznotes_history-changes");
pub const HISTORY_DETAIL: AzString = AzString::from_const_str("__aznotes_history-detail");
pub const HISTORY_RESTORE: AzString = AzString::from_const_str("__aznotes_history-restore");
pub const HISTORY_VERSION: AzString = AzString::from_const_str("__aznotes_history-version");
pub const HISTORY_VERSIONS: AzString = AzString::from_const_str("__aznotes_history-versions");
pub const NOTE_SCROLL: AzString = AzString::from_const_str("__aznotes_note-scroll");
pub const NOTES_AREA: AzString = AzString::from_const_str("__aznotes_notes-area");
pub const RESTORE_NOTE: AzString = AzString::from_const_str("__aznotes_restore-note");
pub const SETTING_AUTOSAVE: AzString = AzString::from_const_str("__aznotes_setting-autosave");
pub const SETTING_FOLDER: AzString = AzString::from_const_str("__aznotes_setting-folder");
pub const SETTING_RELOAD: AzString = AzString::from_const_str("__aznotes_setting-reload");
pub const SETTING_TEXT_SIZE: AzString = AzString::from_const_str("__aznotes_setting-text-size");
pub const SETTING_VERSIONS: AzString = AzString::from_const_str("__aznotes_setting-versions");
pub const SETTINGS: AzString = AzString::from_const_str("__aznotes_settings");
pub const SHEET_BACKDROP: AzString = AzString::from_const_str("__aznotes_sheet-backdrop");
pub const SHEET_CANCEL: AzString = AzString::from_const_str("__aznotes_sheet-cancel");
pub const SHEET_DELETE: AzString = AzString::from_const_str("__aznotes_sheet-delete");
pub const SHEET_FIELD: AzString = AzString::from_const_str("__aznotes_sheet-field");
pub const SHEET_LINK: AzString = AzString::from_const_str("__aznotes_sheet-link");
pub const SHEET_NEW_NOTEBOOK: AzString = AzString::from_const_str("__aznotes_sheet-new-notebook");
pub const SHEET_OK: AzString = AzString::from_const_str("__aznotes_sheet-ok");
pub const SHEET_OPEN: AzString = AzString::from_const_str("__aznotes_sheet-open");
pub const SHEET_REMOVE: AzString = AzString::from_const_str("__aznotes_sheet-remove");
pub const SHEET_RENAME_NOTEBOOK: AzString = AzString::from_const_str("__aznotes_sheet-rename-notebook");
pub const SHEET_TRASH_NOTEBOOK: AzString = AzString::from_const_str("__aznotes_sheet-trash-notebook");
pub const TRASH_BAR: AzString = AzString::from_const_str("__aznotes_trash-bar");

/// One of File's pages (`ui::pages`): `__aznotes_backstage-settings`.
#[must_use]
pub fn backstage_page(name: &str) -> AzString {
    AzString::from(format!("__aznotes_backstage-{name}"))
}

//! AzContacts: the address book of the Azlin apps (the plan:
//! azul-apps/planning/core/contacts.md), a heavy desktop program on azul's widget family (the
//! sidebar, the ribbon with the location, the Preview, the phone's drawer and sheets) that works the
//! same on a phone.
//!
//! The model is plain Rust, tested without a window, in azlin-contacts-core (so the Azlin Bridge's
//! CardDAV runs the same code); it keeps its module names here (`crate::contact`):
//! - [`vcard`]: vCard 3.0 / 4.0 content lines - folding, escaping, parameters, multiple values;
//! - [`contact`]: the contact and its vCard 3.0 / 4.0 form;
//! - [`book`]: the list - sort by first or last name (diacritics folded), letter sections, the A-Z jump, initials, search, groups;
//! - [`dupes`]: possible duplicates (same email, phone or name) and merging two contacts;
//! - [`store`]: one contacts/<uid>.vcf file per contact, loading, the import preview, export;
//! - [`sample`]: the --sample address book (300 contacts, the plan's special cards and duplicate pairs).
//!
//! The window is split by the parts of its frame, each with the tests that need no window next to it:
//! - plain logic (no azul types): `nav` (what the sidebar, the rail, the sheets, File's `...` and the
//!   place hold, the list's rows, the Call and Mail links), `recent` (the date a contact was added),
//!   `arrive` (the files that arrive from outside), `snapshot` (the state a scenario asks for);
//! - the frame: `ui_frame`, `ui_sidebar`, `ui_ribbon`, `ui_location`, `ui_list`, `ui_preview`,
//!   `ui_sheet`, `ui_more`, `ui_status`; what the commands do: `actions`; what leaves the app: `share`
//!   and `print`; the debug server's ops: `e2e_ops`;
//! - `ui`: the state, the start, the screens that replace the list (the edit form, the import
//!   preview, the merge screen), the settings page, the keys and the files.

pub use azcontacts_core::{book, contact, csv, dupes, sample, shared, store, vcard};

mod actions;
mod arrive;
mod commands;
mod e2e_ops;
pub mod ids;
mod import_other;
pub mod l10n;
#[cfg(test)]
mod l10n_tests;
mod nav;
pub mod photo;
mod print;
mod recent;
mod server_book;
mod share;
mod snapshot;
mod ui_bar;
mod ui_frame;
mod ui_list;
mod ui_location;
mod ui_more;
mod ui_preview;
mod ui_ribbon;
mod ui_sheet;
mod ui_sidebar;
mod ui_status;

/// The window (the state, the screens that replace the list, the settings, the keys, the files).
pub mod ui;

/// Starts AzContacts (the switches are read from the command line).
pub fn start() {
    ui::start();
}

/// The entry point of the Android build: the activity loads the library and this constructor starts the app.
#[cfg(target_os = "android")]
#[ctor::ctor(unsafe)]
fn azul_android_init() {
    start();
}

//! What arrives in AzContacts from outside, and what becomes of it: a file given on the command
//! line, dropped on the window, picked in the import screen or typed there, and (once the engine's
//! open handler, `set_open_handler`, is on master) the files the system sends to the app -
//! "Open with", "Share to". ONE rule serves every way in: a `.vcf` or `.csv` file opens as the
//! import preview (`ui::open_import_file`).
//!
//! The questions every app asks of an arriving file - the extension, whether it is there and is a
//! file, how large it is - and the words for a refusal are azul-appkit's (`azul_appkit::arrive`);
//! this module holds AzContacts' own part: which files are meant ([`is_contacts_file`],
//! [`CONTACT_EXTENSIONS`]) and how large one may be ([`MAX_FILE_BYTES`]). It names no azul type, so
//! its tests run anywhere.
//!
//! The document types the app will declare for the system (`[[app.documents]]` of
//! scripts/demo_apps.toml, in the commit that wires the open handler) are the ones of
//! [`CONTACT_EXTENSIONS`]: vCard (`vcf`, `vcard`) and CSV (`csv`).

use std::path::Path;

use azul_appkit::arrive::has_extension;

/// The most bytes of one file the import reads. A vCard with embedded photos for a few thousand
/// people is some tens of MiB; a larger file is no address book of a person: it is refused with the
/// reason, never cut (an import that silently loses its end is worse than none).
pub(crate) const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// The names (without the dot) of the files AzContacts imports: the document types it declares.
pub(crate) static CONTACT_EXTENSIONS: [&str; 3] = ["vcf", "vcard", "csv"];

/// Whether the file's name says it is one AzContacts imports (the case of the extension does not
/// matter).
#[must_use]
pub(crate) fn is_contacts_file(path: &Path) -> bool {
    has_extension(path, &CONTACT_EXTENSIONS)
}

#[cfg(test)]
#[path = "arrive_test.rs"]
mod arrive_test;

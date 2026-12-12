//! What leaves the app: a link opened with the system's handler (a `tel:` link starts the dialer, a
//! `mailto:` link the mail program, on a phone through an activity or `UIApplication`, on a desktop
//! through the opener of the platform) and the platform's share sheet.
//!
//! The share sheet is the system's (`azul_appkit::handover`: `can_share`, `hand_file`). A contact is shared as the file it is, a vCard
//! (`.vcf`) written into the `exports` folder of the data root and handed over from there - the card other apps and people's address books
//! take - not as pasted text. Where the platform has no share sheet the callers fall back to the export file in `exports/` (`actions.rs`).

use std::path::{Path, PathBuf};

use azul::callbacks::CallbackInfo;
use azul_appkit::handover::{self, Handed};

/// Opens `link` (`tel:+4970710000`, `mailto:anna@example.org`) with the system's handler; `false`
/// where nothing started (the link does not parse, the platform has no opener, no program handles
/// it). A headless or scripted run opens nothing and says `true`, as the engine's opener does.
#[must_use]
pub(crate) fn open_link(link: &str) -> bool {
    match azul::url::Url::parse(link).into_result() {
        Ok(url) => url.open(),
        Err(_) => false,
    }
}

/// Whether the platform has a share sheet to offer (asked of the engine whenever the window has a
/// `CallbackInfo` at hand).
#[must_use]
pub(crate) fn can_share(info: &CallbackInfo) -> bool {
    handover::can_share(info)
}

/// The folder of the data root the export commands write into, and a shared card too.
pub(crate) const EXPORTS_FOLDER: &str = "exports";

/// The most characters of a contact's name that go into its file's name.
const MAX_NAME_CHARS: usize = 64;

/// The file name of a contact's vCard: the name as the person knows it, what a folder (or another app showing the name) may not hold left
/// out (a letter, a digit, a space, `-` and `_` stay), and `.vcf` at its end. A contact with no name is `contact.vcf`.
#[must_use]
pub(crate) fn vcard_file_name(display_name: &str) -> String {
    let cleaned: String = display_name
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_') { c } else { '_' })
        .take(MAX_NAME_CHARS)
        .collect();
    let base = cleaned.trim();
    format!("{}.vcf", if base.is_empty() { "contact" } else { base })
}

/// Writes the contact's vCard into the exports folder under [`vcard_file_name`] and hands the file to the share sheet, `name` the
/// contact's name and the sheet's title; says where the file is and what became of the share.
///
/// # Errors
/// The system's reason when the folder or the file could not be written.
pub(crate) fn share_vcard(root: &Path, info: &mut CallbackInfo, name: &str, vcard: &str) -> std::io::Result<(PathBuf, Handed)> {
    let key = format!("{EXPORTS_FOLDER}/{}", vcard_file_name(name));
    let path = azul_appkit::data::local_path(root, &key);
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(&path, vcard)?;
    let handed = handover::hand_file(info, &path, name);
    Ok((path, handed))
}

#[cfg(test)]
#[path = "share_test.rs"]
mod share_test;

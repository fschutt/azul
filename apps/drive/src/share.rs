//! Share on a phone: the quick-action sheet's Share row hands a FILE of this computer to the platform's
//! share sheet (`CallbackInfo::share`, WP-F's: `ShareRequest::file(path)`), where the platform has one
//! (`can_share()`). The row is there only for a file on a drive on this computer: a cloud file has no path to
//! hand over (its link is Share > Copy link, `Action::Share`), a folder is not a file.
//!
//! WP-F's calls (`azul::dialog::{ShareRequest, ShareStatus}`, `CallbackInfo::{can_share, share}`) are behind the
//! cargo feature `share`, which is on by default; every such call site is marked `WP-F share`. Without the
//! feature (`--no-default-features`) the platform can share nothing as far as AzDrive knows, and the sheet has
//! no Share row. A desktop answers `can_share()` with false, so the row shows on a phone's share sheet only.

use azul::prelude::*;

use crate::{browse::Entry, DriveState};

/// Whether the platform has a share sheet to hand a file to: asked at the long press, kept in
/// `DriveState::can_share` for the sheet's build.
#[cfg(feature = "share")]
pub(crate) fn available(info: &CallbackInfo) -> bool {
    // WP-F share: `CallbackInfo::can_share()`
    info.can_share()
}

/// Without WP-F's calls (the feature `share` is off): no share sheet.
#[cfg(not(feature = "share"))]
pub(crate) fn available(_info: &CallbackInfo) -> bool {
    false
}

/// Whether the sheet of `entry` has a Share row: the platform shares, and the entry is a file of a drive on
/// this computer.
#[must_use]
pub(crate) fn row_shown(can_share: bool, entry: &Entry, cloud: bool) -> bool {
    can_share && !cloud && !entry.is_folder
}

/// Hands the file `key` of the open drive to the platform's share sheet.
#[cfg(feature = "share")]
pub(crate) fn share_item(info: &mut CallbackInfo, s: &mut DriveState, key: &str) {
    use azul::{
        dialog::{ShareRequest, ShareStatus},
        str::String as AzString,
    };
    use azul_appkit::l10n::Phrase;
    let Some(index) = s.current_drive() else {
        return;
    };
    let path = match s.local_item(index, key) {
        Ok(Some(path)) => path,
        Ok(None) => return,
        Err(e) => {
            s.warn(crate::l10n::drive_error_text(&e));
            return;
        }
    };
    // WP-F share: `ShareRequest::file(path)`, its status
    let request = ShareRequest::file(AzString::from(path.display().to_string()));
    match info.share(request) {
        ShareStatus::Shown => println!("AZDRIVE_SHARED {key}"),
        ShareStatus::Unsupported(why) | ShareStatus::Failed(why) | ShareStatus::Refused(why) => {
            s.warn(Phrase::new("azdrive-share-not-shown").arg("why", why.as_str()));
        }
    }
}

/// Without WP-F's calls: the row is never shown, so this is never asked.
#[cfg(not(feature = "share"))]
pub(crate) fn share_item(_info: &mut CallbackInfo, s: &mut DriveState, _key: &str) {
    s.warn(azul_appkit::l10n::Text::key("azdrive-share-unavailable"));
}

#[cfg(test)]
#[path = "share_test.rs"]
mod share_test;

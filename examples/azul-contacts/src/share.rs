//! What leaves the app: a link opened with the system's handler (a `tel:` link starts the dialer, a
//! `mailto:` link the mail program, on a phone through an activity or `UIApplication`, on a desktop
//! through the opener of the platform) and the platform's share sheet.
//!
//! The share sheet is WP-F's (`CallbackInfo::share(ShareRequest::text(..))`, `can_share()`): it is
//! not on master yet, so [`can_share`] and [`share_text`] are the ONE place that waits for it. The
//! callers are done: Share exists as a ribbon button, a sheet row and a menu row, and where the
//! platform has no share sheet it falls back to the export file in `exports/` (`actions.rs`).

use azul::callbacks::CallbackInfo;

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
/// `CallbackInfo` at hand). WP-F's `CallbackInfo::can_share` answers here once it lands; today no
/// platform does.
#[must_use]
pub(crate) fn can_share(_info: &CallbackInfo) -> bool {
    false
}

/// Hands `text` (a contact as vCard) to the platform's share sheet, `title` the contact's name;
/// `false` where it cannot (the caller offers the export file instead). WP-F's
/// `CallbackInfo::share(ShareRequest::text(text).with_title(title))` goes here.
#[must_use]
pub(crate) fn share_text(_info: &mut CallbackInfo, _title: &str, _text: &str) -> bool {
    false
}

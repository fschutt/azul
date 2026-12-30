//! Links that leave the app and links that come into it, each behind ONE function:
//!
//! - [`hand_out_link`]: a room's link goes to the people it is for. A phone opens the system's
//!   share sheet ("Share link", `ShareRequest::url`), a desktop copies the link ("Copy link"), and a
//!   phone whose sheet could not be shown copies it too: the button never does nothing;
//! - [`on_open`]: the app's open handler, installed once at the window's start. A link of the
//!   `azlin` scheme the system hands over (a mail, a message, an invitation from AzCalendar) opens
//!   that room's view or its waiting room, as `--open` does. The manifest declares the scheme with
//!   the host `meet` (`[app.links] hosts`): Android's filter takes only those links, iOS has no host
//!   filter for a custom scheme, so [`room_link_of`] checks the host of what arrives.
//!
//! What arrives is capped: a link longer than [`MAX_LINK_CHARS`] is not a room's and is left out
//! with a line in the log. A call is never left for a link: while one is on (or a meeting is being
//! opened) the window says so and the link is dropped.

use azul::dialog::{OpenedKind, ShareRequest, ShareStatus};

use super::*;

/// The longest link an open request is taken up for, characters. A room link is about a hundred
/// (`azlin://meet/<26 characters>#<26 characters>`); more is something else.
pub(crate) const MAX_LINK_CHARS: usize = 2048;

/// The host of the `azlin` links this app opens (`azlin://meet/<room>`); the links of the other
/// Azlin apps (`azlin://drive/...`) are theirs.
pub(crate) const LINK_HOST: &str = "meet";

/// The scheme of the links this app opens, with its separator.
const SCHEME: &str = "azlin://";

/// How many characters of what arrived a log line quotes.
const QUOTED_CHARS: usize = 60;

/// The room link `text` is, as it is to be opened: `Some` for an `azlin://meet/...` link that
/// reads as a room (an id or a code, its invite secret behind `#`), `None` for another host of the
/// scheme, a text over [`MAX_LINK_CHARS`], or a link no room has.
#[must_use]
pub(crate) fn room_link_of(text: &str) -> Option<String> {
    let link = text.trim();
    if link.chars().count() > MAX_LINK_CHARS {
        return None;
    }
    // `get` and not a slice: a text that is not ASCII there is no scheme, and no boundary panics
    let head = link.get(..SCHEME.len())?;
    if !head.eq_ignore_ascii_case(SCHEME) {
        return None;
    }
    let host = link[SCHEME.len()..].split(['/', '?', '#']).next().unwrap_or("");
    (host.eq_ignore_ascii_case(LINK_HOST) && rooms::parse_room_link(link).is_some()).then(|| link.to_string())
}

/// The key of the button that hands a link out: "Copied" after a copy, else "Share link" on a
/// phone (`share`) and "Copy link" on a desktop.
#[must_use]
pub(crate) const fn link_button_key(copied: bool, share: bool) -> &'static str {
    if copied {
        "azmeet-copied"
    } else if share {
        "azmeet-share-link"
    } else {
        "azmeet-copy-link"
    }
}

/// What handing a link out did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinkOut {
    /// The system's share sheet is up.
    Shared,
    /// The clipboard is asked to take the link: [`on_copy_answer`] hears whether it did.
    Copying,
}

/// Which text was copied last, for the button that says "Copied" when the clipboard has answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CopiedText {
    /// The link of the meeting that is open.
    Meeting,
    /// The link of the room whose page is open.
    Room,
    /// The address of this computer, for a direct call.
    Address,
}

/// The clipboard has answered the last copy: its button says "Copied", or the notice says why it does not.
pub(crate) extern "C" fn on_copy_answer(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let Some(heard) = s.copying.heard(&mut info) else {
        return Update::DoNothing;
    };
    let trouble = azul_appkit::copying::trouble(heard.answer);
    let copied = trouble.is_none();
    match heard.kept {
        CopiedText::Meeting => {
            if let Some(room) = s.room.as_mut() {
                room.copied = copied;
            }
        }
        CopiedText::Room => s.room_copied = copied,
        CopiedText::Address => s.direct.copied = copied,
    }
    if let Some(key) = trouble {
        s.notice = Text::key(key);
    }
    Update::RefreshDom
}

/// Hands `link` out: through the system's share sheet when `share` (a phone's window) and the
/// platform has one, else onto the clipboard; a sheet that could not be shown falls back to the
/// clipboard, and the log says why.
pub(crate) fn hand_out_link(info: &mut CallbackInfo, link: &str, share: bool) -> LinkOut {
    if share && info.can_share() {
        let title = t("azmeet-share-link-title");
        match info.share(ShareRequest::url(link).with_title(title.as_str())) {
            ShareStatus::Shown => return LinkOut::Shared,
            ShareStatus::Unsupported(why) | ShareStatus::Failed(why) | ShareStatus::Refused(why) => {
                eprintln!("[azmeet] the link could not be shared ({}): it is copied instead", why.as_str());
            }
        }
    }
    copy_text(info, link);
    LinkOut::Copying
}

/// The first characters of what arrived, for a log line.
fn quoted(text: &str) -> String {
    text.chars().take(QUOTED_CHARS).collect()
}

/// The app's open handler: the links the system asks this app to open. One room opens, the last
/// link of a request that names one; what is no link of a room is left out and logged.
pub(crate) extern "C" fn on_open(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(request) = info.get_open_request().into_option() else {
        return Update::DoNothing;
    };
    let mut link = None;
    for item in request.items.as_ref() {
        match item.kind {
            OpenedKind::Url => match room_link_of(item.text.as_str()) {
                Some(found) => link = Some(found),
                None => eprintln!("[azmeet] not opened: {:?} is no link of a room of this app", quoted(&said::link(item.text.as_str()))),
            },
            OpenedKind::File | OpenedKind::Text => {
                eprintln!("[azmeet] not opened: this app opens links, not {:?}", quoted(item.name.as_str()));
            }
        }
    }
    match link {
        Some(link) => open_asked(&mut data, &mut info, link),
        None => Update::DoNothing,
    }
}

/// Opens the room of `link` now, or keeps it for the start's steps while this device's identity is
/// not loaded (a link that started the app arrives before it).
pub(crate) fn open_asked(data: &mut RefAny, info: &mut CallbackInfo, link: String) -> Update {
    {
        let Some(mut s) = data.downcast_mut::<MeetState>() else {
            return Update::DoNothing;
        };
        if s.identity.is_none() {
            s.asked_link = Some(link);
            // A link the person opened asks for the device's key: the keychain is asked now.
            drop(s);
            crate::device_identity::load_identity_asked(data, info);
            return Update::DoNothing;
        }
        // a call, a waiting room or a meeting being opened is not left for a link
        if s.room.as_ref().is_some_and(|room| room.stage != Stage::Start || room.busy) {
            eprintln!("[azmeet] not opened: a meeting is on, {:?}", quoted(&said::link(&link)));
            s.notice = Text::key("azmeet-open-busy");
            return Update::RefreshDom;
        }
    }
    open_link(data, info, &link)
}

#[cfg(test)]
#[path = "share_test.rs"]
mod share_test;

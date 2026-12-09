//! The footer line of the frame (azul's `StatusBar`): the unread messages (a click opens the first conversation that has some), where
//! the chats are kept (this device alone, or backed up to the team drive and how much waits) and the notice of the last thing that was
//! done (what could not be written, a limit that was hit). A phone's footer speaks only when there is a notice.

use azul::{callbacks::ButtonOnClickCallbackType, prelude::*, widgets::{StatusBar, StatusBarSegment}};
use azul_appkit::l10n::{t, t_args, Arg};

use crate::{
    actions::{self, Action},
    ids,
    ui::{BackupState, ChatApp, Facts},
};

/// Whether the footer has nothing to say. A phone has no standing status line (the rail holds the badges): its footer speaks only
/// when there is a notice.
#[must_use]
pub(crate) fn is_silent(phone: bool, notice: &str) -> bool {
    phone && notice.is_empty()
}

/// The words for where the chats are kept.
#[must_use]
pub(crate) fn storage_words(backup: &BackupState) -> String {
    if !backup.signed_in {
        t("azchat-status-local")
    } else if !backup.on {
        t("azchat-status-backup-off")
    } else if backup.waiting > 0 {
        t_args("azchat-backup-waiting", &[("count", Arg::from(backup.waiting))])
    } else {
        t("azchat-status-backup-ok-words")
    }
}

/// The footer: the unread, the storage, the notice. A phone's footer holds the notice alone.
pub(crate) fn footer(s: &ChatApp, app: &RefAny, facts: &Facts) -> Dom {
    if is_silent(s.phone, &s.notice) {
        return Dom::create_div();
    }
    if s.phone {
        return StatusBar::create(vec![StatusBarSegment::create(s.notice.as_str())]).dom().with_id(ids::STATUS);
    }
    let mut segments = Vec::new();
    if facts.unread > 0 {
        segments.push(
            StatusBarSegment::create(t_args("azchat-status-unread", &[("count", Arg::from(facts.unread))]))
                .with_on_click(actions::action_ref(app, Action::NextUnread), actions::on_action as ButtonOnClickCallbackType),
        );
    }
    segments.push(
        StatusBarSegment::create(storage_words(&s.backup))
            .with_on_click(actions::action_ref(app, Action::OpenStorage), actions::on_action as ButtonOnClickCallbackType),
    );
    if s.net.peer_count() > 0 {
        segments.push(StatusBarSegment::create(t_args("azchat-status-direct", &[("count", Arg::from(s.net.peer_count()))])));
    }
    if !s.notice.is_empty() {
        segments.push(StatusBarSegment::create(s.notice.as_str()));
    }
    StatusBar::create(segments).dom().with_id(ids::STATUS)
}

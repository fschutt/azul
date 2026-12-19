//! The footer line of the frame: the notice of the last thing that was done (what could not be written, a limit that was hit), while
//! there is one. Where the chats are kept has its words here too (`storage_words`, the Storage page's line).

use azul::{prelude::*, widgets::StatusBarSegment};
use azul_appkit::l10n::{t, t_args, Arg};

use crate::{
    ids,
    ui::{BackupState, ChatApp, Facts},
};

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

/// The footer: the notice, while there is one. The unread count is the badge of the conversation rows and the storage has its page
/// (File > Storage), so no bar stands at the foot of the window otherwise.
pub(crate) fn footer(s: &ChatApp, app: &RefAny, facts: &Facts) -> Dom {
    let _ = (app, facts);
    if s.notice.is_empty() {
        return Dom::create_div();
    }
    azul_appkit::notice::strip(vec![StatusBarSegment::create(s.notice.as_str())]).with_id(ids::STATUS)
}

#[cfg(test)]
#[path = "ui_status_test.rs"]
mod ui_status_test;

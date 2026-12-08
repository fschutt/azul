//! The footer line of the frame (azul's `StatusBar`): how many contacts there are, the possible
//! duplicates that wait for a look (a click opens the merge screen) and the notice of the last
//! thing that was done (an export's path, a deleted contact, what could not be written). The command
//! line of the wireframe: idle it says the status.

use azul::{callbacks::ButtonOnClickCallbackType, prelude::*, widgets::{StatusBar, StatusBarSegment}};
use azul_appkit::l10n::{t_args, Arg};

use crate::{
    actions::{self, Action},
    ids,
    ui::{ContactsApp, Facts},
};

/// Whether the footer has nothing to say. A phone has no standing status line (the rail holds the badge of
/// the possible duplicates, the list names its count): its footer speaks only when there is a notice.
#[must_use]
pub(crate) fn is_silent(phone: bool, notice: &str) -> bool {
    phone && notice.is_empty()
}

/// The footer: the count, the duplicates, the notice. A phone's footer holds the notice alone.
pub(crate) fn footer(s: &ContactsApp, app: &RefAny, facts: &Facts) -> Dom {
    if is_silent(s.phone, &s.notice) {
        return Dom::create_div();
    }
    if s.phone {
        return StatusBar::create(vec![StatusBarSegment::create(s.notice.as_str())])
            .dom()
            .with_id(ids::CONTACTS_STATUS);
    }
    let dupes = facts.counts.duplicates;
    let mut segments = vec![StatusBarSegment::create(t_args(
        "azcontacts-status-contacts",
        &[("count", Arg::from(s.book.len()))],
    ))];
    if dupes > 0 {
        segments.push(
            StatusBarSegment::create(t_args("azcontacts-status-duplicates", &[("count", Arg::from(dupes))]))
                .with_on_click(actions::action_ref(app, Action::Duplicates), actions::on_action as ButtonOnClickCallbackType),
        );
    }
    if !s.notice.is_empty() {
        segments.push(StatusBarSegment::create(s.notice.as_str()));
    }
    StatusBar::create(segments).dom().with_id(ids::CONTACTS_STATUS)
}

#[cfg(test)]
#[path = "ui_status_test.rs"]
mod ui_status_test;

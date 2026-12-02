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

/// The footer: the count, the duplicates, the notice.
pub(crate) fn footer(s: &ContactsApp, app: &RefAny, facts: &Facts) -> Dom {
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

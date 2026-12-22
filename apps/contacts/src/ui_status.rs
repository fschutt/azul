//! The footer line of the frame: the notice of the last thing that was done (an export's path, a deleted contact, what could not be
//! written), while there is one. The count of the contacts is line 1 of the band and the possible duplicates are a row of the sidebar.

use azul::{prelude::*, widgets::StatusBarSegment};

use crate::{
    ids,
    ui::{ContactsApp, Facts},
};

/// The footer: the notice, while there is one. The count of the contacts is line 1 of the band and the possible duplicates are a row of
/// the sidebar, so no bar stands at the foot of the window otherwise.
pub(crate) fn footer(s: &ContactsApp, app: &RefAny, facts: &Facts) -> Dom {
    let _ = (app, facts);
    if s.notice.is_empty() {
        return Dom::create_div();
    }
    azul_appkit::notice::strip(vec![StatusBarSegment::create(s.notice.as_str())]).with_id(ids::CONTACTS_STATUS)
}

#[cfg(test)]
#[path = "ui_status_test.rs"]
mod ui_status_test;

//! The location block at the head of the ribbon's File tab (azul's `LocationBar`): "Workbooks" as the parent line, the shown workbook's
//! name big and bold under it. The crumb opens the list of workbooks and the `...` beside the name opens File's other pages (Info, New,
//! Save, Export, Close). The name is no field: a person edits in the three rows of the Home tab.

use azul::{
    callbacks::{CallbackInfo, LocationOnEventCallbackType, RefAny, Update},
    dom::Dom,
    widgets::{LocationBar, LocationCrumb, LocationEvent, LocationEventKind},
};
use azul_appkit::l10n::t;

use crate::{AppState, BACKSTAGE_ITEMS};

/// The tag of the "Workbooks" crumb.
const WORKBOOKS: usize = 1;

/// The page of the backstage that lists the workbooks.
#[must_use]
pub(crate) fn open_pane() -> usize {
    BACKSTAGE_ITEMS.iter().position(|item| *item == "Open").unwrap_or(0)
}

/// The location block of the File tab.
#[must_use]
pub(crate) fn location(s: &AppState, app: &RefAny, window_width: f32) -> Dom {
    let block = LocationBar::create(s.doc.title.clone())
        .with_parent(LocationCrumb::create(t("azsheets-location-workbooks"), WORKBOOKS))
        .with_editable(false)
        .with_more(true)
        .with_on_event(app.clone(), on_location as LocationOnEventCallbackType)
        .dom();
    if !crate::backstage_shown(s) {
        return block;
    }
    // while the File pages are the body, the band's search line searches the names of the pages and their settings
    azul_appkit::pages_view::location_with_search(block, azul_appkit::command_bar::command_bar::<AppState>(app, s, window_width))
}

/// The block's reports: the crumb opens the list of workbooks, `...` File's first page.
extern "C" fn on_location(mut data: RefAny, mut info: CallbackInfo, event: LocationEvent) -> Update {
    let pane = match event.kind {
        LocationEventKind::CrumbClicked if event.tag == WORKBOOKS => open_pane(),
        LocationEventKind::MoreClicked => 0,
        _ => return Update::DoNothing,
    };
    crate::with_app(&mut data, &mut info, |info, app, s| crate::backstage_pane(info, app, s, pane))
}

#[cfg(test)]
#[path = "ui_location_test.rs"]
mod ui_location_test;

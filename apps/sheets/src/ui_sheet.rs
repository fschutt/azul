//! The phone's quick-action sheet for an open workbook (azul's `ActionSheet`): Show, switch collaboration on or off, the exports (CSV,
//! PDF: written into the exports folder, then handed to the person by `share_out`), Close. It opens from a long press on a
//! workbook's row of the sidebar and lies over the whole frame; a scrim tap or Escape closes it. A desktop has no sheet (it has the
//! ribbon, the File pages and the keys). While the quick actions of a worksheet are open (`ui_worksheet`), its sheet takes the place.

use azul::{
    callbacks::{ActionSheetOnEventCallbackType, CallbackInfo, RefAny, Update},
    dom::Dom,
    widgets::{ActionSheet, ActionSheetEvent, ActionSheetEventKind, ActionSheetItem},
};
use azul_appkit::l10n::{label, t};

use crate::{Action, AppState};

/// The rows of the sheet, by tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    Show,
    Collab,
    ExportCsv,
    ExportPdf,
    Close,
}

impl Row {
    /// The tag of the row.
    #[must_use]
    pub(crate) const fn tag(self) -> usize {
        match self {
            Self::Show => 1,
            Self::Collab => 2,
            Self::ExportCsv => 3,
            Self::ExportPdf => 4,
            Self::Close => 5,
        }
    }

    /// The row a tag names.
    #[must_use]
    pub(crate) const fn of_tag(tag: usize) -> Option<Self> {
        match tag {
            1 => Some(Self::Show),
            2 => Some(Self::Collab),
            3 => Some(Self::ExportCsv),
            4 => Some(Self::ExportPdf),
            5 => Some(Self::Close),
            _ => None,
        }
    }

    /// The export a row runs on the workbook once it is shown; `None` for the other rows.
    #[must_use]
    pub(crate) const fn export(self) -> Option<Action> {
        match self {
            Self::ExportCsv => Some(Action::ExportCsv),
            Self::ExportPdf => Some(Action::ExportPdf),
            _ => None,
        }
    }
}

/// The key of the collaboration row's words: it offers the state it would switch to.
#[must_use]
pub(crate) const fn collab_key(on: bool) -> &'static str {
    if on {
        "azsheets-sheet-collab-off"
    } else {
        "azsheets-sheet-collab-on"
    }
}

/// The sheet over the frame, when a phone has one open.
#[must_use]
pub(crate) fn sheet(s: &AppState, app: &RefAny, phone: bool) -> Option<Dom> {
    if let Some(worksheet) = crate::ui_worksheet::sheet(s, app, phone) {
        return Some(worksheet);
    }
    let id = s.sheet_book.clone().filter(|_| phone)?;
    let (title, sync, collab) = s.row_of(&id)?;
    let sheet = ActionSheet::create()
        .with_title(title, t(sync.key()))
        .with_open(true)
        .with_on_event(app.clone(), on_sheet as ActionSheetOnEventCallbackType)
        .with_item(ActionSheetItem::create(label("azsheets-sheet-show"), "grid_on", Row::Show.tag()))
        .with_item(ActionSheetItem::create(label(collab_key(collab)), "group_add", Row::Collab.tag()))
        .with_item(ActionSheetItem::create(label("azsheets-sheet-export-csv"), "description", Row::ExportCsv.tag()))
        .with_item(ActionSheetItem::create(label("azsheets-sheet-export-pdf"), "picture_as_pdf", Row::ExportPdf.tag()))
        .with_item(ActionSheetItem::create(label("azsheets-sheet-close"), "close", Row::Close.tag()));
    Some(sheet.dom())
}

/// A row chosen runs on the workbook the sheet was opened for; a scrim tap closes the sheet.
extern "C" fn on_sheet(mut data: RefAny, mut info: CallbackInfo, event: ActionSheetEvent) -> Update {
    crate::with_app(&mut data, &mut info, |info, app, s| {
        let Some(id) = s.sheet_book.take() else {
            return;
        };
        if !matches!(event.kind, ActionSheetEventKind::ItemChosen) {
            return;
        }
        let Some(row) = Row::of_tag(event.tag) else {
            return;
        };
        match row {
            Row::Show => crate::switch_book(info, app, s, &id),
            Row::Collab => {
                let on = !matches!(s.row_of(&id), Some((_, _, true)));
                s.set_collab(&id, on);
            }
            Row::Close => crate::close_book(info, app, s, &id),
            Row::ExportCsv | Row::ExportPdf => {
                // the export runs on the workbook on screen: the one of the row is shown first
                crate::switch_book(info, app, s, &id);
                if let Some(action) = row.export() {
                    crate::act(info, app, s, action);
                }
            }
        }
    })
}

#[cfg(test)]
#[path = "ui_sheet_test.rs"]
mod ui_sheet_test;

//! The phone's quick-action sheet for an open deck (azul's `ActionSheet`): Show, switch
//! collaboration on or off, the exports (PDF, a `.show` copy: written into the exports folder,
//! then handed to the person by `commands::share_out`), Close. It opens from a long press on a
//! deck's row of the sidebar and lies over the whole frame; a scrim tap or Escape closes it. A
//! desktop has no sheet (it has the ribbon, the File pages and the keys).

use azul::{
    callbacks::{ActionSheetOnEventCallbackType, CallbackInfo, RefAny, Update},
    dom::Dom,
    widgets::{ActionSheet, ActionSheetEvent, ActionSheetEventKind, ActionSheetItem},
};
use azul_appkit::l10n::{label, t};

use crate::{
    app::{AppState, Command, Export},
    commands,
};

/// The rows of the sheet, by tag.
const SHOW: usize = 1;
const COLLAB: usize = 2;
const CLOSE: usize = 3;
const EXPORT_PDF: usize = 4;
const EXPORT_DECK: usize = 5;
const EXPORT_PPTX: usize = 6;

/// What a row of the sheet asks for deck `index`, whose collaboration is `collab` now.
#[must_use]
pub(crate) fn command_of(tag: usize, index: usize, collab: bool) -> Option<Command> {
    match tag {
        SHOW => Some(Command::SwitchDeck(index)),
        COLLAB => Some(Command::Collab(index, !collab)),
        EXPORT_PDF => Some(Command::ExportOf(index, Export::Pdf)),
        EXPORT_DECK => Some(Command::ExportOf(index, Export::Deck)),
        EXPORT_PPTX => Some(Command::ExportOf(index, Export::Pptx)),
        CLOSE => Some(Command::CloseDeckAt(index)),
        _ => None,
    }
}

/// The key of the collaboration row's words: it offers the state it would switch to.
#[must_use]
pub(crate) const fn collab_key(on: bool) -> &'static str {
    if on {
        "azshow-sheet-collab-off"
    } else {
        "azshow-sheet-collab-on"
    }
}

/// The sheet over the frame, when a phone has one open.
#[must_use]
pub(crate) fn sheet(st: &AppState, app: &RefAny, phone: bool) -> Option<Dom> {
    let index = st.sheet_deck.filter(|_| phone)?;
    let d = st.open.get(index)?;
    let sync = t(d.sync().key());
    let sheet = ActionSheet::create()
        .with_title(d.editor.deck.title.clone(), sync)
        .with_open(true)
        .with_on_event(app.clone(), on_sheet as ActionSheetOnEventCallbackType)
        .with_item(ActionSheetItem::create(label("azshow-sheet-show"), "slideshow", SHOW))
        .with_item(ActionSheetItem::create(label(collab_key(d.collab)), "group_add", COLLAB))
        .with_item(ActionSheetItem::create(label("azshow-sheet-export-pdf"), "picture_as_pdf", EXPORT_PDF))
        .with_item(ActionSheetItem::create(label("azshow-sheet-export-pptx"), "slideshow", EXPORT_PPTX))
        .with_item(ActionSheetItem::create(label("azshow-sheet-export-deck"), "file_download", EXPORT_DECK))
        .with_item(ActionSheetItem::create(label("azshow-sheet-close"), "close", CLOSE));
    Some(sheet.dom())
}

/// A row chosen runs its command on the deck the sheet was opened for; a scrim tap closes the sheet.
extern "C" fn on_sheet(mut data: RefAny, mut info: CallbackInfo, event: ActionSheetEvent) -> Update {
    let asked = match data.downcast_mut::<AppState>() {
        Some(mut st) => {
            let index = st.sheet_deck.take();
            let collab = index.and_then(|i| st.open.get(i)).is_some_and(|d| d.collab);
            index.map(|i| (i, collab))
        }
        None => return Update::DoNothing,
    };
    let command = match (event.kind, asked) {
        (ActionSheetEventKind::ItemChosen, Some((index, collab))) => command_of(event.tag, index, collab),
        _ => None,
    };
    match command {
        Some(command) => commands::run(&mut data, command, &mut info),
        None => Update::RefreshDom,
    }
}

#[cfg(test)]
#[path = "ui_sheet_test.rs"]
mod ui_sheet_test;

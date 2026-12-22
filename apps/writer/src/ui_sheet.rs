//! The phone's quick-action sheet for an open document (azul's `ActionSheet`): Show, switch
//! collaboration on or off, the exports (PDF, Word, Markdown: written into the exports folder, then handed to
//! the person by `commands::share_out`), Close. It opens from a long press on a document's row of the sidebar
//! and lies over the whole frame; a scrim tap or Escape closes it. A desktop has no sheet (it has
//! the ribbon, the File pages and the keys).

use azul::{
    callbacks::{ActionSheetOnEventCallbackType, CallbackInfo, RefAny, Update},
    dom::Dom,
    widgets::{ActionSheet, ActionSheetEvent, ActionSheetEventKind, ActionSheetItem},
};
use azul_appkit::{
    flow::Quick,
    l10n::{label, t},
    text_ribbon::TextTools,
};

use crate::{
    app::{AppState, Command, Export},
    commands,
};

/// The rows of the sheet, by tag.
const SHOW: usize = 1;
const COLLAB: usize = 2;
const CLOSE: usize = 3;
const EXPORT_PDF: usize = 4;
const EXPORT_MD: usize = 5;
const EXPORT_DOCX: usize = 6;

/// What a row of the sheet asks for document `index`, whose collaboration is `collab` now.
#[must_use]
pub(crate) fn command_of(tag: usize, index: usize, collab: bool) -> Option<Command> {
    match tag {
        SHOW => Some(Command::Switch(index)),
        COLLAB => Some(Command::Collab(index, !collab)),
        EXPORT_PDF => Some(Command::ExportOf(index, Export::Pdf)),
        EXPORT_MD => Some(Command::ExportOf(index, Export::Markdown)),
        EXPORT_DOCX => Some(Command::ExportOf(index, Export::Word)),
        CLOSE => Some(Command::Close(index)),
        _ => None,
    }
}

/// The key of the collaboration row's words: it offers the state it would switch to.
#[must_use]
pub(crate) const fn collab_key(on: bool) -> &'static str {
    if on {
        "azwriter-sheet-collab-off"
    } else {
        "azwriter-sheet-collab-on"
    }
}

/// The sheet over the frame, when a phone has one open.
#[must_use]
pub(crate) fn sheet(st: &AppState, app: &RefAny, phone: bool) -> Option<Dom> {
    let index = st.sheet_doc.filter(|_| phone)?;
    let doc = st.open.get(index)?;
    let sync = t(st.sync_of(index).key());
    let sheet = ActionSheet::create()
        .with_title(doc.shown_title(), sync)
        .with_open(true)
        .with_on_event(app.clone(), on_sheet as ActionSheetOnEventCallbackType)
        .with_item(ActionSheetItem::create(label("azwriter-sheet-show"), "description", SHOW))
        .with_item(ActionSheetItem::create(label(collab_key(doc.collab)), "group_add", COLLAB))
        .with_item(ActionSheetItem::create(label("azwriter-sheet-export-pdf"), "picture_as_pdf", EXPORT_PDF))
        .with_item(ActionSheetItem::create(label("azwriter-sheet-export-word"), "description", EXPORT_DOCX))
        .with_item(ActionSheetItem::create(label("azwriter-sheet-export-md"), "article", EXPORT_MD))
        .with_item(ActionSheetItem::create(label("azwriter-sheet-close"), "close", CLOSE));
    Some(sheet.dom())
}

/// A row chosen runs its command on the document the sheet was opened for; a scrim tap closes the sheet.
extern "C" fn on_sheet(mut data: RefAny, mut info: CallbackInfo, event: ActionSheetEvent) -> Update {
    let asked = match data.downcast_mut::<AppState>() {
        Some(mut st) => {
            let index = st.sheet_doc.take();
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

/// The tools of a phone's text. Bold, Italic and Underline are the band's, Undo is the rail's; the rest are the rows of the formatting menu.
pub(crate) static PHONE_TOOLS: [Quick; 19] = [
    Quick::Undo,
    Quick::Redo,
    Quick::Bold,
    Quick::Italic,
    Quick::Underline,
    Quick::Bullets,
    Quick::Numbers,
    Quick::Checklist,
    Quick::Heading1,
    Quick::Heading2,
    Quick::Heading3,
    Quick::Quote,
    Quick::Outdent,
    Quick::Indent,
    Quick::Strike,
    Quick::SizeUp,
    Quick::SizeDown,
    Quick::Highlight,
    Quick::FontColor,
];

/// The formatting menu over the frame, while a phone has it open: a row runs its formatting and closes the menu.
#[must_use]
pub(crate) fn format_sheet(st: &AppState, app: &RefAny, phone: bool) -> Option<Dom> {
    if !phone || !st.format_menu || st.doc().is_none() {
        return None;
    }
    let shown: Vec<Quick> = crate::ui_location::BAND_QUICK.iter().copied().chain([Quick::Undo]).collect();
    let tools = TextTools::create(app, &PHONE_TOOLS, Command::Quick, st.doc().map(|doc| &doc.editor));
    Some(tools.sheet(&shown, on_format_sheet as ActionSheetOnEventCallbackType))
}

/// A row chosen runs its formatting; any event (a row, the scrim, Escape) closes the menu.
extern "C" fn on_format_sheet(mut data: RefAny, mut info: CallbackInfo, event: ActionSheetEvent) -> Update {
    match data.downcast_mut::<AppState>() {
        Some(mut st) => st.format_menu = false,
        None => return Update::DoNothing,
    }
    let chosen = (event.kind == ActionSheetEventKind::ItemChosen).then(|| Quick::of_tag(event.tag)).flatten();
    match chosen {
        Some(quick) => commands::run(&mut data, Command::Quick(quick), &mut info),
        None => Update::RefreshDom,
    }
}

#[cfg(test)]
#[path = "ui_sheet_test.rs"]
mod ui_sheet_test;

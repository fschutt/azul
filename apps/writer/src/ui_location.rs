//! The two blocks of the ribbon's first tabs.
//!
//! The File tab shows the location (azul's `LocationBar`): "Documents" as the parent line, the shown document's title big and bold under
//! it. The crumb opens the list of documents and the `...` beside the title opens File's other pages (Info, New, Open, Save, Export,
//! Close), the backstage. There is no pen: a document's title is its first heading, so it is edited in the page.
//!
//! The Home tab shows the band, the three lines of every document app:
//!
//! - line 1, small and in a monospace font: where the caret is (`p. 2 / 5`). A person types a page (`3`), a heading (`#2`, `#budget`) or
//!   a line (`:40`) into it and Enter goes there (`crate::jump`);
//! - line 2, big: the title of the document, which the person changes in place (the text of the first heading);
//! - line 3: the search bar, which also takes `/commands` (`ui_search`), and on a desktop the quick actions of the Font and Paragraph
//!   groups at its right end ([`BAND_ROW`]).
//!
//! At the side of the lines stand four buttons of one size in a grid of two by two: bold, italic, underline and bullets. On a phone the
//! quick actions that are left stand in the rail. The view switch is the first button of the rail's quick group.

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, CallbackInfo, LocationOnEventCallbackType, RefAny, TextInputOnFocusLostCallbackType,
        TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType, Update,
    },
    dom::{Dom, VirtualKeyCode},
    widgets::{
        LocationBar, LocationCrumb, LocationEvent, LocationEventKind, OnTextInputReturn, SidebarQuickState, TextInputState,
        TextInputValid,
    },
};
use azul_appkit::{
    command_bar::command_bar,
    edit_line::{band_button, quick_icon},
    flow::{self, Quick},
    home_band::{Binding, HomeBand, Row, LEAD_PX},
    l10n::t,
};

use crate::{
    app::{command, AppState, BackstagePage, Command},
    commands::{on_command, run},
    ids, jump,
};

/// The tag of the "Documents" crumb.
const DOCUMENTS: usize = 1;

/// What the band names: the title of the shown document. With nothing open it is the app's own name.
#[must_use]
pub(crate) fn place(st: &AppState) -> String {
    st.doc().map_or_else(|| "AzWriter".to_string(), crate::model::DocumentModel::title)
}

/// The location block of the File tab.
#[must_use]
pub(crate) fn location(app: &RefAny, st: &AppState) -> Dom {
    LocationBar::create(place(st))
        .with_parent(LocationCrumb::create(t("azwriter-location-documents"), DOCUMENTS))
        .with_editable(false)
        .with_more(true)
        .with_on_event(app.clone(), on_location as LocationOnEventCallbackType)
        .dom()
}

/// The block's reports: the crumb opens the list of documents, `...` File's other pages.
extern "C" fn on_location(mut data: RefAny, mut info: CallbackInfo, event: LocationEvent) -> Update {
    let cmd = match event.kind {
        LocationEventKind::CrumbClicked if event.tag == DOCUMENTS => Command::OpenBackstage(BackstagePage::Open),
        LocationEventKind::MoreClicked => Command::OpenBackstage(BackstagePage::Info),
        // no pen: nothing is edited here
        _ => return Update::DoNothing,
    };
    crate::commands::run(&mut data, cmd, &mut info)
}

/// One button of the band: it runs `cmd`, a screen reader hears `name`. A `toggled` one is lit.
fn band_icon(app: &RefAny, icon: &str, name: &str, cmd: Command, toggled: Option<bool>, phone: bool) -> Dom {
    band_button(icon, name, command(app, cmd), on_command as ButtonOnClickCallbackType, toggled, None, phone)
}

/// The four buttons of the band's quadrant, the formatting a writer reaches for first: bold, italic, underline and the bullet list. The
/// rail does not offer them again.
pub(crate) static BAND_QUICK: [Quick; 4] = [Quick::Bold, Quick::Italic, Quick::Underline, Quick::Bullets];

/// The quick actions at the right end of a desktop's search line, in the order of Word's Home tab: the Font group (strike-through), then
/// the Paragraph group (numbers, checklist, quote, outdent, indent). The larger text, the marker and the ink stand in the rail and the
/// four of the quadrant above, so that no action stands twice on one screen; the smaller text and the code stand in the Font group.
pub(crate) static BAND_ROW: [Quick; 6] = [
    Quick::Strike,
    Quick::Numbers,
    Quick::Checklist,
    Quick::Quote,
    Quick::Outdent,
    Quick::Indent,
];

/// What the first line shows: the page the caret is on, of all the pages (`p. 2 / 5`). Empty with no document open.
#[must_use]
pub(crate) fn jump_place(st: &AppState) -> String {
    st.doc().map_or_else(String::new, |doc| {
        let starts = doc.pages.starts_for(doc.doc().block_count());
        jump::place_text(doc.pages.page_of(doc.editor.caret_block, doc.editor.caret_byte), starts.len())
    })
}

fn text_return(update: Update) -> OnTextInputReturn {
    OnTextInputReturn { update, valid: TextInputValid::Yes }
}

/// The title line reports text: it is kept, and taken when Enter is pressed or the line is left.
extern "C" fn on_title_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut st) = data.downcast_mut::<AppState>() {
        st.title_draft = Some(state.get_text().as_str().to_string());
    }
    text_return(Update::DoNothing)
}

/// Enter takes the title, Escape gives the change up.
extern "C" fn on_title_key(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    let update = match key {
        Some(VirtualKeyCode::Return) => run(&mut data, Command::SetTitle(state.get_text().as_str().to_string()), &mut info),
        Some(VirtualKeyCode::Escape) => {
            if let Some(mut st) = data.downcast_mut::<AppState>() {
                st.title_draft = None;
            }
            Update::RefreshDom
        }
        _ => Update::DoNothing,
    };
    text_return(update)
}

/// Leaving the title line takes the title.
extern "C" fn on_title_blur(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> Update {
    let pending = data.downcast_ref::<AppState>().is_some_and(|st| st.title_draft.is_some());
    if !pending {
        return Update::DoNothing;
    }
    run(&mut data, Command::SetTitle(state.get_text().as_str().to_string()), &mut info)
}

/// The first line reports text: it is kept until Enter goes there.
extern "C" fn on_jump_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut st) = data.downcast_mut::<AppState>() {
        st.jump_draft = Some(state.get_text().as_str().to_string());
    }
    text_return(Update::DoNothing)
}

/// Enter goes to the place the text names, Escape gives it up.
extern "C" fn on_jump_key(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    let update = match key {
        Some(VirtualKeyCode::Return) => run(&mut data, Command::Jump(state.get_text().as_str().to_string()), &mut info),
        Some(VirtualKeyCode::Escape) => {
            if let Some(mut st) = data.downcast_mut::<AppState>() {
                st.jump_draft = None;
            }
            Update::RefreshDom
        }
        _ => Update::DoNothing,
    };
    text_return(update)
}

/// Leaving the first line puts the place of the caret back in it.
extern "C" fn on_jump_blur(mut data: RefAny, _info: CallbackInfo, _state: TextInputState) -> Update {
    let Some(mut st) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    if st.jump_draft.take().is_some() {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// The band of the Home tab. On a phone it is the whole tab, on a desktop the groups follow it.
#[must_use]
pub(crate) fn band(app: &RefAny, st: &AppState, phone: bool, window_width: f32) -> Dom {
    let editor = st.doc().map(|d| &d.editor);
    // a quick action that is no toggle (Indent, Outdent, Quote) says no state; a toggle says whether it is on
    let lit = |quick: Quick| match flow::quick_state(quick, editor) {
        SidebarQuickState::Plain => None,
        state => Some(state == SidebarQuickState::On),
    };
    let quick = |quick: Quick| band_icon(app, quick.icon(), quick.key(), Command::Quick(quick), lit(quick), phone);
    let small = |quick: Quick| {
        quick_icon(quick.icon(), quick.key(), command(app, Command::Quick(quick)), on_command as ButtonOnClickCallbackType, lit(quick), None)
    };
    let (jump_row, title_row) = if st.doc().is_some() {
        let title = st.title_draft.clone().unwrap_or_else(|| place(st));
        let jump_text = st.jump_draft.clone().unwrap_or_else(|| jump_place(st));
        (
            Row::Edit(
                Binding::create(ids::JUMP_FIELD.as_str(), &jump_text, "azwriter-jump-field")
                    .with_on_text(app.clone(), on_jump_text as TextInputOnTextInputCallbackType)
                    .with_on_key(app.clone(), on_jump_key as TextInputOnVirtualKeyDownCallbackType)
                    .with_on_focus_lost(app.clone(), on_jump_blur as TextInputOnFocusLostCallbackType),
            ),
            Row::Edit(
                Binding::create(ids::TITLE_FIELD.as_str(), &title, "azwriter-title-field")
                    .with_on_text(app.clone(), on_title_text as TextInputOnTextInputCallbackType)
                    .with_on_key(app.clone(), on_title_key as TextInputOnVirtualKeyDownCallbackType)
                    .with_on_focus_lost(app.clone(), on_title_blur as TextInputOnFocusLostCallbackType),
            ),
        )
    } else {
        (Row::Hidden, Row::Text(place(st)))
    };
    let band = HomeBand::create(ids::BAND.as_str(), jump_row, title_row, command_bar::<AppState>(app, st, window_width))
        .with_buttons(BAND_QUICK.iter().map(|q| quick(*q)).collect())
        .with_quick_actions(BAND_ROW.iter().map(|q| small(*q)).collect())
        .with_phone(phone);
    if phone {
        band.dom()
    } else {
        band.with_width(LEAD_PX).dom()
    }
}

#[cfg(test)]
#[path = "ui_location_test.rs"]
mod ui_location_test;

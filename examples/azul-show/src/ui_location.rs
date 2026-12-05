//! The band of the File tab, the same three rows as in the other document apps:
//!
//! - where the person is: "Slide 3 of 11";
//! - the title of the shown deck, big and editable with a pencil (Enter or leaving the line gives the deck the title typed, one undo step,
//!   and the sidebar's row follows; Escape gives it up);
//! - the search line, which also takes `/commands` (`ui_search`).
//!
//! At the side of the two rows stand two buttons of one size: the notes (the pane that comes on demand) and the dots that open File's
//! other pages (Info, New, Open, Save, Export, Close), the backstage.

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, CallbackInfo, RefAny, TextInputOnFocusLostCallbackType, TextInputOnTextInputCallbackType,
        TextInputOnVirtualKeyDownCallbackType, Update,
    },
    dom::{Dom, VirtualKeyCode},
    str::String as AzString,
    widgets::{Button, OnTextInputReturn, TextInputState, TextInputValid},
};
use azul_appkit::{
    edit_line::{home_band, where_line, EditLine, EditLineSize},
    l10n::{label, t, t_args, Arg},
};

use crate::{
    app::{command, AppState, BackstagePage, Command},
    commands::on_command,
    ids, ui_search,
};

/// What the band names: the title of the shown deck. With nothing open it is the app's own name.
#[must_use]
pub(crate) fn place(st: &AppState) -> String {
    st.editor().map_or_else(|| "AzShow".to_string(), |e| e.deck.title.clone())
}

/// Where the person is, as the first row says it: the slide on the canvas and how many there are.
#[must_use]
pub(crate) fn where_text(st: &AppState) -> String {
    match st.editor() {
        Some(e) => t_args(
            "azshow-where",
            &[("n", Arg::from((e.current + 1).to_string())), ("count", Arg::from(e.deck.slides.len().to_string()))],
        ),
        None => t("azshow-status-no-deck"),
    }
}

/// The width and the height of one button of the band, px: both are the same size.
const fn button_px(phone: bool) -> (u32, u32) {
    if phone {
        (44, 38)
    } else {
        (36, 30)
    }
}

/// One icon button of the band: it runs `cmd`, a screen reader hears `name`.
fn band_icon(app: &RefAny, icon: &str, name: &str, cmd: Command, phone: bool) -> Dom {
    let (w, h) = button_px(phone);
    Dom::create_div()
        .with_css(format!(
            "display: flex; flex-direction: row; align-items: center; justify-content: center; flex-grow: 0; flex-shrink: 0; \
             width: {w}px; height: {h}px;"
        ))
        .with_child(
            Button::create(AzString::from(""))
                .with_icon(AzString::from(icon))
                .with_on_click(command(app, cmd), on_command as ButtonOnClickCallbackType)
                .dom()
                .with_accessibility_name(label(name))
                .with_css("margin: 0px;"),
        )
}

const fn done(update: Update) -> OnTextInputReturn {
    OnTextInputReturn { update, valid: TextInputValid::Yes }
}

/// What is typed in the title is kept; the window is not rebuilt for it (the line shows its own text).
extern "C" fn on_title_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut st) = data.downcast_mut::<AppState>() {
        st.rename_text = state.get_text().as_str().to_string();
        st.renaming = true;
    }
    done(Update::DoNothing)
}

/// Enter gives the deck the title typed, Escape gives it up.
extern "C" fn on_title_key(mut data: RefAny, mut info: CallbackInfo, _state: TextInputState) -> OnTextInputReturn {
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    let typed = match data.downcast_ref::<AppState>() {
        Some(st) if st.renaming => st.rename_text.clone(),
        _ => return done(Update::DoNothing),
    };
    match key {
        Some(VirtualKeyCode::Return) => done(crate::commands::run(&mut data, Command::Rename(typed), &mut info)),
        Some(VirtualKeyCode::Escape) => {
            if let Some(mut st) = data.downcast_mut::<AppState>() {
                st.renaming = false;
                st.rename_text.clear();
            }
            done(Update::RefreshDom)
        }
        _ => done(Update::DoNothing),
    }
}

/// Leaving the title gives the deck the title typed, when something was typed.
extern "C" fn on_title_blur(mut data: RefAny, mut info: CallbackInfo, _state: TextInputState) -> Update {
    let typed = match data.downcast_ref::<AppState>() {
        Some(st) if st.renaming => st.rename_text.clone(),
        _ => return Update::DoNothing,
    };
    crate::commands::run(&mut data, Command::Rename(typed), &mut info)
}

/// The band of the File tab.
#[must_use]
pub(crate) fn band(app: &RefAny, st: &AppState, phone: bool) -> Dom {
    let open = st.editor().is_some();
    let title = EditLine::create(ids::TITLE.as_str(), &place(st), "azshow-deck-title")
        .with_size(EditLineSize::Big)
        .with_weight(700)
        .with_pencil(open)
        .with_on_text(app.clone(), on_title_text as TextInputOnTextInputCallbackType)
        .with_on_key(app.clone(), on_title_key as TextInputOnVirtualKeyDownCallbackType)
        .with_on_focus_lost(app.clone(), on_title_blur as TextInputOnFocusLostCallbackType)
        .dom(phone);
    let side = Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-grow: 0; flex-shrink: 0; margin-left: 6px;")
        .with_child(band_icon(app, "notes", "azshow-notes-toggle", Command::ToggleNotes, phone))
        .with_child(band_icon(app, "more_horiz", "azshow-page-info", Command::OpenBackstage(BackstagePage::Info), phone));
    home_band(ids::BAND.as_str(), vec![where_line(&where_text(st), phone), title], side, ui_search::search(app, st))
}

#[cfg(test)]
#[path = "ui_location_test.rs"]
mod ui_location_test;

//! The row over the slides while the title of a section is typed: a line with the pen in front of it (azlin-appkit's edit line), shown
//! after the pen of a section header (in the thumbnails' column, the sorter) was pressed. Enter gives the section the title typed, one undo
//! step; Escape, and leaving the line without a change, give it up.
//!
//! ```text
//! +--------------------------------------------+
//! | [/] Introduction                           |   <- the row, over whatever view is shown
//! +--------------------------------------------+
//! | the slides                                 |
//! ```

use azul::{
    callbacks::{CallbackInfo, RefAny, TextInputOnFocusLostCallbackType, TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType, Update},
    dom::{Dom, VirtualKeyCode},
    widgets::{OnTextInputReturn, TextInputState, TextInputValid},
};
use azul_appkit::edit_line::{EditLine, EditLineSize};

use crate::{
    app::{AppState, Command},
    ids,
};

const fn done(update: Update) -> OnTextInputReturn {
    OnTextInputReturn { update, valid: TextInputValid::Yes }
}

/// What is typed is kept; the window is not rebuilt for it (the line shows its own text).
extern "C" fn on_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut st) = data.downcast_mut::<AppState>() {
        if let Some((_, typed)) = st.renaming_section.as_mut() {
            *typed = state.get_text().as_str().to_string();
        }
    }
    done(Update::DoNothing)
}

/// Enter gives the section the title typed, Escape gives it up.
extern "C" fn on_key(mut data: RefAny, mut info: CallbackInfo, _state: TextInputState) -> OnTextInputReturn {
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    let pending = data.downcast_ref::<AppState>().and_then(|st| st.renaming_section.clone());
    let Some((slide_id, typed)) = pending else {
        return done(Update::DoNothing);
    };
    match key {
        Some(VirtualKeyCode::Return) => done(crate::commands::run(&mut data, Command::RenameSection(slide_id, typed), &mut info)),
        Some(VirtualKeyCode::Escape) => {
            if let Some(mut st) = data.downcast_mut::<AppState>() {
                st.renaming_section = None;
            }
            done(Update::RefreshDom)
        }
        _ => done(Update::DoNothing),
    }
}

/// Leaving the line gives the section the title typed.
extern "C" fn on_blur(mut data: RefAny, mut info: CallbackInfo, _state: TextInputState) -> Update {
    let pending = data.downcast_ref::<AppState>().and_then(|st| st.renaming_section.clone());
    match pending {
        Some((slide_id, typed)) => crate::commands::run(&mut data, Command::RenameSection(slide_id, typed), &mut info),
        None => Update::DoNothing,
    }
}

/// The row over the slides, while a section's title is typed; `None` otherwise.
#[must_use]
pub(crate) fn rename_row(app: &RefAny, st: &AppState, phone: bool) -> Option<Dom> {
    let (_, typed) = st.renaming_section.as_ref()?;
    let line = EditLine::create(ids::SECTION_NAME.as_str(), typed, "azshow-section-name")
        .with_placeholder("azshow-section-name")
        .with_size(EditLineSize::Medium)
        .with_autofocus(true)
        .with_on_text(app.clone(), on_text as TextInputOnTextInputCallbackType)
        .with_on_key(app.clone(), on_key as TextInputOnVirtualKeyDownCallbackType)
        .with_on_focus_lost(app.clone(), on_blur as TextInputOnFocusLostCallbackType)
        .dom(phone);
    Some(
        Dom::create_div()
            .with_css(
                "display: flex; flex-direction: row; align-items: center; flex-grow: 0; flex-shrink: 0; padding: 4px 12px; \
                 border-bottom: 1px solid system:separator;",
            )
            .with_child(line),
    )
}

#[cfg(test)]
#[path = "ui_section_test.rs"]
mod ui_section_test;

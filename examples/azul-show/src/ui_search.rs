//! The band's search line: a line of text finds the next slide (or note) that holds it, a line that starts with `/` runs a command
//! (`/new slide`, `/theme`). The kit's `command_line_rules` reads the line and finds the command; this file is what AzShow registers and
//! what each command runs.

use azul::{
    callbacks::{CallbackInfo, RefAny, TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType, Update},
    dom::{Dom, VirtualKeyCode},
    widgets::{OnTextInputReturn, TextInputState, TextInputValid},
};
use azul_appkit::{
    command_line_rules::{parse, resolve, CommandSpec, Line},
    edit_line::{clear_field, search_line},
    l10n::{t_args, Arg},
};

use crate::{
    app::{AppState, Command, View, NEW_SLIDE_LAYOUT},
    find_ui, ids,
};

/// The registered commands, in the order a prefix offers them. A command's tag is its position in [`command_of`].
pub(crate) static COMMANDS: [CommandSpec; 20] = [
    CommandSpec { name: "new slide", tag: 0 },
    CommandSpec { name: "layout", tag: 1 },
    CommandSpec { name: "theme", tag: 2 },
    CommandSpec { name: "present", tag: 3 },
    CommandSpec { name: "present here", tag: 4 },
    CommandSpec { name: "undo", tag: 5 },
    CommandSpec { name: "redo", tag: 6 },
    CommandSpec { name: "notes", tag: 7 },
    CommandSpec { name: "thumbnails", tag: 8 },
    CommandSpec { name: "normal", tag: 9 },
    CommandSpec { name: "sorter", tag: 10 },
    CommandSpec { name: "outline", tag: 11 },
    CommandSpec { name: "save", tag: 12 },
    CommandSpec { name: "bold", tag: 13 },
    CommandSpec { name: "italic", tag: 14 },
    CommandSpec { name: "underline", tag: 15 },
    CommandSpec { name: "bullets", tag: 16 },
    CommandSpec { name: "duplicate slide", tag: 17 },
    CommandSpec { name: "find", tag: 18 },
    CommandSpec { name: "export pdf", tag: 19 },
];

/// What the command with this tag runs.
#[must_use]
pub(crate) fn command_of(tag: usize) -> Option<Command> {
    Some(match tag {
        0 => Command::NewSlide(NEW_SLIDE_LAYOUT),
        1 => Command::NextLayout,
        2 => Command::NextTheme,
        3 => Command::StartShow { from_current: false },
        4 => Command::StartShow { from_current: true },
        5 => Command::Undo,
        6 => Command::Redo,
        7 => Command::ToggleNotes,
        8 => Command::ToggleThumbs,
        9 => Command::View(View::Normal),
        10 => Command::View(View::Sorter),
        11 => Command::View(View::Outline),
        12 => Command::Save,
        13 => Command::Bold,
        14 => Command::Italic,
        15 => Command::Underline,
        16 => Command::Bullets,
        17 => Command::DuplicateSlides,
        18 => Command::Find(false),
        19 => Command::ExportPdf,
        _ => return None,
    })
}

/// The search line of the band.
#[must_use]
pub(crate) fn search(app: &RefAny, st: &AppState) -> Dom {
    search_line(
        ids::SEARCH.as_str(),
        &st.search.text,
        "azshow-search-placeholder",
        "azshow-search-name",
        (app.clone(), on_search_text as TextInputOnTextInputCallbackType),
        (app.clone(), on_search_key as TextInputOnVirtualKeyDownCallbackType),
    )
}

const fn done(update: Update) -> OnTextInputReturn {
    OnTextInputReturn { update, valid: TextInputValid::Yes }
}

/// What is typed is kept; the window is not rebuilt for it (the line shows its own text).
extern "C" fn on_search_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut st) = data.downcast_mut::<AppState>() {
        st.search.text = state.get_text().as_str().to_string();
        st.search.last = None;
    }
    done(Update::DoNothing)
}

/// Enter runs a command or goes to the next slide that holds what was typed.
extern "C" fn on_search_key(mut data: RefAny, mut info: CallbackInfo, _state: TextInputState) -> OnTextInputReturn {
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    if key != Some(VirtualKeyCode::Return) {
        return done(Update::DoNothing);
    }
    let typed = match data.downcast_ref::<AppState>() {
        Some(st) => st.search.text.clone(),
        None => return done(Update::DoNothing),
    };
    let update = match parse(&typed) {
        Line::Empty => Update::DoNothing,
        Line::Command { name, .. } => match resolve(name, &COMMANDS).and_then(|(spec, _)| command_of(spec.tag)) {
            Some(command) => {
                if let Some(mut st) = data.downcast_mut::<AppState>() {
                    // the command is done: the line is empty again
                    st.search.text.clear();
                    st.search.last = None;
                }
                clear_field(&mut info, ids::SEARCH.as_str());
                crate::commands::run(&mut data, command, &mut info)
            }
            None => {
                if let Some(mut st) = data.downcast_mut::<AppState>() {
                    st.message = t_args("azshow-unknown-command", &[("name", Arg::from(name))]);
                }
                Update::RefreshDom
            }
        },
        Line::Search(_) => {
            let Some(mut st) = data.downcast_mut::<AppState>() else {
                return done(Update::DoNothing);
            };
            if let Some(said) = find_ui::go_from_line(&mut st) {
                st.message = said;
            }
            Update::RefreshDom
        }
    };
    done(update)
}

#[cfg(test)]
#[path = "ui_search_test.rs"]
mod ui_search_test;

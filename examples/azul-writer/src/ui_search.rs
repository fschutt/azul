//! The band's search line: a line of text searches the document, a line that starts with `/` runs a command (`/bold`, `/heading 2`).
//! The kit's `command_line_rules` reads the line and finds the command; this file is what AzWriter registers, what each command runs and
//! how a search walks the document.

use azul::{
    callbacks::{CallbackInfo, RefAny, TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType, Update},
    dom::{Dom, VirtualKeyCode},
    widgets::{OnTextInputReturn, RichBlockKind, TextInputState, TextInputValid},
};
use azul_appkit::{
    command_line_rules::{parse, resolve, CommandSpec, Line},
    edit_line::{clear_field, search_line},
    flow::Quick,
    l10n::{t_args, Arg},
};

use crate::{
    app::{AppState, Command, View},
    commands, ids, place,
};

/// The registered commands, in the order a prefix offers them. A command's tag is its position in [`command_of`].
pub(crate) static COMMANDS: [CommandSpec; 24] = [
    CommandSpec { name: "bold", tag: 0 },
    CommandSpec { name: "italic", tag: 1 },
    CommandSpec { name: "underline", tag: 2 },
    CommandSpec { name: "strike", tag: 3 },
    CommandSpec { name: "code", tag: 4 },
    CommandSpec { name: "heading 1", tag: 5 },
    CommandSpec { name: "heading 2", tag: 6 },
    CommandSpec { name: "heading 3", tag: 7 },
    CommandSpec { name: "bullets", tag: 8 },
    CommandSpec { name: "numbers", tag: 9 },
    CommandSpec { name: "checklist", tag: 10 },
    CommandSpec { name: "quote", tag: 11 },
    CommandSpec { name: "indent", tag: 12 },
    CommandSpec { name: "outdent", tag: 13 },
    CommandSpec { name: "bigger", tag: 14 },
    CommandSpec { name: "smaller", tag: 15 },
    CommandSpec { name: "highlight", tag: 16 },
    CommandSpec { name: "colour", tag: 17 },
    CommandSpec { name: "undo", tag: 18 },
    CommandSpec { name: "redo", tag: 19 },
    CommandSpec { name: "pages", tag: 20 },
    CommandSpec { name: "reflow", tag: 21 },
    CommandSpec { name: "save", tag: 22 },
    CommandSpec { name: "export pdf", tag: 23 },
];

/// What the command with this tag runs.
#[must_use]
pub(crate) fn command_of(tag: usize) -> Option<Command> {
    Some(match tag {
        0 => Command::Quick(Quick::Bold),
        1 => Command::Quick(Quick::Italic),
        2 => Command::Quick(Quick::Underline),
        3 => Command::Quick(Quick::Strike),
        4 => Command::Quick(Quick::Code),
        5 => Command::kind(RichBlockKind::Heading(1)),
        6 => Command::kind(RichBlockKind::Heading(2)),
        7 => Command::kind(RichBlockKind::Heading(3)),
        8 => Command::Quick(Quick::Bullets),
        9 => Command::Quick(Quick::Numbers),
        10 => Command::Quick(Quick::Checklist),
        11 => Command::Quick(Quick::Quote),
        12 => Command::Quick(Quick::Indent),
        13 => Command::Quick(Quick::Outdent),
        14 => Command::Quick(Quick::SizeUp),
        15 => Command::Quick(Quick::SizeDown),
        16 => Command::Quick(Quick::Highlight),
        17 => Command::Quick(Quick::FontColor),
        18 => Command::Quick(Quick::Undo),
        19 => Command::Quick(Quick::Redo),
        20 => Command::View(View::Pages),
        21 => Command::View(View::Flow),
        22 => Command::Save,
        23 => Command::ExportPdf,
        _ => return None,
    })
}

/// The first block at or after `from` (and, wrapping round, before it) whose text holds `needle`, case aside. `None` when no block does.
#[must_use]
pub(crate) fn next_block_with(blocks: &[String], needle: &str, from: usize) -> Option<usize> {
    let needle = needle.trim().to_lowercase();
    if needle.is_empty() || blocks.is_empty() {
        return None;
    }
    let count = blocks.len();
    (0..count).map(|step| (from + step) % count).find(|&block| blocks[block].to_lowercase().contains(needle.as_str()))
}

/// The text of every block of the shown document.
fn block_texts(st: &AppState) -> Vec<String> {
    st.doc()
        .map(|doc| doc.doc().blocks.as_slice().iter().map(|b| b.get_text().as_str().to_string()).collect())
        .unwrap_or_default()
}

/// The search line of the band.
#[must_use]
pub(crate) fn search(app: &RefAny, st: &AppState) -> Dom {
    search_line(
        ids::SEARCH.as_str(),
        &st.find,
        "azwriter-search-placeholder",
        "azwriter-search-name",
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
        st.find = state.get_text().as_str().to_string();
        st.find_from = 0;
    }
    done(Update::DoNothing)
}

/// Enter runs a command or finds the next block that holds what was typed.
extern "C" fn on_search_key(mut data: RefAny, mut info: CallbackInfo, _state: TextInputState) -> OnTextInputReturn {
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    if key != Some(VirtualKeyCode::Return) {
        return done(Update::DoNothing);
    }
    let typed = match data.downcast_ref::<AppState>() {
        Some(st) => st.find.clone(),
        None => return done(Update::DoNothing),
    };
    let update = match parse(&typed) {
        Line::Empty => Update::DoNothing,
        Line::Command { name, .. } => match resolve(name, &COMMANDS).and_then(|(spec, _)| command_of(spec.tag)) {
            Some(command) => {
                if let Some(mut st) = data.downcast_mut::<AppState>() {
                    // the command is done: the line is empty again
                    st.find.clear();
                }
                clear_field(&mut info, ids::SEARCH.as_str());
                commands::run(&mut data, command, &mut info)
            }
            None => {
                if let Some(mut st) = data.downcast_mut::<AppState>() {
                    st.notice = t_args("azwriter-unknown-command", &[("name", Arg::from(name))]);
                }
                Update::RefreshDom
            }
        },
        Line::Search(needle) => {
            let Some(mut st) = data.downcast_mut::<AppState>() else {
                return done(Update::DoNothing);
            };
            let blocks = block_texts(&st);
            match next_block_with(&blocks, needle, st.find_from) {
                Some(block) => {
                    st.find_from = block + 1;
                    place::scroll_to_block(&mut info, block);
                    Update::DoNothing
                }
                None => {
                    st.notice = t_args("azwriter-not-found", &[("text", Arg::from(needle))]);
                    Update::RefreshDom
                }
            }
        }
    };
    done(update)
}

#[cfg(test)]
#[path = "ui_search_test.rs"]
mod ui_search_test;

//! The line a terminal types for what a button does. Every action of the Pages and Runners screens that reaches a machine
//! shows the command of the program that does the same, in one line that can be copied: what the window does is what the
//! programs do, and a person who prefers the terminal (or has to script it) finds it here.

use azul::prelude::*;
use azul_appkit::{l10n::t, pieces};

use crate::{
    ws_actions::Act,
    ws_look::{button, code, muted},
};

/// The line `text` with the words that say what it is, and the button that copies it. `id` is the id of the box. `None` on a phone, which
/// has no terminal to type it into.
pub(crate) fn command(app: &RefAny, id: &str, text: &str) -> Option<Dom> {
    if app.clone().downcast_ref::<crate::Manager>().is_some_and(|m| m.ws.phone) {
        return None;
    }
    let line = pieces::column(
        "gap: 3px; min-width: 0px;",
        vec![
            muted(&t("azworkspace-cli-same")),
            pieces::flex_row(
                "gap: 8px; align-items: center; flex-wrap: wrap; min-width: 0px;",
                vec![pieces::block("flex-grow: 1; min-width: 0px;", code(text)), button(app, "azworkspace-copy", &format!("{id}-copy"), Act::CopyText(text.to_string()))],
            ),
        ],
    )
    .with_id(id);
    Some(line)
}

#[cfg(test)]
#[path = "ws_cli_test.rs"]
mod ws_cli_test;

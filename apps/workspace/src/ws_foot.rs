//! The foot of the window: the one place that says what is open, and what runs.
//!
//! - Nothing is open and nothing runs: there is no foot.
//! - One thing is wrong: the foot says that thing in its own words, with the button that settles it.
//! - Several are wrong: the bell with their number, and the worst of them in the same way. The bell opens their list (`FAULTS`).
//! - Nothing is wrong, but the setup is not finished: the foot says the next step with its button. The bell does not count it, the
//!   list of what is not finished is the Overview.
//! - What a page lists itself the foot does not say again there, and a flow (`ws_flow`) has its own buttons at the bottom: there it
//!   says only what runs.
//!
//! There is no sentence that counts ("2 things need attention"): it would fit every program and says nothing of this one.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t_args, Arg},
    pieces,
};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_lines::{Kind, Line},
    ws_look::{button, line_dot, pressable, say},
    ws_nav::{Section, View},
};

/// The page with the list of what is wrong.
const FAULTS: (Section, View) = (Section::Overview, View::Alerts);

/// Whether the page `view` lists what is wrong itself.
const fn lists_faults(view: View) -> bool {
    matches!(view, View::Alerts | View::Overview)
}

/// What the foot says of the things that are open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Open<'a> {
    Nothing,
    /// The one fault, or the next step of the setup when nothing is wrong.
    One(&'a Line),
    /// Several faults (`count`, the worst is one of them).
    Several { worst: &'a Line, count: usize },
}

/// What is open among `lines`, without what the page `view` lists itself.
pub(crate) fn open_of(lines: &[Line], view: View) -> Open<'_> {
    let faults: Vec<&Line> = lines.iter().filter(|line| line.kind() == Kind::Fault && !lists_faults(view)).collect();
    let begun = lines.iter().find(|line| line.kind() == Kind::Begun && view != View::Overview);
    // the first of the worst
    match (faults.iter().rev().max_by_key(|line| line.level), faults.len()) {
        (None, _) => begun.map_or(Open::Nothing, Open::One),
        (Some(fault), 1) => Open::One(fault),
        (Some(worst), count) => Open::Several { worst, count },
    }
}

/// The thing itself: the server or the domain it is about, and what is wrong with it.
pub(crate) fn sentence(line: &Line) -> String {
    let words = say(&line.words);
    if line.source.is_empty() { words } else { format!("{}: {words}", line.source) }
}

/// The bell with the number of faults.
fn bell(ws: &Ws, app: &RefAny, count: usize) -> Dom {
    let name = t_args("azworkspace-foot-bell", &[("count", Arg::from(count))]);
    let face = pieces::flex_row(
        "gap: 4px; padding: 2px 6px; min-height: 24px; flex-shrink: 0; border-radius: 6px; cursor: pointer; box-sizing: border-box;",
        vec![
            Dom::create_icon("notifications").with_css("font-size: 18px; width: 18px; flex-shrink: 0;"),
            pieces::block("font-weight: bold; font-size: 13px;", pieces::text(count.to_string())),
        ],
    );
    let (section, view) = FAULTS;
    let number = ws.views_of(section).iter().position(|one| *one == view).unwrap_or(0);
    pressable(app, face, &name, Act::OpenView(section, number)).with_id("workspace-foot-bell")
}

/// The foot of the window.
pub(crate) fn foot(ws: &Ws, app: &RefAny, lines: &[Line]) -> Dom {
    let open = if ws.flows.shown().is_some() { Open::Nothing } else { open_of(lines, ws.view()) };
    let mut row = match open {
        Open::Nothing => vec![],
        Open::One(line) => vec![line_dot(line)],
        Open::Several { worst, count } => vec![bell(ws, app, count), line_dot(worst)],
    };
    match open {
        Open::Nothing => {}
        Open::One(line) | Open::Several { worst: line, .. } => {
            // a long sentence goes on in a second line, it is never cut off
            row.push(pieces::block("flex: 0 1 auto; min-width: 0px;", pieces::text(sentence(line))).with_id("workspace-foot-open"));
            row.push(button(app, line.button(), "workspace-foot-settle", Act::Fix(line.id.clone())));
        }
    }
    if let Some(busy) = &ws.busy {
        row.push(pieces::block("flex-grow: 1; min-width: 0px; text-align: right; opacity: 0.75;", pieces::text(say(&busy.words))).with_id("workspace-foot-busy"));
    }
    if row.is_empty() {
        return Dom::create_div();
    }
    pieces::flex_row("gap: 8px; padding: 4px 14px; font-size: 13px; border-top: 1px solid system:separator; flex-shrink: 0;", row).with_id("workspace-footer")
}

#[cfg(test)]
#[path = "ws_foot_test.rs"]
mod ws_foot_test;

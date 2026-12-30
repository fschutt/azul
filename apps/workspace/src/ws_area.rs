//! What the page of an area shows below its state: a row for every page under it that the sidebar lists, each with the one fact about it. The
//! page of an area is what a press on its name in the sidebar opens: how it stands in one look, the next step with the main button, and these
//! rows. An area whose own page is a list (Domains, Servers, People) needs none.

use azul::{
    prelude::*,
    str::String as AzString,
};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::checks::Level;

use crate::{
    apps,
    ws::Ws,
    ws_actions::Act,
    ws_lines::Line,
    ws_look::{card, controls, dot, frame_page, grey_dot, primary, pressable},
    ws_nav::{Section, View},
    ws_shown, Manager,
};

/// The fact at the end of a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Fact {
    /// Its name says it all.
    Nothing,
    Text(String),
    /// Something is wrong there.
    Look(String),
}

/// The rows of the pages under `section`: `fact` says what stands at the end of each.
pub(crate) fn ways(ws: &Ws, app: &RefAny, lines: &[Line], section: Section, fact: impl Fn(View) -> Fact) -> Vec<Dom> {
    let views = ws.views_of(section);
    let rows: Vec<Dom> = views
        .iter()
        .enumerate()
        .filter(|(number, _)| *number > 0 && ws_shown::lists_view(ws, lines, section, *number))
        .map(|(number, view)| way(app, section, number, *view, fact(*view)))
        .collect();
    if rows.is_empty() {
        return Vec::new();
    }
    vec![rows_box(&format!("workspace-area-{}", section.name()), rows)]
}

/// The box round rows that lead to pages.
pub(crate) fn rows_box(id: &str, rows: Vec<Dom>) -> Dom {
    pieces::column("flex-shrink: 0; border: 1px solid system:separator; border-radius: 8px; overflow: hidden;", rows).with_id(id)
}

/// Where a row stands in its box: the ones under the first have a line over them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edge {
    First,
    Below,
}

fn way(app: &RefAny, section: Section, number: usize, view: View, fact: Fact) -> Dom {
    let edge = if number > 1 { Edge::Below } else { Edge::First };
    row(app, &format!("workspace-area-{}-{number}", section.name()), &t(view.name()), fact, Act::OpenView(section, number), edge)
}

/// A row that leads to a page: its name, the fact about it and the arrow.
pub(crate) fn row(app: &RefAny, id: &str, name: &str, fact: Fact, act: Act, edge: Edge) -> Dom {
    let mut row = vec![pieces::block("flex: 1 1 0px; min-width: 0px; font-size: 14px;", pieces::text(name))];
    match fact {
        Fact::Nothing => {}
        Fact::Text(text) => row.push(pieces::block("font-size: 13px; color: system:secondary-text;", pieces::text(text))),
        Fact::Look(text) => row.extend([dot(Level::Warn), pieces::block("font-size: 13px;", pieces::text(text))]),
    }
    row.push(Dom::create_icon(AzString::from("chevron_right")).with_css("font-size: 20px; width: 20px; flex-shrink: 0; opacity: 0.5;"));
    let line = match edge {
        Edge::First => "",
        Edge::Below => "border-top: 1px solid system:separator;",
    };
    let row = pieces::flex_row(&format!("gap: 10px; align-items: center; padding: 10px 14px; min-height: 44px; box-sizing: border-box; cursor: pointer; {line}"), row);
    pressable(app, row, name, act).with_id(id)
}

/// Updates: how many there are, the button that makes them, and the pages of the apps and the servers.
pub(crate) fn updates(m: &Manager, app: &RefAny, lines: &[Line]) -> Dom {
    let ws = &m.ws;
    let pending = apps::updatable_count(m);
    let servers = crate::ws_fleet::outdated_servers(&ws.fleet_ui, &ws.workspace);
    let all = pending + servers.unwrap_or(0);
    let count = |n: usize| if n == 0 { t("azworkspace-tile-updates-none") } else { t_args("azworkspace-tile-updates", &[("count", Arg::from(n))]) };
    // what nobody looked at yet is not called up to date
    let ready = apps::updates_ready(m);
    let is_known = ready.is_some() && servers.is_some();
    let (mark, words) = match all {
        0 if !is_known => (grey_dot(), t("azworkspace-fleet-not-looked")),
        0 => (dot(Level::Ok), count(0)),
        _ => (dot(Level::Warn), count(all)),
    };
    let mut state = vec![pieces::flex_row("gap: 10px;", vec![mark, pieces::block("font-weight: bold; font-size: 16px;", pieces::text(words))])];
    // the page with what is to be updated has the button that does it
    let next = match (pending, servers) {
        (0, Some(late)) if late > 0 => Some(View::Fleet),
        (0, _) => None,
        _ => Some(View::Apps),
    };
    if let Some(number) = next.and_then(|view| ws.views_of(Section::Updates).iter().position(|one| *one == view)) {
        state.push(controls(vec![primary(app, "azworkspace-area-see-updates", "workspace-area-go", Act::OpenView(Section::Updates, number))]));
    }
    let mut children = vec![card("workspace-area-state", state)];
    children.extend(ways(ws, app, lines, Section::Updates, |view| match view {
        View::Apps if pending > 0 => Fact::Look(count(pending)),
        View::Apps if ready.is_none() => Fact::Text(t("azworkspace-fleet-not-looked")),
        View::Fleet => match servers {
            None => Fact::Text(t("azworkspace-fleet-not-looked")),
            Some(0) => Fact::Text(count(0)),
            Some(late) => Fact::Look(count(late)),
        },
        _ => Fact::Nothing,
    }));
    frame_page("workspace-page-area-updates", children)
}

#[cfg(test)]
#[path = "ws_area_test.rs"]
mod ws_area_test;

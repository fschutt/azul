//! The Overview: how the whole stands in one line, a tile per section, and the one list of things to
//! look at with a button on every line. The lines are the same lines every section shows.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::checks::Level;

use crate::{
    ws_actions::Act,
    ws_lines::{self, fix_label, Line, Tile},
    ws_look::{self, button, card, controls, dot, heading, idle_button, line_row, muted, frame_page, pressable, primary},
    Manager,
};

/// The Overview page.
pub(crate) fn page(m: &Manager, app: &RefAny, lines: &[Line]) -> Dom {
    let ws = &m.ws;
    let level = ws_lines::overall(lines);
    let count = ws_lines::to_look_at(lines);
    let headline = if count == 0 {
        t("azworkspace-overview-fine")
    } else {
        t_args("azworkspace-overview-look", &[("count", Arg::from(count))])
    };
    let checked = if ws.workspace.servers.iter().any(|s| s.checked_at > 0) {
        muted(&t("azworkspace-overview-checked"))
    } else {
        muted(&t("azworkspace-overview-not-checked"))
    };
    let check = if ws.running > 0 {
        idle_button(app, "azworkspace-check-now", "workspace-check-now", Act::CheckNow, "azworkspace-busy")
    } else {
        primary(app, "azworkspace-check-now", "workspace-check-now", Act::CheckNow)
    };
    let status = pieces::flex_row(
        "gap: 10px;",
        vec![
            dot(level),
            pieces::block("font-weight: bold; font-size: 17px; flex-grow: 1;", pieces::text(headline)),
            check,
        ],
    )
    .with_id("workspace-overview-status".into());
    let tiles = ws_lines::tiles(&ws.workspace, lines, ws.updates_ready);
    let tile_row = Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-wrap: wrap; gap: 10px;")
        .with_children(DomVec::from_vec(tiles.iter().map(|tile| tile_card(app, tile)).collect()))
        .with_id("workspace-tiles".into());
    let mut children = vec![status, checked, tile_row, heading(&t("azworkspace-overview-things"))];
    if lines.is_empty() {
        children.push(card("workspace-nothing", vec![muted(&t("azworkspace-overview-nothing"))]));
    } else {
        let rows: Vec<Dom> = lines.iter().map(|line| look_row(app, line)).collect();
        children.push(pieces::column("gap: 8px;", rows).with_id("workspace-things".into()));
    }
    frame_page("workspace-page-overview", children)
}

/// One tile: a short fact about a section and its worst state; it opens the section.
fn tile_card(app: &RefAny, tile: &Tile) -> Dom {
    let name = t(tile.section.def().name);
    let words = t_args(tile.words, &[("count", Arg::from(tile.count))]);
    let inside = pieces::column(
        "gap: 4px; padding: 10px 12px; min-width: 150px; flex-grow: 1; border: 1px solid rgba(127, 127, 127, 0.35); border-radius: 8px;",
        vec![
            pieces::flex_row(
                "gap: 8px;",
                vec![pieces::block("font-weight: bold; flex-grow: 1;", pieces::text(name.as_str())), dot(tile.level)],
            ),
            pieces::block("font-size: 12px; opacity: 0.85;", pieces::text(words)),
        ],
    );
    pressable(app, inside, &name, Act::Open(tile.section)).with_id(format!("workspace-tile-{}", tile.section.name()).as_str().into())
}

/// One thing to look at: what is wrong in plain words and the button that deals with it.
fn look_row(app: &RefAny, line: &Line) -> Dom {
    let text = ws_look::say(&line.words);
    let id = format!("workspace-line-{}", line.id.replace(':', "-"));
    let label = line.fix.and_then(fix_label).unwrap_or("azworkspace-look");
    let main = if line.level == Level::Fail && line.fix.is_some() {
        primary(app, label, &format!("{id}-fix"), Act::Fix(line.id.clone()))
    } else {
        button(app, label, &format!("{id}-fix"), Act::Fix(line.id.clone()))
    };
    line_row(&id, line.level, &line.source, &text, vec![controls(vec![main])])
}

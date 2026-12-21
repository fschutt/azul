//! The Overview: how the whole stands in one line, the guide ("Set up your first ..."), a card per section, and the
//! list of things to look at with a button on every line. The lines are the same lines every section shows.
//!
//! A card is a title, one status or number and one action, and nothing else (`apps/workspace/DASHBOARD.md`). A
//! computer with no Azlin app has one more card first: "No apps installed yet", whose button starts the install.

use azul::{
    callbacks::ButtonOnClickCallbackType,
    prelude::*,
    str::String as AzString,
    widgets::{Button, ButtonType},
};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::checks::Level;

use crate::{
    ws_actions::Act,
    ws_guide::{self, Has, Step},
    ws_lines::{self, fix_label, Line, Tile},
    ws_look::{self, button, controls, dot, frame_page, heading, idle_button, line_row, primary},
    Manager,
};

/// The box of a card: as wide as its row lets it be, never narrower than its words.
pub(crate) const CARD: &str = "gap: 8px; padding: 12px; min-width: 150px; flex-grow: 1; flex-basis: 0px; align-items: flex-start; \
                    border: 1px solid system:separator; border-radius: 8px; box-sizing: border-box;";

/// A row of cards that wraps.
fn cards(id: &str, children: Vec<Dom>) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-wrap: wrap; gap: 10px; flex-shrink: 0;")
        .with_children(DomVec::from_vec(children))
        .with_id(id)
}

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
    let left = ws_guide::left(&Has::of(&ws.workspace, ws.pending_key.is_some()));
    let check = if ws.running > 0 {
        idle_button(app, "azworkspace-check-now", "workspace-check-now", Act::CheckNow, "azworkspace-busy")
    } else if left.is_empty() {
        primary(app, "azworkspace-check-now", "workspace-check-now", Act::CheckNow)
    } else {
        // the guide's next step is the one thing to do first
        button(app, "azworkspace-check-now", "workspace-check-now", Act::CheckNow)
    };
    let status = pieces::flex_row(
        "gap: 10px;",
        vec![
            dot(level),
            pieces::block("font-weight: bold; font-size: 17px; flex-grow: 1;", pieces::text(headline)),
            check,
        ],
    )
    .with_id("workspace-overview-status");
    let mut children = vec![status];
    // a computer with no Azlin app: one card whose button starts the install (a phone installs none)
    if crate::can_install(m) && !crate::any_app(m) && !m.ws.phone {
        children.push(cards("workspace-install", vec![install_card(app)]));
    }
    if !left.is_empty() {
        children.push(heading(&t("azworkspace-guide-title")));
        let steps: Vec<Dom> = left.iter().enumerate().map(|(place, step)| guide_card(app, *step, place == 0)).collect();
        children.push(cards("workspace-guide", steps));
    }
    let tiles = ws_lines::tiles(&ws.workspace, lines, ws.updates_ready);
    children.push(cards("workspace-tiles", tiles.iter().map(|tile| tile_card(app, tile)).collect()));
    if !lines.is_empty() {
        children.push(heading(&t("azworkspace-overview-things")));
        let rows: Vec<Dom> = lines.iter().map(|line| look_row(app, line)).collect();
        children.push(pieces::column("gap: 8px;", rows).with_id("workspace-things"));
    }
    frame_page("workspace-page-overview", children)
}

/// The card of a computer with no Azlin app: what is missing and the button that installs apps.
fn install_card(app: &RefAny) -> Dom {
    pieces::column(CARD, vec![pieces::block("font-weight: bold;", pieces::text(t("azworkspace-install-none"))), install_button(app)])
        .with_id("workspace-install-card")
}

/// The button that starts the install of apps (the Overview's card, an empty Updates).
pub(crate) fn install_button(app: &RefAny) -> Dom {
    Button::create(AzString::from(t("azworkspace-install-start")))
        .with_button_type(ButtonType::Primary)
        .with_on_click(app.clone(), on_install as ButtonOnClickCallbackType)
        .dom()
        .with_id(AzString::from("workspace-install-start"))
}

extern "C" fn on_install(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    crate::wizard::open(&mut m);
    Update::RefreshDom
}

/// One step of the guide: what to set up and the button that starts it. The next step's button is the page's main one.
fn guide_card(app: &RefAny, step: Step, next: bool) -> Dom {
    let id = format!("workspace-guide-{}", step.name());
    let start = if next {
        primary(app, "azworkspace-guide-start", &format!("{id}-start"), Act::Start(step))
    } else {
        button(app, "azworkspace-guide-start", &format!("{id}-start"), Act::Start(step))
    };
    pieces::column(CARD, vec![pieces::block("font-weight: bold;", pieces::text(t(step.title()))), start]).with_id(id.as_str())
}

/// One card: a section, the one fact about it with its worst state, and the button that opens it.
fn tile_card(app: &RefAny, tile: &Tile) -> Dom {
    let name = t(tile.section.def().name);
    let words = t_args(tile.words, &[("count", Arg::from(tile.count))]);
    let id = format!("workspace-tile-{}", tile.section.name());
    pieces::column(
        CARD,
        vec![
            pieces::block("font-weight: bold;", pieces::text(name.as_str())),
            pieces::flex_row("gap: 8px;", vec![dot(tile.level), pieces::block("font-size: 17px;", pieces::text(words))]),
            button(app, "azworkspace-tile-open", &format!("{id}-open"), Act::Open(tile.section)),
        ],
    )
    .with_id(id.as_str())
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

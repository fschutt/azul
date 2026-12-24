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
use azworkspace_core::{admin_model::Onboarding, checks::Level};

use crate::{
    ws_actions::Act,
    ws_guide::{self, Has, Step},
    ws_lines::{self, fix_label, Line, Tile},
    ws_look::{self, button, controls, dot, frame_page, grey_dot, heading, idle_button, line_row, muted, primary},
    Manager,
};

/// The box of a card: as wide as its row lets it be, never narrower than its words.
pub(crate) const CARD: &str = "gap: 8px; padding: 12px; min-width: 150px; flex-grow: 1; flex-basis: 0px; align-items: flex-start; \
                    border: 1px solid system:separator; border-radius: 8px; box-sizing: border-box;";

/// A row of cards that wraps.
pub(crate) fn cards(id: &str, children: Vec<Dom>) -> Dom {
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
    // without a server and a domain there is nothing to look at, and nothing is fine yet
    let empty = count == 0 && ws.workspace.servers.is_empty() && ws.workspace.domains.is_empty();
    let headline = if empty {
        t("azworkspace-overview-empty")
    } else if count == 0 {
        t("azworkspace-overview-fine")
    } else {
        t_args("azworkspace-overview-look", &[("count", Arg::from(count))])
    };
    let left = ws_guide::left(&Has::of(&ws.workspace, crate::ws_vm_picker::has_key(ws)));
    let check = if ws.running > 0 {
        idle_button(app, "azworkspace-check-now", "workspace-check-now", Act::CheckNow, "azworkspace-busy")
    } else if left.is_empty() {
        primary(app, "azworkspace-check-now", "workspace-check-now", Act::CheckNow)
    } else {
        // the guide's next step is the one thing to do first
        button(app, "azworkspace-check-now", "workspace-check-now", Act::CheckNow)
    };
    let mut status = vec![if empty { grey_dot() } else { dot(level) }, pieces::block("font-weight: bold; font-size: 17px; flex-grow: 1; min-width: 0px;", pieces::text(headline))];
    if !empty {
        status.push(check);
    }
    let status = pieces::flex_row("gap: 10px;", status)
    .with_id("workspace-overview-status");
    let mut children = vec![status];
    if let Some(at) = ws_lines::oldest_look(&ws.workspace) {
        let ago = crate::ws_domains::ago(at);
        children.push(muted(&t_args("azworkspace-versions-last-checked", &[("ago", Arg::from(ago.as_str()))])).with_id("workspace-overview-looked"));
    }
    let begun = ws.flows.begun();
    if !begun.is_empty() {
        children.push(cards("workspace-flows", begun.iter().map(|flow| crate::ws_flow::card(m, app, *flow)).collect()));
    }
    // a computer with no Azlin app: one card whose button starts the install (a phone installs none)
    if crate::install_way(m) == crate::InstallWay::Open && !crate::any_app(m) && !begun.contains(&crate::ws_flow::Flow::Apps) {
        children.push(cards("workspace-install", vec![install_card(app)]));
    }
    if !ws.workspace.onboarding.finished {
        children.push(cards("workspace-setup", vec![setup_card(app, &ws.workspace.onboarding)]));
    }
    if !left.is_empty() {
        children.push(heading(&t("azworkspace-guide-title")));
        let steps: Vec<Dom> = left.iter().enumerate().map(|(place, step)| guide_card(app, *step, place == 0, ws.phone)).collect();
        children.push(cards("workspace-guide", steps));
    }
    let tiles = ws_lines::tiles(&ws.workspace, lines, ws.updates_ready, crate::ws_fleet::outdated_servers(&ws.fleet_ui, &ws.workspace));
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
    pieces::column(CARD, vec![pieces::block("font-weight: bold;", pieces::text(t("azworkspace-install-none"))), install_button(app, "")])
        .with_id("workspace-install-card")
}

/// The card that starts or continues the guided setup flow without hijacking login.
fn setup_card(app: &RefAny, onboarding: &Onboarding) -> Dom {
    let rows = if let Some(page) = onboarding.resume_page() {
        vec![
            pieces::block("font-weight: bold;", pieces::text(t("azworkspace-ob-back-title"))),
            muted(&t_args("azworkspace-ob-back-lead", &[("page", Arg::from(page.number()))])),
            controls(vec![
                primary(app, "azworkspace-ob-continue", "workspace-ob-resume", Act::Resume),
                button(app, "azworkspace-ob-again", "workspace-ob-restart", Act::Ask(Box::new(Act::StartAgain))),
            ]),
        ]
    } else {
        vec![
            azul_appkit::help::with_help(pieces::block("font-weight: bold;", pieces::text(t("azworkspace-ob-welcome-title"))), &t("azworkspace-ob-welcome-info")),
            primary(app, "azworkspace-ob-begin", "workspace-ob-start", Act::Resume),
        ]
    };
    pieces::column(CARD, rows).with_id("workspace-setup-card")
}

/// The button that starts the install of apps (the Overview's card, an empty Updates).
/// It is grey with `held` (made words) when that is not empty.
pub(crate) fn install_button(app: &RefAny, held: &str) -> Dom {
    let mut button = Button::create(AzString::from(t("azworkspace-install-start")))
        .with_button_type(ButtonType::Primary)
        .with_on_click(app.clone(), on_install as ButtonOnClickCallbackType);
    if !held.is_empty() {
        button = button.with_disabled(AzString::from(held));
    }
    button
        .dom()
        .with_id(AzString::from("workspace-install-start"))
}

pub(crate) extern "C" fn on_install(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    crate::wizard::open(&mut m);
    Update::RefreshDom
}

/// One step of the guide: what to set up and the button that starts it. The next step's button is the page's main one.
fn guide_card(app: &RefAny, step: Step, next: bool, phone: bool) -> Dom {
    let id = format!("workspace-guide-{}", step.name());
    let start = if next {
        primary(app, "azworkspace-guide-start", &format!("{id}-start"), Act::Start(step))
    } else {
        button(app, "azworkspace-guide-start", &format!("{id}-start"), Act::Start(step))
    };
    // all of one size, so that the last one of an odd number is not a card over the whole width
    let size = if phone { "" } else { " flex-grow: 0; flex-basis: 240px;" };
    pieces::column(&format!("{CARD}{size}"), vec![pieces::block("font-weight: bold;", pieces::text(t(step.title()))), start]).with_id(id.as_str())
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
            pieces::flex_row("gap: 8px; min-width: 0px; align-self: stretch;", vec![if tile.empty() { grey_dot() } else { dot(tile.level) }, pieces::block("font-size: 17px; flex: 1 1 0px; min-width: 0px;", pieces::text(words))]),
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

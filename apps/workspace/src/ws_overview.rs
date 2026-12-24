//! The Overview: how the whole stands in one line, the things to do that fit the person (`ws_guide`), a card per section with something in
//! it, and the list of things to look at with a button on every line. The lines are the same lines every section shows.
//!
//! A thing to do is one big row that starts it. A card is a title, one status or number and one action, and nothing else
//! (`apps/workspace/DASHBOARD.md`). On a computer with no Azlin app the install of the apps is one of the things to do.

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
    ws::Ws,
    ws_actions::Act,
    ws_guide::{self, Step},
    ws_lines::{self, Kind, Line, Tile},
    ws_look::{self, button, choice, choice_box, controls, dot, frame_page, heading, idle_button, muted, primary},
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

/// The Overview page. Until the person has said what they want, the one question of a new account stands in its place, or above it when the
/// workspace has something in it.
pub(crate) fn page(m: &Manager, app: &RefAny, lines: &[Line]) -> Dom {
    let ws = &m.ws;
    let begun = ws.flows.begun();
    let asks = ws.workspace.wants.is_open();
    if asks && ws.workspace.has_nothing() && begun.is_empty() {
        return crate::ws_want::question(ws, app);
    }
    let level = ws_lines::overall(lines);
    let count = ws_lines::to_look_at(lines);
    let open = crate::ws_half::on_overview(m, app);
    // without a server and a domain there is nothing to look at, and as long as something is left to do nothing is fine yet
    let is_sound = lines.iter().all(|line| line.kind() != Kind::Fault);
    let empty = is_sound && ws.workspace.servers.is_empty() && ws.workspace.domains.is_empty();
    let is_quiet = empty || (is_sound && open.is_some());
    // what this person may not do is not offered
    let left = ws_guide::left_for(ws);
    let mut children = Vec::new();
    if asks {
        children.push(crate::ws_want::above(ws, app));
    }
    if !is_quiet {
        children.extend(status(ws, app, level, count, left.is_empty() && !asks));
    }
    if !begun.is_empty() {
        children.push(cards("workspace-flows", begun.iter().map(|flow| crate::ws_flow::card(m, app, *flow)).collect()));
    }
    let setup = ws.workspace.onboarding.resume_page();
    if let Some(page) = setup {
        children.push(cards("workspace-setup", vec![setup_card(app, page)]));
    }
    children.extend(open);
    let left: Vec<Step> = left.into_iter().filter(|step| *step != Step::Email || setup.is_none()).collect();
    // a computer with no Azlin app can have them installed (a phone installs none)
    let installs = crate::install_way(m) == crate::InstallWay::Open && !crate::any_app(m) && !begun.contains(&crate::ws_flow::Flow::Apps);
    if !left.is_empty() || installs {
        children.push(heading(&t("azworkspace-guide-title")));
        let mut rows: Vec<Dom> = left.iter().map(|step| offer(app, *step, ws.phone)).collect();
        if installs {
            rows.push(install_row(app, ws.phone));
        }
        children.push(cards("workspace-guide", rows));
    }
    let tiles = ws_lines::tiles(&ws.workspace, lines, ws.updates_ready, crate::ws_fleet::outdated_servers(&ws.fleet_ui, &ws.workspace));
    // what is not there yet is offered above, and is no card with a nought
    let tiles: Vec<Dom> = tiles.iter().filter(|tile| !empty && !tile.empty()).map(|tile| tile_card(app, tile)).collect();
    if !tiles.is_empty() {
        children.push(cards("workspace-tiles", tiles));
    }
    if !lines.is_empty() {
        children.push(heading(&t("azworkspace-overview-things")));
        let rows: Vec<Dom> = lines.iter().map(|line| look_row(app, line)).collect();
        children.push(pieces::column("gap: 8px;", rows).with_id("workspace-things"));
    }
    frame_page("workspace-page-overview", children)
}

/// How the whole stands, in one line with Check now, and when it was looked at last.
fn status(ws: &Ws, app: &RefAny, level: Level, count: usize, is_main: bool) -> Vec<Dom> {
    let headline = if count == 0 { t("azworkspace-overview-fine") } else { t_args("azworkspace-overview-look", &[("count", Arg::from(count))]) };
    let check = if ws.running > 0 {
        idle_button(app, "azworkspace-check-now", "workspace-check-now", Act::CheckNow, "azworkspace-busy")
    } else if is_main {
        primary(app, "azworkspace-check-now", "workspace-check-now", Act::CheckNow)
    } else {
        // the things to do come first
        button(app, "azworkspace-check-now", "workspace-check-now", Act::CheckNow)
    };
    let line = vec![dot(level), pieces::block("font-weight: bold; font-size: 17px; flex-grow: 1; min-width: 0px;", pieces::text(headline)), check];
    let mut rows = vec![pieces::flex_row("gap: 10px;", line).with_id("workspace-overview-status")];
    if let Some(at) = ws_lines::oldest_look(&ws.workspace) {
        let ago = crate::ws_domains::ago(at);
        rows.push(muted(&t_args("azworkspace-versions-last-checked", &[("ago", Arg::from(ago.as_str()))])).with_id("workspace-overview-looked"));
    }
    rows
}

/// The width of a row of the offers: two beside each other on a desktop.
const fn offer_width(phone: bool) -> &'static str {
    if phone { "width: 100%; min-width: 0px;" } else { "flex: 0 1 360px; min-width: 260px;" }
}

/// One thing to do: a big row that starts it.
fn offer(app: &RefAny, step: Step, phone: bool) -> Dom {
    let id = match step {
        Step::Join => "workspace-start-join".to_string(),
        step => format!("workspace-guide-{}", step.name()),
    };
    pieces::column(offer_width(phone), vec![choice(app, step.icon(), &t(step.title()), &id, Act::Start(step))])
}

/// The row that installs the apps on a computer that has none.
fn install_row(app: &RefAny, phone: bool) -> Dom {
    let words = t("azworkspace-install-start");
    let row = pieces::clickable(choice_box("install_desktop", &words), &words, app.clone(), on_install as azul::callbacks::CallbackType);
    pieces::column(offer_width(phone), vec![row.with_id("workspace-install-start")]).with_id("workspace-install-card")
}

/// The card that goes on with the setup of the email where it was left.
fn setup_card(app: &RefAny, page: azworkspace_core::admin_model::Page) -> Dom {
    let rows = vec![
        pieces::block("font-weight: bold;", pieces::text(t("azworkspace-guide-email"))),
        muted(&t_args("azworkspace-ob-back-lead", &[("page", Arg::from(page.number()))])),
        controls(vec![
            primary(app, "azworkspace-ob-continue", "workspace-ob-resume", Act::Resume),
            button(app, "azworkspace-ob-again", "workspace-ob-restart", Act::Ask(Box::new(Act::StartAgain))),
        ]),
    ];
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

/// One card: a section, the one fact about it with its worst state, and the button that opens it.
fn tile_card(app: &RefAny, tile: &Tile) -> Dom {
    let name = t(tile.section.def().name);
    let words = t_args(tile.words, &[("count", Arg::from(tile.count))]);
    let id = format!("workspace-tile-{}", tile.section.name());
    pieces::column(
        CARD,
        vec![
            pieces::block("font-weight: bold;", pieces::text(name.as_str())),
            pieces::flex_row("gap: 8px; min-width: 0px; align-self: stretch;", vec![dot(tile.level), pieces::block("font-size: 17px; flex: 1 1 0px; min-width: 0px;", pieces::text(words))]),
            button(app, "azworkspace-tile-open", &format!("{id}-open"), Act::Open(tile.section)),
        ],
    )
    .with_id(id.as_str())
}

/// One thing to look at: what is wrong in plain words and the button that deals with it.
fn look_row(app: &RefAny, line: &Line) -> Dom {
    let text = ws_look::say(&line.words);
    let id = format!("workspace-line-{}", line.id.replace(':', "-"));
    let label = line.button();
    let main = if line.level == Level::Fail && line.fix.is_some() {
        primary(app, label, &format!("{id}-fix"), Act::Fix(line.id.clone()))
    } else {
        button(app, label, &format!("{id}-fix"), Act::Fix(line.id.clone()))
    };
    ws_look::marked_row(&id, ws_look::line_dot(line), &line.source, &text, vec![controls(vec![main])])
}

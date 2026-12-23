//! The window's frame.
//!
//! ```text
//! desktop                                                    phone
//! +--------------------------------------------------+      +--------------------+
//! | the team                                         |      | = # general   [][] |
//! +---+-----------+----------------------------------+      |                    |
//! | o | Team    v | # general | topic     [][][][ ]  |      |  the messages      |
//! | o | # general +------------------------+---------+      |                    |
//! | o | # design  |  the messages          | people  |      |                    |
//! | + | > Lounge  |                        | or the  |      |  ( composer      ) |
//! +---+-----------+                        | thread  |      +--------------------+
//! | me   [m][h][s]|  ( composer          ) |         |      the teams and the channels are a drawer from the left, the people
//! +---------------+------------------------+---------+      one from the right, a thread a page of its own
//! ```

use azul::{callbacks::LayoutCallbackInfo, dom::AccessibilityRole, prelude::*, widgets::SidebarState};
use azul_appkit::{
    insets::Insets,
    pieces::clickable_as,
    shell::{clear_of_bars, window_draws_under_the_bars},
    ui as kit,
};
use azul_chat_core::space::SpaceState;

use crate::{
    actions::{self, Action},
    ids,
    look::{self, div, words},
    ui::{self, ChatApp, Facts, Reading},
    ui_channels, ui_composer, ui_head, ui_messages, ui_over, ui_pane, ui_rail, ui_screens, ui_thread,
};

/// How wide a phone's drawers are at most, and what of the messages stays in sight beside them.
const DRAWER: (f32, f32) = (332.0, 52.0);

/// The window's DOM below the body element: the chat, or the settings page where it is open.
pub(crate) fn window(s: &ChatApp, app: &RefAny, info: &LayoutCallbackInfo) -> Dom {
    if kit::settings_open(&s.kit) {
        // a page that is no frame keeps clear of the system's bars itself (a phone draws under them)
        return div("", vec![clear_of_bars(ui::settings_page(s, app), info)])
            .with_css("display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0px;");
    }
    let facts = Facts::of(s);
    let mut parts = Vec::new();
    if !s.phone {
        parts.push(bar(s, info));
    }
    parts.push(if s.locked() {
        div("c-main", vec![ui_messages::locked(app)])
    } else if s.phone {
        phone(s, app, &facts)
    } else {
        desktop(s, app, &facts)
    });
    let mut inside = vec![div("c-frame", parts).with_css("flex-direction: column;")];
    inside.extend(ui_screens::dialog(s, app));
    inside.extend(ui_over::over(s, app, &facts));
    div(if s.phone { "c-root p-root" } else { "c-root" }, inside)
        .with_css(phone_pads(s, info))
        .with_component_css(look::sheet(s.dark))
        .with_id(ids::FRAME)
}

/// What a phone's window keeps clear of: the bars, the cutout, the keyboard.
fn phone_pads(s: &ChatApp, info: &LayoutCallbackInfo) -> String {
    let insets = Insets::of(info);
    if !s.phone || !window_draws_under_the_bars(info) {
        return format!("box-sizing: border-box; padding-bottom: {}px;", insets.inside_root().lift());
    }
    format!(
        "box-sizing: border-box; padding: {}px {}px {}px {}px;",
        insets.top,
        insets.right,
        insets.bottom_clear() + insets.lift(),
        insets.left
    )
}

/// The strip along the top of a desktop's window: it holds the window's own controls, moves the window, and names the team.
fn bar(s: &ChatApp, info: &LayoutCallbackInfo) -> Dom {
    let insets = kit::title_insets(info);
    let mut inside = Vec::new();
    match s.current_team() {
        Some(team) => {
            inside.push(look::team_face(&team.name, "c-face c-barface"));
            inside.push(words("c-cut", team.name.as_str()));
        }
        None => inside.push(words("", azul_appkit::l10n::t("azchat-section-direct"))),
    }
    let side = insets.left.max(insets.right);
    div("c-bar", inside)
        .with_css(format!("height: {}px; padding: 0px {side}px; -azul-app-region: drag;", insets.height.max(30.0)))
        .with_id(ids::BAR)
}

/// The teams, the channels and the person's own strip under both.
fn side(s: &ChatApp, app: &RefAny, facts: &Facts) -> Dom {
    let mut top = vec![ui_rail::rail(s, app, facts)];
    if s.phone || s.sidebar == SidebarState::Expanded {
        top.push(ui_channels::column(s, app, facts));
        return div("c-side", vec![div("c-sidetop", top), ui_channels::me(s, app)]);
    }
    div("c-side", vec![div("c-sidetop", top)])
}

fn desktop(s: &ChatApp, app: &RefAny, facts: &Facts) -> Dom {
    div("c-frame", vec![side(s, app, facts), main(s, app)])
}

/// The open conversation with its header, and the pane beside it; the storage page in its place.
fn main(s: &ChatApp, app: &RefAny) -> Dom {
    if matches!(s.reading, Reading::Storage) {
        return div("c-main", vec![ui_screens::storage_page(s, app)]);
    }
    let Some(space) = s.current_space() else {
        return div("c-main", vec![ui_messages::nothing_open(s, app)]);
    };
    let mut talk = vec![ui_messages::list(s, app)];
    match space.state {
        SpaceState::Active => {
            talk.extend(ui_messages::room_lines(s, app));
            talk.push(ui_composer::composer(s, app, space));
        }
        SpaceState::Request => {
            talk.insert(0, ui_messages::request_bar(s, app, space));
            talk.push(ui_composer::notice(s));
        }
        SpaceState::Blocked => talk.push(ui_messages::blocked_bar(s, app, space)),
    }
    let mut body = vec![div("c-talk", talk).with_id(ids::CONVERSATION)];
    if !s.phone {
        body.extend(ui_pane::beside(s, app));
    }
    div("c-main", vec![ui_head::head(s, app, space), div("c-body", body)])
}

/// The shade beside a phone's drawer: a tap puts the drawer away.
fn scrim(app: &RefAny, action: Action) -> Dom {
    let dom = div("c-over dim", Vec::new()).with_id(ids::DRAWER_SCRIM);
    clickable_as(dom, "azchat-close", AccessibilityRole::PushButton, actions::action_ref(app, action), actions::on_action)
}

fn phone(s: &ChatApp, app: &RefAny, facts: &Facts) -> Dom {
    let mut layers = vec![main(s, app)];
    let width = (s.window.0 - DRAWER.1).min(DRAWER.0).max(200.0);
    if let Some(page) = ui_thread::page(s, app) {
        layers.push(page);
    } else if let Some(page) = ui_pane::search_page(s, app) {
        layers.push(page);
    }
    if s.people_over {
        layers.push(scrim(app, Action::CloseSide));
        layers.push(div("p-drawer", vec![ui_pane::people_or_pins(s, app)]).with_css(format!("right: 0px; width: {width}px;")));
    }
    if s.sidebar == SidebarState::Expanded {
        layers.push(scrim(app, Action::ToggleSidebar));
        let drawer = div("p-drawer", vec![side(s, app, facts)]).with_css(format!("left: 0px; width: {width}px;"));
        layers.push(drawer.with_id(ids::DRAWER));
    }
    div("c-frame", layers).with_css("position: relative;")
}

//! Settings, in six pages: what every Azlin app's settings begin with (the kit's General: the language, light or dark, the design), the
//! account, the notifications, the updates, where the files are, and what one opens once a year. They are drawn in the look of the kit's
//! settings page (`azul_appkit::look`), so that General and the others are one page to the eye.

use azul::{
    callbacks::{ButtonOnClickCallbackType, SwitchOnToggleCallbackType},
    prelude::*,
    str::String as AzString,
    widgets::{Button, Switch, SwitchState},
};
use azul_appkit::{
    l10n::t,
    look::{row, section},
    pieces, ui,
};

use crate::{
    storage,
    ws::Ws,
    ws_actions::{self, Act},
    ws_area::{self, Edge, Fact},
    ws_look::frame_page,
    ws_mesh::MeshAct,
    ws_monitor::MonitorAct,
    ws_nav::{Section, View},
    ws_shown, ws_sshkeys, Manager,
};

/// The page of the open view.
pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    match m.ws.view() {
        View::Account => account(m, app),
        View::Notices => notices(m, app),
        View::Channel => crate::ws_updates::settings_page(m, app),
        View::Storage => place(m, app),
        View::Advanced => advanced(m, app),
        _ => frame_page("workspace-page-general", ui::general(&m.kit)),
    }
}

/// Rows of a part of a page, one under the other.
fn rows(rows: Vec<Dom>) -> Dom {
    pieces::column("gap: 10px; min-width: 0px;", rows)
}

/// The account: its name, who uses it, and the recovery code. Sign out is in the sidebar's user area, on every page.
fn account(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let account = crate::ws_accounts::setting(ws, app);
    let mut parts = Vec::new();
    if !account.is_empty() {
        parts.push(section("azworkspace-account-title", rows(account)).with_id("workspace-settings-account"));
    }
    parts.extend([
        section("azworkspace-you-title", rows(vec![crate::ws_who::setting(ws, app)])).with_id("workspace-settings-who"),
        section("azworkspace-recovery-title", rows(crate::ws_recovery::setting(ws, app))).with_id("workspace-settings-recovery"),
    ]);
    frame_page("workspace-page-account", parts)
}

/// What the system tells while the window is not in sight. The runners are named to whoever has some.
fn notices(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let trouble = ws.workspace.monitor.settings.tell;
    let mut switches = vec![switch(app, "azworkspace-notices-trouble", "workspace-notices-trouble", trouble, |on| Act::Monitor(MonitorAct::Tell(on)))];
    if ws_shown::lists(ws, &ws.lines(), Section::Runners) {
        let joining = ws.workspace.networks.notify_requests;
        switches.push(switch(app, "azworkspace-notices-joining", "workspace-notices-joining", joining, |on| Act::Mesh(MeshAct::Notify(on))));
    }
    frame_page("workspace-page-notices", vec![section("azworkspace-notices-title", pieces::column("", switches))])
}

/// Where the files are: the storage of the mail and the team, and the folder of this app.
fn place(m: &Manager, app: &RefAny) -> Dom {
    let mut parts = vec![section("azworkspace-storage-title", storage::section_with(m, app, false))];
    parts.extend(ui::data_folder(&m.kit));
    frame_page("workspace-page-storage", parts)
}

/// The keys, the shortcuts and the version.
fn advanced(m: &Manager, app: &RefAny) -> Dom {
    let keys = ws_area::row(app, "workspace-settings-keys", &t(View::Keys.name()), Fact::Nothing, ws_sshkeys::open_page(), Edge::First);
    let mut parts = vec![ws_area::rows_box("workspace-settings-more", vec![keys])];
    parts.extend(ui::shortcuts(&m.kit));
    let about = Button::create(AzString::from(t("azworkspace-shortcut-about")))
        .with_on_click(app.clone(), on_about as ButtonOnClickCallbackType)
        .dom()
        .with_id("workspace-settings-about");
    parts.push(section("kit-about-version", rows(vec![pieces::flex_row("gap: 12px; align-items: center; flex-wrap: wrap;", vec![pieces::text(crate::ABOUT.version), about])])));
    frame_page("workspace-page-advanced", parts)
}

extern "C" fn on_about(mut data: RefAny, _info: CallbackInfo) -> Update {
    match data.downcast_mut::<Manager>() {
        Some(mut m) => {
            m.about_open = true;
            Update::RefreshDom
        }
        None => Update::DoNothing,
    }
}

/// What a switch does when it is pressed: the act for its new state.
struct Switched {
    app: RefAny,
    act: fn(bool) -> Act,
}

/// A row with a switch: `act` is what its new state does.
fn switch(app: &RefAny, label: &str, id: &str, on: bool, act: fn(bool) -> Act) -> Dom {
    let data = RefAny::new(Switched { app: app.clone(), act });
    row(label, Switch::create(on).with_on_toggle(data, on_switch as SwitchOnToggleCallbackType).dom().with_id(id))
}

extern "C" fn on_switch(mut data: RefAny, mut info: CallbackInfo, state: SwitchState) -> Update {
    let Some((mut app, act)) = data.downcast_ref::<Switched>().map(|switched| (switched.app.clone(), (switched.act)(state.checked))) else {
        return Update::DoNothing;
    };
    ws_actions::run(&mut app, &mut info, act)
}

#[cfg(test)]
#[path = "ws_settings_test.rs"]
mod ws_settings_test;

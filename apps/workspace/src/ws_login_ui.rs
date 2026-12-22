//! The login screen as a split screen: the art and the name of the app on one side, the form on the other.
//!
//! ```text
//! desktop                                         phone
//! +---------------------+----------------------+   +----------------------+
//! | Azlin Workspace     |                      |   | Azlin Workspace      |
//! | --                  |                      |   | --                   |
//! |         .--.        |  [ Create Account ]  |   |        .--.          |
//! |        (    )       |  [ Sign in        ]  |   |       (    )         |
//! |       /      \      |                      |   |      /      \        |
//! |      |        |     |                      |   | November . Limbourg  |
//! | November . Limbourg |                      |   +----------------------+
//! +---------------------+----------------------+   | [ Create Account ]   |
//!                                                  | [ Sign in        ]   |
//!                                                  +----------------------+
//! ```
//!
//! The art is a figure of the calendar of the Tres Riches Heures, picked by the local date (`ws_login_art`). It
//! stands on the ground of the desk, the neutral of the shared chrome: light by day, dark at night. The form is
//! the two buttons; a device that knows its account names it, and a refusal says its reason. Every id starts
//! with `workspace-login`.

use azul::{
    dom::{AccessibilityInfo, AccessibilityRole},
    image::ImageRef,
    prelude::*,
    str::String as AzString,
};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{account, checks::Level};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_login::{self, Doing, LoginAct, LoginUi, Step},
    ws_login_art::{self, Cutout},
    ws_look::{button, dot, idle_button, muted, plain, primary, say},
};

/// The ground of the art: the desk of the shared chrome, by its token. This screen has no colour of its own.
const ART_GROUND: &str = "background: system:under-page-background; color: system:text;";
/// The ground of the form: the window's.
const FORM_GROUND: &str = "background: system:window-background; color: system:text;";
/// The box the figure is fitted into on a desktop, in px.
static DESKTOP_BOX: (f32, f32) = (360.0, 430.0);
/// The box the figure is fitted into on a phone, in px.
static PHONE_BOX: (f32, f32) = (280.0, 300.0);
/// How many times larger than its picture a small figure may be drawn.
const GROW: f32 = 1.5;

/// The id of the screen.
pub(crate) const ID: &str = "workspace-login";

fn s(text: &str) -> AzString {
    AzString::from(text)
}

/// The whole screen: the art on the left of a desktop and at the top of a phone, the form on the other side.
pub(crate) fn screen(ws: &Ws, app: &RefAny) -> Dom {
    let form = || match (ws.is_unowned(), ws.is_stranger()) {
        (true, _) => unowned(ws, app),
        (false, true) => stranger(ws, app),
        (false, false) => {
            let mut rows = form(&ws.login, app);
            if ws.recovery.is_there {
                rows.extend(with_code(ws, app));
            }
            rows
        }
    };
    let (month, day) = ws.login.day;
    let cutout = ws_login_art::of(month, day);
    let art = ws.login_art.as_ref();
    let body = if ws.phone {
        pieces::column(
            "flex-grow: 1; min-height: 0px;",
            vec![
                art_side(art, cutout, month, true).with_id("workspace-login-band"),
                pieces::column(&format!("flex-shrink: 0; padding: 24px 24px 32px 24px; gap: 12px; {FORM_GROUND}"), form())
                    .with_id("workspace-login-form"),
            ],
        )
    } else {
        pieces::flex_row(
            "align-items: stretch; flex-grow: 1; min-height: 0px;",
            vec![
                art_side(art, cutout, month, false).with_id("workspace-login-panel"),
                pieces::column(
                    &format!("flex-grow: 1; min-width: 0px; justify-content: center; align-items: center; padding: 48px; {FORM_GROUND}"),
                    vec![pieces::column("width: 100%; max-width: 320px; gap: 12px;", form()).with_id("workspace-login-form")],
                ),
            ],
        )
    };
    pieces::column("width: 100%; height: 100%; min-height: 0px;", vec![body]).with_id(s(ID))
}

/// The one question about a workspace of an earlier version: is it the one of whoever is signed in? An owner says which one he is.
fn unowned(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let workspace = &ws.workspace;
    let name = [Some(workspace.name.clone()), workspace.domains.first().map(|domain| domain.name.clone())].into_iter().flatten().find(|name| !name.is_empty()).unwrap_or_else(|| t("azworkspace-title"));
    let count = |n: usize| Arg::from(n);
    let what = t_args("azworkspace-own-what", &[("servers", count(workspace.servers.len())), ("domains", count(workspace.domains.len())), ("people", count(workspace.people.len()))]);
    let mut rows = vec![plain(&t_args("azworkspace-own-ask", &[("name", Arg::from(name))])).with_id("workspace-own-ask"), muted(&what).with_id("workspace-own-what")];
    let owners = workspace.owners();
    if owners.is_empty() {
        rows.push(primary(app, "azworkspace-own-yes", "workspace-own-yes", Act::Own(None)));
    }
    for (at, address) in owners.into_iter().enumerate() {
        rows.push(crate::ws_look::button_text(app, &t_args("azworkspace-own-yes-as", &[("address", Arg::from(address.as_str()))]), &format!("workspace-own-yes-{at}"), Act::Own(Some(address))));
    }
    rows.push(button(app, "azworkspace-account-sign-out", "workspace-login-sign-out", Act::Login(LoginAct::SignOut)));
    if let Some(words) = &ws.notice {
        rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&say(words))]).with_id("workspace-login-problem"));
    }
    rows
}

/// What somebody sees whom the workspace does not know: the sentence with the code of the account, and the way out.
fn stranger(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let account = ws.login.signed_in_id().unwrap_or_default().to_string();
    let mut rows = vec![
        plain(&say(&ws.stranger_words())).with_id("workspace-login-unknown"),
    ];
    if ws.recovery.is_there {
        rows.extend(with_code(ws, app));
    } else {
        rows.push(muted(&t("azworkspace-who-restore")).with_id("workspace-login-restore"));
    }
    rows.push(button(app, "azworkspace-who-copy", "workspace-login-copy-code", Act::CopyText(account)));
    rows.push(primary(app, "azworkspace-account-sign-out", "workspace-login-sign-out", Act::Login(LoginAct::SignOut)));
    rows
}

/// "Enter your recovery code", then the field for it.
fn with_code(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    if !ws.recovery.asks {
        return vec![button(app, "azworkspace-recovery-enter", "workspace-login-code", Act::Login(LoginAct::AskCode))];
    }
    let go = "azworkspace-recovery-go";
    let act = Act::Login(LoginAct::Recover);
    let press = if matches!(ws.login.step, Step::Working(_)) { idle_button(app, go, "workspace-login-recover", act, "azworkspace-busy-login") } else { primary(app, go, "workspace-login-recover", act) };
    vec![crate::ws_recovery::code_field(ws, app), press]
}

/// The side of the art: the name of the app at the top, the figure of the month at the foot, its caption under it.
/// Without the picture (the engine could not read it) the side is the ground with the name and the caption.
fn art_side(art: Option<&ImageRef>, cutout: &Cutout, month: u32, phone: bool) -> Dom {
    let caption = t_args("azworkspace-login-art-caption", &[("month", Arg::from(t(ws_login_art::month_key(month))))]);
    let (size, name_px, side, padding) = if phone {
        (ws_login_art::fit(cutout, PHONE_BOX, GROW), 22, "flex-grow: 1; min-height: 0px;", "28px 24px 12px 24px")
    } else {
        (ws_login_art::fit(cutout, DESKTOP_BOX, GROW), 28, "width: 46%; min-width: 280px; flex-shrink: 0;", "44px 40px 20px 40px")
    };
    let mut figure = Vec::new();
    if let Some(image) = art {
        figure.push(
            Dom::create_image(image.clone())
                .with_css(format!("width: {}px; height: {}px; min-width: {}px; flex-shrink: 0;", size.0, size.1, size.0))
                .with_accessibility_assign(AccessibilityInfo::named(s(&caption), AccessibilityRole::Graphic))
                .with_id("workspace-login-art"),
        );
    }
    pieces::column(
        &format!("{side} overflow: hidden; padding: {padding}; gap: 10px; {ART_GROUND}"),
        vec![
            pieces::block(&format!("font-size: {name_px}px; font-weight: bold;"), pieces::text(t("azworkspace-title"))).with_id("workspace-login-name"),
            // the one accent of the screen: a thin line under the name
            pieces::column("width: 32px; height: 2px; flex-shrink: 0; background: system:accent;", Vec::new()),
            pieces::flex_row("flex-grow: 1; min-height: 0px; align-items: flex-end; justify-content: center;", figure),
            muted(&caption).with_id("workspace-login-caption"),
        ],
    )
}

/// The form: the account this device knows, the two buttons, and the reason when a press was refused.
fn form(st: &LoginUi, app: &RefAny) -> Vec<Dom> {
    let mut rows = Vec::new();
    if let Some(file) = &st.file {
        rows.push(
            muted(&t_args("azworkspace-login-account", &[("id", Arg::from(account::short_id(file.key_id())))])).with_id("workspace-login-account"),
        );
    }
    rows.push(buttons(st, app));
    if let Step::Refused(words) = &st.step {
        rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&say(words))]).with_id("workspace-login-problem"));
    }
    rows
}

/// The two buttons, the one that leads first and as the main button. While a press works, both wait.
fn buttons(st: &LoginUi, app: &RefAny) -> Dom {
    let lead = st.leads();
    let other = if lead == Doing::LogIn { Doing::Create } else { Doing::LogIn };
    let one = |doing: Doing, main: bool| {
        let (id, act) = match doing {
            Doing::Create => ("workspace-login-create", Act::Login(LoginAct::Create)),
            Doing::LogIn => ("workspace-login-log-in", Act::Login(LoginAct::LogIn)),
        };
        let label = ws_login::label(doing);
        if matches!(st.step, Step::Working(_)) {
            idle_button(app, label, id, act, "azworkspace-busy-login")
        } else if main {
            primary(app, label, id, act)
        } else {
            button(app, label, id, act)
        }
    };
    pieces::column("gap: 8px; align-items: stretch;", vec![one(lead, true), one(other, false)]).with_id("workspace-login-buttons")
}

#[cfg(test)]
#[path = "ws_login_ui_test.rs"]
mod ws_login_ui_test;

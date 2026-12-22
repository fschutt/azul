//! The login screen as a split screen: the name of the app and the form on one side, a picture on the other.
//!
//! ```text
//! desktop                                         phone
//! +----------------------+----------------------+  +----------------------+
//! |                      |######################|  |######################|
//! |  Azlin Workspace     |######################|  |###### picture #######|
//! |  --                  |######################|  |######################|
//! |  [ Create Account ]  |###### picture #######|  +----------------------+
//! |  [ Sign in        ]  |######################|  | Azlin Workspace      |
//! |                      |######################|  | --                   |
//! |                      |######################|  | [ Create Account ]   |
//! +----------------------+----------------------+  | [ Sign in        ]   |
//!                                                  +----------------------+
//! ```
//!
//! The picture is the calendar miniature of the month from the Tres Riches Heures (`ws_login_art`). It fills its
//! side; what does not fit is cut at the edges, around the point the miniature names. The form is the two
//! buttons; a device that knows its account names it, and a refusal says its reason. Every id starts with
//! `workspace-login`.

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
    ws_login_art::{self, Miniature},
    ws_look::{button, dot, idle_button, muted, plain, primary, say},
};

/// The ground of the form: the window's.
const FORM_GROUND: &str = "background: system:window-background; color: system:text;";

/// The id of the screen.
pub(crate) const ID: &str = "workspace-login";

fn s(text: &str) -> AzString {
    AzString::from(text)
}

/// The whole screen: the picture on the right half of a desktop and at the top of a phone, the form on the other side.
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
    let picture = ws.login_art.as_ref().map(|image| picture(image, ws_login_art::of(ws.login.month)));
    let body = if ws.phone {
        let mut rows = vec![name(22)];
        rows.extend(form());
        // without a picture the form stands at the foot all the same, where the thumb is
        let band = pieces::column("flex-grow: 1; min-height: 0px; overflow: hidden;", picture.into_iter().collect()).with_id("workspace-login-band");
        let form = pieces::column(&format!("flex-shrink: 0; padding: 24px 24px 32px 24px; gap: 12px; {FORM_GROUND}"), rows).with_id("workspace-login-form");
        pieces::column("flex-grow: 1; min-height: 0px;", vec![band, form])
    } else {
        let mut rows = vec![name(28)];
        rows.extend(form());
        let mut sides = vec![pieces::column(
            &format!("box-sizing: border-box; width: 50%; min-width: 368px; flex-grow: 1; flex-shrink: 0; justify-content: center; align-items: center; padding: 48px 24px; {FORM_GROUND}"),
            vec![pieces::column("width: 100%; max-width: 320px; gap: 12px;", rows).with_id("workspace-login-form")],
        )];
        if let Some(picture) = picture {
            sides.push(pieces::column("width: 50%; min-width: 0px; overflow: hidden;", vec![picture]).with_id("workspace-login-panel"));
        }
        pieces::flex_row("align-items: stretch; flex-grow: 1; min-height: 0px;", sides)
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

/// The name of the app in `size` px, and the one accent of the screen: a thin line under it.
fn name(size: u32) -> Dom {
    pieces::column(
        "gap: 10px; padding-bottom: 12px;",
        vec![
            pieces::block(&format!("font-size: {size}px; font-weight: bold;"), pieces::text(t("azworkspace-title"))).with_id("workspace-login-name"),
            pieces::column("width: 32px; height: 2px; flex-shrink: 0; background: system:accent;", Vec::new()),
        ],
    )
}

/// What a screen reader says of `miniature`.
fn spoken(miniature: &Miniature) -> String {
    t_args("azworkspace-login-art-caption", &[("month", Arg::from(t(miniature.month_key)))])
}

/// The picture of the month, as large as its side: never squashed, cut at the edges around its anchor.
fn picture(image: &ImageRef, miniature: &Miniature) -> Dom {
    let (x, y) = miniature.anchor;
    Dom::create_image(image.clone())
        .with_css(format!("display: block; width: 100%; height: 100%; min-width: 0px; min-height: 0px; object-fit: cover; object-position: {x}% {y}%;"))
        .with_accessibility_assign(AccessibilityInfo::named(s(&spoken(miniature)), AccessibilityRole::Graphic))
        .with_id("workspace-login-art")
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

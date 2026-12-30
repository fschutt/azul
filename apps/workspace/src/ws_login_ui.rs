//! The login screen as a split screen: the name of the app and the form on one side, a picture on the other.
//!
//! ```text
//! desktop                                         phone
//! +----------------------+----------------------+  +----------------------+
//! |                      |######################|  |######################|
//! |        Welcome to    |######################|  |###### picture #######|
//! |        AZLIN         |######################|  |######################|
//! |        W o r k s p a c e ##################|  |######################|
//! |                      |######################|  |######################|
//! |  [ Work  v][ Log in ]|###### picture #######|  +----------------------+
//! |  last used today     |######################|  | Welcome to           |
//! |                      |######################|  | AZLIN Workspace      |
//! |  [Create new account]|######################|  | [ Work  v][ Log in ] |
//! +----------------------+----------------------+  | [Create new account] |
//!                                                  +----------------------+
//! ```
//!
//! The picture is the calendar miniature of the month from the Tres Riches Heures (`ws_login_art`). It fills its
//! side; what does not fit is cut at the edges, around the point the miniature names. The form names the account that is
//! chosen, a list of them when there are several (`ws_accounts`), and has the two buttons. A refusal says its reason. Every id starts with `workspace-login`.

use azul::{
    dom::{AccessibilityInfo, AccessibilityRole},
    image::ImageRef,
    prelude::*,
    str::String as AzString,
};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
    typeface::STACK,
};
use azworkspace_core::checks::Level;

use crate::{
    ws::Ws,
    ws_accounts::{self, Waits},
    ws_actions::Act,
    ws_host_login,
    ws_login::{self, Doing, LoginAct, Open, Refusal, Step},
    ws_login_art::{self, Miniature},
    ws_look::{button, controls, dot, idle_button, muted, plain, primary, say},
    ws_recovery::Asks,
};

/// The ground of the form: the window's.
const FORM_GROUND: &str = "background: system:window-background; color: system:text;";

/// The two parts of the name of the app, the same in every language.
const BRAND: &str = "AZLIN";
const PRODUCT: &str = "Workspace";

/// The id of the screen.
pub(crate) const ID: &str = "workspace-login";

fn s(text: &str) -> AzString {
    AzString::from(text)
}

/// The whole screen: the picture on the right half of a desktop and at the top of a phone, the form on the other side.
pub(crate) fn screen(ws: &Ws, app: &RefAny) -> Dom {
    let form = || match (ws.is_unowned(), ws.is_stranger()) {
        (true, _) => unowned(ws, app),
        (false, true) => match crate::ws_team_ui::outside(ws, app) {
            Some(mut rows) => {
                rows.push(primary(app, "azworkspace-account-sign-out", "workspace-login-sign-out", Act::Login(LoginAct::SignOut)));
                rows
            }
            None => stranger(ws, app),
        },
        (false, false) => form(ws, app),
    };
    let picture = ws.login_art.as_ref().map(|image| picture(image, ws_login_art::of(ws.login.month)));
    let body = if ws.phone {
        let mut rows = vec![small_name()];
        rows.extend(form());
        // without a picture the form stands at the foot all the same, where the thumb is
        let band = pieces::column("flex-grow: 1; min-height: 0px; overflow: hidden;", picture.into_iter().collect()).with_id("workspace-login-band");
        let form = pieces::column(&format!("flex-shrink: 0; padding: 24px 24px 32px 24px; gap: 12px; {FORM_GROUND}"), rows).with_id("workspace-login-form");
        pieces::column("flex-grow: 1; min-height: 0px;", vec![band, form])
    } else {
        let mut rows = vec![large_name()];
        rows.extend(form());
        // The form stands at a fixed distance from the picture, so the last word of the name runs into it in a window of any width.
        let mut sides = vec![pieces::column(
            &format!("box-sizing: border-box; width: 50%; min-width: 384px; flex-grow: 1; flex-shrink: 0; justify-content: center; align-items: flex-end; padding: 48px 40px 48px 24px; {FORM_GROUND}"),
            vec![pieces::column("width: 320px; gap: 12px;", rows).with_id("workspace-login-form")],
        )];
        if let Some(picture) = picture {
            sides.push(pieces::column("width: 50%; min-width: 0px; overflow: hidden;", vec![picture]).with_id("workspace-login-panel"));
        }
        pieces::flex_row("align-items: stretch; flex-grow: 1; min-height: 0px;", sides)
    };
    pieces::column("width: 100%; height: 100%; min-height: 0px;", vec![body]).with_id(s(ID))
}

/// What a workspace without an owner is called: its name, else its first domain.
pub(crate) fn unowned_name(ws: &Ws) -> String {
    let workspace = &ws.workspace;
    [Some(workspace.name.clone()), workspace.domains.first().map(|domain| domain.name.clone())].into_iter().flatten().find(|name| !name.is_empty()).unwrap_or_else(|| t("azworkspace-title"))
}

/// The one question about a workspace of an earlier version: is it the one of whoever is signed in? An owner says which one he is.
fn unowned(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let workspace = &ws.workspace;
    let name = unowned_name(ws);
    let count = |n: usize| Arg::from(n);
    let what = t_args("azworkspace-own-what", &[("servers", count(workspace.servers.len())), ("domains", count(workspace.domains.len())), ("people", count(workspace.people.len()))]);
    let mut rows = vec![plain(&t_args("azworkspace-own-ask", &[("name", Arg::from(name))])).with_id("workspace-own-ask"), muted(&what).with_id("workspace-own-what")];
    let owners = workspace.owners();
    if owners.is_empty() {
        rows.push(primary(app, "azworkspace-own-yes", "workspace-own-yes", Act::Own(None)));
    }
    for (at, person) in owners.into_iter().enumerate() {
        rows.push(crate::ws_look::button_text(app, &t_args("azworkspace-own-yes-as", &[("address", Arg::from(crate::ws_groups::person_name(ws, &person)))]), &format!("workspace-own-yes-{at}"), Act::Own(Some(person))));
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
    }
    rows.push(button(app, "azworkspace-who-copy", "workspace-login-copy-code", Act::CopyText(account)));
    rows.push(primary(app, "azworkspace-account-sign-out", "workspace-login-sign-out", Act::Login(LoginAct::SignOut)));
    rows
}

/// "Enter your recovery code", and on a computer without a workspace "Restore workspace"; then the fields for the one that was
/// pressed, and the other below them.
fn with_code(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let code = ws.recovery.is_there.then(|| button(app, "azworkspace-recovery-enter", "workspace-login-code", Act::Login(LoginAct::AskCode)));
    let copy = ws_host_login::takes_copy(ws).then(|| button(app, "azworkspace-copy-bring", "workspace-login-copy", Act::Login(LoginAct::AskCopy)));
    let (mut rows, other) = match ws.recovery.asks {
        Asks::Nothing => return code.into_iter().chain(copy).collect(),
        Asks::Code => (Vec::new(), copy),
        Asks::Copy => (vec![crate::ws_recovery::file_field(ws, app)], code),
    };
    let go = "azworkspace-recovery-go";
    let act = Act::Login(LoginAct::Recover);
    let press = if ws.login.is_busy() { idle_button(app, go, "workspace-login-recover", act, "azworkspace-busy-login") } else { primary(app, go, "workspace-login-recover", act) };
    let cancel = button(app, "azworkspace-cancel", "workspace-login-fields-cancel", Act::Login(LoginAct::Cancel));
    rows.extend([crate::ws_recovery::code_field(ws, app), pieces::flex_row("gap: 8px; align-items: center; flex-wrap: wrap;", vec![press, cancel])]);
    rows.extend(other);
    rows
}

/// One line of the name of the app, in Calmet.
fn name_line(size: u32, css: &str, text: &str) -> Dom {
    pieces::block(&format!("font-family: {STACK}; font-size: {size}px; line-height: 1.05; font-weight: normal; white-space: nowrap; {css}"), pieces::text(text))
}

/// The name on a desktop: three lines, and the last word is longer than the side of the form, so it runs into the picture. It lies above both sides.
fn large_name() -> Dom {
    pieces::column(
        "position: relative; z-index: 1; width: 320px; padding-bottom: 28px; overflow: visible;",
        vec![
            name_line(34, "", &t("azworkspace-login-welcome")),
            name_line(64, "letter-spacing: 0.12em;", BRAND),
            name_line(104, "", PRODUCT).with_id("workspace-login-product"),
        ],
    )
    .with_id("workspace-login-name")
}

/// The name on a phone, whose picture is above the form: two lines.
fn small_name() -> Dom {
    pieces::column(
        "padding-bottom: 12px;",
        vec![
            name_line(20, "", &t("azworkspace-login-welcome")),
            pieces::flex_row("gap: 10px; align-items: baseline; flex-wrap: wrap;", vec![name_line(38, "letter-spacing: 0.08em;", BRAND), name_line(38, "", PRODUCT)]),
        ],
    )
    .with_id("workspace-login-name")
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

/// The form: the account and "Log in" beside it, "Create new account" below it. While something runs or waits, that and "Cancel" have the page.
/// What went wrong is one sentence above the buttons.
fn form(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    if let Some(rows) = ws_accounts::removal(ws, app) {
        return rows;
    }
    let st = &ws.login;
    let waits = match &st.step {
        Step::Working(doing) => Some((*doing, Waits::Runs(Open::Work))),
        Step::Asking(doing) => Some((*doing, Waits::Runs(Open::Question(st.wait.how)))),
        Step::NoAnswer(doing, open) => Some((*doing, Waits::NoAnswer(*open))),
        Step::Idle | Step::Cancelled | Step::Refused(_) | Step::SignedIn(_) => None,
    };
    if let Some((doing, waits)) = waits {
        let words = match doing {
            Doing::Create => "azworkspace-login-creating",
            Doing::LogIn => "azworkspace-busy-login",
        };
        let mut rows: Vec<Dom> = Vec::new();
        if let Some(file) = st.file.as_ref().filter(|_| doing == Doing::LogIn && !st.is_by_code) {
            rows.push(pieces::block("font-size: 18px; font-weight: bold; min-width: 0px;", pieces::text(ws_accounts::title(&st.accounts, file.key_id()))).with_id("workspace-login-account"));
        }
        rows.extend(ws_accounts::waiting(ws, app, words, waits));
        return rows;
    }
    let mut rows = Vec::new();
    if let Some(refusal) = st.refusal() {
        rows.extend(ws_accounts::problem(ws, app, &refusal.words()));
    }
    if let Some(words) = ws.notice.as_ref().filter(|_| st.refusal().is_none()) {
        // that somebody signed out, or that an account went from this computer
        rows.push(muted(&say(words)).with_id("workspace-login-said"));
    }
    if ws.works_on() {
        rows.push(muted(&t("azworkspace-lock-work")).with_id("workspace-login-work"));
    }
    rows.extend(buttons(ws, app));
    rows.extend(with_code(ws, app));
    rows
}

/// "Log in" leads where an account or a key is known; "Create new account" is always there, the quieter one.
fn buttons(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let st = &ws.login;
    let (create, log_in) = (("workspace-login-create", Act::Login(LoginAct::Create)), ("workspace-login-log-in", Act::Login(LoginAct::LogIn)));
    let is_tried = st.refusal().is_some_and(|refusal| !matches!(refusal, Refusal::Exists));
    let label = if is_tried && st.file.is_some() { "azworkspace-login-again" } else { ws_login::label(Doing::LogIn) };
    let mut rows = Vec::new();
    if let Some(chooser) = ws_accounts::chooser(ws, app) {
        rows.push(pieces::flex_row("gap: 8px; align-items: center; min-width: 0px;", vec![chooser, primary(app, label, log_in.0, log_in.1)]));
        rows.extend(ws_accounts::about_chosen(ws));
        if matches!(st.refusal(), Some(Refusal::KeyGone | Refusal::KeyDamaged)) && !ws.recovery.is_there {
            rows.push(muted(&t("azworkspace-login-key-gone-no-code")).with_id("workspace-login-no-code"));
        }
        let below = std::iter::once(button(app, ws_login::label(Doing::Create), create.0, create.1)).chain(ws_accounts::remove_button(ws, app));
        rows.push(pieces::column("padding-top: 12px;", vec![controls(below.collect())]));
    } else if st.leads() == Doing::LogIn {
        rows.push(primary(app, label, log_in.0, log_in.1));
        rows.push(button(app, ws_login::label(Doing::Create), create.0, create.1));
    } else {
        rows.push(primary(app, ws_login::label(Doing::Create), create.0, create.1));
        rows.push(button(app, label, log_in.0, log_in.1));
    }
    // an account of another computer comes here with its backup: the button for that is below
    if st.refusal() == Some(&Refusal::NoAccount) && ws_host_login::takes_copy(ws) {
        rows.push(muted(&t("azworkspace-login-no-account-way")).with_id("workspace-login-way"));
    }
    vec![pieces::column("gap: 8px; align-items: stretch;", rows).with_id("workspace-login-buttons")]
}

#[cfg(test)]
#[path = "ws_login_ui_test.rs"]
mod ws_login_ui_test;

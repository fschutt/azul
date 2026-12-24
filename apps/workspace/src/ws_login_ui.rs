//! The login screen as a split screen: the name of the app and the form on one side, a picture on the other.
//!
//! ```text
//! desktop                                         phone
//! +----------------------+----------------------+  +----------------------+
//! |                      |######################|  |######################|
//! |  Azlin Workspace     |######################|  |###### picture #######|
//! |  --                  |######################|  |######################|
//! |  [ Work  v][ Log in ]|###### picture #######|  +----------------------+
//! |  last used today     |######################|  | Azlin Workspace      |
//! |                      |######################|  | --                   |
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
    insets::Insets,
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::checks::Level;

use crate::{
    ws::Ws,
    ws_accounts::{self, Waits},
    ws_actions::Act,
    ws_door::Side,
    ws_host_login,
    ws_login::{self, Doing, LoginAct, Open, Refusal, Step},
    ws_login_art::{self, Miniature},
    ws_look::{button, dot, idle_button, muted, plain, primary, say},
    ws_recovery::Asks,
};

/// The ground of the form: the window's.
const FORM_GROUND: &str = "background: system:window-background; color: system:text;";

/// The id of the screen.
pub(crate) const ID: &str = "workspace-login";

fn s(text: &str) -> AzString {
    AzString::from(text)
}

/// What the page has to know of the window.
#[derive(Default)]
pub(crate) struct Room {
    /// What it keeps clear of: the bars of a phone and the keyboard.
    pub(crate) insets: Insets,
    /// Where the window begins, seen from the page.
    pub(crate) origin: (f32, f32),
    /// The size of the buttons of the window, where they lie over the picture (not on a Mac).
    pub(crate) corner: Option<(f32, f32)>,
    /// The line about work that is not on the disk.
    pub(crate) line: Option<Dom>,
}

/// The whole screen: the picture on the right half of a desktop and at the top of a phone, the form on the other side. Each of the two
/// covers its side up to the edge of the window: they are the halves of the door (`ws_door`).
pub(crate) fn screen(ws: &Ws, app: &RefAny, room: Room) -> Dom {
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
    let Room { insets, origin, corner, line } = room;
    let (top, bottom) = (insets.top, insets.bottom_clear() + insets.lift());
    let door = &ws.door;
    let half = |side: Side, id: Option<&str>, css: &str, children: Vec<Dom>| {
        let half = pieces::column(&format!("position: relative; box-sizing: border-box; {FORM_GROUND} {css} {}", door.css(side)), children).with_key(door.key(side));
        match id {
            Some(id) => half.with_id(s(id)),
            None => half,
        }
    };
    let (direction, halves) = if ws.phone {
        let mut rows = vec![name(22)];
        rows.extend(form());
        rows.extend(line);
        // without a picture the form stands at the foot all the same, where the thumb is
        let band = format!("flex-grow: 1; min-height: 0px; overflow: hidden; padding: {top}px {}px 0px {}px;", insets.right, insets.left);
        let foot = format!("flex-shrink: 0; padding: 24px {}px {}px {}px; gap: 12px;", 24.0 + insets.right, 32.0 + bottom, 24.0 + insets.left);
        ("column", vec![half(Side::Top, Some("workspace-login-band"), &band, picture.into_iter().collect()), half(Side::Foot, Some("workspace-login-form"), &foot, rows)])
    } else {
        let mut rows = vec![name(28)];
        rows.extend(form());
        rows.extend(line);
        let right = if picture.is_some() { 0.0 } else { insets.right };
        let css = format!(
            "width: 50%; min-width: 368px; flex-grow: 1; flex-shrink: 0; justify-content: center; align-items: center; padding: {}px {}px {}px {}px;",
            48.0 + top,
            24.0 + right,
            48.0 + bottom,
            24.0 + insets.left
        );
        let mut sides = vec![half(Side::Left, None, &css, vec![pieces::column("width: 100%; max-width: 320px; gap: 12px;", rows).with_id("workspace-login-form")])];
        if let Some(picture) = picture {
            let css = format!("width: 50%; min-width: 0px; overflow: hidden; padding: {top}px {}px {bottom}px 0px;", insets.right);
            let shown = [Some(picture), corner.map(under_buttons)].into_iter().flatten().collect();
            sides.push(half(Side::Right, Some("workspace-login-panel"), &css, shown));
        }
        ("row", sides)
    };
    let stage = Dom::create_div()
        .with_css(format!("position: relative; display: flex; flex-direction: {direction}; align-items: stretch; width: 100%; height: 100%; min-height: 0px;"))
        .with_children(DomVec::from_vec(door.still(origin).into_iter().chain(halves).collect()))
        .with_id(s(ID));
    door.staged(stage)
}

/// The ground of the window under its buttons, which lie over the picture where they are at the right.
fn under_buttons((width, height): (f32, f32)) -> Dom {
    Dom::create_div().with_css(format!("position: absolute; top: 0px; right: 0px; width: {width}px; height: {height}px; {FORM_GROUND} border-bottom-left-radius: 6px;"))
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
        rows.extend(ws_accounts::waiting(app, words, waits));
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
        rows.push(pieces::column("padding-top: 12px; align-items: flex-start;", vec![button(app, ws_login::label(Doing::Create), create.0, create.1)]));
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

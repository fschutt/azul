//! The login screen as a split screen: the form on one side, a large panel of art on the other. On a phone
//! the art is a band above the form.
//!
//! ```text
//! desktop                                         phone
//! +----------------------+---------------------+   +----------------------+
//! | [] Azlin Workspace   | Your workspace,     |   | Your work-     .--.  |
//! |                      | your key.           |   | space, ...    (    ) |
//! | Sign in to your      |                     |   +---------------/----\-+
//! | workspace            |              .--.   |   | [] Azlin Workspace   |
//! | one sentence         |             (    )  |   | Sign in to your ...  |
//! | [ Log in          ]  |            /      \ |   | [ Log in          ]  |
//! | [ Create new acc. ]  |           |        ||   | [ Create new acc. ]  |
//! | where the key stays  |           |        ||   | where the key stays  |
//! +----------------------+---------------------+   +----------------------+
//! ```
//!
//! The art is the portrait of St. Jean-Marie Vianney (public domain), cut to black and white with its outline as
//! the alpha (`resources/LICENSE-art.txt`), over the blue of the Azlin site. Every id starts with `workspace-login`.

use azul::{
    dom::{AccessibilityInfo, AccessibilityRole},
    error::ResultRawImageDecodeImageError,
    image::{ImageRef, RawImage},
    prelude::*,
    str::String as AzString,
    vec::U8VecRef,
};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{account::{self, Route}, checks::Level};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_login::{self, Doing, KeyPlace, LoginAct, LoginUi, Step},
    ws_look::{dot, idle_button, muted, plain, primary, say},
};

/// The picture of the art panel: 480 x 709, grey with alpha.
static ART: &[u8] = include_bytes!("../resources/login-art.png");
/// The size of the picture, in px.
const ART_SIZE: (f32, f32) = (480.0, 709.0);
/// The blue of the panel: the accent of the Azlin site at the top, ink at the foot.
const PANEL: &str = "background: linear-gradient(to bottom, #1b6fe0, #0a3f8f, #0b1a33);";

/// The id of the screen.
pub(crate) const ID: &str = "workspace-login";

fn s(text: &str) -> AzString {
    AzString::from(text)
}

/// The picture of the art panel, decoded (`None` when the engine cannot read it: the panel is the blue alone).
pub(crate) fn decode_art() -> Option<ImageRef> {
    let image = match RawImage::decode_image_bytes_any(U8VecRef::from(ART)) {
        ResultRawImageDecodeImageError::Ok(image) => image,
        ResultRawImageDecodeImageError::Err(_) => return None,
    };
    ImageRef::create_rawimage(image).into_option()
}

/// The whole screen.
pub(crate) fn screen(ws: &Ws, app: &RefAny) -> Dom {
    let art = ws.login_art.as_ref();
    let body = if ws.phone {
        pieces::column(
            "flex-grow: 1; min-height: 0px; overflow-y: auto;",
            vec![band(art), pieces::column("padding: 28px 24px 32px 24px; gap: 14px;", form(&ws.login, ws.phone, app))],
        )
    } else {
        pieces::flex_row(
            "align-items: stretch; flex-grow: 1; min-height: 0px;",
            vec![
                pieces::column(
                    "flex-grow: 1; min-width: 0px; justify-content: center; align-items: center; padding: 48px; overflow-y: auto;",
                    vec![pieces::column("width: 100%; max-width: 380px; gap: 14px;", form(&ws.login, ws.phone, app)).with_id("workspace-login-form")],
                ),
                panel(art),
            ],
        )
    };
    pieces::column("width: 100%; height: 100%; min-height: 0px;", vec![body]).with_id(s(ID))
}

/// The picture at `width` px, or nothing when it could not be decoded.
fn picture(art: Option<&ImageRef>, width: f32) -> Option<Dom> {
    let height = (width * ART_SIZE.1 / ART_SIZE.0).round();
    art.map(|image| {
        Dom::create_image(image.clone())
            .with_css(format!("width: {width}px; height: {height}px; min-width: {width}px; flex-shrink: 0;"))
            .with_accessibility_assign(AccessibilityInfo::named(s(&t("azworkspace-login-art-label")), AccessibilityRole::Graphic))
            .with_id("workspace-login-art")
    })
}

/// The line on the art.
fn quote(size: u32) -> Dom {
    pieces::block(
        &format!("font-family: serif; font-size: {size}px; line-height: 1.2; color: #ffffff;"),
        pieces::text(t("azworkspace-login-art-quote")),
    )
}

/// The panel of a desktop: the line at the top, the portrait at the foot on the right, cut by the edge.
fn panel(art: Option<&ImageRef>) -> Dom {
    let mut foot = vec![pieces::column("flex-grow: 1;", Vec::new())];
    foot.extend(picture(art, 420.0));
    pieces::column(
        &format!("width: 46%; min-width: 280px; flex-shrink: 0; overflow: hidden; {PANEL}"),
        vec![
            pieces::column(
                "padding: 44px 40px 0px 40px; gap: 10px; flex-shrink: 0;",
                vec![
                    pieces::block("font-size: 12px; letter-spacing: 1px; color: rgba(255, 255, 255, 0.75);", pieces::text("AZLIN")),
                    quote(30),
                ],
            ),
            pieces::flex_row("flex-grow: 1; align-items: flex-end; justify-content: flex-end; min-height: 0px;", foot),
        ],
    )
    .with_id("workspace-login-panel")
}

/// The band of a phone: the line on the left, the head and shoulders on the right, cut by the foot of the band.
fn band(art: Option<&ImageRef>) -> Dom {
    let mut row = vec![pieces::column("flex-grow: 1; min-width: 0px; padding: 0px 12px 28px 24px;", vec![quote(22)])];
    row.extend(picture(art, 150.0));
    pieces::flex_row(&format!("height: 210px; flex-shrink: 0; align-items: flex-end; overflow: hidden; {PANEL}"), row).with_id("workspace-login-band")
}

/// The form: the name of the app, the title, one sentence, the two buttons, and what happens to the key.
fn form(st: &LoginUi, phone: bool, app: &RefAny) -> Vec<Dom> {
    let route = st.route_on(phone);
    let returning = st.file.is_some();
    let mut rows = vec![
        pieces::flex_row(
            "gap: 8px;",
            vec![
                pieces::column("width: 22px; height: 22px; border-radius: 6px; background: #0a62d4;", Vec::new()),
                pieces::block("font-weight: bold; font-size: 14px;", pieces::text(t("azworkspace-title"))),
            ],
        ),
        pieces::block("font-size: 26px; font-weight: bold; padding-top: 18px;", pieces::text(t("azworkspace-login-title"))).with_id("workspace-login-title"),
        pieces::block(
            "font-size: 14px; opacity: 0.8;",
            pieces::text(t(if returning { "azworkspace-login-lead-back" } else { "azworkspace-login-lead-new" })),
        ),
    ];
    if let Some(file) = &st.file {
        rows.push(
            muted(&t_args("azworkspace-login-account", &[("id", Arg::from(account::short_id(file.key_id())))])).with_id("workspace-login-account"),
        );
    }
    rows.push(buttons(st, route, app));
    match &st.step {
        Step::Working(doing) => rows.push(muted(&t(ws_login::working_words(*doing))).with_id("workspace-login-working")),
        Step::Refused(words) => {
            rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&say(words))]).with_id("workspace-login-problem"));
        }
        Step::Idle | Step::SignedIn(_) | Step::Remembered => {}
    }
    rows.push(muted(&t(ws_login::where_words(KeyPlace::of(route, ws_login::MAC)))).with_id("workspace-login-where"));
    rows
}

/// The two buttons, the one that leads first and as the main button. While a press works, both wait.
fn buttons(st: &LoginUi, route: Route, app: &RefAny) -> Dom {
    let lead = st.leads();
    let other = if lead == Doing::LogIn { Doing::Create } else { Doing::LogIn };
    let one = |doing: Doing, main: bool| {
        let (id, act) = match doing {
            Doing::Create => ("workspace-login-create", Act::Login(LoginAct::Create)),
            Doing::LogIn => ("workspace-login-log-in", Act::Login(LoginAct::LogIn)),
        };
        let label = ws_login::label(doing, route);
        if matches!(st.step, Step::Working(_)) {
            idle_button(app, label, id, act, "azworkspace-busy-login")
        } else if main {
            primary(app, label, id, act)
        } else {
            crate::ws_look::button(app, label, id, act)
        }
    };
    pieces::column("gap: 8px; align-items: stretch; padding-top: 8px;", vec![one(lead, true), one(other, false)]).with_id("workspace-login-buttons")
}

#[cfg(test)]
#[path = "ws_login_ui_test.rs"]
mod ws_login_ui_test;

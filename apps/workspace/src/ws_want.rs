//! "What do you want to do first?": the one question of a new account, on the Overview until it is answered, and the same answers in the
//! settings. Several can be ticked. They are in the workspace of the account (`azworkspace_core::wants`); what follows from them is in
//! `ws_nav`, `ws_shown` and `ws_guide`.

use azul::{prelude::*, str::String as AzString};
use azul_appkit::{help::with_help, l10n::t, pieces};
use azworkspace_core::wants::Want;

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_guide::Step,
    ws_look::{choice, frame_page, idle_button, pressable, primary},
    ws_runners_ui::switch,
};

/// The icon of an answer.
const fn icon(want: Want) -> &'static str {
    match want {
        Want::Office => "mail",
        Want::Team => "group",
        Want::Website => "public",
        Want::Software => "code",
        Want::Companies => "business",
        Want::Everything => "apps",
    }
}

/// The key of the words of an answer.
const fn words(want: Want) -> &'static str {
    match want {
        Want::Office => "azworkspace-want-office",
        Want::Team => "azworkspace-want-team",
        Want::Website => "azworkspace-want-website",
        Want::Software => "azworkspace-want-software",
        Want::Companies => "azworkspace-want-companies",
        Want::Everything => "azworkspace-want-everything",
    }
}

/// A big row that is ticked or not.
fn answer(app: &RefAny, want: Want, ticked: bool) -> Dom {
    let text = t(words(want));
    let glyph = |name: &str, css: &str| Dom::create_icon(AzString::from(name)).with_css(format!("font-size: 24px; width: 24px; flex-shrink: 0; {css}"));
    let label = pieces::block("font-size: 15px; font-weight: bold;", pieces::text(text.as_str()));
    let label = match want {
        Want::Companies => with_help(label, &t("azworkspace-want-companies-info")),
        Want::Office | Want::Team | Want::Website | Want::Software | Want::Everything => label,
    };
    let (mark, line) = if ticked { (glyph("check_box", "color: system:accent;"), "system:accent") } else { (glyph("check_box_outline_blank", "opacity: 0.5;"), "system:separator") };
    let row = pieces::flex_row(
        &format!("gap: 14px; align-items: center; padding: 14px 16px; min-height: 56px; min-width: 0px; box-sizing: border-box; border: 1px solid {line}; border-radius: 10px; cursor: pointer;"),
        vec![glyph(icon(want), "opacity: 0.85;"), pieces::block("flex: 1 1 0px; min-width: 0px;", label), mark],
    );
    pressable(app, row, &text, Act::Want(want)).with_id(format!("workspace-want-{}", want.name()).as_str())
}

/// The question, in the place of the Overview of a new account.
pub(crate) fn question(ws: &Ws, app: &RefAny) -> Dom {
    frame_page("workspace-page-want", rows(ws, app))
}

/// The question above an Overview that has something to say already: what is there and what is broken stays in sight.
pub(crate) fn above(ws: &Ws, app: &RefAny) -> Dom {
    pieces::column("gap: 10px; padding-bottom: 12px; flex-shrink: 0;", rows(ws, app)).with_id("workspace-want-above")
}

/// The title and the answers. Below them, apart, the way in for whoever was invited, and "Show everything", which is no answer.
fn rows(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    const NEXT: &str = "azworkspace-button-next";
    const GO: &str = "workspace-want-go";
    let mut rows: Vec<Dom> = Want::ANSWERS.iter().map(|want| answer(app, *want, ws.wanting.has(*want))).collect();
    let go = if ws.wanting.is_open() { idle_button(app, NEXT, GO, Act::Wanted, "azworkspace-want-none") } else { primary(app, NEXT, GO, Act::Wanted) };
    rows.push(pieces::flex_row("justify-content: flex-end; padding-top: 4px;", vec![go]));
    rows.push(pieces::block("height: 12px; flex-shrink: 0;", pieces::text("")));
    if crate::ws_guide::may_join(ws) {
        rows.push(choice(app, Step::Join.icon(), &t(Step::Join.title()), "workspace-start-join", Act::Start(Step::Join)));
    }
    rows.push(choice(app, icon(Want::Everything), &t(words(Want::Everything)), "workspace-want-everything", Act::Want(Want::Everything)));
    let title = with_help(pieces::block("font-size: 22px; font-weight: bold;", pieces::text(t("azworkspace-want-title"))), &t("azworkspace-want-info")).with_id("workspace-want-title");
    vec![title, pieces::column("gap: 10px; width: 100%; max-width: 560px;", rows).with_id("workspace-want")]
}

/// The answers in the settings, a line with a box for each. The last one that is ticked stays: without an answer the question comes back.
pub(crate) fn setting(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let wants = &ws.workspace.wants;
    let line = |want: Want| {
        let may = !wants.toggled(want).is_open();
        switch(app, &format!("workspace-want-{}", want.name()), &t(words(want)), wants.has(want), Act::Want(want), may)
    };
    Want::ALL.iter().map(|want| line(*want)).collect()
}

#[cfg(test)]
#[path = "ws_want_test.rs"]
mod ws_want_test;

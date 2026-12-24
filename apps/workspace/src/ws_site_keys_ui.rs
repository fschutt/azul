//! The page "Deploy keys" of a site, the versions that wait for a yes on top of "Versions", and the sheets of a new key (`ws_site_keys`).

use azul::{prelude::*, str::String as AzString};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{access::model::NeededKey, admin_model::Workspace, checks::Level};

use crate::{
    screen::Facts,
    ws::Field,
    ws_actions::Act,
    ws_group_sheets::said_words,
    ws_groups_ui::{chip, gbutton, tag, GREY, YELLOW},
    ws_look::{self, ago_seconds, button, code, controls, dot, field, heading, muted, plain, primary},
    ws_site::{Site, SiteAct},
    ws_site_keys::{Key, KeyField, KeySheet, KeysAct, KeysUi, May, Place, Seen, Waiting, Yes, DAYS, SECRET_NAME},
};

const ROW: &str = "gap: 12px; align-items: center; flex-wrap: wrap; padding: 10px 14px; border: 1px solid system:separator; border-radius: 8px; min-width: 0px;";
const SHEET: &str = "gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;";
/// The digits of a commit that are shown.
const COMMIT: usize = 10;

fn act(a: KeysAct) -> Act {
    Act::Site(SiteAct::Keys(a))
}

fn cell(css: &str, text: impl Into<AzString>) -> Dom {
    pieces::block(css, pieces::text(text))
}

fn commit(text: &str) -> String {
    text.chars().take(COMMIT).collect()
}

/// `version 44, 1f2e3d4c5b, from 203.0.113.24, 2 hours ago`.
fn last(key: &Key, now: u64) -> String {
    let Some(last) = &key.last else { return t("azworkspace-site-keys-unused") };
    let ago = ago_seconds(now.saturating_sub(last.at));
    let mut parts = vec![t_args("azworkspace-site-keys-version", &[("version", Arg::from(last.version))])];
    parts.extend([commit(&last.commit), last.from.clone(), ago].into_iter().filter(|part| !part.is_empty()));
    parts.join(", ")
}

/// Who made a key, by the lists of the workspace.
fn maker(model: &Workspace, key: &Key) -> String {
    let named = |words: &str, name: &str| t_args(words, &[("name", Arg::from(name))]);
    if key.by.is_empty() || model.maker.as_deref() == Some(key.by.as_str()) {
        return t("azworkspace-site-keys-by-owner");
    }
    if let Some(name) = model.access.left_name(&key.by) {
        return named("azworkspace-site-keys-by-left", name);
    }
    model.people.iter().find(|person| person.account.as_deref() == Some(key.by.as_str())).map_or_else(|| t("azworkspace-site-keys-by-other"), |person| named("azworkspace-site-keys-by", &person.name))
}

/// A key that was stopped when its maker left, and that a CI job still needs.
fn needed_row(old: &NeededKey, at: usize, app: &RefAny, may: bool) -> Dom {
    let cells = vec![
        dot(Level::Warn),
        cell("font-size: 13px; flex-grow: 1; min-width: 180px;", t_args("azworkspace-site-keys-needed", &[("name", Arg::from(old.name.as_str()))])),
        gbutton(app, "azworkspace-site-keys-new", &format!("workspace-site-key-renew-{at}"), act(KeysAct::Renew(old.clone())), may, "azworkspace-pages-not-allowed"),
        gbutton(app, "azworkspace-site-keys-enough", &format!("workspace-site-key-enough-{at}"), act(KeysAct::Enough(old.clone())), may, "azworkspace-pages-not-allowed"),
    ];
    pieces::flex_row(ROW, cells).with_id(format!("workspace-site-key-needed-{at}"))
}

fn key_row(key: &Key, at: usize, model: &Workspace, f: &Facts<'_>, app: &RefAny, may: bool) -> Dom {
    let end = if key.until <= f.now {
        tag(&t("azworkspace-site-ended"), GREY)
    } else {
        cell("font-size: 13px; min-width: 80px;", t_args("azworkspace-site-days", &[("days", Arg::from((key.until - f.now).div_ceil(86_400)))]))
    };
    let stop = Act::Ask(Box::new(act(KeysAct::Stop { id: key.id.clone(), name: key.name.clone() })));
    let cells = vec![
        cell("font-size: 15px; font-weight: bold; min-width: 130px;", key.name.as_str()),
        cell("font-size: 13px; min-width: 120px;", t(key.may.words())),
        end,
        cell("font-size: 13px; opacity: 0.8; min-width: 150px;", maker(model, key)),
        cell("font-size: 13px; opacity: 0.8; flex-grow: 1; min-width: 180px;", last(key, f.now)),
        gbutton(app, "azworkspace-site-keys-stop", &format!("workspace-site-key-stop-{at}"), stop, may, "azworkspace-pages-not-allowed"),
    ];
    pieces::flex_row(ROW, cells).with_id(format!("workspace-site-key-{at}"))
}

/// The servers that did not answer: what they hold is not in the rows.
fn missed(seen: &Seen) -> Option<Dom> {
    (!seen.missed.is_empty())
        .then(|| pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&t_args("azworkspace-site-without", &[("servers", Arg::from(seen.missed.join(", ")))]))]).with_id("workspace-site-keys-missed"))
}

/// The page of the keys.
pub(crate) fn part(st: &KeysUi, shown: &Site, model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Vec<Dom> {
    let may = f.may_manage_servers(model);
    let mut out = Vec::new();
    if let Some(words) = st.problem(&shown.host) {
        out.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Fail), plain(&ws_look::say(words))]).with_id("workspace-site-keys-problem"));
    }
    out.push(controls(vec![gbutton(app, "azworkspace-site-keys-new", "workspace-site-key-new", act(KeysAct::New), may, "azworkspace-pages-not-allowed")]));
    out.extend(model.access.needed_keys.iter().filter(|old| old.host == shown.host).enumerate().map(|(at, old)| needed_row(old, at, app, may)));
    let Some(seen) = st.seen(&shown.host) else { return out };
    out.extend(missed(seen));
    if seen.keys.is_empty() {
        out.push(muted(&t("azworkspace-site-keys-none")).with_id("workspace-site-keys-none"));
    }
    let rows = seen.keys.iter().enumerate().map(|(at, key)| key_row(key, at, model, f, app, may)).collect();
    out.push(pieces::column("gap: 6px; min-width: 0px;", rows).with_id("workspace-site-keys"));
    out
}

/// What a version asks for, or why that cannot be said.
fn asks(one: &Waiting, seen: &Seen) -> Vec<Dom> {
    // What was allowed before is the word of the servers: with one that is silent everything is shown.
    let shown = if seen.missed.is_empty() { &one.new } else { &one.all };
    match shown {
        Ok(new) => new.iter().map(|ask| code(ask)).collect(),
        Err(why) => vec![plain(why)],
    }
}

/// The versions that wait for a yes, for the top of "Versions".
pub(crate) fn waiting(st: &KeysUi, host: &str, model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Vec<Dom> {
    let Some(seen) = st.seen(host) else { return Vec::new() };
    let may = f.may_manage_servers(model);
    let row = |(at, one): (usize, &Waiting)| {
        let quiet = seen.missed.is_empty() && one.new.as_ref().is_ok_and(Vec::is_empty);
        let what = act(KeysAct::Let(Yes { build: one.build.clone(), version: one.version, asks: one.asks.clone(), sure: !quiet }));
        let press = if quiet { what } else { Act::Ask(Box::new(what)) };
        let from = [one.key.clone(), commit(&one.commit), ago_seconds(f.now.saturating_sub(one.at))].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(", ");
        let mut cells = vec![
            cell("font-size: 16px; font-weight: bold; min-width: 60px;", format!("v{}", one.version)),
            tag(&t("azworkspace-site-keys-waits"), YELLOW),
            cell("font-size: 13px; opacity: 0.8; flex-grow: 1; min-width: 180px;", from),
        ];
        if one.new.is_ok() {
            cells.push(gbutton(app, "azworkspace-site-keys-let", &format!("workspace-site-let-{at}"), press, may, "azworkspace-pages-not-allowed"));
        }
        let asked = asks(one, seen);
        if !asked.is_empty() {
            cells.push(pieces::column("gap: 2px; width: 100%; min-width: 0px;", asked).with_id(format!("workspace-site-asks-{at}")));
        }
        pieces::flex_row(ROW, cells).with_id(format!("workspace-site-waits-{at}"))
    };
    let rows: Vec<Dom> = seen.waiting.iter().enumerate().map(row).collect();
    if rows.is_empty() {
        return rows;
    }
    vec![pieces::column("gap: 6px; min-width: 0px;", rows).with_id("workspace-site-waits")]
}

fn typed(app: &RefAny, st: &KeysUi, which: KeyField, label: &str, placeholder: &str, id: &str) -> Dom {
    field(app, Field::SiteKeys(which), st.form.get(which), label, placeholder, id, "gap: 3px;")
}

fn new_key(st: &KeysUi, f: &Facts<'_>, app: &RefAny) -> Vec<Dom> {
    let form = &st.form;
    let chips = |chips: Vec<Dom>| pieces::flex_row("gap: 8px; flex-wrap: wrap;", chips);
    let mut rows = vec![
        typed(app, st, KeyField::Name, "azworkspace-site-keys-name", "azworkspace-site-keys-name-ph", "workspace-site-key-name"),
        heading(&t("azworkspace-site-keys-may")),
        chips(May::ALL.iter().map(|may| chip(app, &t(may.words()), &format!("workspace-site-key-may-{}", may.word()), act(KeysAct::May(*may)), form.may == *may)).collect()),
        heading(&t("azworkspace-site-keys-time")),
        chips(DAYS.iter().map(|days| chip(app, &t_args("azworkspace-site-days", &[("days", Arg::from(*days))]), &format!("workspace-site-key-days-{days}"), act(KeysAct::Days(*days)), form.days == *days)).collect()),
        heading(&t("azworkspace-site-keys-place")),
        chips(vec![
            chip(app, &t("azworkspace-site-keys-place-store"), "workspace-site-key-place-store", act(KeysAct::Place(Place::Store)), form.place == Place::Store),
            chip(app, &t("azworkspace-site-keys-place-show"), "workspace-site-key-place-show", act(KeysAct::Place(Place::Show)), form.place == Place::Show),
        ]),
    ];
    if form.place == Place::Store {
        rows.push(typed(app, st, KeyField::Secret, "azworkspace-site-keys-secret", "azworkspace-site-keys-secret-ph", "workspace-site-key-secret"));
        rows.push(typed(app, st, KeyField::Repository, "azworkspace-site-keys-repository", "azworkspace-site-keys-repository-ph", "workspace-site-key-repository"));
    }
    rows.extend(said_words(f.notice));
    rows.push(controls(vec![button(app, "azworkspace-cancel", "workspace-sheet-cancel", Act::CloseSheet), primary(app, "azworkspace-site-keys-make", "workspace-site-key-make", act(KeysAct::Make))]));
    rows
}

fn shown(st: &KeysUi, f: &Facts<'_>, app: &RefAny) -> Vec<Dom> {
    let Some(made) = &st.shown else { return vec![controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet)])] };
    let mut rows = vec![plain(&t_args("azworkspace-site-keys-once", &[("name", Arg::from(made.name.as_str()))]))];
    rows.push(pieces::flex_row(
        "gap: 8px; align-items: center; min-width: 0px;",
        vec![
            pieces::block("font-family: monospace; font-size: 12px; user-select: text; word-break: break-all; overflow-wrap: anywhere; min-width: 0px; flex-grow: 1; flex-shrink: 1;", pieces::text(made.key.as_str())).with_id("workspace-site-key-shown"),
            primary(app, "azworkspace-copy", "workspace-site-key-copy", act(KeysAct::CopyShown)),
        ],
    ));
    rows.push(heading(&t("azworkspace-site-keys-in-the-job")));
    rows.push(code(&format!("azproxy deploy FOLDER --key-env {SECRET_NAME}")));
    if !made.missed.is_empty() {
        rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&t_args("azworkspace-site-without", &[("servers", Arg::from(made.missed.join(", ")))]))]));
    }
    rows.extend(said_words(f.notice));
    rows.push(controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet)]));
    rows
}

/// The title (a key) and the content of a sheet of the keys.
pub(crate) fn sheet(st: &KeysUi, f: &Facts<'_>, app: &RefAny, sheet: KeySheet) -> (&'static str, Dom) {
    match sheet {
        KeySheet::New => ("azworkspace-site-keys-new", pieces::column(SHEET, new_key(st, f, app)).with_id("workspace-site-key-sheet")),
        KeySheet::Shown => ("azworkspace-site-keys-title", pieces::column(SHEET, shown(st, f, app)).with_id("workspace-site-key-sheet")),
    }
}

#[cfg(test)]
#[path = "ws_site_keys_ui_test.rs"]
mod ws_site_keys_ui_test;

//! "Advanced" of a domain, drawn (`ws_zone`): closed, one button; open, the token with what it may do, and the DNS records.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::Workspace,
    cf_access::{Extent, Inactive, Right, TokenCheck, ValidUntil, ZoneSeen, TOKENS_PAGE},
    cf_records::{zone_is_added, Keeper, RecordKind, ZoneRecord},
    checks::Level,
    cloudflare::Zone,
    groups::day_of,
    words::Words,
};

use crate::{
    ws::{Field, Ws},
    ws_actions::Act,
    ws_cloudflare::{company_of, Company},
    ws_group_sheets::said_words,
    ws_groups::date_year_words,
    ws_groups_ui::{chip, gbutton},
    ws_look::{self, button, card, controls, danger, dot, field, grey_dot, heading, heading_help, idle_button, muted, plain, primary, secret_field},
    ws_zone::{line_of, servers_for, Checked, Doing, Records, Said, Saved, ZoneAct, ZoneField, ZoneSheet, ZoneUi},
};

/// The most records that are drawn; the search finds the others.
const MAX_ROWS: usize = 200;
/// From this many records on there is a search.
const SEARCH_FROM: usize = 10;

const WIDE: &str = "gap: 3px; flex-grow: 1; min-width: 180px;";

fn act(a: ZoneAct) -> Act {
    Act::Zone(a)
}

/// The part of the page of `domain`. Nothing for a domain whose DNS is known to be at another company.
pub(crate) fn card_of(ws: &Ws, app: &RefAny, domain: &str) -> Option<Dom> {
    match company_of(ws, domain) {
        Some(Company::Other(_)) => return None,
        Some(Company::Cloudflare) | None => {}
    }
    let st = &ws.zone_ui;
    let is_open = st.open.as_deref() == Some(domain);
    let toggle = gbutton(app, if is_open { "azworkspace-zone-close" } else { "azworkspace-zone-open" }, "workspace-zone-toggle", act(ZoneAct::Toggle(domain.to_string())), !st.holds(), "azworkspace-busy");
    if !is_open {
        return Some(controls(vec![toggle]).with_id("workspace-zone"));
    }
    let mut rows = vec![controls(vec![toggle]), heading_help(&t("azworkspace-zone-token"), &t_args("azworkspace-zone-token-info", &[("read", Arg::from(ZONE_READ)), ("edit", Arg::from(DNS_EDIT))]))];
    rows.extend(token_part(st, app));
    rows.extend(check_rows(st, app, domain));
    rows.extend(records_part(st, app));
    Some(card("workspace-zone", rows))
}

fn busy(st: &ZoneUi) -> bool {
    st.doing != Doing::Nothing
}

/// A button that waits while something runs.
fn wbutton(st: &ZoneUi, app: &RefAny, label: &str, id: &str, what: ZoneAct) -> Dom {
    gbutton(app, label, id, act(what), !busy(st), "azworkspace-busy")
}

// ---- the token ----

/// The field for a token with its two buttons.
fn token_field(st: &ZoneUi, app: &RefAny) -> Vec<Dom> {
    let ready = match &st.checked {
        Checked::Typed(check, _) => check.usable_zone().is_some(),
        Checked::NotYet | Checked::OfSaved(_) | Checked::Failed(_) => false,
    };
    let save = match (ready, busy(st)) {
        (true, false) => primary(app, "azworkspace-zone-save", "workspace-zone-save", act(ZoneAct::Save)),
        (true, true) => idle_button(app, "azworkspace-zone-save", "workspace-zone-save", act(ZoneAct::Save), "azworkspace-busy"),
        (false, _) => idle_button(app, "azworkspace-zone-save", "workspace-zone-save", act(ZoneAct::Save), "azworkspace-zone-need-check"),
    };
    let mut buttons = vec![wbutton(st, app, "azworkspace-zone-check", "workspace-zone-check", ZoneAct::Check), save];
    if matches!(st.saved, Saved::Replacing(_)) {
        buttons.push(wbutton(st, app, "azworkspace-cancel", "workspace-zone-keep", ZoneAct::KeepSaved));
    }
    buttons.push(button(app, "azworkspace-zone-tokens-page", "workspace-zone-tokens-page", Act::OpenUrl(TOKENS_PAGE.to_string())));
    vec![
        secret_field(app, Field::Zone(ZoneField::Token), st.token.as_str(), "azworkspace-zone-token", "azworkspace-zone-token-placeholder", "workspace-zone-token", "gap: 3px; max-width: 520px;"),
        controls(buttons),
    ]
}

fn token_part(st: &ZoneUi, app: &RefAny) -> Vec<Dom> {
    match &st.saved {
        Saved::NotRead => vec![muted(&t("azworkspace-busy-zone-key"))],
        Saved::Missing | Saved::Replacing(_) => token_field(st, app),
        Saved::Unreadable(words) => std::iter::once(row("workspace-zone-keychain", dot(Level::Warn), "", &ws_look::say(words), Vec::new())).chain(token_field(st, app)).collect(),
        Saved::There(_) => vec![
            row("workspace-zone-saved", dot(Level::Ok), "", &t("azworkspace-zone-saved"), Vec::new()),
            controls(vec![
                wbutton(st, app, "azworkspace-zone-check", "workspace-zone-check", ZoneAct::Check),
                wbutton(st, app, "azworkspace-zone-replace", "workspace-zone-replace", ZoneAct::Replace),
                gbutton(app, "azworkspace-zone-remove", "workspace-zone-remove", Act::Ask(Box::new(act(ZoneAct::RemoveToken))), !busy(st), "azworkspace-busy"),
            ]),
        ],
    }
}

/// One line: a light, a name, a text and what stands at its end.
fn row(id: &str, light: Dom, name: &str, text: &str, end: Vec<Dom>) -> Dom {
    let mut parts = vec![light];
    if !name.is_empty() {
        parts.push(pieces::block("font-weight: bold; font-size: 13px; min-width: 150px;", pieces::text(name)));
    }
    parts.push(pieces::block("font-size: 13px; flex-grow: 1; min-width: 0px;", pieces::text(text)));
    parts.extend(end);
    pieces::flex_row("gap: 10px; align-items: center; flex-wrap: wrap; min-width: 0px;", parts).with_id(id)
}

/// A right in Cloudflare's own words, as they stand in the lists of its token page.
const ZONE_READ: &str = "Zone / Zone / Read";
const DNS_READ: &str = "Zone / DNS / Read";
const DNS_EDIT: &str = "Zone / DNS / Edit";

fn missing(right: &str) -> String {
    t_args("azworkspace-zone-missing", &[("right", Arg::from(right))])
}

fn right_row(id: &str, name: &str, right: Right, needed: &str) -> Dom {
    match right {
        Right::Yes => row(id, dot(Level::Ok), &t(name), &t("azworkspace-zone-yes"), Vec::new()),
        Right::No => row(id, dot(Level::Fail), &t(name), &missing(needed), Vec::new()),
        Right::NotKnown => row(id, grey_dot(), &t(name), &t("azworkspace-zone-not-known"), Vec::new()),
    }
}

fn day(at: u64) -> String {
    date_year_words(day_of(at))
}

/// What the check found: one row for each right.
fn check_rows(st: &ZoneUi, app: &RefAny, domain: &str) -> Vec<Dom> {
    let check = match &st.checked {
        Checked::NotYet => return Vec::new(),
        Checked::Failed(words) => return vec![row("workspace-zone-check-failed", dot(Level::Warn), "", &ws_look::say(words), Vec::new())],
        Checked::Typed(check, _) | Checked::OfSaved(check) => check,
    };
    let token = |level: Level, text: String| row("workspace-zone-row-token", dot(level), &t("azworkspace-zone-row-token"), &text, Vec::new());
    let mut rows = Vec::new();
    let mut lacks = false;
    match check {
        TokenCheck::Unknown => {
            rows.push(token(Level::Fail, t("azworkspace-zone-token-unknown")));
            lacks = true;
        }
        TokenCheck::Inactive(why) => {
            let key = match why {
                Inactive::Disabled => "azworkspace-zone-token-disabled",
                Inactive::Expired => "azworkspace-zone-token-expired",
                Inactive::Other => "azworkspace-zone-token-inactive",
            };
            rows.push(token(Level::Fail, t(key)));
            lacks = true;
        }
        TokenCheck::Active { until, zone } => {
            let text = match until {
                ValidUntil::At(at) => t_args("azworkspace-zone-valid-until", &[("date", Arg::from(day(*at)))]),
                ValidUntil::NoEnd => t("azworkspace-zone-valid"),
            };
            rows.push(token(Level::Ok, text));
            match zone {
                ZoneSeen::NotListed => {
                    let text = t_args("azworkspace-zone-not-listed", &[("domain", Arg::from(domain)), ("right", Arg::from(ZONE_READ))]);
                    rows.push(row("workspace-zone-row-zone", dot(Level::Fail), &t("azworkspace-zone-row-zone"), &text, Vec::new()));
                    lacks = true;
                }
                ZoneSeen::Found { zone, read, change, extent } => {
                    rows.push(zone_row(zone));
                    rows.push(right_row("workspace-zone-row-read", "azworkspace-zone-row-read", *read, DNS_READ));
                    rows.push(right_row("workspace-zone-row-change", "azworkspace-zone-row-change", *change, DNS_EDIT));
                    rows.extend(more_line(extent));
                    lacks = *read == Right::No || *change == Right::No;
                }
            }
        }
    }
    // with the field on show the button to Cloudflare stands beside it already
    if lacks && matches!(st.saved, Saved::There(_)) {
        rows.push(controls(vec![button(app, "azworkspace-zone-tokens-page", "workspace-zone-tokens-page", Act::OpenUrl(TOKENS_PAGE.to_string()))]));
    }
    rows
}

fn zone_row(zone: &Zone) -> Dom {
    let (level, text) = if zone.status == "active" {
        (Level::Ok, t_args("azworkspace-zone-found", &[("zone", Arg::from(zone.name.as_str()))]))
    } else {
        (Level::Warn, t_args("azworkspace-zone-found-waits", &[("zone", Arg::from(zone.name.as_str())), ("servers", Arg::from(zone.name_servers.join(", ")))]))
    };
    row("workspace-zone-row-zone", dot(level), &t("azworkspace-zone-row-zone"), &text, Vec::new())
}

/// The one line of a token that can do more than the records of this zone need.
fn more_line(extent: &Extent) -> Option<Dom> {
    let text = match extent {
        Extent::JustEnough => return None,
        Extent::More { other_zones: 0, rights } => t_args("azworkspace-zone-more-rights", &[("rights", Arg::from(rights.join(", ")))]),
        Extent::More { other_zones, rights } if rights.is_empty() => t_args("azworkspace-zone-more-domains", &[("count", Arg::from(*other_zones))]),
        Extent::More { other_zones, rights } => t_args("azworkspace-zone-more-both", &[("count", Arg::from(*other_zones)), ("rights", Arg::from(rights.join(", ")))]),
    };
    Some(muted(&text).with_id("workspace-zone-more"))
}

// ---- the records ----

fn records_part(st: &ZoneUi, app: &RefAny) -> Vec<Dom> {
    let mut rows = Vec::new();
    let said = match &st.said {
        Said::Nothing => None,
        Said::Done(words) => Some((Level::Ok, words)),
        Said::NotDone(words) => Some((Level::Warn, words)),
    };
    if let Some((level, words)) = said {
        rows.push(row("workspace-zone-said", dot(level), "", &ws_look::say(words), Vec::new()));
    }
    if st.at().is_none() {
        return rows;
    }
    rows.push(heading(&t("azworkspace-zone-records")));
    let may = st.may_change();
    let add = act(ZoneAct::Sheet(ZoneSheet::Add));
    let add = match (may, busy(st)) {
        (true, false) => primary(app, "azworkspace-zone-add", "workspace-zone-add", add),
        (true, true) => idle_button(app, "azworkspace-zone-add", "workspace-zone-add", add, "azworkspace-busy"),
        (false, _) => idle_button(app, "azworkspace-zone-add", "workspace-zone-add", add, "azworkspace-zone-may-not"),
    };
    rows.push(controls(vec![add, wbutton(st, app, "azworkspace-zone-look", "workspace-zone-look", ZoneAct::Look)]));
    match &st.records {
        Records::NotRead => rows.push(muted(&t("azworkspace-busy-zone-list"))),
        Records::Failed(words) => rows.push(row("workspace-zone-list-failed", dot(Level::Warn), "", &ws_look::say(words), Vec::new())),
        Records::Shown(list) => rows.extend(list_of(st, app, list, may)),
    }
    rows
}

fn list_of(st: &ZoneUi, app: &RefAny, list: &[ZoneRecord], may: bool) -> Vec<Dom> {
    let mut rows = Vec::new();
    if list.is_empty() {
        rows.push(muted(&t("azworkspace-zone-none")));
        return rows;
    }
    let wanted = st.search.trim().to_lowercase();
    if list.len() >= SEARCH_FROM || !wanted.is_empty() {
        rows.push(pieces::flex_row(
            "gap: 8px; align-items: flex-end; min-width: 0px;",
            vec![
                field(app, Field::Zone(ZoneField::Search), &st.search, "azworkspace-zone-search", "azworkspace-zone-search-placeholder", "workspace-zone-search", WIDE),
                button(app, "azworkspace-zone-search", "workspace-zone-search-go", act(ZoneAct::Enter(ZoneField::Search))),
            ],
        ));
    }
    let found: Vec<&ZoneRecord> = list.iter().filter(|r| wanted.is_empty() || line_of(r).to_lowercase().contains(&wanted)).collect();
    if found.is_empty() {
        rows.push(muted(&t("azworkspace-zone-no-match")));
    }
    let shown = found.len().min(MAX_ROWS);
    rows.extend(found.iter().take(MAX_ROWS).enumerate().map(|(at, record)| record_row(st, app, at, record, may)));
    if shown < found.len() {
        rows.push(muted(&t_args("azworkspace-zone-more-rows", &[("shown", Arg::from(shown)), ("count", Arg::from(found.len()))])));
    }
    rows
}

/// One record: its kind, its name, its value, and the two buttons of it.
fn record_row(st: &ZoneUi, app: &RefAny, at: usize, record: &ZoneRecord, may: bool) -> Dom {
    let value = record.priority().map(|p| format!("{p} ")).unwrap_or_default() + &record.value();
    let mut words = vec![
        pieces::block("font-size: 13px; font-weight: bold; min-width: 0px; word-break: break-all;", pieces::text(record.record.name.as_str())),
        pieces::block("font-family: monospace; font-size: 12px; min-width: 0px; word-break: break-all;", pieces::text(value)),
    ];
    if record.record.proxied {
        words.push(muted(&t("azworkspace-zone-proxied")));
    }
    let mut parts = vec![
        pieces::block("font-size: 12px; font-weight: bold; min-width: 56px;", pieces::text(record.record.kind.as_str())),
        pieces::column("gap: 2px; flex-grow: 1; min-width: 0px;", words),
    ];
    match record.keeper {
        Keeper::Cloudflare => parts.push(muted(&t("azworkspace-zone-managed"))),
        Keeper::Person => {
            let on = may && !busy(st);
            let why = if may { "azworkspace-busy" } else { "azworkspace-zone-may-not" };
            if RecordKind::of(&record.record.kind).is_some() {
                parts.push(gbutton(app, "azworkspace-zone-edit", &format!("workspace-zone-edit-{at}"), act(ZoneAct::Sheet(ZoneSheet::Edit(Box::new(record.clone())))), on, why));
            }
            parts.push(gbutton(app, "azworkspace-zone-delete", &format!("workspace-zone-delete-{at}"), act(ZoneAct::Sheet(ZoneSheet::Delete(Box::new(record.clone())))), on, why));
        }
    }
    pieces::flex_row("gap: 10px; align-items: center; padding: 6px 10px; border: 1px solid system:separator; border-radius: 6px; min-width: 0px;", parts).with_id(format!("workspace-zone-record-{at}").as_str())
}

// ---- the sheets ----

/// The title (a key) and the content of a sheet.
pub(crate) fn sheet(st: &ZoneUi, model: &Workspace, notice: Option<&Words>, app: &RefAny, sheet: &ZoneSheet) -> (&'static str, Dom) {
    let mut rows: Vec<Dom> = said_words(notice).into_iter().collect();
    let cancel = button(app, "azworkspace-cancel", "workspace-sheet-cancel", Act::CloseSheet);
    let title = match sheet {
        ZoneSheet::Add => {
            rows.push(controls(RecordKind::ALL.into_iter().map(|kind| chip(app, kind.label(), &format!("workspace-zone-kind-{}", kind.label().to_lowercase()), act(ZoneAct::Kind(kind)), kind == st.draft.kind)).collect()));
            rows.extend(fields(st, model, app));
            rows.extend(beside_line(st));
            let label = if st.beside.is_empty() { "azworkspace-zone-add" } else { "azworkspace-zone-add-anyway" };
            rows.push(controls(vec![cancel, wprimary(st, app, label, "workspace-zone-add-go", ZoneAct::Add)]));
            "azworkspace-zone-title-add"
        }
        ZoneSheet::Edit(shown) => {
            rows.push(now_line(shown));
            rows.extend(fields(st, model, app));
            rows.extend(beside_line(st));
            let label = if st.beside.is_empty() { "azworkspace-zone-save" } else { "azworkspace-zone-save-anyway" };
            rows.push(controls(vec![cancel, wprimary(st, app, label, "workspace-zone-edit-go", ZoneAct::Change)]));
            "azworkspace-zone-title-edit"
        }
        ZoneSheet::Delete(shown) => {
            rows.push(plain(&line_of(shown)).with_id("workspace-zone-delete-line"));
            rows.push(plain(&t("azworkspace-zone-no-undo")));
            let go = if busy(st) { idle_button(app, "azworkspace-zone-delete", "workspace-zone-delete-go", act(ZoneAct::Delete), "azworkspace-busy") } else { danger(app, "azworkspace-zone-delete", "workspace-zone-delete-go", act(ZoneAct::Delete)) };
            rows.push(controls(vec![cancel, go]));
            "azworkspace-zone-title-delete"
        }
    };
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

fn wprimary(st: &ZoneUi, app: &RefAny, label: &str, id: &str, what: ZoneAct) -> Dom {
    if busy(st) {
        idle_button(app, label, id, act(what), "azworkspace-busy")
    } else {
        primary(app, label, id, act(what))
    }
}

/// The record as it is, above the fields that change it.
fn now_line(shown: &ZoneRecord) -> Dom {
    plain(&t_args("azworkspace-zone-now", &[("record", Arg::from(line_of(shown)))])).with_id("workspace-zone-now")
}

fn beside_line(st: &ZoneUi) -> Option<Dom> {
    if st.beside.is_empty() {
        return None;
    }
    let there = st.beside.iter().map(line_of).collect::<Vec<_>>().join(", ");
    Some(pieces::flex_row("gap: 8px; align-items: flex-start; min-width: 0px;", vec![dot(Level::Warn), plain(&t_args("azworkspace-zone-beside", &[("records", Arg::from(there))]))]).with_id("workspace-zone-beside"))
}

fn value_keys(kind: RecordKind) -> (&'static str, &'static str) {
    match kind {
        RecordKind::A => ("azworkspace-zone-value-address", "azworkspace-zone-value-a-ph"),
        RecordKind::Aaaa => ("azworkspace-zone-value-address", "azworkspace-zone-value-aaaa-ph"),
        RecordKind::Cname => ("azworkspace-zone-value-target", "azworkspace-zone-value-cname-ph"),
        RecordKind::Txt => ("azworkspace-zone-value-text", "azworkspace-zone-value-txt-ph"),
        RecordKind::Mx => ("azworkspace-zone-value-mail", "azworkspace-zone-value-mx-ph"),
    }
}

/// The name with the zone behind it, the value, and the own servers that fit.
fn fields(st: &ZoneUi, model: &Workspace, app: &RefAny) -> Vec<Dom> {
    let zone = st.at().map(|(zone, _)| zone.name.clone()).unwrap_or_default();
    let typed = |which: ZoneField, text: &str, label: &str, placeholder: &str, id: &str, css: &str| field(app, Field::Zone(which), text, label, placeholder, id, css);
    let kind = st.draft.kind;
    let (label, placeholder) = value_keys(kind);
    let mut name = vec![typed(ZoneField::Name, &st.draft.name, "azworkspace-zone-name", "azworkspace-zone-name-ph", "workspace-zone-name", WIDE)];
    // a whole name in the field needs nothing behind it
    if zone_is_added(&st.draft.name, &zone) {
        name.push(pieces::block("font-size: 13px; padding: 0px 0px 7px 0px;", pieces::text(format!(".{zone}"))));
    }
    let mut rows = vec![pieces::flex_row("gap: 6px; align-items: flex-end; min-width: 0px;", name), typed(ZoneField::Value, &st.draft.value, label, placeholder, "workspace-zone-value", WIDE)];
    let servers = servers_for(model, kind);
    if !servers.is_empty() {
        let chips = servers.iter().enumerate().map(|(at, (name, address))| {
            let on = st.draft.value.trim() == address.to_string();
            chip(app, &format!("{name} {address}"), &format!("workspace-zone-server-{at}"), act(ZoneAct::Server(*address)), on)
        });
        rows.push(pieces::column("gap: 3px;", vec![pieces::block("font-size: 12px;", pieces::text(t("azworkspace-zone-servers"))), controls(chips.collect())]));
    }
    if kind == RecordKind::Mx {
        rows.push(typed(ZoneField::Priority, &st.draft.priority, "azworkspace-zone-priority", "azworkspace-zone-priority-ph", "workspace-zone-priority", "gap: 3px; max-width: 160px;"));
    }
    rows
}

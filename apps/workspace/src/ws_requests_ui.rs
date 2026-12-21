//! The requests as the Pages section shows them: the folder they come through, the list, and the sheet "What this page asks for".
//!
//! Everything the sheet says of a page is read from the package that was checked; the name and the note are the words of the sender and
//! are marked as such by where they stand. What the version before did not ask for has the tag "New".

use azlin_page_approval::{
    asks::{Ask, Group, ANY},
    code_of,
    ledger::{Standing, Who},
    review::{Review, Row},
};
use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{admin_model::Workspace, checks::Level, groups::day_of};

use crate::{
    screen::Facts,
    ws::Field,
    ws_actions::Act,
    ws_group_sheets::said_words,
    ws_groups::date_words,
    ws_groups_ui::{gbutton, tag, GREEN, GREY},
    ws_look::{self, button, card, code, controls, danger, dot, field, frame_page, grey_dot, heading, muted, plain, primary},
    ws_requests::{Check, Opened, RequestField, RequestsAct, RequestsUi},
    ws_requests_sql::Sql,
    ws_requests_work::{Item, Shown, Texts},
    ws_runners_ui::switch,
};

/// The tint of the tag "New".
const NEW: &str = "rgba(217, 140, 0, 0.30)";
/// The tint of a warning.
const WARN: &str = "rgba(208, 58, 58, 0.26)";
/// The most rows of one list that are drawn at first; the rest is behind a button, and the page is approved only after it was pressed.
const MAX_ROWS: usize = 200;

/// A button of the requests as an `Act`.
pub(crate) fn act(a: RequestsAct) -> Act {
    Act::Requests(a)
}

fn key(field: RequestField) -> Field {
    Field::Requests(field)
}

fn day(at: u64) -> String {
    date_words(day_of(at))
}

/// The size in the unit that reads best.
fn size(bytes: u64) -> String {
    azlin_sdt::limits::bytes_text(bytes)
}

// ---- the page ----

/// The page of the requests.
pub(crate) fn page(st: &RequestsUi, model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Dom {
    let may = f.may_manage_servers(model);
    let mut parts = vec![place_card(st, may, app)];
    if let Some(words) = &st.trouble {
        parts.push(plain(&ws_look::say(words)).with_id("workspace-requests-trouble"));
    }
    if st.me.is_some() {
        parts.push(list_card(st, may, app));
    }
    if !st.waiting.is_empty() {
        parts.push(waiting_card(st, may, app));
    }
    frame_page("workspace-page-requests", parts)
}

/// Where the requests come through.
fn place_card(st: &RequestsUi, may: bool, app: &RefAny) -> Dom {
    let not = "azworkspace-pages-not-allowed";
    let mut rows = vec![heading(&t("azworkspace-requests-place"))];
    if let Some(me) = &st.me {
        rows.push(code(&me.folder).with_id("workspace-requests-folder"));
        rows.push(muted(&t_args("azworkspace-requests-me", &[("name", Arg::from(me.name.as_str())), ("code", Arg::from(me.code.as_str()))])).with_id("workspace-requests-me"));
        rows.push(controls(vec![
            gbutton(app, "azworkspace-requests-look", "workspace-requests-look", act(RequestsAct::Look), may && !st.busy, if may { "azworkspace-busy" } else { not }),
            gbutton(app, "azworkspace-requests-stop", "workspace-requests-stop", act(RequestsAct::Stop), may && !st.busy, if may { "azworkspace-busy" } else { not }),
        ]));
    } else {
        rows.push(field(app, key(RequestField::Folder), &st.drafts.folder, "azworkspace-requests-folder", "azworkspace-requests-folder-placeholder", "workspace-requests-folder-field", "gap: 3px; min-width: 0px;"));
        rows.push(field(app, key(RequestField::Name), &st.drafts.name, "azworkspace-requests-name", "azworkspace-requests-name-placeholder", "workspace-requests-name-field", "gap: 3px; min-width: 0px;"));
        rows.push(controls(vec![if may && !st.busy {
            primary(app, "azworkspace-requests-take", "workspace-requests-take", act(RequestsAct::Take))
        } else {
            gbutton(app, "azworkspace-requests-take", "workspace-requests-take", act(RequestsAct::Take), false, if may { "azworkspace-busy" } else { not })
        }]));
    }
    card("workspace-requests-place", rows)
}

/// Who a request is from: the name, and what is known of the key.
fn who_tag(who: &Who) -> Option<Dom> {
    match who {
        Who::Known(_) => None,
        Who::New => Some(tag(&t("azworkspace-requests-new-sender"), NEW)),
        Who::TakenName => Some(tag(&t("azworkspace-requests-taken-name"), WARN)),
    }
}

/// The name a request is shown under: the one that was compared, else the one it says.
fn name_of(who: &Who, said: &str) -> String {
    match who {
        Who::Known(name) => name.clone(),
        Who::New | Who::TakenName => said.to_string(),
    }
}

const fn standing_words(standing: Standing) -> &'static str {
    match standing {
        Standing::Open => "azworkspace-requests-open",
        Standing::Replaced => "azworkspace-requests-replaced",
        Standing::Expired => "azworkspace-requests-expired",
        Standing::Withdrawn => "azworkspace-requests-withdrawn",
        Standing::Answered => "azworkspace-requests-answered",
    }
}

fn item_row(item: &Item, at: usize, may: bool, app: &RefAny) -> Dom {
    let request = &item.signed.request;
    let open = item.standing == Standing::Open;
    let head = t_args("azworkspace-requests-head", &[("host", Arg::from(request.host.as_str())), ("version", Arg::from(request.version))]);
    let from = t_args("azworkspace-requests-from", &[("name", Arg::from(name_of(&item.who, &request.name))), ("date", Arg::from(day(request.issued)))]);
    let mut lines = vec![pieces::block("font-weight: bold; font-size: 14px; word-break: break-all;", pieces::text(head)), muted(&from)];
    if !request.note.is_empty() {
        lines.push(plain(&request.note));
    }
    let mut cells = vec![if open { dot(Level::Warn) } else { grey_dot() }, pieces::column("gap: 1px; flex-grow: 1; min-width: 150px;", lines)];
    cells.extend(who_tag(&item.who).filter(|_| open));
    if open {
        cells.push(controls(vec![gbutton(app, "azworkspace-requests-review", &format!("workspace-request-open-{at}"), act(RequestsAct::Open(at)), may, "azworkspace-pages-not-allowed")]));
    } else {
        cells.push(muted(&t(standing_words(item.standing))));
    }
    pieces::flex_row("gap: 12px; align-items: center; flex-wrap: wrap; padding: 8px 12px; border: 1px solid rgba(127, 127, 127, 0.35); border-radius: 8px; min-width: 0px;", cells).with_id(format!("workspace-request-{at}").as_str())
}

fn list_card(st: &RequestsUi, may: bool, app: &RefAny) -> Dom {
    let mut rows = vec![heading(&t_args("azworkspace-requests-title", &[("count", Arg::from(st.open_count()))]))];
    if st.items.is_empty() {
        rows.push(muted(&t(if st.busy { "azworkspace-busy-requests" } else { "azworkspace-requests-none" })).with_id("workspace-requests-none"));
    }
    // the ones that wait come first, each with its place in the list
    let mut order: Vec<usize> = (0..st.items.len()).collect();
    order.sort_by_key(|at| st.items[*at].standing != Standing::Open);
    rows.extend(order.into_iter().take(MAX_ROWS).map(|at| item_row(&st.items[at], at, may, app)));
    if st.unreadable > 0 {
        rows.push(muted(&t_args("azworkspace-requests-unreadable", &[("count", Arg::from(st.unreadable))])).with_id("workspace-requests-unreadable"));
    }
    if st.more {
        rows.push(muted(&t("azworkspace-requests-more")));
    }
    card("workspace-requests-list", rows)
}

fn waiting_card(st: &RequestsUi, may: bool, app: &RefAny) -> Dom {
    let mut rows = vec![heading(&t("azworkspace-requests-waiting"))];
    for (at, one) in st.waiting.iter().enumerate() {
        let head = t_args("azworkspace-requests-head", &[("host", Arg::from(one.host.as_str())), ("version", Arg::from(one.version))]);
        rows.push(pieces::flex_row(
            "gap: 12px; align-items: center; flex-wrap: wrap;",
            vec![
                pieces::column("flex-grow: 1; min-width: 150px;", vec![plain(&head)]),
                gbutton(app, "azworkspace-requests-put", &format!("workspace-request-put-{at}"), act(RequestsAct::Place(at)), may && !st.busy, if may { "azworkspace-busy" } else { "azworkspace-pages-not-allowed" }),
            ],
        ));
    }
    card("workspace-requests-waiting", rows)
}

// ---- the sheet ----

/// The words of one thing that is asked for.
pub(crate) fn ask_words(ask: &Ask) -> String {
    let (a, b, c) = (ask.word(0), ask.word(1), ask.word(2));
    let mb = Arg::from(ask.amount.unwrap_or(0));
    let host = |name: &str| if name == ANY { t("azworkspace-asks-any-host") } else { name.to_string() };
    match (ask.group, a) {
        (Group::App, "program") => format!("{b} {c}"),
        (Group::App, "module") => b.to_string(),
        (Group::App, "command") => t_args("azworkspace-asks-command", &[("command", Arg::from(b))]),
        (Group::App, "memory-mb") => t_args("azworkspace-asks-memory", &[("mb", mb)]),
        (Group::App, "concurrency") => t_args("azworkspace-asks-concurrency", &[("count", mb)]),
        (Group::App, "job") => t_args("azworkspace-asks-job", &[("name", Arg::from(b)), ("when", Arg::from(c)), ("command", Arg::from(ask.word(3)))]),
        (Group::App, "browser") => t("azworkspace-asks-browser-app"),
        (Group::Storage, "server") => t_args("azworkspace-asks-storage-server", &[("name", Arg::from(b)), ("path", Arg::from(c)), ("mb", mb)]),
        (Group::Storage, "browser") => t_args("azworkspace-asks-storage-browser", &[("mb", mb)]),
        (Group::Database, _) => t_args(
            match b {
                "rows" => "azworkspace-asks-database-rows",
                "statements" => "azworkspace-asks-database-rate",
                "running" => "azworkspace-asks-database-running",
                "connections" => "azworkspace-asks-database-connections",
                "session" => "azworkspace-asks-database-session",
                "write" => "azworkspace-asks-database-write",
                "text" => "azworkspace-asks-database-text",
                _ => "azworkspace-asks-database-handles",
            },
            &[("name", Arg::from(a)), ("count", mb)],
        ),
        (Group::Outgoing, "script") => t_args("azworkspace-asks-out-script", &[("host", Arg::from(host(b)))]),
        (Group::Outgoing, "form") => t_args("azworkspace-asks-out-form", &[("host", Arg::from(host(b)))]),
        (Group::Outgoing, "redirect") => t_args("azworkspace-asks-out-redirect", &[("host", Arg::from(host(b)))]),
        (Group::Outgoing, _) => t_args("azworkspace-asks-out-load", &[("host", Arg::from(host(b)))]),
        (Group::Exposed, "secret-file") => t_args("azworkspace-asks-secret-file", &[("path", Arg::from(b))]),
        (Group::Exposed, _) => t_args("azworkspace-asks-read-by", &[("host", Arg::from(host(b)))]),
        (Group::Statement, _) => if c.is_empty() { ask.word(4).to_string() } else { c.to_string() },
        (Group::SignIn, mode) => match mode {
            "anonymous" => t("azworkspace-asks-sign-in-anonymous"),
            "idp" => t("azworkspace-asks-sign-in-idp"),
            "passkeys" => t("azworkspace-asks-sign-in-passkeys"),
            "team" => t("azworkspace-asks-sign-in-team"),
            "keys" => t("azworkspace-asks-sign-in-keys"),
            "users" => t("azworkspace-asks-sign-in-users"),
            other => other.to_string(),
        },
        (Group::Host | Group::Secret, _) => a.to_string(),
    }
}

const fn group_words(group: Group) -> &'static str {
    match group {
        Group::Host => "azworkspace-asks-hosts",
        Group::App => "azworkspace-asks-app",
        Group::Secret => "azworkspace-asks-secrets",
        Group::Storage => "azworkspace-asks-storage",
        Group::Database => "azworkspace-asks-databases",
        Group::Statement => "azworkspace-asks-statements",
        Group::Outgoing => "azworkspace-asks-outgoing",
        Group::SignIn => "azworkspace-asks-sign-in",
        Group::Exposed => "azworkspace-asks-exposed",
    }
}

fn new_tag(new: bool) -> Option<Dom> {
    new.then(|| tag(&t("azworkspace-requests-new"), NEW))
}

fn ask_row(row: &Row) -> Dom {
    let mut cells = vec![pieces::block("font-size: 13px; flex-grow: 1; min-width: 0px; word-break: break-word;", pieces::text(ask_words(&row.ask)))];
    cells.extend(new_tag(row.new));
    pieces::flex_row("gap: 8px; align-items: center; padding: 2px 0px;", cells)
}

/// One statement: its name, whether it writes, its text, its tables and columns.
fn sql_row(one: &Sql, new: bool) -> Dom {
    let mut head = vec![pieces::block("font-size: 13px; font-weight: bold; flex-grow: 1; min-width: 0px; word-break: break-all;", pieces::text(if one.name.is_empty() { one.handle.as_str() } else { one.name.as_str() }))];
    head.push(if one.writes { tag(&t("azworkspace-asks-writes"), WARN) } else { tag(&t("azworkspace-asks-reads"), GREY) });
    head.extend(new_tag(new || one.new));
    let mut rows = vec![pieces::flex_row("gap: 8px; align-items: center;", head), code(&azlin_page_approval::asks::shown(&one.text))];
    if !one.tables.is_empty() {
        rows.push(muted(&t_args("azworkspace-asks-tables", &[("tables", Arg::from(one.tables.join(", ")))])));
    }
    if !one.columns.is_empty() {
        let columns = if one.columns.iter().any(|name| name == "*") { t("azworkspace-asks-all-columns") } else { t_args("azworkspace-asks-columns", &[("columns", Arg::from(azlin_page_approval::asks::shown(&one.columns.join(", "))))]) };
        rows.push(muted(&columns));
    }
    pieces::column("gap: 2px; padding: 4px 0px; min-width: 0px;", rows)
}

/// Whether a list of what the page asks for is longer than what is drawn at first.
pub(crate) fn is_cut(shown: &Shown) -> bool {
    let texts = if let Texts::Read(texts) = &shown.texts { texts.len() } else { 0 };
    texts > MAX_ROWS || Group::ALL.into_iter().any(|group| shown.review.rows.iter().filter(|row| row.ask.group == group).count() > MAX_ROWS)
}

fn group_part(shown: &Shown, group: Group, all: bool, app: &RefAny) -> Option<Dom> {
    let most = if all { usize::MAX } else { MAX_ROWS };
    let rows: Vec<&Row> = shown.review.rows.iter().filter(|row| row.ask.group == group).collect();
    if rows.is_empty() {
        return None;
    }
    let mut parts = vec![heading(&t(group_words(group)))];
    if let (Group::Statement, Texts::Read(texts)) = (group, &shown.texts) {
        parts.extend(texts.iter().take(most).map(|one| sql_row(one, rows.iter().any(|row| row.new && row.ask.word(4) == one.handle))));
    } else {
        parts.extend(rows.iter().take(most).map(|row| ask_row(row)));
        if group == Group::Statement {
            parts.push(plain(&t("azworkspace-asks-no-texts")).with_id("workspace-request-no-texts"));
        }
    }
    if rows.len() > most {
        parts.push(plain(&t_args("azworkspace-asks-more", &[("count", Arg::from(rows.len() - most))])));
        parts.push(controls(vec![button(app, "azworkspace-asks-show-all", &format!("workspace-request-all-{}", group.word()), act(RequestsAct::ShowAll))]));
    }
    Some(pieces::column("gap: 2px; min-width: 0px;", parts).with_id(format!("workspace-request-group-{}", group.word()).as_str()))
}

/// The page itself: files, size, what it is compared with, its end.
fn package_part(review: &Review, lost: Option<u64>) -> Vec<Dom> {
    let mut rows = vec![muted(&t_args("azworkspace-requests-files", &[("count", Arg::from(review.files)), ("size", Arg::from(size(review.unpacked)))])).with_id("workspace-request-files")];
    if let Some(version) = lost {
        rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Fail), plain(&t_args("azworkspace-requests-lost", &[("version", Arg::from(version))]))]).with_id("workspace-request-lost"));
    }
    match (&review.base, &review.differ) {
        (Some(base), Some(files)) => {
            let words = t_args(
                "azworkspace-requests-compared-with",
                &[("version", Arg::from(base.version)), ("date", Arg::from(day(base.at))), ("added", Arg::from(files.added)), ("changed", Arg::from(files.changed)), ("removed", Arg::from(files.removed))],
            );
            rows.push(plain(&words).with_id("workspace-request-base"));
            if review.signed.request.version <= base.version {
                rows.push(tag(&t("azworkspace-requests-older"), WARN));
            }
            if review.nothing_new() {
                rows.push(tag(&t("azworkspace-requests-nothing-new"), GREEN).with_id("workspace-request-nothing-new"));
            }
        }
        _ if lost.is_some() => {}
        _ => rows.push(plain(&t("azworkspace-requests-first")).with_id("workspace-request-base")),
    }
    if let Some(end) = review.ends {
        rows.push(muted(&t_args("azworkspace-requests-ends", &[("date", Arg::from(day(end)))])));
    }
    rows
}

fn shown_parts(shown: &Shown, all: bool, app: &RefAny) -> Vec<Dom> {
    let review = &shown.review;
    let mut parts = package_part(review, shown.lost);
    for (host, owner) in &shown.others {
        parts.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Fail), plain(&t_args("azworkspace-requests-other-owner", &[("host", Arg::from(host.as_str())), ("name", Arg::from(owner.as_str()))]))]).with_id("workspace-request-other-owner"));
    }
    parts.extend(Group::ALL.into_iter().filter_map(|group| group_part(shown, group, all, app)));
    let absent: Vec<String> = Group::ALL.into_iter().filter(|group| review.rows.iter().all(|row| row.ask.group != *group)).map(|group| t(group_words(group))).collect();
    if !absent.is_empty() {
        parts.push(muted(&t_args("azworkspace-requests-absent", &[("list", Arg::from(absent.join(", ")))])).with_id("workspace-request-absent"));
    }
    if !review.dropped.is_empty() {
        let mut rows = vec![heading(&t("azworkspace-requests-dropped"))];
        rows.extend(review.dropped.iter().take(MAX_ROWS).map(|ask| muted(&ask_words(ask))));
        parts.push(pieces::column("gap: 2px;", rows));
    }
    if !review.package_changes.is_empty() {
        let mut rows = vec![heading(&t("azworkspace-requests-packages"))];
        for change in review.package_changes.iter().take(MAX_ROWS) {
            let words = match (change.before.is_empty(), change.now.is_empty()) {
                (true, _) => format!("{} {}", change.name, change.now),
                (false, true) => t_args("azworkspace-requests-package-gone", &[("name", Arg::from(change.name.as_str()))]),
                (false, false) => format!("{} {} > {}", change.name, change.before, change.now),
            };
            let mut cells = vec![pieces::block("font-size: 13px; flex-grow: 1; min-width: 0px; word-break: break-all;", pieces::text(words))];
            cells.extend(new_tag(change.before.is_empty()));
            rows.push(pieces::flex_row("gap: 8px; align-items: center;", cells));
        }
        parts.push(pieces::column("gap: 2px;", rows).with_id("workspace-request-packages"));
    }
    parts.push(muted(&if shown.networks.is_empty() { t("azworkspace-requests-no-network") } else { t_args("azworkspace-requests-goes-to", &[("networks", Arg::from(shown.networks.join(", ")))]) }).with_id("workspace-request-goes-to"));
    parts
}

/// The sender: the name, the code while the key is new, the note.
fn sender_part(open: &Opened) -> Vec<Dom> {
    let request = &open.signed.request;
    let mut cells = vec![plain(&t_args("azworkspace-requests-from", &[("name", Arg::from(name_of(&open.who, &request.name))), ("date", Arg::from(day(request.issued)))]))];
    cells.extend(who_tag(&open.who));
    let mut rows = vec![pieces::flex_row("gap: 8px; align-items: center; flex-wrap: wrap;", cells).with_id("workspace-request-from")];
    if !request.note.is_empty() {
        rows.push(muted(&request.note).with_id("workspace-request-note"));
    }
    if !matches!(open.who, Who::Known(_)) {
        rows.push(code(&code_of(&open.signed.publisher)).with_id("workspace-request-code"));
    }
    rows
}

/// The title (a key) and the content of the sheet.
pub(crate) fn sheet(st: &RequestsUi, f: &Facts<'_>, app: &RefAny) -> (&'static str, Dom) {
    let title = "azworkspace-requests-sheet";
    let close = || button(app, "azworkspace-close", "workspace-sheet-close", act(RequestsAct::Close));
    let Some(open) = &st.open else { return (title, pieces::column("gap: 10px; padding: 4px;", vec![controls(vec![close()])])) };
    let request = &open.signed.request;
    let mut rows = vec![pieces::block("font-weight: bold; font-size: 18px; word-break: break-all;", pieces::text(t_args("azworkspace-requests-head", &[("host", Arg::from(request.host.as_str())), ("version", Arg::from(request.version))])))];
    rows.extend(sender_part(open));
    rows.extend(said_words(f.notice));
    match &open.check {
        Check::Running => rows.push(muted(&t("azworkspace-requests-checking")).with_id("workspace-request-checking")),
        Check::Failed(words) => rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Fail), plain(&ws_look::say(words))]).with_id("workspace-request-failed")),
        Check::Ready(shown) => rows.extend(shown_parts(shown, open.all, app)),
    }
    if open.asks_reason {
        rows.push(field(app, key(RequestField::Reason), &st.drafts.reason, "azworkspace-requests-reason", "azworkspace-requests-reason-placeholder", "workspace-request-reason", "gap: 3px; min-width: 0px;"));
        rows.push(controls(vec![
            if open.busy { gbutton(app, "azworkspace-requests-refuse", "workspace-request-refuse", act(RequestsAct::Refuse), false, "azworkspace-busy") } else { danger(app, "azworkspace-requests-refuse", "workspace-request-refuse", act(RequestsAct::Refuse)) },
            button(app, "azworkspace-requests-back", "workspace-request-back", act(RequestsAct::AskReason(false))),
        ]));
        return (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows));
    }
    if matches!(open.check, Check::Ready(_)) {
        if !matches!(open.who, Who::Known(_)) {
            rows.push(switch(app, "workspace-request-compared", &t_args("azworkspace-requests-compared", &[("name", Arg::from(request.name.as_str()))]), open.compared, act(RequestsAct::Compared(!open.compared)), !open.busy));
        }
        rows.push(switch(app, "workspace-request-later", &t("azworkspace-requests-later"), open.later, act(RequestsAct::Later(!open.later)), !open.busy));
    }
    rows.push(controls(vec![
        match open.why_not() {
            None => primary(app, "azworkspace-requests-approve", "workspace-request-approve", act(RequestsAct::Approve)),
            Some(why) => gbutton(app, "azworkspace-requests-approve", "workspace-request-approve", act(RequestsAct::Approve), false, why),
        },
        gbutton(app, "azworkspace-requests-refuse-open", "workspace-request-refuse-open", act(RequestsAct::AskReason(true)), !open.busy, "azworkspace-busy"),
        close(),
    ]));
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

#[cfg(test)]
#[path = "ws_requests_ui_test.rs"]
mod ws_requests_ui_test;

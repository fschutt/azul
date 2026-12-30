//! The requests as the Pages section shows them: the folder they come through, the list, and the sheet "What this page asks for".
//!
//! Everything the sheet says of a page is read from the package that was checked; the name and the note are the words of the sender and
//! are marked as such by where they stand. What the version before did not ask for has the tag "New".

use azlin_page_approval::{
    asks::{written, Ask, Group, ANY},
    code_of,
    ledger::{Standing, Who},
    review::Row,
};
use azproxy::sqlgate::allowlist::Rule;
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
    ws_requests_sql::{value_text, Sql},
    ws_requests_work::{Item, Shown, Texts, Waiting},
    ws_runners_ui::switch,
};

/// The tint of the tag "New".
const NEW: &str = "rgba(217, 140, 0, 0.30)";
/// The tint of a warning.
const WARN: &str = "rgba(208, 58, 58, 0.26)";
/// The most rows of one list that are drawn at first; the rest is behind a button, and the page is approved only after it was pressed.
const MAX_ROWS: usize = 200;
/// The most characters of one text that are drawn at first; the rest is behind the same button.
const MAX_TEXT: usize = 300;
/// An ask whose words have fewer characters than this is drawn whole: with the words around it, it stays under [`MAX_TEXT`].
const LONG_WORDS: usize = 160;

fn is_long(text: &str) -> bool {
    text.chars().nth(MAX_TEXT).is_some()
}

/// `text`, or its beginning while the lists are not opened.
fn clip(text: &str, all: bool) -> String {
    match text.char_indices().nth(MAX_TEXT) {
        Some((end, _)) if !all => format!("{} ...", &text[..end]),
        _ => text.to_string(),
    }
}

fn is_long_ask(ask: &Ask) -> bool {
    ask.words.iter().map(|word| word.chars().count()).sum::<usize>() > LONG_WORDS
}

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

/// The page of the requests. `folders`: the ones the workspace uses already.
pub(crate) fn page(st: &RequestsUi, model: &Workspace, folders: &[String], f: &Facts<'_>, app: &RefAny) -> Dom {
    let may = f.may_manage_servers(model);
    let mut parts = vec![place_card(st, may, folders, app)];
    if let Some(words) = &st.trouble {
        parts.push(plain(&ws_look::say(words)).with_id("workspace-requests-trouble"));
    }
    if st.me.is_some() {
        parts.push(list_card(st, may, app));
    }
    if !st.waiting.is_empty() {
        parts.push(pages_card(&st.waiting, "azworkspace-requests-waiting", "workspace-requests-waiting", "azworkspace-requests-put", "workspace-request-put", RequestsAct::Place, may, st.busy, app));
    }
    if !st.following.is_empty() {
        parts.push(pages_card(&st.following, "azworkspace-requests-following", "workspace-requests-following", "azworkspace-requests-ask-again", "workspace-request-ask-again", RequestsAct::AskAgain, may, st.busy, app));
    }
    frame_page("workspace-page-requests", parts)
}

/// Where the requests come through.
fn place_card(st: &RequestsUi, may: bool, folders: &[String], app: &RefAny) -> Dom {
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
        rows.extend(crate::ws_folder::question(app, folders, key(RequestField::Folder), &st.drafts.folder, "workspace-requests-folder-field"));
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
        Who::Out { lost, .. } => Some(tag(&t(if *lost { "azworkspace-requests-lost-device" } else { "azworkspace-requests-removed" }), WARN)),
    }
}

/// The name a request is shown under: the one that was compared, else the one it says.
fn name_of(who: &Who, said: &str) -> String {
    match who {
        Who::Known(name) => name.clone(),
        Who::Out { name, .. } if !name.is_empty() => name.clone(),
        Who::Out { .. } => said.to_string(),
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

/// Approved pages under `title`, each with one button.
#[allow(clippy::too_many_arguments)] // two lists of one form
fn pages_card(pages: &[Waiting], title: &str, id: &str, label: &str, button_id: &str, press: fn(usize) -> RequestsAct, may: bool, busy: bool, app: &RefAny) -> Dom {
    let mut rows = vec![heading(&t(title))];
    for (at, one) in pages.iter().enumerate() {
        let head = t_args("azworkspace-requests-head", &[("host", Arg::from(one.host.as_str())), ("version", Arg::from(one.version))]);
        rows.push(pieces::flex_row(
            "gap: 12px; align-items: center; flex-wrap: wrap;",
            vec![
                pieces::column("flex-grow: 1; min-width: 150px;", vec![plain(&head)]),
                gbutton(app, label, &format!("{button_id}-{at}"), act(press(at)), may && !busy, if may { "azworkspace-busy" } else { "azworkspace-pages-not-allowed" }),
            ],
        ));
    }
    card(id, rows)
}

// ---- the sheet ----

/// What a database ask can say, each with words of its own.
static DATABASE_WORDS: [&str; 9] = ["handles", "text", "write", "rows", "statements", "running", "connections", "session", "cache"];

/// The visitors who may use something: `anon` and `user` in words, a group as it is written.
fn who_words(who: &str) -> String {
    let word = |one: &str| match one {
        "anon" => t("azworkspace-asks-who-anyone"),
        "user" => t("azworkspace-asks-who-user"),
        other => other.to_string(),
    };
    who.split(", ").map(word).collect::<Vec<_>>().join(", ")
}

/// The words of one thing that is asked for.
pub(crate) fn ask_words(ask: &Ask) -> String {
    let (a, b, c) = (ask.word(0), ask.word(1), ask.word(2));
    let mb = Arg::from(ask.amount.unwrap_or(0));
    let host = |name: &str| if name == ANY { t("azworkspace-asks-any-host") } else { name.to_string() };
    match (ask.group, a) {
        (Group::App, "program") => t_args("azworkspace-asks-program", &[("name", Arg::from(b)), ("version", Arg::from(c)), ("digest", Arg::from(ask.word(3)))]),
        (Group::App, "module") => b.to_string(),
        (Group::App, "command") => t_args("azworkspace-asks-command", &[("command", Arg::from(b))]),
        (Group::App, "memory-mb") => t_args("azworkspace-asks-memory", &[("mb", mb)]),
        (Group::App, "concurrency") => t_args("azworkspace-asks-concurrency", &[("count", mb)]),
        (Group::App, "body-mb") => t_args("azworkspace-asks-body", &[("mb", mb)]),
        (Group::App, "request-seconds") => t_args("azworkspace-asks-request-seconds", &[("count", mb)]),
        (Group::App, "cache-mb") => t_args("azworkspace-asks-cache", &[("mb", mb)]),
        (Group::App, "port") => t_args("azworkspace-asks-port", &[("port", Arg::from(b))]),
        (Group::App, "job") => t_args("azworkspace-asks-job", &[("name", Arg::from(b)), ("when", Arg::from(c)), ("count", mb), ("command", Arg::from(ask.word(3)))]),
        (Group::App, "php-in-browser") if b.is_empty() => t("azworkspace-asks-php-browser"),
        (Group::App, "php-in-browser") => format!("{}: {b}", t("azworkspace-asks-php-browser")),
        (Group::App, "function") => {
            // each part is named: what the visitor sends, what the server sets, what he gets
            let parts = ["azworkspace-asks-function-in", "azworkspace-asks-function-set", "azworkspace-asks-function-out", "azworkspace-asks-function-most"].into_iter().enumerate();
            let rest = parts.filter(|(at, _)| !ask.word(at + 4).is_empty()).map(|(at, key)| t_args(key, &[("list", Arg::from(ask.word(at + 4)))])).collect::<Vec<_>>().join("; ");
            t_args("azworkspace-asks-function", &[("name", Arg::from(b)), ("code", Arg::from(c)), ("who", Arg::from(who_words(ask.word(3)))), ("rest", Arg::from(rest))])
        }
        (Group::App, "browser") => t("azworkspace-asks-browser-app"),
        (Group::Storage, "server") => t_args("azworkspace-asks-storage-server", &[("name", Arg::from(b)), ("path", Arg::from(c)), ("mb", mb)]),
        (Group::Storage, "browser") => t_args("azworkspace-asks-storage-browser", &[("mb", mb)]),
        (Group::Database, _) if b == "dialect" => t_args("azworkspace-asks-database-dialect", &[("name", Arg::from(a))]),
        (Group::Database, _) if DATABASE_WORDS.contains(&b) => t_args(
            match b {
                "rows" => "azworkspace-asks-database-rows",
                "statements" => "azworkspace-asks-database-rate",
                "running" => "azworkspace-asks-database-running",
                "connections" => "azworkspace-asks-database-connections",
                "session" => "azworkspace-asks-database-session",
                "cache" => "azworkspace-asks-database-cache",
                "write" => "azworkspace-asks-database-write",
                "text" => "azworkspace-asks-database-text",
                _ => "azworkspace-asks-database-handles",
            },
            &[("name", Arg::from(a)), ("count", mb)],
        ),
        (Group::Outgoing, "script") => t_args("azworkspace-asks-out-script", &[("host", Arg::from(host(b)))]),
        (Group::Outgoing, "form") => t_args("azworkspace-asks-out-form", &[("host", Arg::from(host(b)))]),
        (Group::Outgoing, "redirect") => t_args("azworkspace-asks-out-redirect", &[("host", Arg::from(host(b)))]),
        (Group::Outgoing, "load") => t_args("azworkspace-asks-out-load", &[("host", Arg::from(host(b)))]),
        (Group::Outgoing, "app") => t_args("azworkspace-asks-out-app", &[("host", Arg::from(b))]),
        (Group::Outgoing, "server") => t_args("azworkspace-asks-out-server", &[("name", Arg::from(c)), ("host", Arg::from(b))]),
        (Group::Outgoing, "tcp" | "udp") => t_args("azworkspace-asks-out-line", &[("host", Arg::from(b)), ("kind", Arg::from(a)), ("who", Arg::from(who_words(c)))]),
        (Group::Outgoing, "mail") => {
            let to = b.split(", ").map(|to| if to == "self" { t("azworkspace-asks-mail-self") } else { to.to_string() }).collect::<Vec<_>>().join(", ");
            t_args("azworkspace-asks-out-mail", &[("to", Arg::from(to)), ("visitor", Arg::from(c)), ("site", Arg::from(ask.word(3)))])
        }
        (Group::Exposed, "secret-file") => t_args("azworkspace-asks-secret-file", &[("path", Arg::from(b))]),
        (Group::Exposed, "stored-files") => t_args("azworkspace-asks-stored-files", &[("name", Arg::from(b)), ("path", Arg::from(c))]),
        (Group::Exposed, _) => t_args("azworkspace-asks-read-by", &[("host", Arg::from(host(b)))]),
        (Group::Statement, _) => {
            // without its text a statement is said by all that the list holds of it
            let name = if c.is_empty() { ask.word(4) } else { c };
            [name, b, a, ask.word(3)].into_iter().filter(|word| !word.is_empty()).collect::<Vec<_>>().join(", ")
        }
        (Group::Closed, "deny") => t_args("azworkspace-asks-closed-deny", &[("path", Arg::from(b))]),
        (Group::Closed, "preview-only") => t_args("azworkspace-asks-closed-preview", &[("path", Arg::from(b))]),
        (Group::Closed, "sign-in") => t_args("azworkspace-asks-closed-sign-in", &[("path", Arg::from(b))]),
        (Group::Closed, "limit") => {
            let path = if c == ANY { b.to_string() } else { format!("{c} {b}") };
            t_args("azworkspace-asks-closed-limit", &[("path", Arg::from(path)), ("visitor", Arg::from(ask.word(3))), ("site", Arg::from(ask.word(4)))])
        }
        (Group::Host | Group::Secret, _) => a.to_string(),
        // what this program has no words for is shown as it is, never left out and never called something else
        (Group::App | Group::Storage | Group::Database | Group::Outgoing | Group::Closed, _) => ask.to_string(),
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
        Group::Exposed => "azworkspace-asks-exposed",
        Group::Closed => "azworkspace-asks-closed",
    }
}

fn new_tag(new: bool) -> Option<Dom> {
    new.then(|| tag(&t("azworkspace-requests-new"), NEW))
}

fn ask_row(row: &Row, all: bool) -> Dom {
    let words = clip(&ask_words(&row.ask), all || !is_long_ask(&row.ask));
    let mut cells = vec![pieces::block("font-size: 13px; flex-grow: 1; min-width: 0px; word-break: break-word;", pieces::text(words))];
    cells.extend(new_tag(row.new));
    pieces::flex_row("gap: 8px; align-items: center; padding: 2px 0px;", cells)
}

/// Where the values of a statement come from: the fixed ones, the ones from the sign-in, and the ones that a visitor chooses.
pub(crate) fn rule_lines(rules: &[Rule]) -> Vec<String> {
    let mut lines = Vec::new();
    let mut free = Vec::new();
    for (at, rule) in rules.iter().enumerate() {
        let slot = Arg::from(at + 1);
        match rule {
            Rule::Client => free.push((at + 1).to_string()),
            Rule::Fixed(value) => lines.push(t_args("azworkspace-asks-value-fixed", &[("slot", slot), ("value", Arg::from(written(&value_text(value))))])),
            Rule::Set(claim) => lines.push(t_args("azworkspace-asks-value-set", &[("slot", slot), ("claim", Arg::from(written(claim)))])),
            Rule::Check(claim) => lines.push(t_args("azworkspace-asks-value-check", &[("slot", slot), ("claim", Arg::from(written(claim)))])),
        }
    }
    if !free.is_empty() {
        lines.push(t_args("azworkspace-asks-value-free", &[("slots", Arg::from(free.join(", ")))]));
    }
    lines
}

/// What is said of a statement below its text: where its values come from, its tables, its columns.
fn sql_lines(one: &Sql) -> Vec<String> {
    let mut lines = rule_lines(&one.rules);
    if !one.tables.is_empty() {
        lines.push(t_args("azworkspace-asks-tables", &[("tables", Arg::from(written(&one.tables.join(", "))))]));
    }
    if one.columns.iter().any(|name| name == "*") {
        lines.push(t("azworkspace-asks-all-columns"));
    } else if !one.columns.is_empty() {
        lines.push(t_args("azworkspace-asks-columns", &[("columns", Arg::from(written(&one.columns.join(", "))))]));
    }
    lines
}

fn is_long_sql(one: &Sql) -> bool {
    is_long(&one.name) || is_long(&written(&one.text)) || sql_lines(one).iter().any(|line| is_long(line))
}

/// One statement: its name, whether it writes, its text, and what is said of it.
fn sql_row(one: &Sql, new: bool, all: bool) -> Dom {
    let name = written(if one.name.is_empty() { &one.handle } else { &one.name });
    let mut head = vec![pieces::block("font-size: 13px; font-weight: bold; flex-grow: 1; min-width: 0px; word-break: break-all;", pieces::text(clip(&name, all)))];
    head.push(if one.writes { tag(&t("azworkspace-asks-writes"), WARN) } else { tag(&t("azworkspace-asks-reads"), GREY) });
    head.extend(new_tag(new || one.new));
    let mut rows = vec![pieces::flex_row("gap: 8px; align-items: center;", head), code(&clip(&written(&one.text), all))];
    rows.extend(sql_lines(one).iter().map(|line| muted(&clip(line, all))));
    pieces::column("gap: 2px; padding: 4px 0px; min-width: 0px;", rows)
}

/// Whether what is drawn at first of `group` is not all that the page asks for: a list that is cut, or a text.
fn is_cut_group(shown: &Shown, group: Group) -> bool {
    if let (Group::Statement, Texts::Read(texts)) = (group, &shown.texts) {
        return texts.len() > MAX_ROWS || texts.iter().any(is_long_sql);
    }
    let mut count = 0;
    shown.review.rows.iter().filter(|row| row.ask.group == group).any(|row| {
        count += 1;
        count > MAX_ROWS || is_long_ask(&row.ask)
    })
}

/// Whether the page asks for more than what is drawn at first.
pub(crate) fn is_cut(shown: &Shown) -> bool {
    Group::ALL.into_iter().any(|group| is_cut_group(shown, group))
}

fn group_part(shown: &Shown, group: Group, all: bool, app: &RefAny) -> Option<Dom> {
    let most = if all { usize::MAX } else { MAX_ROWS };
    let rows: Vec<&Row> = shown.review.rows.iter().filter(|row| row.ask.group == group).collect();
    if rows.is_empty() {
        return None;
    }
    let mut parts = vec![heading(&t(group_words(group)))];
    if let (Group::Statement, Texts::Read(texts)) = (group, &shown.texts) {
        parts.extend(texts.iter().take(most).map(|one| sql_row(one, rows.iter().any(|row| row.new && row.ask.word(4) == one.handle), all)));
    } else {
        parts.extend(rows.iter().take(most).map(|row| ask_row(row, all)));
        if group == Group::Statement {
            parts.push(plain(&t("azworkspace-asks-no-texts")).with_id("workspace-request-no-texts"));
        }
    }
    let count = if let (Group::Statement, Texts::Read(texts)) = (group, &shown.texts) { texts.len() } else { rows.len() };
    if count > most {
        parts.push(plain(&t_args("azworkspace-asks-more", &[("count", Arg::from(count - most))])));
    }
    if !all && is_cut_group(shown, group) {
        parts.push(controls(vec![button(app, "azworkspace-asks-show-all", &format!("workspace-request-all-{}", group.word()), act(RequestsAct::ShowAll))]));
    }
    Some(pieces::column("gap: 2px; min-width: 0px;", parts).with_id(format!("workspace-request-group-{}", group.word()).as_str()))
}

/// The page itself: files, size, what it is compared with, its end.
fn package_part(shown: &Shown) -> Vec<Dom> {
    let (review, lost) = (&shown.review, shown.lost);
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
            if shown.nothing_new() {
                rows.push(tag(&t("azworkspace-requests-nothing-new"), GREEN).with_id("workspace-request-nothing-new"));
            }
        }
        // a live page that is not known here is said below: this is no first version
        _ if lost.is_some() || shown.unasked || !shown.unknown.is_empty() => {}
        _ => rows.push(plain(&t("azworkspace-requests-first")).with_id("workspace-request-base")),
    }
    if let Some(end) = review.ends {
        rows.push(muted(&t_args("azworkspace-requests-ends", &[("date", Arg::from(day(end)))])));
    }
    rows
}

/// How many rows of a list that asks for nothing are not drawn.
fn more_line(count: usize) -> Option<Dom> {
    (count > MAX_ROWS).then(|| muted(&t_args("azworkspace-asks-more", &[("count", Arg::from(count - MAX_ROWS))])))
}

fn shown_parts(shown: &Shown, all: bool, app: &RefAny) -> Vec<Dom> {
    let review = &shown.review;
    let mut parts = package_part(shown);
    for (host, owner) in &shown.others {
        parts.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Fail), plain(&t_args("azworkspace-requests-other-owner", &[("host", Arg::from(host.as_str())), ("name", Arg::from(owner.as_str()))]))]).with_id("workspace-request-other-owner"));
    }
    for (host, version) in &shown.unknown {
        parts.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Fail), plain(&t_args("azworkspace-requests-unknown-live", &[("host", Arg::from(host.as_str())), ("version", Arg::from(*version))]))]).with_id("workspace-request-unknown-live"));
    }
    if shown.unasked {
        parts.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&t("azworkspace-requests-unasked"))]).with_id("workspace-request-unasked"));
    }
    if shown.takes_over() {
        parts.push(plain(&t("azworkspace-requests-takes-over")).with_id("workspace-request-takes-over"));
    }
    if shown.hidden {
        parts.push(plain(&t("azworkspace-requests-hidden")).with_id("workspace-request-hidden"));
    }
    if !review.opened.is_empty() {
        let mut rows = vec![heading(&t("azworkspace-requests-opened"))];
        rows.extend(review.opened.iter().map(|ask| ask_row(&Row { ask: ask.clone(), new: true }, true)));
        parts.push(pieces::column("gap: 2px;", rows).with_id("workspace-request-opened"));
    }
    parts.extend(Group::ALL.into_iter().filter_map(|group| group_part(shown, group, all, app)));
    let absent: Vec<String> = Group::ALL.into_iter().filter(|group| *group != Group::Closed).filter(|group| review.rows.iter().all(|row| row.ask.group != *group)).map(|group| t(group_words(group))).collect();
    if !absent.is_empty() {
        parts.push(muted(&t_args("azworkspace-requests-absent", &[("list", Arg::from(absent.join(", ")))])).with_id("workspace-request-absent"));
    }
    if !review.dropped.is_empty() {
        let mut rows = vec![heading(&t("azworkspace-requests-dropped"))];
        rows.extend(review.dropped.iter().take(MAX_ROWS).map(|ask| muted(&clip(&ask_words(ask), false))));
        rows.extend(more_line(review.dropped.len()));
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
        rows.extend(more_line(review.package_changes.len()));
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
        if open.is_out() {
            // this one page at the most: the ones after it never follow
            rows.push(switch(app, "workspace-request-despite", &t("azworkspace-requests-despite"), open.despite, act(RequestsAct::Despite(!open.despite)), !open.busy));
        } else {
            rows.push(switch(app, "workspace-request-later", &t("azworkspace-requests-later"), open.later, act(RequestsAct::Later(!open.later)), !open.busy));
        }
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

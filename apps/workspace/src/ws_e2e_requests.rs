//! The scenes of the requests: the page before requests are taken, the list, and the sheet "What this page asks for" for a first page with
//! an app, for a later version, for a refusal and for a page that did not hold. The facts are made up and lie in memory: no drive is
//! read, no key is asked for, and the people and hosts are of `example.org`.

use azlin_page_approval::{
    asks::{Ask, Group},
    deps::Change,
    ledger::{Standing, Who},
    request::{Request, SignedRequest},
    review::{Base, Files, Review, Row},
};
use azproxy::sqlgate::{allowlist::Rule, normalize::Value};
use azworkspace_core::{groups::day_of, networks_sample::sample_with_networks, words::Words};

use crate::{
    ws::{Sheet, Ws},
    ws_e2e::reset,
    ws_nav::{Section, View},
    ws_requests::{Check, Opened, RequestSheet},
    ws_requests_sql::Sql,
    ws_requests_work::{Item, Me, Shown, Texts, Waiting},
};

/// The scenes of this file.
pub(crate) const SCENES: [&str; 6] = ["requests-off", "requests", "sheet-request-first", "sheet-request-update", "sheet-request-refuse", "sheet-request-failed"];

const NOW: u64 = 1_800_000_000;
const DAY: u64 = 86_400;

/// Whether `name` is one of them.
pub(crate) fn is_scene(name: &str) -> bool {
    SCENES.contains(&name)
}

fn request(host: &str, version: u64, name: &str, note: &str, issued: u64, key: u8) -> SignedRequest {
    let request = Request {
        id: [version as u8; 16],
        to: "ab".repeat(16),
        host: host.to_string(),
        version,
        build: [version as u8; 32],
        file: [3; 32],
        size: 2_400_000,
        statements: None,
        name: name.to_string(),
        note: note.to_string(),
        issued,
        until: issued + 7 * DAY,
    };
    SignedRequest { request, publisher: [key; 32] }
}

fn first() -> SignedRequest {
    request("booking.example.org", 1, "Ben Baker", "Table booking for the restaurant", NOW - 7_200, 7)
}

fn update() -> SignedRequest {
    request("shop.example.org", 14, "Anna Ito", "Winter sale", NOW - DAY, 8)
}

fn items() -> Vec<Item> {
    let item = |signed, standing, who| Item { signed, standing, who };
    vec![
        item(first(), Standing::Open, Who::New),
        item(update(), Standing::Open, Who::Known("Anna Ito".to_string())),
        item(request("blog.example.org", 3, "Carl Cook", "", NOW - DAY, 9), Standing::Open, Who::Out { name: "Carl Cook".to_string(), lost: false }),
        item(request("docs.example.org", 6, "Anna Ito", "", NOW - 2 * DAY, 8), Standing::Answered, Who::Known("Anna Ito".to_string())),
        item(request("shop.example.org", 13, "Anna Ito", "", NOW - 3 * DAY, 8), Standing::Replaced, Who::Known("Anna Ito".to_string())),
    ]
}

fn ask(group: Group, words: &[&str], amount: Option<u64>) -> Ask {
    Ask::new(group, words, amount)
}

fn rows(asks: Vec<(Ask, bool)>) -> Vec<Row> {
    let mut rows: Vec<Row> = asks.into_iter().map(|(ask, new)| Row { ask, new }).collect();
    rows.sort_by(|a, b| a.ask.cmp(&b.ask));
    rows
}

/// A first page with an app, a database and secrets.
fn first_shown() -> Shown {
    let asks = vec![
        ask(Group::Host, &["booking.example.org"], None),
        ask(Group::App, &["program", "php", "8.3.2102", "sha256-1f"], None),
        ask(Group::App, &["memory-mb"], Some(512)),
        ask(Group::App, &["job", "reminders", "every 3600 s", "php /app/remind.php"], Some(300)),
        ask(Group::Secret, &["DB_URL"], None),
        ask(Group::Secret, &["MAIL_KEY"], None),
        ask(Group::Storage, &["server", "uploads", "/data/uploads"], Some(500)),
        ask(Group::Database, &["main", "handles"], None),
        ask(Group::Database, &["main", "write"], None),
        ask(Group::Database, &["mysql", "dialect"], None),
        ask(Group::Statement, &["main", "read", "bookings_of_day", "2 check:user.id", "0a1b2c3d4e5f"], None),
        ask(Group::Statement, &["main", "write", "add_booking", "", "1a1b2c3d4e5f"], None),
        ask(Group::Outgoing, &["load", "*"], None),
        ask(Group::Outgoing, &["script", "*"], None),
        ask(Group::Outgoing, &["form", "*"], None),
    ];
    let sql = |handle: &str, name: &str, text: &str, rules: Vec<Rule>, writes: bool, columns: &[&str]| Sql { handle: handle.to_string(), mark: handle.to_string(), rules, name: name.to_string(), text: text.to_string(), writes, tables: vec!["bookings".to_string()], columns: columns.iter().map(ToString::to_string).collect(), new: false };
    Shown {
        review: Review {
            signed: first(),
            site: "Table booking".to_string(),
            files: 148,
            unpacked: 9_400_000,
            ends: None,
            rows: rows(asks.into_iter().map(|ask| (ask, false)).collect()),
            dropped: Vec::new(),
            opened: Vec::new(),
            base: None,
            differ: None,
            packages: 31,
            package_changes: Vec::new(),
        },
        texts: Texts::Read(vec![
            sql("0a1b2c3d4e5f", "bookings_of_day", "SELECT id, name, seats FROM bookings WHERE day = ? AND guest = ? LIMIT 200", vec![Rule::Client, Rule::Check("user.id".to_string())], false, &["id", "name", "seats"]),
            sql("1a1b2c3d4e5f", "add_booking", "INSERT INTO bookings (name, phone, seats, day, state) VALUES (?, ?, ?, ?, ?)", vec![Rule::Client, Rule::Client, Rule::Client, Rule::Client, Rule::Fixed(Value::Bytes(b"open".to_vec()))], true, &["name", "phone", "seats", "day", "state"]),
        ]),
        networks: vec!["main".to_string()],
        others: Vec::new(),
        lost: None,
        unknown: Vec::new(),
        unasked: false,
        hidden: false,
    }
}

/// A later version that sends to one host more.
fn update_shown() -> Shown {
    Shown {
        review: Review {
            signed: update(),
            site: "Shop".to_string(),
            files: 96,
            unpacked: 4_100_000,
            ends: None,
            rows: rows(vec![(ask(Group::Host, &["shop.example.org"], None), false), (ask(Group::Outgoing, &["load", "cdn.example.org"], None), false), (ask(Group::Outgoing, &["script", "stats.example.net"], None), true)]),
            dropped: vec![ask(Group::Outgoing, &["load", "old-cdn.example.org"], None)],
            opened: vec![ask(Group::Closed, &["preview-only", "/setup"], None)],
            base: Some(Base { version: 12, at: NOW - 20 * DAY }),
            differ: Some(Files { added: 3, changed: 11, removed: 1 }),
            packages: 42,
            package_changes: vec![Change { name: "astro".to_string(), before: "5.1.0".to_string(), now: "5.2.0".to_string() }, Change { name: "stats-client".to_string(), before: String::new(), now: "1.0.3".to_string() }],
        },
        texts: Texts::None,
        networks: vec!["main".to_string()],
        others: Vec::new(),
        lost: None,
        unknown: Vec::new(),
        unasked: false,
        hidden: false,
    }
}

fn open(ws: &mut Ws, signed: SignedRequest, who: Who, check: Check) {
    ws.requests_ui.open = Some(Opened { signed, who, check, later: false, compared: false, despite: false, asks_reason: false, all: false, busy: false });
    ws.sheet = Sheet::Requests(RequestSheet::Review);
}

/// Puts the window into the scene `name`.
pub(crate) fn scene(ws: &mut Ws, name: &str) -> Result<(), String> {
    reset(ws, sample_with_networks());
    ws.groups_ui.today = Some(day_of(NOW));
    ws.open_section(Section::Pages);
    ws.tab = ws.views().iter().position(|view| *view == View::Requests).unwrap_or(0);
    if name == "requests-off" {
        return Ok(());
    }
    ws.requests_ui.me = Some(Me { name: "Ada Admin".to_string(), folder: "/home/ada/Team".to_string(), code: azlin_page_approval::code_of(b"ada") });
    ws.requests_ui.looked_at = NOW;
    ws.requests_ui.items = items();
    match name {
        "requests" => {
            ws.requests_ui.waiting = vec![Waiting { build: "a".repeat(64), host: "menu.example.org".to_string(), version: 2 }];
            ws.requests_ui.following = vec![Waiting { build: "b".repeat(64), host: "docs.example.org".to_string(), version: 6 }];
        }
        "sheet-request-first" => open(ws, first(), Who::New, Check::Ready(Box::new(first_shown()))),
        "sheet-request-update" => open(ws, update(), Who::Known("Anna Ito".to_string()), Check::Ready(Box::new(update_shown()))),
        "sheet-request-refuse" => {
            open(ws, update(), Who::Known("Anna Ito".to_string()), Check::Ready(Box::new(update_shown())));
            if let Some(open) = &mut ws.requests_ui.open {
                open.asks_reason = true;
            }
        }
        "sheet-request-failed" => open(ws, first(), Who::New, Check::Failed(Words::new("azworkspace-requests-err-other-file"))),
        other => return Err(format!("no scene named {other} among the requests")),
    }
    Ok(())
}

#[cfg(test)]
#[path = "ws_e2e_requests_test.rs"]
mod ws_e2e_requests_test;

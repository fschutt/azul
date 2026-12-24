//! The pages of the first setup: 13 pages in plain words, a rail of seven chapters at the left on
//! a desktop, "Step 4 of 13" on a phone, Back and Next at the foot and "Stop for now" that keeps
//! every answer. Coming back, "Welcome back" offers to continue where the user stopped, or to
//! start again.
//!
//! One function builds a page whatever the form: the rail is left out on a phone, the rest is the
//! same column. The sheet of a phone lies over the page (the key to paste, the mailbox password).

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::{Chapter, Goal, Page},
    checks::Level,
};

use crate::{
    storage,
    ws::{Field, Sheet, Ws},
    ws_actions::Act,
    ws_certificate, ws_dns,
    ws_look::{self, button, code, controls, dot, field, grey_dot, heading, idle_button, muted, plain, pressable, primary, primary_text},
    ws_nav::{Section, View},
    ws_onboard::{self, Beside, Quick},
    ws_people::Whose,
    ws_servers, ws_sheet, Manager,
};

/// The id of the setup's window.
const ID: &str = "workspace-onboarding";

/// The whole window of the first setup.
pub(crate) fn screen(m: &Manager, app: &RefAny, info: &LayoutCallbackInfo) -> Dom {
    let ws = &m.ws;
    let onboarding = &ws.workspace.onboarding;
    let body = if onboarding.stopped && onboarding.resume_page().is_some() {
        welcome_back(m, app)
    } else {
        page_of(m, app, onboarding.page)
    };
    let mut row = Vec::new();
    if !ws.phone {
        row.push(rail(m, app, info));
    }
    // the page scrolls under the top of the window, not behind its buttons
    let top = if ws.phone { 12.0 } else { azul_appkit::ui::title_insets(info).height };
    row.push(pieces::column(
        &format!("flex-grow: 1; min-width: 0px; min-height: 0px; padding-top: {top}px; box-sizing: border-box;"),
        vec![body],
    ));
    let mut root = Dom::create_div()
        .with_css("position: relative; display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0px; background: system:window-background; color: system:text;")
        .with_child(pieces::flex_row("align-items: stretch; flex-grow: 1; min-height: 0px;", row));
    if ws.phone && !matches!(ws.sheet, Sheet::None | Sheet::HostKey { .. }) {
        if let Some(sheet) = ws_sheet::phone(ws, app, info) {
            root.add_child(sheet);
        }
    }
    root.with_id(ID)
}

/// The rail: the chapters, the one the user is in marked, those reached open to go back to.
fn rail(m: &Manager, app: &RefAny, info: &LayoutCallbackInfo) -> Dom {
    let onboarding = &m.ws.workspace.onboarding;
    let here = onboarding.page.chapter();
    let items: Vec<Dom> = Chapter::ALL
        .iter()
        .map(|chapter| {
            let reached = Page::ALL.iter().any(|p| p.chapter() == *chapter && *p <= onboarding.furthest);
            let first = Page::ALL.iter().copied().find(|p| p.chapter() == *chapter).unwrap_or(Page::Welcome);
            let style = if *chapter == here {
                "font-weight: bold; color: system:accent; @theme(flora) { border-radius: 3px; background: system:selection-background-inactive; }"
            } else {
                "color: system:secondary-text;"
            };
            let name = t(ws_onboard::chapter_name(*chapter));
            let row = pieces::block(&format!("padding: 8px 14px; font-size: 13px; {style}"), pieces::text(name.as_str()));
            if reached {
                pressable(app, row, &name, Act::GoTo(first))
            } else {
                row
            }
        })
        .collect();
    // the first chapter stands below the round buttons of the window
    let top = azul_appkit::ui::title_insets(info).height.max(16.0) + 8.0;
    pieces::column(
        &format!("width: 190px; min-width: 190px; padding: {top}px 6px 24px 6px; gap: 2px; background: system:under-page-background; color: system:text; border-right: 1px solid system:separator; box-sizing: border-box;"),
        items,
    )
    .with_id("workspace-ob-rail")
}

/// "Welcome back": continue where the user stopped, or start again.
fn welcome_back(m: &Manager, app: &RefAny) -> Dom {
    let page = m.ws.workspace.onboarding.page;
    column(vec![
        heading(&t("azworkspace-ob-back-title")),
        plain(&t_args("azworkspace-ob-back-lead", &[("page", Arg::from(page.number()))])),
        controls(vec![
            primary(app, "azworkspace-ob-continue", "workspace-ob-continue", Act::Resume),
            button(app, "azworkspace-ob-again", "workspace-ob-again", Act::StartAgain),
        ]),
    ])
}

/// The column every page stands in.
fn column(children: Vec<Dom>) -> Dom {
    let page = pieces::column("padding: 16px 32px 28px 32px; gap: 14px; box-sizing: border-box; width: 100%; max-width: 760px; min-width: 0px; flex-shrink: 0;", children);
    pieces::column("flex-grow: 1; min-width: 0px; min-height: 0px; overflow-y: auto;", vec![page])
}

/// What a quick check says, if it said anything.
pub(crate) fn quick_line(m: &Manager) -> Option<Dom> {
    match &m.ws.onboard.quick {
        Quick::Idle => None,
        Quick::Running => Some(muted(&t("azworkspace-ob-quick-running"))),
        Quick::Good(words) => Some(
            pieces::flex_row("gap: 8px;", vec![dot(Level::Ok), plain(&ws_look::say(words))]).with_id("workspace-ob-quick"),
        ),
        Quick::Problem(words) => Some(
            pieces::flex_row("gap: 8px;", vec![dot(Level::Warn), plain(&ws_look::say(words))]).with_id("workspace-ob-quick"),
        ),
    }
}

/// The one question at the foot of a page: two answers to press, and one kind line once one is
/// pressed. The page goes on whatever the answer is.
fn question_card(ws: &Ws, app: &RefAny, page: Page) -> Dom {
    let Some(question) = ws_onboard::question_of(page) else { return pieces::column("", Vec::new()) };
    let answer = |which: usize| {
        let on = ws.onboard.picked == Some(which);
        let ring = if on { "2px solid system:accent" } else { "2px solid system:separator" };
        let dot_css = format!("width: 16px; height: 16px; border-radius: 8px; border: {ring}; padding: 3px; flex-shrink: 0;");
        let inner = if on { "width: 10px; height: 10px; border-radius: 5px; background: system:accent;" } else { "width: 10px; height: 10px;" };
        let text = t(question.answers[which]);
        let row = pieces::flex_row(
            "gap: 10px; align-items: center; padding: 4px 0px;",
            vec![pieces::block(&dot_css, pieces::column(inner, Vec::new())), plain(&text)],
        );
        pressable(app, row, &text, Act::PickAnswer(which)).with_id(format!("workspace-ob-answer-{which}").as_str())
    };
    let mut rows = vec![
        pieces::block(
            "font-size: 12px; font-weight: bold; color: system:accent; @theme(flora) { font-size: 11px; text-transform: uppercase; letter-spacing: 0.12em; color: system:secondary-text; }",
            pieces::text(t("azworkspace-ob-question-label")),
        ),
        pieces::block("font-weight: bold;", pieces::text(t(question.question))),
        answer(0),
        answer(1),
    ];
    if let Some(which) = ws.onboard.picked {
        let mark = if which == 0 { dot(Level::Ok) } else { grey_dot() };
        rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![mark, plain(&t(question.lines[which]))]).with_id("workspace-ob-answer-line"));
    }
    pieces::column(
        "gap: 4px; padding: 12px 16px; border-radius: 8px; border: 1px solid system:separator; background: system:under-page-background; flex-shrink: 0; @theme(flora) { border-radius: 3px; border-left: 3px solid system:accent; background: system:window-background; }",
        rows,
    )
    .with_id("workspace-ob-question")
}

/// The page with its title, its sentence, what it holds and the buttons under it.
fn page_of(m: &Manager, app: &RefAny, page: Page) -> Dom {
    let ws = &m.ws;
    let mut children = vec![
        muted(&t_args("azworkspace-ob-step", &[("n", Arg::from(page.number())), ("of", Arg::from(Page::ALL.len()))])),
    ];
    let title = pieces::block("font-size: 24px; font-weight: bold;", pieces::text(t(ws_onboard::title(page)))).with_id("workspace-ob-title");
    match ws_onboard::beside(page) {
        Beside::Nothing => children.push(title),
        Beside::Shown(key) => children.extend([title, plain(&t(key))]),
        Beside::Help(key) => children.push(azul_appkit::help::with_help(title, &t(key))),
    }
    children.extend(content(m, app, page));
    if let Some(line) = notice_line(ws) {
        children.push(line);
    }
    children.push(nav(ws, app, page));
    column(children)
}

/// The last thing to tell, in the page.
fn notice_line(ws: &Ws) -> Option<Dom> {
    ws.notice
        .as_ref()
        .map(|words| pieces::flex_row("gap: 8px;", vec![dot(Level::Warn), pieces::selectable(plain(&ws_look::say(words)))]).with_id("workspace-ob-notice"))
}

/// What a page holds.
#[allow(clippy::too_many_lines)] // one match: a page, its content
fn content(m: &Manager, app: &RefAny, page: Page) -> Vec<Dom> {
    let ws = &m.ws;
    match page {
        Page::Welcome => Vec::new(),
        Page::Goal => {
            let chosen = ws.workspace.onboarding.goal;
            let option = |goal: Goal, title: &str, id: &str| {
                let on = chosen == Some(goal);
                let inside = pieces::column(
                    &format!(
                        "gap: 4px; padding: 12px 14px; border-radius: 8px; background: system:control-background; border: {}; @theme(flora) {{ border-radius: 3px; background: system:window-background; }}",
                        if on { "2px solid system:accent" } else { "1px solid system:separator" }
                    ),
                    vec![pieces::block("font-weight: bold;", pieces::text(t(title)))],
                );
                pressable(app, inside, &t(title), Act::Choose(goal)).with_id(id)
            };
            vec![
                option(Goal::Mail, "azworkspace-ob-goal-mail", "workspace-ob-goal-mail"),
                option(Goal::Look, "azworkspace-ob-goal-look", "workspace-ob-goal-look"),
            ]
        }
        Page::Storage => {
            // the same margin as the fields above it
            let question = pieces::column("padding: 0px 16px 12px 16px; flex-shrink: 0;", vec![question_card(ws, app, page)]);
            vec![storage::section_with(m, app, false), question]
        }
        Page::WebAddress => {
            let mut rows = crate::ws_picker::content(m, app);
            if ws.onboard.picker.mode == crate::ws_picker::Mode::List {
                rows.push(question_card(ws, app, page));
            }
            rows
        }
        Page::Server => vec![
            field(app, Field::ServerName, &ws.drafts.server_name, "azworkspace-server-name", "azworkspace-server-name-placeholder", "workspace-server-name", "gap: 3px;"),
            field(app, Field::ServerHost, &ws.drafts.server_host, "azworkspace-server-host", "azworkspace-server-host-placeholder", "workspace-server-host", "gap: 3px;"),
            controls(vec![
                field(app, Field::ServerUser, &ws.drafts.server_user, "azworkspace-server-user", "azworkspace-server-user-placeholder", "workspace-server-user", "gap: 3px; flex-grow: 1;"),
                field(app, Field::ServerPort, &ws.drafts.server_port, "azworkspace-server-port", "azworkspace-server-port-placeholder", "workspace-server-port", "gap: 3px; width: 90px;"),
            ]),
            controls(vec![button(app, "azworkspace-vmp-tab", "workspace-ob-get-server", Act::OpenView(Section::Servers, ws.views_of(Section::Servers).iter().position(|view| *view == View::Order).unwrap_or(0)))]),
        ],
        Page::Key => {
            let mut rows = vec![ws_servers::key_part(ws, app)];
            rows.extend(quick_line(m));
            rows.push(question_card(ws, app, page));
            rows
        }
        Page::Fingerprint => match &ws.sheet {
            Sheet::HostKey { host, key, changed, .. } => vec![ws_servers::host_key(app, host, &key.fingerprint, *changed)],
            _ if ws.running > 0 => vec![muted(&t("azworkspace-ob-fingerprint-wait"))],
            // the key could not be read, or the question was left: why, and the way to ask again
            _ => {
                let id = ws.workspace.onboarding.server.clone().unwrap_or_default();
                let mut rows: Vec<Dom> = ws.workspace.server(&id).into_iter().flat_map(|s| &s.checks).map(|c| ws_look::line_row(&format!("workspace-ob-check-{}", c.id), c.level, "", &ws_look::say(&c.words), Vec::new())).collect();
                rows.push(controls(vec![primary(app, "azworkspace-ob-again-scan", "workspace-ob-scan", Act::CheckServer(id))]));
                rows
            }
        },
        Page::HostCheck => {
            let server = ws.workspace.onboarding.server.as_deref().and_then(|id| ws.workspace.server(id));
            match server {
                Some(server) if !server.checks.is_empty() => {
                    let row = |c: &azworkspace_core::checks::Check| {
                        let id = format!("workspace-ob-check-{}", c.id);
                        let fix = c.fix.and_then(|fix| crate::ws_lines::fix_label(fix).map(|label| button(app, label, &format!("{id}-fix"), Act::ServerFix(server.id.clone(), fix))));
                        ws_look::line_row(&id, c.level, "", &ws_look::say(&c.words), fix.into_iter().collect())
                    };
                    let mut rows: Vec<Dom> = server.checks.iter().map(row).collect();
                    rows.push(controls(vec![button(app, "azworkspace-check-now", "workspace-ob-check-again", Act::CheckServer(server.id.clone()))]));
                    rows
                }
                _ => vec![muted(&t("azworkspace-ob-hostcheck-wait"))],
            }
        }
        Page::Install => {
            let server = ws.workspace.onboarding.server.as_deref().and_then(|id| ws.workspace.server(id));
            let mut rows: Vec<Dom> = server
                .map(|s| s.install.steps.iter().map(|(step, status)| ws_servers::step_row(*step, status)).collect())
                .unwrap_or_default();
            rows.push(controls(vec![primary(app, "azworkspace-ob-install-go", "workspace-ob-install-go", Act::InstallNow)]));
            rows
        }
        Page::DnsLines => match ws.workspace.onboarding.domain.as_str() {
            "" => vec![muted(&t("azworkspace-ob-dns-none"))],
            domain => crate::ws_domains::names_of(m, app, domain),
        },
        Page::Waiting => {
            let domain = ws.workspace.onboarding.domain.clone();
            let records = ws.workspace.lines_to_have(&domain);
            let (found, all) = ws_dns::tally(&records);
            let mut rows = vec![
                plain(&t_args("azworkspace-ob-waiting-tally", &[("found", Arg::from(found)), ("all", Arg::from(all))])),
                controls(vec![primary(app, "azworkspace-adv-check", "workspace-ob-check", Act::LookNow(domain.clone()))]),
            ];
            rows.extend(ws_certificate::card_of(ws, app, &domain));
            rows
        }
        Page::FirstAddress => {
            let domain = ws.workspace.onboarding.domain.as_str();
            let local = ws.drafts.first_address.split('@').next().unwrap_or_default().trim().to_ascii_lowercase();
            let mut rows = vec![controls(vec![
                field(app, Field::FirstAddress, &ws.drafts.first_address, "azworkspace-ob-first-label", "azworkspace-ob-first-placeholder", "workspace-ob-first", "gap: 3px; flex-grow: 1;"),
            ])];
            let whose = crate::ws_people::whose(ws, Whose::Mine);
            let address = format!("{local}@{domain}");
            let entry = ws.workspace.person(&address);
            // whose an entry is that is there already, the list says
            if entry.is_none() && crate::ws_people::is_unlisted(ws) {
                rows.push(crate::ws_people::whose_row(app, whose));
            }
            if !local.is_empty() {
                let words = match (whose, entry) {
                    (Whose::Mine, None) => "azworkspace-ob-first-preview-owner",
                    (Whose::SomebodyElse, None) => "azworkspace-ob-first-preview-other",
                    (Whose::Mine | Whose::SomebodyElse, Some(person)) if crate::ws_people::is_mine(ws, person) => "azworkspace-ob-first-preview",
                    (Whose::Mine | Whose::SomebodyElse, Some(_)) => "azworkspace-ob-first-preview-there",
                };
                rows.push(plain(&t_args(words, &[("address", Arg::from(address))])).with_id("workspace-ob-first-preview"));
            }
            rows.push(muted(&t("azworkspace-ob-first-password")));
            rows
        }
        Page::Done => {
            let domain = ws.workspace.onboarding.domain.as_str();
            let mut rows = vec![plain(&t_args("azworkspace-ob-done-text", &[("domain", Arg::from(domain))]))];
            rows.extend(sign_in(ws, domain));
            rows
        }
    }
}

/// How to sign in with a mail app: the server, the ports and the user name. The password is the one
/// shown once when the mailbox was made.
fn sign_in(ws: &Ws, domain: &str) -> Vec<Dom> {
    let first = &ws.workspace.onboarding.first_address;
    if first.is_empty() || !ws.workspace.people.iter().any(|p| p.local_part == *first && p.mailbox == azworkspace_core::admin_model::Mailbox::Yes) {
        return Vec::new();
    }
    let host = azworkspace_core::dns_records::mail_host(domain);
    let line = |label: &str, value: &str, id: &str| pieces::flex_row("gap: 10px; align-items: baseline; flex-wrap: wrap;", vec![muted(&t(label)), code(value)]).with_id(id);
    vec![
        heading(&t("azworkspace-ob-signin-title")),
        pieces::column(
            "gap: 4px;",
            vec![
                line("azworkspace-ob-signin-user", &format!("{first}@{domain}"), "workspace-ob-signin-user"),
                line("azworkspace-ob-signin-server", &host, "workspace-ob-signin-server"),
                line("azworkspace-ob-signin-imap", "993", "workspace-ob-signin-imap"),
                line("azworkspace-ob-signin-smtp", "465", "workspace-ob-signin-smtp"),
            ],
        ),
        muted(&t("azworkspace-ob-signin-password")),
    ]
}

/// Back, Next and Stop for now under a page.
fn nav(ws: &Ws, app: &RefAny, page: Page) -> Dom {
    let mut row = Vec::new();
    if page > Page::Welcome {
        row.push(button(app, "azworkspace-ob-back", "workspace-ob-back", Act::Back));
    }
    let last = page == Page::Done;
    let next_label = if last { "azworkspace-ob-finish" } else if page == Page::Welcome { "azworkspace-ob-begin" } else { "azworkspace-ob-next" };
    if page == Page::Storage {
        row.push(button(app, "azworkspace-ob-skip-storage", "workspace-ob-skip-storage", Act::SkipStorage));
    }
    let blocked = blocked(ws, page);
    // a company chosen on page 4 is named on the button
    let named = if page == Page::WebAddress { crate::ws_picker::next_label(ws) } else { None };
    row.push(match (blocked, named) {
        (Some(reason), _) => idle_button(app, next_label, "workspace-ob-next", Act::Next, reason),
        (None, Some(text)) => primary_text(app, &text, "workspace-ob-next", Act::Next),
        (None, None) => primary(app, next_label, "workspace-ob-next", Act::Next),
    });
    if page == Page::Welcome {
        row.push(button(app, "azworkspace-ob-finish", "workspace-ob-back-overview", Act::Open(Section::Overview)));
    } else if !last {
        row.push(button(app, "azworkspace-ob-stop", "workspace-ob-stop", Act::Stop));
    }
    controls(row).with_id("workspace-ob-nav")
}

/// Why Next waits on a page, as a key (`None`: it does not).
fn blocked(ws: &Ws, page: Page) -> Option<&'static str> {
    match page {
        Page::Goal if ws.workspace.onboarding.goal.is_none() => Some("azworkspace-ob-goal-needed"),
        Page::WebAddress => crate::ws_picker::blocked(ws),
        Page::Waiting => {
            let domain = ws.workspace.onboarding.domain.as_str();
            let ready = ws.workspace.domain(domain).is_some_and(|d| !d.records.is_empty() && azworkspace_core::dns_records::required_ready(&d.records));
            (!ready).then_some("azworkspace-ob-waiting-needed")
        }
        Page::FirstAddress if ws.running > 0 => Some("azworkspace-busy"),
        Page::FirstAddress if ws.drafts.first_address.trim().is_empty() => Some("azworkspace-ob-first-empty"),
        Page::Key if ws.pending_key.is_none() && ws.workspace.onboarding.server.is_none() => Some("azworkspace-server-needs-key"),
        Page::Install => {
            let done = ws
                .workspace
                .onboarding
                .server
                .as_deref()
                .and_then(|id| ws.workspace.server(id))
                .is_some_and(|s| s.install.finished());
            (!done).then_some("azworkspace-ob-install-needed")
        }
        Page::Fingerprint => {
            let pinned = ws
                .workspace
                .onboarding
                .server
                .as_deref()
                .and_then(|id| ws.workspace.server(id))
                .is_some_and(|s| s.host_key.is_some());
            (!pinned).then_some("azworkspace-ob-fingerprint-wait")
        }
        _ => None,
    }
}

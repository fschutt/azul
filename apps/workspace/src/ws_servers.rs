//! Servers: one list of the company's servers with the task of each and how it stands, and the page of one: how it stands and what runs
//! on it, its programs, its keys and what was done on it. And the sheets of a server: its form, a key that is pasted, and the question
//! "Is this your server?" with the key the server shows.
//!
//! The private key is never shown and never written to the workspace file: the form shows the
//! public half, the fingerprint of the server is the user's to confirm, and a key that changed
//! is a red line, never a silent accept.

use azul::{prelude::*, str::String as AzString};
use azul_appkit::{
    commands::{Choice, Command, Commands},
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::{Server, ServerRole, StepStatus, Went},
    checks::Level,
    half::{Stand, Thing},
    installs::Program,
    pages::PageMode,
    stalwart_plan::StepId,
};

use crate::{
    ws::{Field, PasswordShown, Sheet, Ws},
    ws_actions::Act,
    ws_commands::{again, choice, page_bar, row_dots, with_menu, BUSY},
    ws_domains::ago,
    ws_group_sheets::said,
    ws_groups_ui::{tag, GREEN, GREY, YELLOW},
    ws_half, ws_lines,
    ws_look::{self, area, button, card, code, controls, dot, field, frame_page, heading, icon_button, line_row, muted, plain, pressable, primary},
    ws_nav::{Section, View},
    ws_versions::{newest, Newest},
};

fn s(text: &str) -> AzString {
    AzString::from(text)
}

/// The words of a role.
pub(crate) fn role_words(role: ServerRole) -> &'static str {
    match role {
        ServerRole::Mail => "azworkspace-role-mail",
        ServerRole::Pages => "azworkspace-role-pages",
        ServerRole::Runner => "azworkspace-role-runner",
    }
}

/// How a server stands: its worst level and the words that say it.
fn standing(server: &Server) -> (Level, String) {
    let worst = server.checks.iter().map(|c| c.level).max().unwrap_or(Level::Ok);
    let open = server.checks.iter().filter(|c| c.level != Level::Ok).count();
    match worst {
        Level::Ok => (Level::Ok, t("azworkspace-server-works")),
        Level::Warn => (Level::Warn, t_args("azworkspace-server-look", &[("count", Arg::from(open))])),
        Level::Fail => (Level::Fail, t("azworkspace-server-trouble")),
    }
}

/// A tab of the page of a server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ServerTab {
    /// How it stands, and what runs on it.
    #[default]
    State,
    /// What is installed, how old it is, and what can be installed.
    Programs,
    Keys,
    /// What was done on it.
    History,
}

impl ServerTab {
    /// In the order of the page.
    pub(crate) const ALL: [ServerTab; 4] = [ServerTab::State, ServerTab::Programs, ServerTab::Keys, ServerTab::History];

    pub(crate) const fn name(self) -> &'static str {
        match self {
            ServerTab::State => "state",
            ServerTab::Programs => "programs",
            ServerTab::Keys => "keys",
            ServerTab::History => "history",
        }
    }

    const fn words(self) -> &'static str {
        match self {
            ServerTab::State => "azworkspace-view-overview",
            ServerTab::Programs => "azworkspace-programs-title",
            ServerTab::Keys => "azworkspace-server-tab-keys",
            ServerTab::History => "azworkspace-view-activity",
        }
    }
}

/// Which servers the list shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Shows {
    #[default]
    All,
    /// The ones with this task.
    Task(ServerRole),
}

/// What the list of the servers and the page of one hold.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ServersUi {
    pub(crate) tab: ServerTab,
    pub(crate) shows: Shows,
}

/// The page of the servers: the open one, or the list.
pub(crate) fn page(ws: &Ws, app: &RefAny) -> Dom {
    match ws.server_open.as_deref().and_then(|id| ws.workspace.server(id)) {
        Some(server) => server_page(ws, app, server),
        None => list(ws, app),
    }
}

// ---- the list ----

/// The tasks that a server of the list has.
fn tasks(ws: &Ws) -> Vec<ServerRole> {
    [ServerRole::Mail, ServerRole::Pages, ServerRole::Runner].into_iter().filter(|role| ws.workspace.servers.iter().any(|server| server.roles.contains(role))).collect()
}

/// The name of a task in an id.
const fn task_name(role: ServerRole) -> &'static str {
    match role {
        ServerRole::Mail => "mail",
        ServerRole::Pages => "pages",
        ServerRole::Runner => "runner",
    }
}

fn list(ws: &Ws, app: &RefAny) -> Dom {
    let head = Commands::of("workspace-servers", t("azworkspace-section-servers"))
        .main(Command::new("workspace-server-add", "azworkspace-server-add", "add", Act::AddServerSheet))
        .sign(again("workspace-servers-check", "azworkspace-check-now", Act::CheckNow).held_while(ws.running > 0, BUSY));
    let mut children = vec![page_bar(app, &head)];
    if ws.workspace.servers.is_empty() {
        children.push(card("workspace-servers-none", vec![plain(&t("azworkspace-servers-none"))]));
    }
    let tasks = tasks(ws);
    // the last server of a task may be gone
    let shown = match ws.servers_ui.shows {
        Shows::Task(role) if tasks.contains(&role) => Some(role),
        Shows::Task(_) | Shows::All => None,
    };
    if tasks.len() > 1 && ws.workspace.servers.len() > 1 {
        let mut options = vec![Choice::new("all", "azworkspace-servers-all", Act::ServersOf(Shows::All))];
        options.extend(tasks.iter().map(|role| Choice::new(task_name(*role), role_words(*role), Act::ServersOf(Shows::Task(*role)))));
        let chosen = shown.and_then(|role| tasks.iter().position(|one| *one == role)).map_or(0, |at| at + 1);
        children.push(controls(vec![choice(app, "workspace-servers-shown", "azworkspace-section-servers", &options, Some(chosen))]));
    }
    children.extend(ws.workspace.servers.iter().filter(|server| shown.is_none_or(|role| server.roles.contains(&role))).map(|server| server_row(ws, app, server)));
    children.extend(crate::ws_vm_page::earlier(ws, app));
    children.extend(crate::ws_host_networks::second_network(ws, app));
    frame_page("workspace-page-servers", children)
}

/// What can be done with one server. A server whose key nobody confirmed yet is asked for it by the same look. One that an earlier
/// version ordered can be deleted at its provider.
fn server_commands(ws: &Ws, server: &Server) -> Commands<Act> {
    let id = &server.id;
    let list = Commands::of(format!("workspace-server-{id}"), server.name.as_str());
    let list = if server.host_key.is_some() {
        // on the tab of the programs it is their versions that are looked at
        let look = if ws.shows_programs() { again("workspace-versions-check", "azworkspace-check-now", Act::LookVersions) } else { again("workspace-server-check", "azworkspace-check-now", Act::CheckServer(id.clone())) };
        list.sign(look.held_while(ws.running > 0, BUSY))
    } else {
        list.main(Command::new("workspace-server-check", "azworkspace-server-confirm", "verified_user", Act::CheckServer(id.clone())).held_while(ws.running > 0, BUSY))
    };
    list.with(Command::new("workspace-server-change", "azworkspace-server-change", "edit", Act::ChangeServerSheet(id.clone())).held_while(ws.running > 0, BUSY))
        .danger(Command::new("workspace-server-remove", "azworkspace-server-remove", "delete", Act::Ask(Box::new(Act::RemoveServer(id.clone())))))
        .danger_some(crate::ws_vm_delete::order_of(ws, server).map(|intent| crate::ws_vm_delete::end_command(ws, intent)))
}

/// The mark of a server and the words of how it stands. No words: what it waits for or asks for stands below it.
fn stands(ws: &Ws, server: &Server) -> (Dom, Option<String>) {
    let stand = ws.workspace.stand(&Thing::Server(server.id.clone())).unwrap_or(Stand::Unused);
    let looked = (!ws_lines::never_looked(server)).then(|| standing(server));
    match (&stand, looked) {
        (Stand::Ready, Some((level, words))) => (dot(level), Some(words)),
        (Stand::Ready, None) => (ws_look::grey_dot(), Some(t("azworkspace-server-not-looked"))),
        (Stand::Settling, _) => (ws_half::mark(&stand), Some(t("azworkspace-half-sets-up"))),
        (Stand::Needs(_) | Stand::Behind(_) | Stand::Asks(_) | Stand::Failed(_) | Stand::Unused, _) => (ws_half::mark(&stand), None),
    }
}

/// What a server needs, or the press that is left.
fn next_step(ws: &Ws, app: &RefAny, server: &Server) -> Option<Dom> {
    let thing = Thing::Server(server.id.clone());
    let stand = ws.workspace.stand(&thing).unwrap_or(Stand::Unused);
    let id = format!("workspace-server-{}", server.id);
    ws_half::way(ws, app, &thing, &format!("{id}-needs")).or_else(|| ws_half::press_button(app, &stand, &format!("{id}-next")).map(|button| controls(vec![button])))
}

/// The tasks of a server, and whether its programs are the newest ones.
fn tags(ws: &Ws, server: &Server) -> Vec<Dom> {
    let mut tags: Vec<Dom> = server.roles.iter().map(|role| tag(&t(role_words(*role)), GREY)).collect();
    if tags.is_empty() {
        tags.push(tag(&t("azworkspace-server-no-task"), GREY));
    }
    match newest(ws, server) {
        Newest::Unknown => {}
        Newest::Yes => tags.push(tag(&t("azworkspace-server-newest"), GREEN)),
        Newest::No => tags.push(tag(&t("azworkspace-server-update"), YELLOW).with_id(format!("workspace-server-{}-update", server.id).as_str())),
    }
    tags
}

/// One server: how it stands in one row, which opens its page, and below it what it needs or the press that is left.
fn server_row(ws: &Ws, app: &RefAny, server: &Server) -> Dom {
    let id = format!("workspace-server-{}", server.id);
    let (mark, words) = stands(ws, server);
    let list = server_commands(ws, server);
    let mut head = vec![pieces::block("font-weight: bold; font-size: 15px;", pieces::text(server.name.as_str()))];
    head.extend(tags(ws, server));
    let mut lines = vec![pieces::flex_row("gap: 8px; flex-wrap: wrap;", head), code(&format!("{}  ({})", server.host, server.user))];
    lines.extend(words.map(|words| muted(&words)));
    let checked = if server.checked_at == 0 { String::new() } else { ago(server.checked_at) };
    let shade = ws.workspace.stand(&Thing::Server(server.id.clone())).map_or("", |stand| ws_half::shade(&stand));
    let inside = pieces::flex_row(&format!("gap: 12px; {shade}"), vec![mark, pieces::column("gap: 2px; flex-grow: 1; min-width: 0px;", lines), muted(&checked), row_dots(app, &list)]);
    let row = with_menu(pressable(app, inside, &server.name, Act::OpenServer(server.id.clone())).with_id(id.as_str()), app, &list);
    // a press in a press would do both
    let below = next_step(ws, app, server).map(|below| pieces::block("padding-left: 22px;", below));
    pieces::column("gap: 4px; padding: 10px 12px; border: 1px solid system:separator; border-radius: 8px; flex-shrink: 0;", [row].into_iter().chain(below).collect())
}

// ---- the page of a server ----

fn server_page(ws: &Ws, app: &RefAny, server: &Server) -> Dom {
    let open = ws.servers_ui.tab;
    let back = icon_button(app, "azworkspace-section-servers", "arrow_back", "workspace-server-back", Act::BackToServers);
    let mut head = vec![pieces::selectable(pieces::address(format!("{}@{}", server.user, server.host).as_str()))];
    head.extend(server.cpu.as_ref().map(|cpu| tag(cpu.name(), GREY).with_id("workspace-server-cpu")));
    head.extend(tags(ws, server));
    let tabs = ServerTab::ALL.map(|tab| Choice::new(tab.name(), tab.words(), Act::ServerTab(tab)));
    let mut children = vec![
        controls(vec![back, page_bar(app, &server_commands(ws, server))]),
        controls(head).with_id("workspace-server-head"),
        controls(vec![choice(app, "workspace-server-tab", "azworkspace-section-servers", &tabs, ServerTab::ALL.iter().position(|tab| *tab == open))]),
    ];
    children.extend(match open {
        ServerTab::State => state_tab(ws, app, server),
        ServerTab::Programs => programs_tab(ws, app, server),
        ServerTab::Keys => keys_tab(ws, app, server),
        ServerTab::History => history_tab(server),
    });
    frame_page("workspace-page-server", children)
}

/// How it stands with what is left to do, what the last look found, and what runs on it.
fn state_tab(ws: &Ws, app: &RefAny, server: &Server) -> Vec<Dom> {
    let (mark, words) = stands(ws, server);
    let mut state: Vec<Dom> = words.map(|words| controls(vec![mark, plain(&words)])).into_iter().collect();
    state.extend(next_step(ws, app, server));
    state.extend(server.checks.iter().map(|check| {
        let id = format!("workspace-check-{}-{}", server.id, check.id);
        // what the app can do about a line is one press away
        let end = check.fix.and_then(ws_lines::fix_label).map(|label| button(app, label, &format!("{id}-fix"), Act::Fix(format!("server:{}:{}", server.id, check.id))));
        line_row(&id, check.level, "", &ws_look::say(&check.words), end.into_iter().collect())
    }));
    let on = uses(ws, server);
    let mut cards = vec![card("workspace-server-state", state)];
    cards.extend(crate::ws_ci_server_ui::card_of(ws, app, server));
    if !on.is_empty() {
        let rows = on.into_iter().enumerate().map(|(i, one)| {
            let inside = pieces::flex_row("gap: 8px; padding: 4px 0px;", vec![pieces::block("flex-grow: 1; min-width: 0px; font-size: 14px;", pieces::text(one.name.as_str())), muted(&t(one.what))]);
            pressable(app, inside, &one.name, one.open).with_id(format!("workspace-server-use-{i}").as_str())
        });
        cards.push(card("workspace-server-uses", [heading(&t("azworkspace-server-uses"))].into_iter().chain(rows).collect()));
    }
    cards
}

/// Something that runs on a server, with the page that has it.
struct Use {
    name: String,
    /// The key of what it is.
    what: &'static str,
    open: Act,
}

/// The mail of the domains, the websites and the jobs that a server has.
fn uses(ws: &Ws, server: &Server) -> Vec<Use> {
    let mail = ws.workspace.on_server(&server.id).mail.into_iter().map(|name| Use { name, what: "azworkspace-section-mail", open: Act::Open(Section::Mail) });
    let sites = ws.workspace.pages.list.iter().filter(|page| page.mode == PageMode::Proxy && page.vms.contains(&server.id));
    let sites = sites.map(|page| Use { name: page.name.clone(), what: "azworkspace-section-pages", open: Act::Half(ws_half::HalfAct::Show(Thing::Website(page.id.clone()))) });
    let jobs = ws.workspace.program_record(&server.id, Program::Azci).map(|_| Use { name: t("azworkspace-view-runs"), what: "azworkspace-section-runners", open: Act::Ci(crate::ws_ci::CiAct::Server(crate::ws_ci_server::CiServerAct::Runs)) });
    mail.chain(sites).chain(jobs).collect()
}

/// The programs, each with its version and what can be done with it.
fn programs_tab(ws: &Ws, app: &RefAny, server: &Server) -> Vec<Dom> {
    let mut parts = vec![crate::ws_host_programs::card_of(ws, app, server)];
    parts.extend(crate::ws_host_networks::memory_of(ws, app, server));
    // the steps are the mail server's: a server for pages or builds has none
    if !azworkspace_core::fleet::no_mail_install(server) {
        let steps = server.install.steps.iter().map(|(step, status)| step_row(*step, status)).collect();
        parts.push(card("workspace-server-steps", vec![heading(&t("azworkspace-versions-mail")), pieces::column("gap: 4px;", steps)]));
    }
    parts.extend(crate::ws_versions::parts(ws, app, server));
    parts
}

fn keys_tab(ws: &Ws, app: &RefAny, server: &Server) -> Vec<Dom> {
    let mut parts = vec![crate::ws_keys_ui::server_keys(ws, app, server)];
    parts.extend(server.host_key.as_ref().map(|code| card("workspace-server-code", vec![heading(&t("azworkspace-server-code")), pieces::selectable(pieces::address(code.as_str()))])));
    parts
}

/// What was done on it, the newest first.
fn history_tab(server: &Server) -> Vec<Dom> {
    if server.history.is_empty() {
        return vec![muted(&t("azworkspace-activity-none")).with_id("workspace-server-history-none")];
    }
    let level = |went: Went| match went {
        Went::Well => Level::Ok,
        Went::Wrong => Level::Warn,
    };
    server.history.iter().enumerate().map(|(i, done)| line_row(&format!("workspace-server-history-{i}"), level(done.went), &ago(done.at), &ws_look::say(&done.words), Vec::new())).collect()
}

/// One step of the install: done, waiting, or stopped with its reason.
pub(crate) fn step_row(step: StepId, status: &StepStatus) -> Dom {
    let (level, extra) = match status {
        StepStatus::Done(_) => (Level::Ok, String::new()),
        StepStatus::Failed(words) => (Level::Fail, ws_look::say(words)),
        StepStatus::Running => (Level::Warn, t("azworkspace-step-running")),
        StepStatus::Pending => (Level::Warn, t("azworkspace-step-pending")),
    };
    let mut words = vec![plain(&ws_look::say(&step.words()))];
    if !extra.is_empty() {
        words.push(muted(&extra));
    }
    pieces::flex_row(
        "gap: 10px; padding: 3px 4px;",
        vec![
            if matches!(status, StepStatus::Pending) { ws_look::grey_dot() } else { dot(level) },
            pieces::column("flex-grow: 1; min-width: 0px; gap: 2px;", words),
        ],
    )
}

// ---- the sheets ----

/// The title and the content of the sheet of a server, if the open sheet is one.
pub(crate) fn sheet(ws: &Ws, app: &RefAny) -> Option<(&'static str, Dom)> {
    match &ws.sheet {
        Sheet::ChangeServer { .. } => Some(("azworkspace-server-change-title", change_form(ws, app))),
        Sheet::Key => Some(("azworkspace-key-title", key_form(ws, app))),
        Sheet::HostKey { host, key, changed, .. } => Some(("azworkspace-hostkey-title", host_key(app, host, &key.fingerprint, *changed))),
        Sheet::Password { address, password, shown } => Some(("azworkspace-password-title", password_sheet(ws, app, address, password, shown))),
        _ => None,
    }
}

/// Whether the app makes the key of a new server now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum KeyWork {
    #[default]
    Idle,
    Making,
}

/// "Advanced" of the key of a new server: a key of one's own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum KeyMore {
    #[default]
    Shut,
    Open,
}

impl KeyMore {
    pub(crate) const fn other(self) -> KeyMore {
        match self {
            KeyMore::Shut => KeyMore::Open,
            KeyMore::Open => KeyMore::Shut,
        }
    }
}

/// The part of the form about the key. The app made one already: here stands what the provider's page wants to have pasted. A key of one's own
/// is under "Advanced".
pub(crate) fn key_part(ws: &Ws, app: &RefAny) -> Dom {
    let mut rows = Vec::new();
    match (&ws.pending_key, ws.key_work) {
        (Some(key), _) => match &key.public_line {
            Some(line) if key.generated => {
                rows.push(ws_look::heading_help(&t("azworkspace-server-key-share"), &t("azworkspace-server-key-info")));
                rows.extend(crate::ws_sshkeys_ui::public_key(ws, app, line, ""));
                rows.push(crate::ws_sshkeys_ui::paste_help(ws, app, line));
            }
            _ => rows.push(plain(&t_args("azworkspace-server-key-kept", &[("fingerprint", Arg::from(key.fingerprint.as_deref().unwrap_or("")))]))),
        },
        (None, KeyWork::Making) => rows.push(muted(&t("azworkspace-busy-key")).with_id("workspace-key-making")),
        // the keyring did not keep it, or nobody has shown yet that he may have one made
        (None, KeyWork::Idle) => rows.push(controls(vec![button(app, "azworkspace-key-make", "workspace-key-make", Act::MakeKey)])),
    }
    let is_open = ws.key_more == KeyMore::Open;
    rows.push(crate::ws_groups_ui::advanced_toggle(app, "workspace-key-advanced", is_open, 0, Act::KeyMore));
    if is_open {
        let own = button(app, "azworkspace-key-paste", "workspace-key-paste", Act::KeySheet);
        // one that was pasted gives way to one that the app makes
        let made = ws.pending_key.as_ref().filter(|key| !key.generated).map(|_| button(app, "azworkspace-key-make", "workspace-key-other", Act::Ask(Box::new(Act::DropKey))));
        rows.push(controls(made.into_iter().chain([own]).chain(crate::ws_keys_ui::existing_keys(ws, app)).collect()));
    }
    pieces::column("gap: 6px;", rows)
}

/// The form of a server that is in the list.
fn change_form(ws: &Ws, app: &RefAny) -> Dom {
    let mut children: Vec<Dom> = said(ws).into_iter().collect();
    children.extend(address_fields(ws, app));
    children.push(controls(vec![button(app, "azworkspace-cancel", "workspace-sheet-close", Act::CloseSheet), primary(app, "azworkspace-access-save", "workspace-server-save", Act::ChangeServer)]));
    pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", children)
}

/// The name of a server, and where and as whom the app signs in.
fn address_fields(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    vec![
        field(app, Field::ServerName, &ws.drafts.server_name, "azworkspace-server-name", "azworkspace-server-name-placeholder", "workspace-server-name", "gap: 3px;"),
        field(app, Field::ServerHost, &ws.drafts.server_host, "azworkspace-server-host", "azworkspace-server-host-placeholder", "workspace-server-host", "gap: 3px;"),
        controls(vec![
            field(app, Field::ServerUser, &ws.drafts.server_user, "azworkspace-server-user", "azworkspace-server-user-placeholder", "workspace-server-user", "gap: 3px; flex-grow: 1;"),
            field(app, Field::ServerPort, &ws.drafts.server_port, "azworkspace-server-port", "azworkspace-server-port-placeholder", "workspace-server-port", "gap: 3px; width: 90px;"),
        ]),
    ]
}

/// The paste sheet: the user's own private key.
fn key_form(ws: &Ws, app: &RefAny) -> Dom {
    pieces::column(
        "gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;",
        said(ws)
            .into_iter()
            .chain([
                area(app, Field::KeyText, &ws.drafts.key_text, "azworkspace-key-paste-label", "azworkspace-key-paste-placeholder", "workspace-key-text"),
                controls(vec![
                    button(app, "azworkspace-cancel", "workspace-key-cancel", Act::CloseSheet),
                    primary(app, "azworkspace-key-use", "workspace-key-use", Act::UseKey),
                ]),
            ])
            .collect(),
    )
}

/// "Is this your server?": the key it shows, to compare with what the server company shows.
pub(crate) fn host_key(app: &RefAny, host: &str, fingerprint: &str, changed: bool) -> Dom {
    let mut rows = Vec::new();
    if changed {
        rows.push(
            pieces::block("font-weight: bold; color: system:danger;", pieces::text(t_args("azworkspace-hostkey-changed", &[("host", Arg::from(host))]))),
        );
        rows.push(code(fingerprint));
        rows.push(muted(&t("azworkspace-hostkey-set-up-again")));
        rows.push(controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet)]));
    } else {
        rows.push(plain(&t_args("azworkspace-hostkey-ask", &[("host", Arg::from(host))])));
        rows.push(code(fingerprint));
        rows.push(muted(&t("azworkspace-hostkey-note")));
        rows.push(muted(&t("azworkspace-hostkey-where")));
        rows.push(controls(vec![
            primary(app, "azworkspace-hostkey-yes", "workspace-hostkey-yes", Act::ConfirmHostKey),
            button(app, "azworkspace-hostkey-no", "workspace-hostkey-no", Act::RefuseHostKey),
        ]));
    }
    pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows).with_id(s("workspace-hostkey"))
}

/// A password with the button that copies it.
fn password_sheet(ws: &Ws, app: &RefAny, address: &str, password: &str, shown: &PasswordShown) -> Dom {
    let mut rows = vec![plain(&t_args("azworkspace-password-for", &[("address", Arg::from(address))])), code(password)];
    match shown {
        PasswordShown::Once(ended) => {
            rows.push(muted(&t("azworkspace-password-once")));
            rows.extend(ended.as_deref().map(crate::ws_password::ended_lines));
            rows.extend(test_mail_line(ws, address));
        }
        PasswordShown::Kept => {}
    }
    rows.push(controls(vec![
        primary(app, "azworkspace-password-copy", "workspace-password-copy", Act::CopyPassword),
        button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet),
    ]));
    pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows)
}

/// What the test mail to `address` found: a line with its dot, or the sentence that it is on its way.
fn test_mail_line(ws: &Ws, address: &str) -> Option<Dom> {
    let test = ws.mail_test.as_ref().filter(|test| test.address == address)?;
    Some(match &test.check {
        Some(check) => pieces::flex_row("gap: 8px; align-items: center;", vec![dot(check.level), plain(&ws_look::say(&check.words))]).with_id("workspace-test-mail"),
        None => muted(&t("azworkspace-test-mail-running")).with_id("workspace-test-mail"),
    })
}

#[cfg(test)]
#[path = "ws_servers_test.rs"]
mod ws_servers_test;

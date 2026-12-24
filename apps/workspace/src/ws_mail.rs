//! Mail: how the mail of the company stands, the steps to get it working, the people with their
//! mailboxes, and the health lines of the mail server and of the names.
//!
//! The steps and the state are `ws_lines`'s, read from the saved workspace: nothing here asks a
//! server. A step that is not done has a button that goes to the page where it is done.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::{Mailbox, Role},
    checks::Level,
};

use crate::{
    ws::Field,
    ws_actions::Act,
    ws_area::{ways, Fact},
    ws_lines::{self, mail_state, setup_steps, Line, MailState, StepState},
    ws_look::{self, button, card, controls, dot, field, grey_dot, heading, line_row, muted, frame_page, plain, primary},
    ws_nav::{Section, View},
    ws_people::Whose,
    Manager,
};

/// The page of the open view.
pub(crate) fn page(m: &Manager, app: &RefAny, lines: &[Line]) -> Dom {
    match m.ws.view() {
        View::Mail => area(m, app, lines),
        View::Health => health(m, app, lines),
        _ => mailboxes(m, app, lines),
    }
}

/// The words of a role.
pub(crate) fn role_words(role: Role) -> &'static str {
    match role {
        Role::Owner => "azworkspace-role-owner",
        Role::Admin => "azworkspace-role-admin",
        Role::Member => "azworkspace-role-member",
        Role::Guest => "azworkspace-role-guest",
    }
}

/// The colour of the state of the mail: green, amber, red.
fn state_level(state: MailState) -> Level {
    match state {
        MailState::Works => Level::Ok,
        MailState::NotSet | MailState::SettingUp => Level::Warn,
        MailState::Trouble => Level::Fail,
    }
}

/// The card on top: does the mail work, and when it does not, the one thing that explains it with its fix. The rest is in Health.
/// `next`: the main button of the page, when the state asks for one.
fn status_card(m: &Manager, app: &RefAny, lines: &[Line], next: Option<Dom>) -> Dom {
    let state = mail_state(&m.ws.workspace);
    let mut rows = vec![pieces::flex_row(
        "gap: 10px;",
        vec![
            // nothing is wrong with what nobody has set up
            if state == MailState::NotSet { grey_dot() } else { dot(state_level(state)) },
            pieces::block("font-weight: bold; font-size: 16px;", pieces::text(t(state.words()))),
        ],
    )];
    if matches!(state, MailState::SettingUp | MailState::Trouble) {
        if let Some(line) = ws_lines::worst_for_mail(lines) {
            let words = ws_look::say(&line.words);
            let text = if line.source.is_empty() { words } else { format!("{}: {words}", line.source) };
            let mut reason = vec![pieces::block("flex-grow: 1; font-size: 13px;", pieces::text(text)).with_id("workspace-mail-reason")];
            if let Some(label) = line.fix.and_then(ws_lines::fix_label) {
                reason.push(button(app, label, "workspace-mail-reason-fix", Act::Fix(line.id.clone())));
            }
            rows.push(pieces::flex_row("gap: 10px; flex-wrap: wrap;", reason));
        }
    }
    rows.extend(next.map(|button| controls(vec![button])));
    card("workspace-mail-state", rows)
}

/// The page of the area: how the mail stands, what is left of its setup, and the pages under it. Without a mail server there is one sentence
/// and one button.
fn area(m: &Manager, app: &RefAny, lines: &[Line]) -> Dom {
    let ws = &m.ws;
    let state = mail_state(&ws.workspace);
    let next = match state {
        MailState::NotSet => Some(primary(app, "azworkspace-area-mail-start", "workspace-mail-start", Act::Start(crate::ws_guide::Step::Email))),
        // the step that is next has its button in the list
        MailState::SettingUp => None,
        MailState::Works | MailState::Trouble => Some(primary(app, "azworkspace-area-mail-add", "workspace-mail-add", Act::OpenView(Section::Mail, 1))),
    };
    let mut children = vec![status_card(m, app, lines, next)];
    match state {
        MailState::NotSet => return frame_page("workspace-page-mail", children),
        MailState::SettingUp => children.push(steps(m, app)),
        MailState::Works | MailState::Trouble => {}
    }
    let boxes = ws.workspace.people.iter().filter(|person| person.has_mailbox()).count();
    let to_look_at = lines.iter().filter(|line| line.place.is_of_mail() && line.level != Level::Ok).count();
    children.extend(ways(ws, app, lines, Section::Mail, |view| match view {
        View::Mailboxes => Fact::Text(boxes.to_string()),
        View::Health if to_look_at > 0 => Fact::Look(to_look_at.to_string()),
        View::Sync => Fact::Text(t(if crate::ws_sync::linked(ws) { "azworkspace-area-on" } else { "azworkspace-area-off" })),
        _ => Fact::Nothing,
    }));
    frame_page("workspace-page-mail", children)
}

/// The people and their mailboxes, and the card that adds one.
fn mailboxes(m: &Manager, app: &RefAny, lines: &[Line]) -> Dom {
    let ws = &m.ws;
    let mut children = vec![status_card(m, app, lines, None)];
    let with_address: Vec<_> = ws.workspace.people.iter().filter_map(|person| Some((person, person.mail.as_ref()?, person.address()?))).collect();
    if with_address.is_empty() {
        children.push(muted(&t("azworkspace-people-none")));
    }
    for (person, mail, address) in with_address {
        let (level, words) = match &mail.mailbox {
            Mailbox::Yes => (Level::Ok, t("azworkspace-mailbox-yes")),
            Mailbox::No => (Level::Warn, t("azworkspace-mailbox-no")),
            Mailbox::Failed(why) => (Level::Warn, ws_look::say(why)),
        };
        let id = format!("workspace-person-{}", person.id);
        // a mailbox that is not made is made with one press; one that is made can get a new password
        let (label, kind, act) = if person.has_mailbox() {
            ("azworkspace-mailbox-new-password", "password", Act::Password(crate::ws_password::PasswordAct::Ask(address.clone())))
        } else {
            ("azworkspace-mailbox-make", "make", Act::MakeMailbox(address.clone()))
        };
        let end = vec![button(app, label, &format!("{id}-{kind}"), act)];
        children.push(line_row(&id, level, &person.name, &format!("{address} - {} - {words}", t(role_words(person.role))), end));
    }
    let domains = &ws.workspace.domains;
    let mut add = vec![heading(&t("azworkspace-person-add-title"))];
    if domains.is_empty() {
        add.push(muted(&t("azworkspace-person-needs-domain")));
        add.push(controls(vec![button(app, "azworkspace-domain-add-title", "workspace-person-domain-add", Act::Open(Section::Domains))]));
    }
    if domains.len() > 1 {
        let open = crate::ws_actions::person_domain(ws);
        let chips = domains.iter().enumerate().map(|(i, domain)| crate::ws_groups_ui::chip(app, &domain.name, &format!("workspace-person-domain-{i}"), Act::PickPersonDomain(domain.name.clone()), open.as_deref() == Some(domain.name.as_str()))).collect();
        add.push(pieces::flex_row("gap: 8px; flex-wrap: wrap;", chips));
    }
    let whose = crate::ws_people::whose(ws, Whose::SomebodyElse);
    if crate::ws_people::is_unlisted(ws) {
        add.push(crate::ws_people::whose_row(app, whose));
    }
    match whose {
        Whose::Mine => {}
        Whose::SomebodyElse => {
            let more = if ws.team.file.is_some() { "azworkspace-person-then-invite" } else { "azworkspace-person-then-share" };
            add.push(muted(&t(more)).with_id("workspace-person-and-then"));
        }
    }
    add.push(controls(vec![
        field(app, Field::PersonName, &ws.drafts.person_name, "azworkspace-person-name", "azworkspace-person-name-placeholder", "workspace-person-name", "gap: 3px; flex-grow: 1; min-width: 160px;"),
        field(app, Field::PersonLocal, &ws.drafts.person_local, "azworkspace-person-local", "azworkspace-person-local-placeholder", "workspace-person-local", "gap: 3px; flex-grow: 1; min-width: 140px;"),
        if domains.is_empty() { ws_look::idle_button(app, "azworkspace-person-add", "workspace-person-add", Act::AddPerson, "azworkspace-person-needs-domain") } else { primary(app, "azworkspace-person-add", "workspace-person-add", Act::AddPerson) },
    ]));
    children.push(card("workspace-add-person", add));
    frame_page("workspace-page-mailboxes", children)
}

/// Where a step is done.
fn step_act(name: &str) -> Act {
    match name {
        "azworkspace-setup-install" => Act::Open(Section::Servers),
        "azworkspace-setup-names" | "azworkspace-setup-certificate" => Act::Open(Section::Domains),
        _ => Act::OpenView(Section::Mail, 1),
    }
}

/// The steps to mail that works, in the order they are done.
fn steps(m: &Manager, app: &RefAny) -> Dom {
    let mut rows = Vec::new();
    for (i, step) in setup_steps(&m.ws.workspace).iter().enumerate() {
        let mark = match step.state {
            StepState::Done => dot(Level::Ok),
            StepState::Failed => dot(Level::Fail),
            StepState::Next => dot(Level::Warn),
            StepState::Later => grey_dot(),
        };
        let mut row = vec![
            mark,
            pieces::block("flex-grow: 1; font-size: 14px;", pieces::text(t(step.name))),
            muted(&t(match step.state {
                StepState::Done => "azworkspace-step-done",
                StepState::Failed => "azworkspace-step-failed",
                StepState::Next => "azworkspace-step-next",
                StepState::Later => "azworkspace-step-later",
            })),
        ];
        if matches!(step.state, StepState::Next | StepState::Failed) {
            row.push(primary(app, "azworkspace-step-go", &format!("workspace-setup-go-{i}"), step_act(step.name)));
        }
        rows.push(
            pieces::flex_row("gap: 10px; padding: 8px 10px; border: 1px solid rgba(127, 127, 127, 0.3); border-radius: 6px;", row)
                .with_id(format!("workspace-setup-{i}").as_str()),
        );
    }
    pieces::column("gap: 8px;", rows).with_id("workspace-mail-steps")
}

/// Every line of the mail server and of the names.
fn health(m: &Manager, app: &RefAny, lines: &[Line]) -> Dom {
    let mut rows = Vec::new();
    for line in lines.iter().filter(|l| l.place.is_of_mail()) {
        let id = format!("workspace-health-{}", line.id.replace(':', "-"));
        let text = ws_look::say(&line.words);
        let end = line.fix.and_then(ws_lines::fix_label).map(|label| button(app, label, &format!("{id}-fix"), Act::Fix(line.id.clone())));
        rows.push(line_row(&id, line.level, &line.source, &text, end.into_iter().collect()));
    }
    if rows.is_empty() {
        // where no mail is set up, nothing is fine yet
        let state = mail_state(&m.ws.workspace);
        rows.push(match state {
            MailState::NotSet => card("workspace-health-not-set", vec![plain(&t(state.words()))]),
            MailState::SettingUp | MailState::Works | MailState::Trouble => card("workspace-health-fine", vec![plain(&t("azworkspace-overview-nothing"))]),
        });
    }
    let mut children = vec![pieces::column("gap: 8px;", rows)];
    children.extend(on_the_server(m, app));
    frame_page("workspace-page-health", children)
}

/// How long ago a look at a server was, in words.
fn ago(at: u64) -> String {
    crate::ws_domains::ago(at)
}

/// What the look at the install of each server found: one row per step, with what differs and the
/// buttons that go with it. The server is the truth, the saved progress only a hint; nothing is
/// changed without a press.
fn on_the_server(m: &Manager, app: &RefAny) -> Vec<Dom> {
    let ws = &m.ws;
    let mut out = Vec::new();
    for server in ws.workspace.servers.iter().filter(|s| s.host_key.is_some()) {
        let look = ws.drift.iter().find(|l| l.server == server.id);
        let mut head = vec![pieces::block("font-weight: bold; font-size: 15px; flex-grow: 1;", pieces::text(server.name.as_str()))];
        head.push(if ws.running > 0 {
            ws_look::idle_button(app, "azworkspace-drift-action-check-again", &format!("workspace-look-install-{}", server.id), Act::LookInstall(server.id.clone()), "azworkspace-busy")
        } else {
            button(app, "azworkspace-drift-action-check-again", &format!("workspace-look-install-{}", server.id), Act::LookInstall(server.id.clone()))
        });
        let mut rows = vec![pieces::flex_row("gap: 10px;", head)];
        match look {
            None => rows.push(muted(&t("azworkspace-health-not-looked"))),
            Some(look) => {
                rows.push(muted(&t_args("azworkspace-health-looked", &[("ago", Arg::from(ago(look.at)))])));
                if let Some(words) = &look.failed {
                    rows.push(line_row(&format!("workspace-health-failed-{}", server.id), Level::Warn, "", &ws_look::say(words), Vec::new()));
                }
                for (i, row) in look.rows.iter().enumerate() {
                    rows.push(drift_row(app, &server.id, i, row));
                }
            }
        }
        out.push(card(&format!("workspace-health-server-{}", server.id), rows));
    }
    out
}

/// One step of the install as the server shows it.
fn drift_row(app: &RefAny, server: &str, i: usize, row: &azworkspace_core::drift::Row) -> Dom {
    use azworkspace_core::drift::{Action, RowState};
    let (level, state) = match &row.state {
        RowState::Done => (Level::Ok, t("azworkspace-health-state-done")),
        RowState::Kept => (Level::Ok, t("azworkspace-health-state-kept")),
        RowState::Needed => (Level::Warn, t("azworkspace-health-state-needed")),
        RowState::Differs => (Level::Warn, t("azworkspace-health-state-differs")),
        RowState::Unknown(words) => (Level::Warn, ws_look::say(words)),
    };
    let mut lines: Vec<Dom> = row.lines.iter().map(|words| muted(&ws_look::say(words))).collect();
    let buttons: Vec<Dom> = row
        .actions
        .iter()
        .map(|action| {
            let label = crate::ws_look::say(&action.words());
            let id = format!("workspace-drift-{server}-{i}-{action:?}").to_ascii_lowercase();
            let act = match action {
                Action::Apply | Action::PutBack => Act::ApplyStep(server.to_string(), row.step),
                Action::Keep => Act::KeepStep(server.to_string(), row.step),
                Action::CheckAgain => Act::LookInstall(server.to_string()),
            };
            ws_look::button_text(app, &label, &id, act)
        })
        .collect();
    let mut children = vec![
        pieces::flex_row(
            "gap: 10px; align-items: center;",
            vec![dot(level), pieces::block("flex-grow: 1; font-size: 14px;", pieces::text(ws_look::say(&row.title))), muted(&state)],
        ),
    ];
    children.append(&mut lines);
    if !buttons.is_empty() {
        children.push(controls(buttons));
    }
    pieces::column("gap: 4px; padding: 6px 4px;", children).with_id(format!("workspace-drift-{server}-{i}").as_str())
}

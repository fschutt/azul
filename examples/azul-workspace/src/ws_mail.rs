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
use azul_workspace_core::{
    admin_model::{Mailbox, Role},
    checks::Level,
};

use crate::{
    ws::Field,
    ws_actions::Act,
    ws_lines::{self, mail_state, setup_steps, Line, MailState, Place, StepState},
    ws_look::{self, button, card, code, controls, dot, field, grey_dot, heading, line_row, muted, page, plain, primary},
    ws_nav::{Section, View},
    Manager,
};

/// The page of the open view.
pub(crate) fn page(m: &Manager, app: &RefAny, lines: &[Line]) -> Dom {
    match m.ws.view() {
        View::Setup => setup(m, app),
        View::Health => health(app, lines),
        _ => mailboxes(m, app),
    }
}

/// The words of a role.
fn role_words(role: Role) -> &'static str {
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

/// The card on top: does the mail work.
fn status_card(m: &Manager) -> Dom {
    let state = mail_state(&m.ws.workspace);
    card(
        "workspace-mail-state",
        vec![pieces::flex_row(
            "gap: 10px;",
            vec![dot(state_level(state)), pieces::block("font-weight: bold; font-size: 16px;", pieces::text(t(state.words())))],
        )],
    )
}

/// The people and their mailboxes, and the card that adds one.
fn mailboxes(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let mut children = vec![status_card(m)];
    if ws.workspace.people.is_empty() {
        children.push(muted(&t("azworkspace-people-none")));
    }
    for person in &ws.workspace.people {
        let (level, words) = match &person.mailbox {
            Mailbox::Yes => (Level::Ok, t("azworkspace-mailbox-yes")),
            Mailbox::No => (Level::Warn, t("azworkspace-mailbox-no")),
            Mailbox::Failed(why) => (Level::Warn, ws_look::say(why)),
        };
        let id = format!("workspace-person-{}", person.address());
        children.push(line_row(&id, level, &person.name, &format!("{} - {} - {}", person.address(), t(role_words(person.role)), words), Vec::new()));
    }
    let has_domain = !ws.workspace.domains.is_empty();
    children.push(card(
        "workspace-add-person",
        vec![
            heading(&t("azworkspace-person-add-title")),
            muted(&t(if has_domain { "azworkspace-person-add-note" } else { "azworkspace-person-needs-domain" })),
            controls(vec![
                field(app, Field::PersonName, &ws.drafts.person_name, "azworkspace-person-name", "azworkspace-person-name-placeholder", "workspace-person-name", "gap: 3px; flex-grow: 1; min-width: 160px;"),
                field(app, Field::PersonLocal, &ws.drafts.person_local, "azworkspace-person-local", "azworkspace-person-local-placeholder", "workspace-person-local", "gap: 3px; flex-grow: 1; min-width: 140px;"),
                primary(app, "azworkspace-person-add", "workspace-person-add", Act::AddPerson),
            ]),
        ],
    ));
    page("workspace-page-mailboxes", children)
}

/// Where a step is done.
fn step_section(name: &str) -> Section {
    match name {
        "azworkspace-setup-install" => Section::Servers,
        "azworkspace-setup-names" | "azworkspace-setup-certificate" => Section::Domains,
        _ => Section::Mail,
    }
}

/// The steps to mail that works, in the order they are done.
fn setup(m: &Manager, app: &RefAny) -> Dom {
    let mut children = vec![status_card(m)];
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
            let act = Act::Open(step_section(step.name));
            row.push(primary(app, "azworkspace-step-go", &format!("workspace-setup-go-{i}"), act));
        }
        rows.push(
            pieces::flex_row("gap: 10px; padding: 8px 10px; border: 1px solid rgba(127, 127, 127, 0.3); border-radius: 6px;", row)
                .with_id(format!("workspace-setup-{i}").as_str().into()),
        );
    }
    children.push(pieces::column("gap: 8px;", rows));
    children.push(plain(&t("azworkspace-setup-note")));
    page("workspace-page-setup", children)
}

/// Every line of the mail server and of the names.
fn health(app: &RefAny, lines: &[Line]) -> Dom {
    let mut rows = Vec::new();
    for line in lines.iter().filter(|l| !matches!(l.place, Place::Updates)) {
        let id = format!("workspace-health-{}", line.id.replace(':', "-"));
        let text = ws_look::say(&line.words);
        let end = line.fix.and_then(ws_lines::fix_label).map(|label| button(app, label, &format!("{id}-fix"), Act::Fix(line.id.clone())));
        rows.push(line_row(&id, line.level, &line.source, &text, end.into_iter().collect()));
    }
    if rows.is_empty() {
        rows.push(card("workspace-health-fine", vec![plain(&t("azworkspace-overview-nothing")), code(&t("azworkspace-health-note"))]));
    }
    page("workspace-page-health", vec![pieces::column("gap: 8px;", rows)])
}

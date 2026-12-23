//! The People section: the people of the workspace with their role and their groups, what a role
//! may do, and the tables of who may do what. The Groups tab is `ws_groups_ui`'s.
//!
//! A person is added on the Mail page (one person, one mailbox); this page is where the role is
//! changed, the groups of a person are read, and a person is removed with everything it takes.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::{Action, Mailbox, Person, Role, PERMISSIONS},
    checks::Level,
    groups::{permission_rows, Closure, GroupAction, GroupRole},
    words::Words,
};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_groups::{group_name, person_name, GroupSheet, PeopleAct},
    ws_groups_ui::{act, chip, gbutton, icon_in, pill, tag, GREEN, GREY, PICKED, YELLOW},
    ws_look::{self, card, code, controls, dot, frame_page, heading, muted, plain, pressable, primary},
    ws_mail::role_words,
    ws_nav::{Section, View},
    Manager,
};

/// The page of the open view of the People section.
pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    match m.ws.view() {
        View::Groups => crate::ws_groups_ui::page(m, app),
        View::Permissions => permissions(m, app),
        _ => people(m, app),
    }
}

/// The roles, from the highest.
const ROLES: [Role; 4] = [Role::Owner, Role::Admin, Role::Member, Role::Guest];

/// The key of what an action is, in words.
fn action_words(action: Action) -> &'static str {
    match action {
        Action::Read => "azworkspace-people-act-read",
        Action::Write => "azworkspace-people-act-write",
        Action::ManagePeople => "azworkspace-people-act-people",
        Action::ManageServers => "azworkspace-people-act-servers",
        Action::ManageOwners => "azworkspace-people-act-owners",
    }
}

/// The name a role has in an id.
fn role_slug(role: Role) -> &'static str {
    match role {
        Role::Owner => "owner",
        Role::Admin => "admin",
        Role::Member => "member",
        Role::Guest => "guest",
    }
}

/// The pill of a role in the workspace.
fn role_label(role: Role) -> Dom {
    let (background, colour) = match role {
        Role::Owner => ("#22346e", "#ffffff"),
        Role::Admin => ("#3a5aaa", "#ffffff"),
        Role::Member => ("transparent", "inherit"),
        Role::Guest => ("rgba(127, 127, 127, 0.22)", "inherit"),
    };
    pill(&t(role_words(role)), background, colour)
}

// ---- the people ----

/// The person the page shows: the one chosen, else the first.
fn open_person(ws: &Ws) -> Option<String> {
    ws.groups_ui
        .person
        .clone()
        .filter(|a| ws.workspace.person(a).is_some())
        .or_else(|| ws.workspace.people.first().map(Person::address))
}

/// The names of the groups a person was put into, with "everyone" left out.
fn group_names(ws: &Ws, address: &str) -> String {
    let names: Vec<String> = ws
        .workspace
        .groups_of(address, Closure::Direct, ws.today())
        .iter()
        .filter_map(|g| ws.workspace.groups.get(&g.group))
        .map(group_name)
        .collect();
    if names.is_empty() {
        t("azworkspace-people-no-groups")
    } else {
        names.join(", ")
    }
}

fn person_row(ws: &Ws, app: &RefAny, person: &Person, index: usize, selected: bool) -> Dom {
    let address = person.address();
    let (level, mailbox) = match &person.mailbox {
        Mailbox::Yes => (Level::Ok, t("azworkspace-mailbox-yes")),
        Mailbox::No => (Level::Warn, t("azworkspace-mailbox-no")),
        Mailbox::Failed(why) => (Level::Warn, ws_look::say(why)),
    };
    let name = person_name(ws, &address);
    let lines = vec![
        pieces::block("font-weight: bold; font-size: 14px;", pieces::text(name.as_str())),
        pieces::block("font-family: monospace; font-size: 11px; opacity: 0.7; word-break: break-all;", pieces::text(address.as_str())),
    ];
    let mut row = vec![dot(level), pieces::column("gap: 1px; flex-grow: 1; min-width: 160px;", lines), role_label(person.role), muted(&group_names(ws, &address))];
    if ws.phone {
        row.push(muted(&mailbox));
    } else {
        row.push(pieces::block("width: 130px; font-size: 12px; opacity: 0.75;", pieces::text(mailbox)));
    }
    let tint = if selected { PICKED } else { "" };
    let inside = pieces::flex_row(
        &format!("gap: 12px; align-items: center; flex-wrap: wrap; padding: 8px 12px; border: 1px solid rgba(127, 127, 127, 0.3); border-radius: 8px; min-width: 0px; {tint}"),
        row,
    );
    pressable(app, inside, &name, act(PeopleAct::OpenPerson(address))).with_id(format!("workspace-people-row-{index}").as_str())
}

fn people(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let mut children = vec![controls(vec![
        primary(app, "azworkspace-person-add-title", "workspace-people-add", Act::Open(Section::Mail)),
        ws_look::button(app, "azworkspace-access-check", "workspace-access-check", Act::Access(crate::ws_access::AccessAct::Look)),
        ws_look::button(app, "azworkspace-access-sheet-log", "workspace-access-log", Act::Access(crate::ws_access::AccessAct::ShowLog)),
    ])];
    if ws.workspace.people.is_empty() {
        children.push(muted(&t("azworkspace-people-empty")));
    }
    children.push(crate::ws_team_ui::card_of(ws, app));
    children.extend(crate::ws_access_ui::cards(ws, app));
    let open = open_person(ws);
    let rows: Vec<Dom> = ws
        .workspace
        .people
        .iter()
        .enumerate()
        .map(|(i, person)| person_row(ws, app, person, i, !ws.phone && open.as_deref() == Some(person.address().as_str())))
        .collect();
    let list = pieces::column("gap: 6px; flex-grow: 1; min-width: 0px;", rows);
    if ws.phone || open.is_none() {
        children.push(list);
    } else if let Some(address) = open {
        children.push(pieces::flex_row(
            "gap: 14px; align-items: flex-start; min-width: 0px;",
            vec![list, pieces::column("width: 340px; flex-shrink: 0;", vec![person_card(ws, app, &address)])],
        ));
    }
    frame_page("workspace-page-people", children)
}

/// What a person may do more and less with another role, in words.
fn role_change(from: Role, to: Role) -> Vec<String> {
    let list = |wanted: &dyn Fn(Action) -> bool| -> String {
        PERMISSIONS.iter().map(|(action, _)| *action).filter(|action| wanted(*action)).map(|action| t(action_words(action))).collect::<Vec<_>>().join(", ")
    };
    let gains = list(&|a| to.allows(a) && !from.allows(a));
    let loses = list(&|a| from.allows(a) && !to.allows(a));
    let mut out = Vec::new();
    if !gains.is_empty() {
        out.push(t_args("azworkspace-people-role-gains", &[("list", Arg::from(gains))]));
    }
    if !loses.is_empty() {
        out.push(t_args("azworkspace-people-role-loses", &[("list", Arg::from(loses))]));
    }
    if out.is_empty() {
        out.push(t("azworkspace-people-role-same"));
    }
    out
}

/// The question that comes after a role was pressed: asked once, with what changes.
fn role_question(ws: &Ws, app: &RefAny, person: &Person, to: Role) -> Dom {
    let mut rows = vec![pieces::block(
        "font-weight: bold; font-size: 13px;",
        pieces::text(t_args("azworkspace-people-role-ask", &[("name", Arg::from(person_name(ws, &person.address()))), ("role", Arg::from(t(role_words(to))))])),
    )];
    rows.extend(role_change(person.role, to).iter().map(|line| plain(line)));
    rows.push(controls(vec![
        ws_look::button(app, "azworkspace-people-role-cancel", "workspace-person-role-no", act(PeopleAct::CancelRole)),
        primary(app, "azworkspace-people-role-confirm", "workspace-person-role-yes", act(PeopleAct::ConfirmRole)),
    ]));
    card("workspace-person-role-ask", rows)
}

/// One person: the role (changed with a second press), the groups, what the role may do, and the
/// button that removes them.
pub(crate) fn person_card(ws: &Ws, app: &RefAny, address: &str) -> Dom {
    let Some(person) = ws.workspace.person(address) else {
        return card("workspace-person-detail", vec![muted(&t("azworkspace-people-none-open"))]);
    };
    let me = ws.actor_role();
    let may_name = me.is_some_and(|me| me.allows(Action::ManagePeople));
    let mut rows = vec![pieces::block("font-weight: bold; font-size: 18px;", pieces::text(person_name(ws, address))), code(address)];
    rows.push(muted(&t("azworkspace-people-role")));
    let chips: Vec<Dom> = ROLES
        .iter()
        .map(|role| {
            let id = format!("workspace-person-role-{}", role_slug(*role));
            if may_name {
                chip(app, &t(role_words(*role)), &id, act(PeopleAct::AskRole(*role)), person.role == *role)
            } else {
                ws_look::idle_button(app, role_words(*role), &id, act(PeopleAct::AskRole(*role)), "azworkspace-groups-not-allowed")
            }
        })
        .collect();
    rows.push(controls(chips));
    if let Some(to) = ws.groups_ui.role_ask {
        rows.push(role_question(ws, app, person, to));
    }
    rows.extend(crate::ws_team_ui::of_person(ws, app, person));
    rows.push(muted(&t("azworkspace-people-groups")));
    let mut pills = Vec::new();
    for g in ws.workspace.groups_of(address, Closure::Effective, ws.today()) {
        let Some(group) = ws.workspace.groups.get(&g.group) else { continue };
        let mut text = group_name(group);
        if g.role > GroupRole::Member {
            text = format!("{text} ({})", ws_look::say(&g.role.label()));
        }
        pills.push(tag(&text, if g.via.is_none() { GREEN } else { GREY }));
    }
    rows.push(pieces::flex_row("gap: 6px; flex-wrap: wrap;", pills).with_id("workspace-person-groups"));
    rows.push(heading(&t_args("azworkspace-people-may-do", &[("role", Arg::from(t(role_words(person.role))))])));
    for (action, _) in &PERMISSIONS {
        let allowed = person.role.allows(*action);
        let mark = if allowed { icon_in("check", "#2e9e4f") } else { icon_in("close", "#9a9a9a") };
        let text = pieces::block(if allowed { "font-size: 13px;" } else { "font-size: 13px; opacity: 0.55;" }, pieces::text(t(action_words(*action))));
        rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![mark, text]));
    }
    rows.extend(crate::ws_access_ui::holds(ws, app, address));
    let may_remove = ws.allowed(None).contains(&GroupAction::SetMemberRole);
    rows.push(controls(vec![gbutton(
        app,
        "azworkspace-people-remove",
        "workspace-person-remove",
        act(PeopleAct::Sheet(GroupSheet::Offboard { address: address.to_string() })),
        may_remove,
        "azworkspace-groups-not-allowed",
    )]));
    card("workspace-person-detail", rows)
}

// ---- the permissions ----

/// The width of a column of a table of roles.
const CELL: &str = "width: 64px; flex-shrink: 0; align-items: center; justify-content: center;";

fn yes_no(yes: bool) -> Dom {
    let inside = if yes { icon_in("check", "#2e9e4f") } else { pieces::block("opacity: 0.45;", pieces::text("\u{2013}")) };
    pieces::flex_row(&format!("{CELL} display: flex;"), vec![inside])
}

/// A table: the first column names a thing to do, the others are the roles that may do it.
fn table(id: &str, title: &str, columns: &[String], rows: Vec<(String, Vec<bool>)>) -> Dom {
    let mut head = vec![pieces::block("flex-grow: 1; min-width: 0px;", pieces::text(""))];
    for column in columns {
        head.push(pieces::block(&format!("{CELL} font-size: 11px; text-align: center;"), pieces::text(column.as_str())));
    }
    let mut lines = vec![
        pieces::flex_row("gap: 8px; align-items: center;", vec![heading(title), tag(&t("azworkspace-permissions-read-only"), GREY)]),
        pieces::flex_row("gap: 4px; align-items: flex-end;", head),
    ];
    for (i, (label, cells)) in rows.into_iter().enumerate() {
        let mut row = vec![pieces::block("flex-grow: 1; min-width: 0px; font-size: 13px;", pieces::text(label))];
        row.extend(cells.into_iter().map(yes_no));
        lines.push(pieces::flex_row("gap: 4px; align-items: center; padding: 3px 0px; border-top: 1px solid rgba(127, 127, 127, 0.2);", row).with_id(format!("{id}-row-{i}").as_str()));
    }
    card(id, lines)
}

/// The cells of the table of the workspace: one row per action, one cell per role of `ROLES`.
fn workspace_cells() -> Vec<(Action, Vec<bool>)> {
    PERMISSIONS.iter().map(|(action, _)| (*action, ROLES.iter().map(|role| role.allows(*action)).collect())).collect()
}

/// The cells of the table of the groups: one row per action; a member of the group, an admin of
/// it, an owner of it, an admin of the workspace. An empty group can be deleted, so the row of the
/// deleting is shown.
fn group_cells() -> Vec<(Words, Vec<bool>)> {
    permission_rows()
        .into_iter()
        .map(|row| {
            let cells = vec![
                GroupRole::Member >= row.group_role,
                GroupRole::Admin >= row.group_role,
                GroupRole::Owner >= row.group_role,
                Role::Admin >= row.workspace_role,
            ];
            (row.label, cells)
        })
        .collect()
}

fn permissions(m: &Manager, _app: &RefAny) -> Dom {
    let ws = &m.ws;
    let workspace_rows: Vec<(String, Vec<bool>)> = workspace_cells().into_iter().map(|(action, cells)| (t(action_words(action)), cells)).collect();
    let workspace_columns: Vec<String> = ROLES.iter().map(|role| t(role_words(*role))).collect();
    let group_columns = vec![
        ws_look::say(&GroupRole::Member.label()),
        t("azworkspace-permissions-group-admin"),
        t("azworkspace-permissions-group-owner"),
        t("azworkspace-permissions-workspace-admin"),
    ];
    let group_rows: Vec<(String, Vec<bool>)> = group_cells().into_iter().map(|(label, cells)| (ws_look::say(&label), cells)).collect();
    let mut tables = vec![
        table("workspace-permissions-workspace", &t("azworkspace-permissions-workspace"), &workspace_columns, workspace_rows),
        table("workspace-permissions-group", &t("azworkspace-permissions-group"), &group_columns, group_rows),
    ];
    let notes = card(
        "workspace-permissions-notes",
        ["azworkspace-permissions-note-1", "azworkspace-permissions-note-2", "azworkspace-permissions-note-3", "azworkspace-permissions-note-4"].iter().map(|key| plain(&t(key))).collect(),
    );
    let tinted = pieces::column(&format!("background: {YELLOW}; border-radius: 8px;"), vec![notes]);
    let page: Vec<Dom> = if ws.phone {
        tables.push(tinted);
        tables
    } else {
        vec![pieces::flex_row("gap: 14px; align-items: flex-start; min-width: 0px;", vec![
            pieces::column("flex-grow: 1; min-width: 0px;", vec![tables.remove(0)]),
            pieces::column("flex-grow: 1; min-width: 0px; gap: 14px;", vec![tables.remove(0), tinted]),
        ])]
    };
    frame_page("workspace-page-permissions", page)
}

#[cfg(test)]
#[path = "ws_people_test.rs"]
mod ws_people_test;

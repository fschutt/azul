//! The People section: the people of the workspace with their role and their groups, what a role
//! may do, and the tables of who may do what. The Groups tab is `ws_groups_ui`'s.
//!
//! "Add person" is a flow of its own (`ws_invite`): a name, and an invitation. This page is where the role is
//! changed, the groups of a person are read, and a person is removed with everything it takes. A mailbox is
//! something that a person can have, and is given on the Mail page.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::{Action, Mailbox, Person, Role, PERMISSIONS},
    checks::Level,
    groups::{permission_rows, Closure, GroupRole},
    leaving::Leaving,
    words::Words,
};

use crate::{
    ws::{Field, Ws},
    ws_actions::Act,
    ws_groups::{group_name, person_name, removal_refused, role_refused, GroupSheet, PeopleAct},
    ws_groups_ui::{act, chip, icon_in, pill, tag, GREEN, GREY, PICKED},
    ws_look::{self, card, code, controls, dot, frame_page, heading, muted, plain, pressable, primary},
    ws_mail::role_words,
    ws_nav::View,
    ws_team::TeamAct,
    ws_team_ui::{standing, standing_words, Standing},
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

// ---- the one who made the workspace ----

/// Whom a new address is for. Only the one who made the workspace and has no entry among the people is asked: everybody else adds somebody else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Whose {
    Mine,
    SomebodyElse,
}

/// The id of the account that made the workspace, as long as it has no entry among the people: an owner all the same
/// ([`azworkspace_core::admin_model::Workspace::maker`]).
fn unlisted(ws: &Ws) -> Option<String> {
    ws.workspace.maker.as_deref().map(|account| ws.workspace.known_as(account))
}

/// Whether the one who acts is that account: the key of this sign-in, not a name in a file. Never in a shared workspace, where the signed list says who
/// somebody is, and not while it is being shared: the list that comes back names the entries of before.
pub(crate) fn is_unlisted(ws: &Ws) -> bool {
    ws.team.file.is_none() && !ws.team.busy && unlisted(ws).is_some_and(|id| id == ws.actor())
}

/// Whether the one who acts may say "This is me" of this entry, and own the workspace as this person: only the account that made the workspace, and only
/// of an entry that nobody has.
pub(crate) fn may_be_me(ws: &Ws, person: &Person) -> bool {
    is_unlisted(ws) && person.account.is_none() && person.member.is_none()
}

/// Whether this entry has the account that is signed in.
pub(crate) fn is_mine(ws: &Ws, person: &Person) -> bool {
    ws.has_sign_in() && person.account.as_deref().is_some_and(|account| ws.login.signed_in_id() == Some(account))
}

/// Whom the new address of the form is for: what was picked, else `unless`.
pub(crate) fn whose(ws: &Ws, unless: Whose) -> Whose {
    if is_unlisted(ws) {
        ws.drafts.whose.unwrap_or(unless)
    } else {
        Whose::SomebodyElse
    }
}

/// The question whom the new address is for.
pub(crate) fn whose_row(app: &RefAny, picked: Whose) -> Dom {
    let choice = |label: &str, id: &str, whose: Whose| chip(app, &t(label), id, Act::PickWhose(whose), picked == whose);
    pieces::flex_row(
        "gap: 8px; align-items: center; flex-wrap: wrap;",
        vec![muted(&t("azworkspace-person-whose")), choice("azworkspace-person-whose-mine", "workspace-person-whose-mine", Whose::Mine), choice("azworkspace-person-whose-other", "workspace-person-whose-other", Whose::SomebodyElse)],
    )
    .with_id("workspace-person-whose")
}

/// The words for the one who made the workspace: "You", or the account when somebody else looks at it.
fn unlisted_name(ws: &Ws, id: &str) -> String {
    let account = id.strip_prefix(azworkspace_core::admin_model::ACCOUNT).unwrap_or(id);
    if is_unlisted(ws) {
        t("azworkspace-people-you")
    } else {
        crate::ws_accounts::title(&ws.login.accounts, account)
    }
}

fn unlisted_row(ws: &Ws, app: &RefAny, id: &str, selected: bool) -> Dom {
    let name = unlisted_name(ws, id);
    let row = vec![dot(Level::Ok), pieces::block("font-weight: bold; font-size: 14px; flex-grow: 1; min-width: 160px;", pieces::text(name.as_str())), role_label(Role::Owner)];
    pressable(app, row_box(row, selected), &name, act(PeopleAct::OpenPerson(id.to_string()))).with_id("workspace-people-row-maker")
}

/// The card of the one who made the workspace: the owner, and the button that adds their address.
fn unlisted_card(ws: &Ws, app: &RefAny, id: &str) -> Dom {
    let mut rows = vec![pieces::block("font-weight: bold; font-size: 18px;", pieces::text(unlisted_name(ws, id))), muted(&t("azworkspace-people-role")), controls(vec![role_label(Role::Owner)])];
    rows.extend(may_do(Role::Owner));
    if is_unlisted(ws) {
        rows.push(controls(vec![ws_look::button(app, "azworkspace-people-your-address", "workspace-people-your-address", Act::AddMyself)]));
    }
    card("workspace-person-detail", rows)
}

/// "This is me" and "This is not me": who sits here is the entry, or is not. An entry that is theirs says so. In a shared workspace the signed list says
/// who somebody is: there "This is not me" of an owner asks whom the workspace belongs to.
fn me_or_not(ws: &Ws, app: &RefAny, person: &Person) -> Vec<Dom> {
    let button = |label: &str, id: &str, what: PeopleAct| controls(vec![ws_look::button(app, label, id, Act::Ask(Box::new(act(what))))]);
    if is_mine(ws, person) {
        let mut rows = vec![muted(&t("azworkspace-people-you")).with_id("workspace-person-you")];
        if !ws.team.busy && person.role == Role::Owner {
            rows.push(match &ws.team.file {
                None => button("azworkspace-people-not-me", "workspace-person-not-me", PeopleAct::NotMe),
                Some(_) => controls(vec![ws_look::button(app, "azworkspace-people-not-me", "workspace-person-not-me", act(PeopleAct::Sheet(GroupSheet::HandOver)))]),
            });
        }
        rows
    } else if may_be_me(ws, person) {
        vec![button("azworkspace-people-is-me", "workspace-person-is-me", PeopleAct::IsMe(person.id.clone()))]
    } else {
        Vec::new()
    }
}

/// The field that gives somebody an address who has none. Nobody needs one to be in the workspace.
fn give_address(ws: &Ws, app: &RefAny, person: &Person) -> Option<Dom> {
    let may = ws.actor_role().is_some_and(|role| role.allows(Action::ManagePeople));
    (may && person.mail.is_none()).then(|| {
        controls(vec![
            ws_look::field(app, Field::PersonLocal, &ws.drafts.person_local, "azworkspace-address-label", "azworkspace-address-placeholder", "workspace-person-address", "gap: 3px; flex-grow: 1; min-width: 160px;"),
            ws_look::button(app, "azworkspace-address-add", "workspace-person-address-add", Act::GiveAddress(person.id.clone())),
        ])
    })
}

// ---- the people ----

/// The person the page shows: the one chosen, else the one who made the workspace and has no entry, else the first.
pub(crate) fn open_person(ws: &Ws) -> Option<String> {
    let maker = unlisted(ws);
    ws.groups_ui
        .person
        .clone()
        .filter(|id| ws.workspace.person(id).is_some() || maker.as_ref() == Some(id))
        .or(maker)
        .or_else(|| ws.workspace.people.first().map(|person| person.id.clone()))
}

/// The box of a row of the list.
fn row_box(row: Vec<Dom>, selected: bool) -> Dom {
    let tint = if selected { PICKED } else { "" };
    pieces::flex_row(
        &format!("gap: 12px; align-items: center; flex-wrap: wrap; padding: 8px 12px; border: 1px solid rgba(127, 127, 127, 0.3); border-radius: 8px; min-width: 0px; {tint}"),
        row,
    )
}

/// The names of the groups a person was put into, with "everyone" left out.
fn group_names(ws: &Ws, person: &str) -> String {
    let names: Vec<String> = ws
        .workspace
        .groups_of(person, Closure::Direct, ws.today())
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
    // somebody without mail lacks nothing
    let (level, mailbox) = match person.mail.as_ref().map(|mail| &mail.mailbox) {
        None => (Level::Ok, String::new()),
        Some(Mailbox::Yes) => (Level::Ok, t("azworkspace-mailbox-yes")),
        Some(Mailbox::No) => (Level::Warn, t("azworkspace-mailbox-no")),
        Some(Mailbox::Failed(why)) => (Level::Warn, ws_look::say(why)),
    };
    let name = person_name(ws, &person.id);
    let mut lines = vec![pieces::block("font-weight: bold; font-size: 14px;", pieces::text(name.as_str()))];
    lines.extend(person.address().map(pieces::address));
    // who was invited and is not there yet
    match standing(ws, person) {
        now @ (Standing::Waiting { .. } | Standing::Ended | Standing::Arrived) => lines.push(muted(&standing_words(now))),
        Standing::NotInvited | Standing::In { .. } => {}
    }
    let mut row = vec![dot(level), pieces::column("gap: 1px; flex-grow: 1; min-width: 160px;", lines), role_label(person.role), muted(&group_names(ws, &person.id))];
    if ws.phone {
        row.extend((!mailbox.is_empty()).then(|| muted(&mailbox)));
    } else {
        row.push(pieces::block("width: 130px; font-size: 12px; opacity: 0.75;", pieces::text(mailbox)));
    }
    pressable(app, row_box(row, selected), &name, act(PeopleAct::OpenPerson(person.id.clone()))).with_id(format!("workspace-people-row-{index}").as_str())
}

fn people(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let mut children = vec![controls(vec![
        primary(app, "azworkspace-person-add-title", "workspace-people-add", Act::Team(TeamAct::AddPerson)),
        ws_look::button(app, "azworkspace-access-check", "workspace-access-check", Act::Access(crate::ws_access::AccessAct::Look)),
        ws_look::button(app, "azworkspace-access-sheet-log", "workspace-access-log", Act::Access(crate::ws_access::AccessAct::ShowLog)),
    ])];
    let maker = unlisted(ws);
    if ws.workspace.people.is_empty() && maker.is_none() {
        children.push(muted(&t("azworkspace-people-empty")));
    }
    children.push(crate::ws_team_ui::card_of(ws, app));
    children.extend(crate::ws_access_ui::cards(ws, app));
    let open = open_person(ws);
    let is_open = |id: &str| !ws.phone && open.as_deref() == Some(id);
    let mut rows: Vec<Dom> = maker.iter().map(|id| unlisted_row(ws, app, id, is_open(id))).collect();
    rows.extend(ws.workspace.people.iter().enumerate().map(|(i, person)| person_row(ws, app, person, i, is_open(&person.id))));
    let list = pieces::column("gap: 6px; flex-grow: 1; min-width: 0px;", rows);
    if ws.phone || open.is_none() {
        children.push(list);
    } else if let Some(person) = open {
        children.push(pieces::flex_row(
            "gap: 14px; align-items: flex-start; min-width: 0px;",
            vec![list, pieces::column("width: 340px; flex-shrink: 0;", vec![person_card(ws, app, &person)])],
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
        pieces::text(t_args("azworkspace-people-role-ask", &[("name", Arg::from(person_name(ws, &person.id))), ("role", Arg::from(t(role_words(to))))])),
    )];
    rows.extend(role_change(person.role, to).iter().map(|line| plain(line)));
    if to == Role::Owner {
        rows.push(plain(&t("azworkspace-people-role-owner-warn")).with_id("workspace-person-role-warn"));
    }
    rows.push(controls(vec![
        ws_look::button(app, "azworkspace-people-role-cancel", "workspace-person-role-no", act(PeopleAct::CancelRole)),
        primary(app, "azworkspace-people-role-confirm", "workspace-person-role-yes", act(PeopleAct::ConfirmRole)),
    ]));
    card("workspace-person-role-ask", rows)
}

/// One person: the role (changed with a second press), the groups, what the role may do, and the
/// button that removes them.
pub(crate) fn person_card(ws: &Ws, app: &RefAny, id: &str) -> Dom {
    if unlisted(ws).as_deref() == Some(id) {
        return unlisted_card(ws, app, id);
    }
    let Some(person) = ws.workspace.person(id) else {
        return card("workspace-person-detail", vec![muted(&t("azworkspace-people-none-open"))]);
    };
    let id = person.id.as_str();
    let mut rows = vec![pieces::block("font-weight: bold; font-size: 18px;", pieces::text(person_name(ws, id)))];
    rows.extend(person.address().map(|address| code(&address)));
    rows.extend(me_or_not(ws, app, person));
    rows.extend(give_address(ws, app, person));
    rows.push(muted(&t("azworkspace-people-role")));
    // why a button is off stands under the buttons as well: a phone has no pointer that could rest on one
    let mut whys: Vec<String> = Vec::new();
    let mut say_why = |words: &Words| -> Option<String> {
        let words = ws_look::say(words);
        let is_new = !whys.contains(&words);
        whys.push(words.clone());
        is_new.then_some(words)
    };
    let mut lines = Vec::new();
    let chips: Vec<Dom> = ROLES
        .iter()
        .map(|role| {
            let button = format!("workspace-person-role-{}", role_slug(*role));
            let ask = act(PeopleAct::AskRole { person: id.to_string(), role: *role });
            match role_refused(ws, person, *role) {
                None => chip(app, &t(role_words(*role)), &button, ask, person.role == *role),
                Some(why) => {
                    lines.extend(say_why(&why));
                    ws_look::idle_button(app, role_words(*role), &button, ask, &why.key)
                }
            }
        })
        .collect();
    rows.push(controls(chips));
    if !lines.is_empty() {
        rows.push(muted(&lines.join(" ")).with_id("workspace-person-role-why"));
    }
    if let Some((_, to)) = ws.groups_ui.role_ask.as_ref().filter(|(asked, _)| asked == id) {
        rows.push(role_question(ws, app, person, *to));
    }
    rows.extend(crate::ws_team_ui::of_person(ws, app, person));
    rows.push(muted(&t("azworkspace-people-groups")));
    let mut pills = Vec::new();
    for g in ws.workspace.groups_of(id, Closure::Effective, ws.today()) {
        let Some(group) = ws.workspace.groups.get(&g.group) else { continue };
        let mut text = group_name(group);
        if g.role > GroupRole::Member {
            text = format!("{text} ({})", ws_look::say(&g.role.label()));
        }
        pills.push(tag(&text, if g.via.is_none() { GREEN } else { GREY }));
    }
    rows.push(pieces::flex_row("gap: 6px; flex-wrap: wrap;", pills).with_id("workspace-person-groups"));
    rows.extend(may_do(person.role));
    rows.extend(crate::ws_access_ui::holds(ws, app, id));
    let remove = act(PeopleAct::Sheet(GroupSheet::Offboard { person: id.to_string() }));
    match removal_refused(ws, id) {
        None => rows.push(controls(vec![ws_look::button(app, "azworkspace-people-remove", "workspace-person-remove", remove)])),
        Some(why) => {
            rows.push(controls(vec![ws_look::idle_button(app, "azworkspace-people-remove", "workspace-person-remove", remove, &why.key)]));
            rows.extend(say_why(&why).map(|words| muted(&words).with_id("workspace-person-remove-why")));
            // of an owner somebody asks first
            let may_ask = ws.actor_role().is_some_and(|role| role.allows(Action::ManageOwners));
            if may_ask && ws.workspace.leaving(id, &ws.actor(), ws.clock()) == Leaving::NotAsked {
                rows.push(controls(vec![ws_look::button(app, "azworkspace-owner-ask", "workspace-person-ask-to-leave", Act::Ask(Box::new(act(PeopleAct::AskToLeave(id.to_string())))))]));
            }
        }
    }
    card("workspace-person-detail", rows)
}

/// What a role may do and what not.
fn may_do(role: Role) -> Vec<Dom> {
    let mut rows = vec![heading(&t_args("azworkspace-people-may-do", &[("role", Arg::from(t(role_words(role))))]))];
    for (action, _) in &PERMISSIONS {
        let allowed = role.allows(*action);
        let mark = if allowed { icon_in("check", "#2e9e4f") } else { icon_in("close", "#9a9a9a") };
        let text = pieces::block(if allowed { "font-size: 13px;" } else { "font-size: 13px; opacity: 0.55;" }, pieces::text(t(action_words(*action))));
        rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![mark, text]));
    }
    rows
}

// ---- the permissions ----

/// The width of a column of a table of roles.
const CELL: &str = "width: 64px; flex-shrink: 0; align-items: center; justify-content: center;";

fn yes_no(yes: bool) -> Dom {
    let inside = if yes { icon_in("check", "#2e9e4f") } else { pieces::block("opacity: 0.45;", pieces::text("\u{2013}")) };
    pieces::flex_row(&format!("{CELL} display: flex;"), vec![inside])
}

/// A table: the first column names a thing to do, the others are the roles that may do it.
fn table(id: &str, title: Dom, columns: &[String], rows: Vec<(String, Vec<bool>)>) -> Dom {
    let mut head = vec![pieces::block("flex-grow: 1; min-width: 0px;", pieces::text(""))];
    for column in columns {
        head.push(pieces::block(&format!("{CELL} font-size: 11px; text-align: center;"), pieces::text(column.as_str())));
    }
    let mut lines = vec![
        pieces::flex_row("gap: 8px; align-items: center;", vec![title, tag(&t("azworkspace-permissions-read-only"), GREY)]),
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
        table("workspace-permissions-workspace", heading(&t("azworkspace-permissions-workspace")), &workspace_columns, workspace_rows),
        table("workspace-permissions-group", ws_look::heading_help(&t("azworkspace-permissions-group"), &t("azworkspace-permissions-info")), &group_columns, group_rows),
    ];
    let page: Vec<Dom> = if ws.phone {
        tables
    } else {
        vec![pieces::flex_row("gap: 14px; align-items: flex-start; min-width: 0px;", vec![
            pieces::column("flex-grow: 1; min-width: 0px;", vec![tables.remove(0)]),
            pieces::column("flex-grow: 1; min-width: 0px;", vec![tables.remove(0)]),
        ])]
    };
    frame_page("workspace-page-permissions", page)
}

#[cfg(test)]
#[path = "ws_people_test.rs"]
mod ws_people_test;

//! The shared workspace on the People page: where it is shared, who wants in, the codes that are open, the computers of a person; and its sheets.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    account::short_id,
    admin_model::{Action, Person},
    checks::Level,
    team_file::Place,
};

use crate::{
    ws::{Field, Ws},
    ws_actions::{Act, PathKind},
    ws_groups::person_name,
    ws_groups_ui::chip,
    ws_look::{button, card, code, controls, dot, field, heading, idle_button, muted, path_field, plain, primary, say},
    ws_team::{TeamAct, TeamSheet},
};

fn act(act: TeamAct) -> Act {
    Act::Team(act)
}

/// A button that waits while the list is looked at.
fn press(ws: &Ws, app: &RefAny, label: &str, id: &str, what: TeamAct) -> Dom {
    if ws.team.busy {
        idle_button(app, label, id, act(what), "azworkspace-busy-team")
    } else {
        button(app, label, id, act(what))
    }
}

fn place_words(ws: &Ws, place: &Place) -> String {
    match place {
        Place::Folder(path) => path.clone(),
        Place::Drive(id) => ws.team.drives.iter().find(|(drive, _)| drive == id).map_or_else(|| id.clone(), |(_, name)| name.clone()),
    }
}

/// The card on the People page.
pub(crate) fn card_of(ws: &Ws, app: &RefAny) -> Dom {
    let Some(file) = &ws.team.file else {
        let mut buttons = vec![button(app, "azworkspace-team-share", "workspace-team-share", act(TeamAct::OpenShare))];
        if ws.workspace.is_empty() {
            buttons.push(button(app, "azworkspace-team-join", "workspace-team-join", act(TeamAct::OpenJoin)));
        }
        return card("workspace-team", vec![heading(&t("azworkspace-team-title")), plain(&t("azworkspace-team-alone")), controls(buttons)]);
    };
    let mut rows = vec![heading(&t("azworkspace-team-title"))];
    let read = t_args("azworkspace-team-read", &[("place", Arg::from(place_words(ws, &file.place))), ("ago", Arg::from(crate::ws_domains::ago(file.read_at)))]);
    rows.push(pieces::flex_row(
        "gap: 10px; align-items: center; flex-wrap: wrap;",
        vec![dot(if ws.team.problem.is_some() || ws.team.door.words().is_some() { Level::Warn } else { Level::Ok }), pieces::block("flex-grow: 1; font-size: 13px;", pieces::text(read)), press(ws, app, "azworkspace-team-look", "workspace-team-look", TeamAct::Look)],
    ));
    rows.extend(door(ws));
    if ws.team.door.may_stay_shut() && ws.actor_role().is_some_and(|role| role.allows(Action::ManageOwners)) {
        rows.push(controls(vec![button(app, "azworkspace-ask-team-title", "workspace-team-anew", Act::Ask(Box::new(act(TeamAct::StartAnew))))]));
    }
    if let Some(words) = &ws.team.problem {
        rows.push(plain(&say(words)).with_id("workspace-team-problem"));
    }
    if ws.actor_role().is_some_and(|role| role.allows(Action::ManagePeople)) {
        rows.extend(arrivals(ws, app));
        rows.extend(strangers(ws, app));
        rows.extend(open_codes(ws, app));
    }
    card("workspace-team", rows)
}

/// Why the list cannot be read, when the space is there.
fn door(ws: &Ws) -> Option<Dom> {
    ws.team.door.words().map(|words| plain(&say(&words)).with_id("workspace-team-door"))
}

fn arrivals(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let row = |(at, one): (usize, &crate::ws_team_work::Arrival)| {
        let words = t_args("azworkspace-team-wants-in", &[("address", Arg::from(person_name(ws, &one.person))), ("code", Arg::from(short_id(&one.member)))]);
        let let_in = TeamAct::LetIn { address: one.person.clone(), member: one.member.clone() };
        pieces::flex_row("gap: 10px; align-items: center; flex-wrap: wrap;", vec![dot(Level::Warn), pieces::block("flex-grow: 1; font-size: 13px;", pieces::text(words)), press(ws, app, "azworkspace-team-let-in", &format!("workspace-team-let-in-{at}"), let_in)])
    };
    ws.team.arrivals.iter().enumerate().map(row).collect()
}

/// Whom the list does not have: this computer cannot tell whether the list is not whole yet, or whether somebody let them in past it.
fn strangers(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let row = |(at, one): (usize, &crate::ws_team_work::Arrival)| {
        let words = t_args("azworkspace-team-stranger", &[("address", Arg::from(person_name(ws, &one.person)))]);
        let take_out = press(ws, app, "azworkspace-team-remove-computer", &format!("workspace-team-stranger-{at}"), TeamAct::TakeOut(one.member.clone()));
        pieces::flex_row("gap: 10px; align-items: center; flex-wrap: wrap;", vec![dot(Level::Warn), pieces::block("flex-grow: 1; font-size: 13px;", pieces::text(words)), take_out])
    };
    ws.team.strangers.iter().enumerate().map(row).collect()
}

fn open_codes(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let row = |(at, one): (usize, &crate::ws_team_work::OpenCode)| {
        let until = crate::ws_groups::date_words(azworkspace_core::groups::day_of(one.until));
        let words = t_args("azworkspace-team-code-open", &[("address", Arg::from(person_name(ws, &one.person))), ("until", Arg::from(until))]);
        pieces::flex_row("gap: 10px; align-items: center; flex-wrap: wrap;", vec![pieces::block("flex-grow: 1; font-size: 13px;", pieces::text(words)), press(ws, app, "azworkspace-team-withdraw", &format!("workspace-team-withdraw-{at}"), TeamAct::Withdraw(one.id.clone()))])
    };
    ws.team.codes.iter().enumerate().map(row).collect()
}

/// What the card of a person says of the shared workspace: how he comes in, or his computers.
pub(crate) fn of_person(ws: &Ws, app: &RefAny, person: &Person) -> Vec<Dom> {
    let Some(file) = &ws.team.file else { return Vec::new() };
    let Some(member) = &person.member else {
        let mut rows = vec![muted(&t("azworkspace-team-not-in"))];
        if ws.actor_role().is_some_and(|role| role.allows(Action::ManagePeople)) {
            rows.push(controls(vec![press(ws, app, "azworkspace-team-invite", "workspace-person-invite", TeamAct::Invite(person.id.clone()))]));
        }
        return rows;
    };
    let mut rows = vec![muted(&t("azworkspace-team-computers"))];
    if let Some(held) = file.state.entry(azworkspace_core::team::Kind::Person, &person.id) {
        let by = file.state.person_of(&held.added_by).map(|(by, _)| by).filter(|by| !by.is_empty()).map(|by| person_name(ws, &by));
        let since = crate::ws_groups::date_words(azworkspace_core::groups::day_of(held.added_at));
        let words = match by {
            Some(by) => t_args("azworkspace-team-since-by", &[("since", Arg::from(since)), ("by", Arg::from(by))]),
            None => t_args("azworkspace-team-since", &[("since", Arg::from(since))]),
        };
        rows.insert(0, muted(&words));
    }
    let is_me = *member == file.member;
    let may = is_me || ws.actor_role().is_some_and(|role| role.allows(Action::ManagePeople));
    let own: Vec<&crate::ws_team_work::Computer> = ws.team.computers.iter().filter(|computer| computer.person == person.id).collect();
    for (at, computer) in own.iter().enumerate() {
        let label = if computer.own { t("azworkspace-team-this-computer") } else { short_id(&computer.id) };
        let mut row = vec![pieces::block("flex-grow: 1; font-size: 13px;", pieces::text(label)), muted(&crate::ws_domains::ago(computer.joined))];
        // the only one stays: nobody could come back as this person
        if may && own.len() > 1 {
            row.push(press(ws, app, "azworkspace-team-remove-computer", &format!("workspace-computer-remove-{at}"), TeamAct::RemoveComputer(computer.id.clone())));
        }
        rows.push(pieces::flex_row("gap: 8px; align-items: center;", row));
    }
    if is_me {
        rows.push(controls(vec![press(ws, app, "azworkspace-team-add-computer", "workspace-computer-add", TeamAct::AddComputer)]));
    }
    rows
}

/// What somebody sees who joined and is not let in yet, or who was taken out. `None` for everybody else.
pub(crate) fn outside(ws: &Ws, app: &RefAny) -> Option<Vec<Dom>> {
    if ws.team.file.is_none() || ws.team_me().is_some() {
        return None;
    }
    let mut rows = vec![plain(&say(&ws.stranger_words())).with_id("workspace-team-outside")];
    if !ws.is_of_the_team() {
        return Some(rows);
    }
    rows.extend(door(ws));
    if let Some(words) = &ws.team.problem {
        rows.push(plain(&say(words)).with_id("workspace-team-problem"));
    }
    rows.push(press(ws, app, "azworkspace-team-look", "workspace-team-look", TeamAct::Look));
    Some(rows)
}

/// Where the workspace is: a folder, or one of the drives of AzDrive.
fn place(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let mut rows = Vec::new();
    if !ws.team.drives.is_empty() {
        let mut chips = vec![chip(app, &t("azworkspace-team-in-folder"), "workspace-team-in-folder", act(TeamAct::PickDrive(None)), ws.team.drive.is_none())];
        chips.extend(ws.team.drives.iter().enumerate().map(|(at, (id, name))| chip(app, name, &format!("workspace-team-drive-{at}"), act(TeamAct::PickDrive(Some(id.clone()))), ws.team.drive.as_deref() == Some(id.as_str()))));
        rows.push(pieces::flex_row("gap: 8px; flex-wrap: wrap;", chips));
    }
    if ws.team.drive.is_none() {
        rows.push(path_field(app, Field::TeamFolder, &ws.drafts.team_folder, "azworkspace-team-folder", "azworkspace-team-folder-placeholder", "workspace-team-folder", PathKind::Folder));
    }
    rows
}

/// The title (a key) and the content of a sheet.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: TeamSheet) -> (&'static str, Dom) {
    let mut rows = Vec::new();
    let problem = ws.team.problem.as_ref().map(|words| pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&say(words))]).with_id("workspace-team-problem"));
    let go = |label: &str, id: &str, what: TeamAct| if ws.team.busy { idle_button(app, label, id, act(what), "azworkspace-busy-team") } else { primary(app, label, id, act(what)) };
    let title = match sheet {
        TeamSheet::Share => {
            rows.push(plain(&t("azworkspace-team-share-what")));
            // the list says who may say the rest: the owner stands in it first
            if crate::ws_people::is_unlisted(ws) {
                rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&t("azworkspace-team-yourself-first"))]).with_id("workspace-team-yourself-first"));
                rows.push(controls(vec![primary(app, "azworkspace-people-your-address", "workspace-team-your-address", Act::AddMyself)]));
            } else {
                rows.push(plain(&t_args("azworkspace-team-share-as", &[("name", Arg::from(crate::ws_groups::person_name(ws, &ws.actor())))])).with_id("workspace-team-share-as"));
                rows.extend(place(ws, app));
                rows.extend(problem);
                rows.push(controls(vec![go("azworkspace-team-share", "workspace-team-share-go", TeamAct::Share)]));
            }
            "azworkspace-team-share"
        }
        TeamSheet::Join => {
            rows.push(field(app, Field::TeamCode, &ws.drafts.team_code, "azworkspace-team-code", "azworkspace-team-code-placeholder", "workspace-team-code", "gap: 3px; align-items: stretch;"));
            rows.extend(place(ws, app));
            rows.extend(problem);
            rows.push(controls(vec![go("azworkspace-team-join", "workspace-team-join-go", TeamAct::Join)]));
            "azworkspace-team-join"
        }
        TeamSheet::Code => {
            if let Some((person, text)) = &ws.team.code {
                let words = if person.is_empty() { t("azworkspace-team-code-own") } else { t_args("azworkspace-team-code-for", &[("address", Arg::from(person_name(ws, person)))]) };
                rows.push(plain(&words));
                if let Some(file) = &ws.team.file {
                    rows.push(muted(&t_args("azworkspace-team-code-place", &[("place", Arg::from(place_words(ws, &file.place)))])));
                }
                rows.push(code(text).with_id("workspace-team-code-shown"));
                rows.push(controls(vec![primary(app, "azworkspace-copy", "workspace-team-code-copy", act(TeamAct::CopyCode))]));
            }
            "azworkspace-team-code"
        }
    };
    (title, pieces::column("gap: 12px;", rows))
}

#[cfg(test)]
#[path = "ws_team_ui_test.rs"]
mod ws_team_ui_test;

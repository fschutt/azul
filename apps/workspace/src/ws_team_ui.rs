//! The shared workspace on the People page: where it is shared, who wants in, the codes that are open, the computers of a person; and its sheets.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    account::short_id,
    admin_model::{Action, Person, Role},
    checks::Level,
    team_file::Place,
};

use crate::{
    ws::{Field, Ws},
    ws_actions::{Act, PathKind},
    ws_groups::person_name,
    ws_groups_ui::chip,
    ws_look::{button, card, controls, danger, dot, heading, idle_button, muted, path_field, plain, primary, say},
    ws_team::{TeamAct, TeamSheet, Whose},
    ws_team_work::Leaves,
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
            buttons.push(button(app, "azworkspace-guide-join", "workspace-team-join", act(TeamAct::OpenJoin)));
        }
        return card("workspace-team", vec![heading(&t("azworkspace-team-title")), plain(&t("azworkspace-team-alone")), controls(buttons)]);
    };
    let mut rows = vec![heading(&t("azworkspace-team-title"))];
    let read = t_args("azworkspace-team-read", &[("place", Arg::from(place_words(ws, &file.place))), ("ago", Arg::from(crate::ws_domains::ago(file.read_at)))]);
    rows.push(pieces::flex_row(
        "gap: 10px; align-items: center; flex-wrap: wrap;",
        vec![dot(if ws.team.problem.is_some() || door_words(ws).is_some() { Level::Warn } else { Level::Ok }), pieces::block("flex-grow: 1; font-size: 13px;", pieces::text(read)), press(ws, app, "azworkspace-team-look", "workspace-team-look", TeamAct::Look)],
    ));
    rows.extend(door(ws));
    if ws.team.door.may_stay_shut() && ws.actor_role().is_some_and(|role| role.allows(Action::ManageOwners)) {
        rows.push(controls(vec![button(app, "azworkspace-ask-team-title", "workspace-team-anew", Act::Ask(Box::new(act(TeamAct::StartAnew))))]));
    }
    if let Some(words) = &ws.team.problem {
        rows.push(plain(&say(words)).with_id("workspace-team-problem"));
    }
    rows.extend(owners_who_go(ws, app));
    if ws.actor_role().is_some_and(|role| role.allows(Action::ManagePeople)) {
        rows.extend(tried(ws, app));
        rows.extend(arrivals(ws, app));
        rows.extend(came(ws, app));
        rows.extend(strangers(ws, app));
        rows.extend(open_codes(ws, app));
    }
    card("workspace-team", rows)
}

fn door_words(ws: &Ws) -> Option<azworkspace_core::words::Words> {
    ws.team.door.words(&|person| person_name(ws, person))
}

/// Why the list cannot be read, when the space is there.
fn door(ws: &Ws) -> Option<Dom> {
    door_words(ws).map(|words| plain(&say(&words)).with_id("workspace-team-door"))
}

/// A row of the card: a mark, a sentence, and what can be done about it.
fn row(id: &str, level: Level, words: String, buttons: Vec<Dom>) -> Dom {
    let mut cells = vec![dot(level), pieces::block("flex-grow: 1; font-size: 13px; min-width: 180px;", pieces::text(words))];
    cells.extend(buttons);
    pieces::flex_row("gap: 10px; align-items: center; flex-wrap: wrap;", cells).with_id(id)
}

/// The owners whom another owner wants out: from when on it can be done, and the way to say no.
fn owners_who_go(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let (me, now) = (ws.actor(), ws.clock());
    let may = ws.actor_role().is_some_and(|role| role.allows(Action::ManageOwners));
    let asked = ws.workspace.people.iter().filter_map(|person| Some((person, person.leaves_at?)));
    let one = |(at, (person, from)): (usize, (&Person, u64))| {
        let hours = crate::ws_groups::hours_until(from, now);
        let key = match (person.id == me, hours) {
            (true, 0) => "azworkspace-owner-you-go",
            (true, _) => "azworkspace-owner-you-go-in",
            (false, 0) => "azworkspace-owner-goes",
            (false, _) => "azworkspace-owner-goes-in",
        };
        let words = t_args(key, &[("name", Arg::from(person_name(ws, &person.id))), ("hours", Arg::from(hours))]);
        let label = if person.id == me { "azworkspace-owner-i-stay" } else { "azworkspace-owner-stay" };
        let stay = || button(app, label, &format!("workspace-owner-stay-{at}"), Act::People(crate::ws_groups::PeopleAct::LetStay(person.id.clone())));
        row(&format!("workspace-owner-goes-{at}"), Level::Warn, words, may.then(stay).into_iter().collect())
    };
    asked.enumerate().map(one).collect()
}

/// Who came with an invitation and is not let in without a press ([`crate::ws_team_work::Vouched`]).
pub(crate) fn arrivals(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let one = |(at, one): (usize, &crate::ws_team_work::Newcomer)| {
        // this press is what stands before an administrator: it says as what they come
        let role = ws.workspace.person(&one.person).map_or(Role::Member, |person| person.role);
        let words = t_args("azworkspace-team-wants-in", &[("name", Arg::from(person_name(ws, &one.person))), ("role", Arg::from(t(crate::ws_mail::role_words(role)))), ("code", Arg::from(short_id(&one.member)))]);
        let let_in = TeamAct::LetIn { person: one.person.clone(), member: one.member.clone() };
        row(&format!("workspace-team-arrival-{at}"), Level::Warn, words, vec![press(ws, app, "azworkspace-team-let-in", &format!("workspace-team-let-in-{at}"), let_in)])
    };
    ws.team.arrivals.iter().enumerate().map(one).collect()
}

/// How long the card shows who came in.
const NEW_FOR_SECS: u64 = 7 * 86_400;

fn remove(app: &RefAny, id: &str, person: &str) -> Dom {
    let sheet = crate::ws_groups::GroupSheet::Offboard { person: person.to_string() };
    button(app, "azworkspace-people-remove", id, Act::People(crate::ws_groups::PeopleAct::Sheet(sheet)))
}

/// Who came in lately, with the way to take them out again: an invitation lets its bearer in, and whoever sent it sees who that was.
fn came(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let now = crate::ws_actions::now();
    let is_other = |person: &&Person| ws.team.file.as_ref().is_some_and(|file| person.member.as_deref() != Some(file.member.as_str()));
    let since = |person: &Person| match standing(ws, person) {
        Standing::In { since: Some(since) } if now.saturating_sub(since) < NEW_FOR_SECS => Some(since),
        Standing::In { .. } | Standing::NotInvited | Standing::Waiting { .. } | Standing::Ended | Standing::Arrived => None,
    };
    let new = ws.workspace.people.iter().filter(is_other).filter_map(|person| Some((person, since(person)?)));
    let one = |(at, (person, since)): (usize, (&Person, u64))| {
        let words = t_args("azworkspace-team-came", &[("name", Arg::from(person_name(ws, &person.id))), ("ago", Arg::from(crate::ws_domains::ago(since)))]);
        row(&format!("workspace-team-came-{at}"), Level::Ok, words, vec![remove(app, &format!("workspace-team-came-remove-{at}"), &person.id)])
    };
    new.enumerate().map(one).collect()
}

/// The invitations that were used a second time: somebody else may have had them.
fn tried(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let one = |(at, one): (usize, &crate::ws_team_work::Tried)| {
        let words = t_args("azworkspace-team-tried", &[("name", Arg::from(person_name(ws, &one.person))), ("ago", Arg::from(crate::ws_domains::ago(one.at)))]);
        let mut buttons = vec![press(ws, app, "azworkspace-team-tried-read", &format!("workspace-team-tried-read-{at}"), TeamAct::ForgetTried(one.id.clone()))];
        if one.person != ws.actor() && ws.workspace.person(&one.person).is_some() {
            buttons.push(remove(app, &format!("workspace-team-tried-remove-{at}"), &one.person));
        }
        row(&format!("workspace-team-tried-{at}"), Level::Warn, words, buttons)
    };
    ws.team.tried.iter().enumerate().map(one).collect()
}

/// How a person stands to the shared workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Standing {
    NotInvited,
    /// Invited, and not there yet.
    Waiting { until: u64 },
    /// The last invitation ended by itself.
    Ended,
    /// There, and somebody has to let them in.
    Arrived,
    /// With the day of the first computer that they have in it, when it is known.
    In { since: Option<u64> },
}

pub(crate) fn standing(ws: &Ws, person: &Person) -> Standing {
    let id = person.id.as_str();
    if person.member.is_some() {
        Standing::In { since: ws.team.computers.iter().filter(|computer| computer.person == id).map(|computer| computer.joined).min() }
    } else if ws.team.arrivals.iter().any(|one| one.person == id) {
        Standing::Arrived
    } else if let Some(code) = ws.team.codes.iter().find(|code| code.person == id) {
        Standing::Waiting { until: code.until }
    } else if ws.team.ran_out.iter().any(|one| one == id) {
        Standing::Ended
    } else {
        Standing::NotInvited
    }
}

/// The words for it.
pub(crate) fn standing_words(standing: Standing) -> String {
    match standing {
        Standing::NotInvited => t("azworkspace-team-not-in"),
        Standing::Waiting { until } => t_args("azworkspace-standing-waits", &[("until", Arg::from(crate::ws_groups::date_words(azworkspace_core::groups::day_of(until))))]),
        Standing::Ended => t("azworkspace-standing-ended"),
        Standing::Arrived => t("azworkspace-standing-arrived"),
        Standing::In { .. } => t("azworkspace-standing-in"),
    }
}

/// How somebody who is not in stands, and the buttons of the invitation.
fn invitation_of(ws: &Ws, app: &RefAny, person: &Person) -> Vec<Dom> {
    let standing = standing(ws, person);
    let mut rows = vec![muted(&standing_words(standing)).with_id("workspace-person-standing")];
    if !ws.actor_role().is_some_and(|role| role.allows(Action::ManagePeople)) {
        return rows;
    }
    let invite = |label: &str| press(ws, app, label, "workspace-person-invite", TeamAct::Invite(person.id.clone()));
    let mut buttons = Vec::new();
    match standing {
        Standing::NotInvited => buttons.push(invite("azworkspace-team-invite")),
        Standing::Ended => buttons.push(invite("azworkspace-team-invite-again")),
        Standing::Waiting { .. } => {
            buttons.push(invite("azworkspace-team-invite-again"));
            let open = ws.team.codes.iter().find(|code| code.person == person.id);
            buttons.extend(open.map(|code| press(ws, app, "azworkspace-team-withdraw", "workspace-person-withdraw", TeamAct::Withdraw(code.id.clone()))));
        }
        // the card above the list has the button
        Standing::Arrived | Standing::In { .. } => {}
    }
    if !buttons.is_empty() {
        rows.push(controls(buttons));
    }
    rows
}

/// What somebody is called whom the list does not have: the name of before, else the letters that their screen shows.
fn stranger_name(ws: &Ws, one: &crate::ws_team_work::Arrival) -> String {
    let name = person_name(ws, &one.person);
    if name == one.person { short_id(&one.member) } else { name }
}

/// Whom the list does not have: this computer cannot tell whether the list is not whole yet, or whether somebody let them in past it.
fn strangers(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let row = |(at, one): (usize, &crate::ws_team_work::Arrival)| {
        let words = t_args("azworkspace-team-stranger", &[("name", Arg::from(stranger_name(ws, one)))]);
        let take_out = press(ws, app, "azworkspace-team-remove-computer", &format!("workspace-team-stranger-{at}"), TeamAct::TakeOut(one.member.clone()));
        pieces::flex_row("gap: 10px; align-items: center; flex-wrap: wrap;", vec![dot(Level::Warn), pieces::block("flex-grow: 1; font-size: 13px;", pieces::text(words)), take_out])
    };
    ws.team.strangers.iter().enumerate().map(row).collect()
}

fn open_codes(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let row = |(at, one): (usize, &crate::ws_team_work::OpenCode)| {
        let until = crate::ws_groups::date_words(azworkspace_core::groups::day_of(one.until));
        let words = t_args("azworkspace-team-code-open", &[("name", Arg::from(person_name(ws, &one.person))), ("until", Arg::from(until))]);
        pieces::flex_row("gap: 10px; align-items: center; flex-wrap: wrap;", vec![pieces::block("flex-grow: 1; font-size: 13px;", pieces::text(words)), press(ws, app, "azworkspace-team-withdraw", &format!("workspace-team-withdraw-{at}"), TeamAct::Withdraw(one.id.clone()))])
    };
    ws.team.codes.iter().enumerate().map(row).collect()
}

/// What the card of a person says of the shared workspace: how he comes in, or his computers.
pub(crate) fn of_person(ws: &Ws, app: &RefAny, person: &Person) -> Vec<Dom> {
    let (Some(file), Some(member)) = (&ws.team.file, &person.member) else {
        // whoever is here is here
        return if crate::ws_people::is_mine(ws, person) { Vec::new() } else { invitation_of(ws, app, person) };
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
            row.push(press(ws, app, "azworkspace-team-remove-computer", &format!("workspace-computer-remove-{at}"), TeamAct::AskRemoveComputer(computer.id.clone())));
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
    rows.push(if crate::ws_team::is_out(ws) {
        press(ws, app, "azworkspace-guide-join", "workspace-team-join-again", TeamAct::JoinAgain)
    } else {
        press(ws, app, "azworkspace-team-look", "workspace-team-look", TeamAct::Look)
    });
    Some(rows)
}

/// Where the workspace is: a folder, or one of the drives of AzDrive.
pub(crate) fn place(ws: &Ws, app: &RefAny) -> Vec<Dom> {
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

/// Before a computer goes out: which links end with it, and the buttons. Only the person of the computer can keep them, on another one.
fn leaving(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let Some((computer, whose)) = ws.team.leaving.as_deref().and_then(|device| crate::ws_team::whose(ws, device)) else {
        // somebody else took it out meanwhile
        return vec![plain(&t("azworkspace-team-leaving-gone")).with_id("workspace-team-leaving-gone")];
    };
    let name = person_name(ws, &computer.person);
    let since = crate::ws_groups::date_words(azworkspace_core::groups::day_of(computer.joined));
    let which = t_args("azworkspace-team-leaving", &[("id", Arg::from(short_id(&computer.id))), ("name", Arg::from(name.clone())), ("since", Arg::from(since))]);
    let remove = |label: &str, id: &str, leaves: Leaves| {
        let what = act(TeamAct::RemoveComputer { device: computer.id.clone(), leaves });
        if ws.team.busy {
            return idle_button(app, label, id, what, "azworkspace-busy-team");
        }
        match leaves {
            Leaves::Replaced => primary(app, label, id, what),
            Leaves::Lost => danger(app, label, id, what),
        }
    };
    let ends = || remove("azworkspace-team-leaving-end", "workspace-team-leaving-end", Leaves::Lost);
    let part = |words: String, id: &'static str, button: Dom| pieces::column("gap: 6px; min-width: 0px;", vec![plain(&words), controls(vec![button])]).with_id(id);
    let mut rows = vec![muted(&which).with_id("workspace-team-leaving")];
    match whose {
        Whose::OwnOther => {
            let keeps = remove("azworkspace-team-leaving-keep", "workspace-team-leaving-keep", Leaves::Replaced);
            rows.push(part(t("azworkspace-team-leaving-replaced"), "workspace-team-leaving-replaced", keeps));
            rows.push(part(t("azworkspace-team-leaving-lost"), "workspace-team-leaving-lost", ends()));
        }
        Whose::This => rows.push(part(t("azworkspace-team-leaving-this"), "workspace-team-leaving-this", ends())),
        Whose::SomebodyElses => rows.push(part(t_args("azworkspace-team-leaving-others", &[("name", Arg::from(name))]), "workspace-team-leaving-others", ends())),
    }
    rows.push(muted(&t("azworkspace-team-leaving-views")).with_id("workspace-team-leaving-views"));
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
            let as_whom = || plain(&t_args("azworkspace-team-share-as", &[("name", Arg::from(person_name(ws, &ws.actor())))])).with_id("workspace-team-share-as");
            rows.push(crate::ws_invite::own_name(ws, app).unwrap_or_else(as_whom));
            rows.extend(place(ws, app));
            rows.extend(problem);
            rows.push(controls(vec![go("azworkspace-team-share", "workspace-team-share-go", TeamAct::Share)]));
            "azworkspace-team-share"
        }
        TeamSheet::Code => {
            if let Some(made) = &ws.team.code {
                rows.push(plain(&t("azworkspace-team-code-own")));
                rows.extend(crate::ws_invite::code_rows(ws, app, made));
            }
            "azworkspace-team-code"
        }
        TeamSheet::Computer => {
            rows.extend(leaving(ws, app));
            "azworkspace-team-leaving-title"
        }
    };
    (title, pieces::column("gap: 12px;", rows))
}

#[cfg(test)]
#[path = "ws_team_ui_test.rs"]
mod ws_team_ui_test;

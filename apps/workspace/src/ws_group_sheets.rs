//! The sheets of the People section: one group or one person (a phone's page for it), the forms
//! that put a person into a group, make or rename a group, move a group, set its rules, and the
//! list of what removing a person takes with it, and the question before an empty group is deleted.
//!
//! One content for both forms: a phone draws it as a bottom sheet, a desktop as a dialog. Each
//! form stops at the model's answer: a refusal is shown inside the sheet, in the words the model
//! gives.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::Role,
    group_policy::{Policy, POLICY_FIELDS},
    groups::{Group, GroupAction, GroupKind, GroupRole, GroupState},
    words::Words,
};

use crate::{
    ws::{Field, Ws},
    ws_actions::Act,
    ws_groups::{self, group_name, person_name, GroupSheet, PeopleAct},
    ws_groups_ui::{self, act, chip, held_back, rules_table, tag, PICKED, YELLOW},
    ws_look::{self, button, controls, danger, field, heading, muted, plain, pressable, primary},
};

/// How many people of a long list the add sheet shows at once.
const SHOWN: usize = 12;

/// What the state op calls a sheet.
pub(crate) fn name(sheet: &GroupSheet) -> &'static str {
    match sheet {
        GroupSheet::Detail { .. } => "group",
        GroupSheet::Person { .. } => "person",
        GroupSheet::Add { .. } => "group-add",
        GroupSheet::New { rename: None, .. } => "group-new",
        GroupSheet::New { rename: Some(_), .. } => "group-rename",
        GroupSheet::Move { .. } => "group-move",
        GroupSheet::Rules { edit: false, .. } => "group-rules",
        GroupSheet::Rules { edit: true, .. } => "group-rules-edit",
        GroupSheet::Offboard { .. } => "offboard",
        GroupSheet::Delete { .. } => "group-delete",
        GroupSheet::Import => "groups-import",
        GroupSheet::Access { .. } => "access",
        GroupSheet::Change => "access-change",
        GroupSheet::Owner { .. } => "access-owner",
        GroupSheet::Lost { .. } => "access-lost",
        GroupSheet::Places { .. } => "access-places",
        GroupSheet::HandOver => "hand-over",
        GroupSheet::Log => "access-log",
    }
}

/// The title (a key) and the content of a sheet.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &GroupSheet) -> (&'static str, Dom) {
    let (title, rows) = match sheet {
        GroupSheet::Detail { group } => ("azworkspace-groups-sheet-group", detail(ws, app, group)),
        GroupSheet::Person { person } => ("azworkspace-groups-sheet-person", one_person(ws, app, person)),
        GroupSheet::Add { group } => ("azworkspace-groups-sheet-add", add(ws, app, group)),
        GroupSheet::New { parent, rename } => (
            if rename.is_some() { "azworkspace-groups-sheet-rename" } else { "azworkspace-groups-sheet-new" },
            new_or_rename(ws, app, parent.as_deref(), rename.as_deref()),
        ),
        GroupSheet::Move { group } => ("azworkspace-groups-sheet-move", move_to(ws, app, group)),
        GroupSheet::Rules { group, edit } => ("azworkspace-groups-sheet-rules", rules(ws, app, group, *edit)),
        GroupSheet::Offboard { person } => ("azworkspace-groups-sheet-offboard", crate::ws_access_ui::offboard(ws, app, person)),
        GroupSheet::Delete { group } => ("azworkspace-groups-sheet-delete", delete(ws, app, group)),
        GroupSheet::Import => ("azworkspace-groups-sheet-import", import(ws, app)),
        GroupSheet::Access { job } => ("azworkspace-access-sheet", crate::ws_access_ui::job(ws, app, job)),
        GroupSheet::Change => ("azworkspace-access-sheet-change", crate::ws_access_ui::change(ws, app)),
        GroupSheet::Owner { place, item } => ("azworkspace-access-sheet-owner", crate::ws_access_ui::owner(ws, app, place, item)),
        GroupSheet::Lost { person, device } => ("azworkspace-access-sheet-lost", crate::ws_access_ui::lost(ws, app, person, device)),
        GroupSheet::Places { group } => ("azworkspace-access-sheet-places", crate::ws_access_ui::places_of_group(ws, app, group)),
        GroupSheet::HandOver => ("azworkspace-groups-sheet-hand-over", hand_over(ws, app)),
        GroupSheet::Log => ("azworkspace-access-sheet-log", crate::ws_access_ui::log(ws, app)),
    };
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

/// What the model said last, inside the sheet.
pub(crate) fn said(ws: &Ws) -> Option<Dom> {
    said_words(ws.notice.as_ref())
}

/// The id of the words that a sheet says itself.
pub(crate) const SAID: &str = "workspace-sheet-notice";

/// The same for words a screen was handed.
pub(crate) fn said_words(notice: Option<&Words>) -> Option<Dom> {
    notice.map(|words| {
        pieces::block("font-size: 13px; padding: 6px 10px; border-radius: 6px; background: rgba(217, 164, 0, 0.22);", pieces::text(ws_look::say(words))).with_id(SAID)
    })
}

/// "Cancel" and the button that does it. A phone's "Cancel" goes back to the group.
fn foot(app: &RefAny, back: Option<&str>, label: &str, id: &str, go: Act) -> Dom {
    let cancel = button(app, "azworkspace-groups-cancel", "workspace-sheet-cancel", act(PeopleAct::Back(back.map(str::to_string))));
    controls(vec![cancel, primary(app, label, id, go)])
}

/// The name of a group, or what stands for one that is gone.
fn name_of(ws: &Ws, id: &str) -> String {
    ws.workspace.groups.get(id).map_or_else(|| id.to_string(), group_name)
}

// ---- the right owner ----

/// To whom a workspace belongs that was shared under the wrong name.
fn hand_over(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let me = ws.actor();
    let mut rows: Vec<Dom> = said(ws).into_iter().collect();
    rows.push(plain(&t_args("azworkspace-hand-over-what", &[("name", Arg::from(person_name(ws, &me)))])));
    let pick = |(at, person): (usize, &azworkspace_core::admin_model::Person)| {
        let picked = ws.groups_ui.pick.as_deref() == Some(person.id.as_str());
        chip(app, &person_name(ws, &person.id), &format!("workspace-hand-over-pick-{at}"), act(PeopleAct::PickPerson(person.id.clone())), picked)
    };
    let others: Vec<Dom> = ws.workspace.people.iter().filter(|person| person.id != me).enumerate().map(pick).collect();
    if !others.is_empty() {
        rows.push(pieces::flex_row("gap: 6px; flex-wrap: wrap;", others).with_id("workspace-hand-over-people"));
    }
    rows.push(controls(vec![button(app, "azworkspace-person-add-title", "workspace-hand-over-new", Act::Team(crate::ws_team::TeamAct::AddPerson))]));
    let go = act(PeopleAct::HandOver);
    let last = match &ws.groups_ui.pick {
        Some(_) => primary(app, "azworkspace-hand-over-go", "workspace-hand-over-go", go),
        None => ws_look::idle_button(app, "azworkspace-hand-over-go", "workspace-hand-over-go", go, "azworkspace-groups-pick-person"),
    };
    rows.push(controls(vec![button(app, "azworkspace-groups-cancel", "workspace-sheet-cancel", Act::CloseSheet), last]));
    rows
}

// ---- one group, one person ----

fn detail(ws: &Ws, app: &RefAny, group: &str) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said(ws).into_iter().collect();
    rows.push(ws_groups_ui::detail(ws, app, group));
    rows.push(controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet)]));
    rows
}

fn one_person(ws: &Ws, app: &RefAny, person: &str) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said(ws).into_iter().collect();
    rows.push(crate::ws_people::person_card(ws, app, person));
    rows.push(controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet)]));
    rows
}

// ---- put a person into a group ----

/// Whether a person matches what was typed, by the name or the mail address.
pub(crate) fn matches(person: &azworkspace_core::admin_model::Person, query: &str) -> bool {
    query.is_empty() || person.name.to_lowercase().contains(query) || person.address().is_some_and(|address| address.to_lowercase().contains(query))
}

fn add(ws: &Ws, app: &RefAny, group_id: &str) -> Vec<Dom> {
    let Some(group) = ws.workspace.groups.get(group_id) else {
        return vec![muted(&t("azworkspace-groups-none-open"))];
    };
    let today = ws.today();
    let query = ws.drafts.group_query.trim().to_lowercase();
    let mut rows = vec![heading(&t_args("azworkspace-groups-add-title", &[("group", Arg::from(group_name(group)))]))];
    rows.extend(said(ws));
    rows.push(field(app, Field::GroupQuery, &ws.drafts.group_query, "azworkspace-groups-add-search", "azworkspace-groups-add-search-placeholder", "workspace-group-query", "gap: 3px;"));
    let found: Vec<&azworkspace_core::admin_model::Person> = ws.workspace.people.iter().filter(|p| matches(p, &query)).collect();
    let mut list = Vec::new();
    for (i, person) in found.iter().take(SHOWN).enumerate() {
        let direct: Vec<String> =
            ws.workspace.groups_of(&person.id, azworkspace_core::groups::Closure::Direct, today).iter().filter_map(|g| ws.workspace.groups.get(&g.group)).map(group_name).collect();
        let is_guest_out = person.role == Role::Guest && group.kind != GroupKind::Project;
        let (note, pickable) = if is_guest_out {
            (t("azworkspace-groups-guest-only-projects"), false)
        } else if ws.workspace.groups.membership(group_id, &person.id).is_some() {
            (t("azworkspace-groups-add-already"), true)
        } else if direct.is_empty() {
            (String::new(), true)
        } else {
            (t_args("azworkspace-groups-add-in", &[("groups", Arg::from(direct.join(", ")))]), true)
        };
        let picked = ws.groups_ui.pick.as_deref() == Some(person.id.as_str());
        let name = person_name(ws, &person.id);
        let mut lines = vec![pieces::block("font-weight: bold; font-size: 14px;", pieces::text(name.as_str()))];
        lines.extend(person.address().map(pieces::address));
        let tint = if picked { PICKED } else { "" };
        let fade = if pickable { "" } else { "opacity: 0.55;" };
        let inside = pieces::flex_row(
            &format!("gap: 10px; align-items: center; padding: 6px 10px; border: 1px solid rgba(127, 127, 127, 0.3); border-radius: 6px; min-width: 0px; {tint} {fade}"),
            vec![pieces::column("gap: 1px; flex-grow: 1; min-width: 0px;", lines), muted(&note)],
        );
        let id = format!("workspace-group-pick-{i}");
        list.push(if pickable { pressable(app, inside, &name, act(PeopleAct::PickPerson(person.id.clone()))).with_id(id.as_str()) } else { inside.with_id(id.as_str()) });
    }
    if found.is_empty() {
        list.push(muted(&t("azworkspace-groups-add-none")));
        if ws.actor_role().is_some_and(|role| role.allows(azworkspace_core::admin_model::Action::ManagePeople)) {
            list.push(controls(vec![button(app, "azworkspace-person-add-title", "workspace-group-new-person", Act::Team(crate::ws_team::TeamAct::AddPerson))]));
        }
    }
    if found.len() > SHOWN {
        list.push(muted(&t_args("azworkspace-groups-add-more", &[("count", Arg::from(found.len() - SHOWN))])));
    }
    rows.push(pieces::column("gap: 4px;", list).with_id("workspace-group-pick-list"));
    rows.push(muted(&t("azworkspace-groups-add-role")));
    let role = ws.groups_ui.role.unwrap_or(GroupRole::Member);
    let roles: Vec<Dom> = [GroupRole::Member, GroupRole::Admin, GroupRole::Owner]
        .iter()
        .map(|r| chip(app, &ws_look::say(&r.label()), &format!("workspace-group-role-{}", slug(*r)), act(PeopleAct::PickRole(*r)), role == *r))
        .collect();
    rows.push(controls(roles));
    rows.push(muted(&t("azworkspace-groups-add-role-note")));
    rows.push(muted(&t("azworkspace-groups-until")));
    let until = ws.groups_ui.until;
    let mut ends: Vec<Dom> = Vec::new();
    for (label, days) in [("azworkspace-groups-until-none", None), ("azworkspace-groups-until-7", Some(7)), ("azworkspace-groups-until-30", Some(30)), ("azworkspace-groups-until-90", Some(90)), ("azworkspace-groups-until-365", Some(365))] {
        let id = format!("workspace-group-until-{}", days.map_or_else(|| "none".to_string(), |d: u32| d.to_string()));
        ends.push(chip(app, &t(label), &id, act(PeopleAct::PickUntil(days)), until == days));
    }
    rows.push(controls(ends));
    if let Some(days) = until {
        rows.push(muted(&t_args("azworkspace-groups-until-on", &[("date", Arg::from(ws_groups::date_words(today.saturating_add(days))))])));
    }
    rows.push(foot(app, Some(group_id), "azworkspace-groups-add-go", "workspace-group-add-go", act(PeopleAct::AddMember(group_id.to_string()))));
    rows
}

fn slug(role: GroupRole) -> &'static str {
    match role {
        GroupRole::Member => "member",
        GroupRole::Admin => "admin",
        GroupRole::Owner => "owner",
    }
}

// ---- make or rename a group ----

fn new_or_rename(ws: &Ws, app: &RefAny, parent: Option<&str>, rename: Option<&str>) -> Vec<Dom> {
    let title = match (rename, parent) {
        (Some(id), _) => t_args("azworkspace-groups-rename-title", &[("group", Arg::from(name_of(ws, id)))]),
        (None, Some(p)) => t_args("azworkspace-groups-new-in", &[("group", Arg::from(name_of(ws, p)))]),
        (None, None) => t("azworkspace-groups-new-top"),
    };
    let mut rows = vec![heading(&title)];
    rows.extend(said(ws));
    rows.push(field(app, Field::GroupName, &ws.drafts.group_name, "azworkspace-groups-name", "azworkspace-groups-name-placeholder", "workspace-group-name", "gap: 3px;"));
    let back = rename.or(parent);
    if rename.is_none() {
        let above = parent.and_then(|p| ws.workspace.groups.get(p)).map(|g| g.kind);
        let chosen = ws.groups_ui.kind.unwrap_or_else(|| ws_groups::first_kind_in(ws, parent));
        rows.push(muted(&t("azworkspace-groups-kind")));
        let kinds: Vec<Dom> = ws_groups::kinds_in(above)
            .into_iter()
            .map(|kind| chip(app, &ws_look::say(&kind.label()), &format!("workspace-group-kind-{}", kind_slug(kind)), act(PeopleAct::PickKind(kind)), chosen == kind))
            .collect();
        rows.push(controls(kinds));
    }
    let label = if rename.is_some() { "azworkspace-groups-rename-go" } else { "azworkspace-groups-new-go" };
    rows.push(foot(app, back, label, "workspace-group-save", act(PeopleAct::SaveGroup)));
    rows
}

fn kind_slug(kind: GroupKind) -> &'static str {
    match kind {
        GroupKind::Team => "team",
        GroupKind::Department => "department",
        GroupKind::Project => "project",
        GroupKind::Everyone => "everyone",
    }
}

// ---- move a group ----

/// The groups from the top down, all of them (what is folded in the tree is not folded here).
fn flat<'a>(ws: &'a Ws, parent: Option<&str>, depth: usize, out: &mut Vec<(&'a Group, usize)>) {
    if depth > ws.limits.group_depth + 1 {
        return;
    }
    let level: Vec<&Group> = match parent {
        Some(p) => ws.workspace.groups.children(p),
        None => ws.workspace.groups.top_level(),
    };
    for group in level.into_iter().filter(|g| g.kind != GroupKind::Everyone) {
        out.push((group, depth));
        flat(ws, Some(&group.id), depth + 1, out);
    }
}

/// Why a group cannot take the moved one, in a few words.
fn no_place(ws: &Ws, moving: &Group, place: &Group) -> Option<String> {
    if ws.workspace.groups.is_in_subtree(&place.id, &moving.id) {
        Some(t("azworkspace-groups-place-itself"))
    } else if place.state == GroupState::Archived {
        Some(ws_look::say(&place.state.label()))
    } else if !moving.kind.fits_in(place.kind) {
        Some(t(if place.kind == GroupKind::Project { "azworkspace-groups-place-project" } else { "azworkspace-groups-place-kind" }))
    } else if moving.parent.as_deref() == Some(place.id.as_str()) {
        Some(t("azworkspace-groups-place-here"))
    } else {
        None
    }
}

fn place_row(app: &RefAny, id: &str, label: &str, note: &str, depth: usize, picked: bool, pick: Option<Act>) -> Dom {
    let tint = if picked { PICKED } else { "" };
    let fade = if pick.is_some() { "" } else { "opacity: 0.55;" };
    let inside = pieces::flex_row(
        &format!("gap: 10px; align-items: center; padding: 6px 10px 6px {}px; border: 1px solid rgba(127, 127, 127, 0.3); border-radius: 6px; min-width: 0px; {tint} {fade}", 10 + depth * 16),
        vec![pieces::block("font-size: 14px; flex-grow: 1; min-width: 0px;", pieces::text(label)), muted(note)],
    );
    match pick {
        Some(go) => pressable(app, inside, label, go).with_id(id),
        None => inside.with_id(id),
    }
}

fn move_to(ws: &Ws, app: &RefAny, group_id: &str) -> Vec<Dom> {
    let Some(moving) = ws.workspace.groups.get(group_id) else {
        return vec![muted(&t("azworkspace-groups-none-open"))];
    };
    let mut rows = vec![heading(&t_args("azworkspace-groups-move-title", &[("group", Arg::from(group_name(moving)))])), muted(&t("azworkspace-groups-move-takes"))];
    rows.extend(said(ws));
    rows.push(muted(&t("azworkspace-groups-move-into")));
    let chosen = ws.groups_ui.target.clone();
    let mut list = Vec::new();
    let top_here = moving.parent.is_none();
    list.push(place_row(
        app,
        "workspace-group-place-top",
        &t("azworkspace-groups-place-top"),
        &t(if top_here { "azworkspace-groups-place-here" } else { "azworkspace-groups-place-top-note" }),
        0,
        chosen == Some(None),
        (!top_here).then(|| act(PeopleAct::PickTarget(None))),
    ));
    let mut all = Vec::new();
    flat(ws, None, 0, &mut all);
    for (place, depth) in all {
        let reason = no_place(ws, moving, place);
        let note = reason.clone().unwrap_or_default();
        let pick = reason.is_none().then(|| act(PeopleAct::PickTarget(Some(place.id.clone()))));
        let picked = chosen.as_ref().is_some_and(|c| c.as_deref() == Some(place.id.as_str()));
        list.push(place_row(app, &format!("workspace-group-place-{}", place.id), &group_name(place), &note, depth, picked, pick));
    }
    rows.push(pieces::column("gap: 4px;", list));
    if let Some(target) = &chosen {
        rows.extend(loosened(ws, group_id, target.as_deref()));
    }
    rows.push(foot(app, Some(group_id), "azworkspace-groups-move-go", "workspace-group-move-go", act(PeopleAct::MoveGroup(group_id.to_string()))));
    rows
}

/// What a move would loosen: the rules inside the moved group that the group it leaves held
/// stricter. The model says it before anything moves.
fn loosened(ws: &Ws, group_id: &str, target: Option<&str>) -> Vec<Dom> {
    let pairs = ws.workspace.loosened_by_move(group_id, target);
    if pairs.is_empty() {
        return Vec::new();
    }
    let mut lines = vec![pieces::block("font-size: 13px; font-weight: bold;", pieces::text(t_args("azworkspace-groups-move-preview", &[("count", Arg::from(pairs.len()))])))];
    for (group, field) in pairs.iter().take(SHOWN) {
        lines.push(muted(&t_args("azworkspace-groups-move-preview-line", &[("group", Arg::from(name_of(ws, group))), ("rule", Arg::from(ws_look::say(&field.label())))])));
    }
    if pairs.len() > SHOWN {
        lines.push(muted(&t_args("azworkspace-groups-move-preview-more", &[("count", Arg::from(pairs.len() - SHOWN))])));
    }
    vec![pieces::column("gap: 3px; padding: 8px 10px; border-radius: 6px; background: rgba(217, 164, 0, 0.18);", lines).with_id("workspace-group-move-preview")]
}

// ---- the rules ----

/// The rules a group inherits: what holds in the group above, or the workspace's own.
fn inherited(ws: &Ws, group: &Group) -> Policy {
    match group.parent.as_deref().and_then(|p| ws.workspace.groups.effective_policy(p)) {
        Some(effective) => effective.policy,
        None => ws.workspace.groups.account_policy.clone(),
    }
}

fn rules(ws: &Ws, app: &RefAny, group_id: &str, edit: bool) -> Vec<Dom> {
    let Some(group) = ws.workspace.groups.get(group_id) else {
        return vec![muted(&t("azworkspace-groups-none-open"))];
    };
    let title = t_args("azworkspace-groups-rules-in", &[("group", Arg::from(group_name(group)))]);
    let mut rows = vec![if edit { ws_look::heading_help(&title, &t("azworkspace-groups-rules-edit-info")) } else { heading(&title) }];
    rows.extend(said(ws));
    if !edit {
        rows.push(rules_table(ws, group));
        if held_back(ws, group) > 0 {
            rows.push(tag(&t("azworkspace-groups-held-note"), YELLOW));
        }
        let may = group.kind != GroupKind::Everyone && ws.allowed(Some(group_id)).contains(&GroupAction::SetPolicy);
        let edit_it = ws_groups_ui::gbutton(app, "azworkspace-groups-rules-edit", "workspace-group-rules-edit", act(PeopleAct::Sheet(GroupSheet::Rules { group: group_id.to_string(), edit: true })), may, "azworkspace-groups-not-allowed");
        let back = button(app, "azworkspace-groups-back", "workspace-sheet-cancel", act(PeopleAct::Back(Some(group_id.to_string()))));
        rows.push(controls(vec![edit_it, back]));
        return rows;
    }
    let above = inherited(ws, group);
    let looser = ws.workspace.loosening_fields(group_id, &ws.groups_ui.rules);
    for (i, field) in POLICY_FIELDS.iter().enumerate() {
        let current = ws_groups::set_value(&ws.groups_ui.rules, *field);
        let mut lines = vec![
            pieces::block("font-weight: bold; font-size: 13px;", pieces::text(ws_look::say(&field.label()))),
            muted(&t_args("azworkspace-groups-rules-above", &[("value", Arg::from(ws_look::say(&field.value_words(&above))))])),
        ];
        let mut choices = vec![chip(app, &t("azworkspace-groups-rule-unset"), &format!("workspace-rule-{i}-unset"), act(PeopleAct::Rule(*field, None)), current.is_none())];
        for (j, value) in ws_groups::options(*field).into_iter().enumerate() {
            choices.push(chip(app, &ws_groups::value_words(*field, value), &format!("workspace-rule-{i}-{j}"), act(PeopleAct::Rule(*field, Some(value))), current == Some(value)));
        }
        lines.push(controls(choices));
        if looser.contains(field) {
            lines.push(tag(&t("azworkspace-groups-rule-looser"), YELLOW).with_id(format!("workspace-rule-{i}-looser").as_str()));
        }
        rows.push(pieces::column("gap: 4px; padding: 6px 0px; border-top: 1px solid rgba(127, 127, 127, 0.2);", lines));
    }
    let clear = button(app, "azworkspace-groups-rules-clear", "workspace-group-rules-clear", act(PeopleAct::ClearRules));
    let back = button(app, "azworkspace-groups-cancel", "workspace-sheet-cancel", act(PeopleAct::Back(Some(group_id.to_string()))));
    let save = primary(app, "azworkspace-groups-rules-save", "workspace-group-rules-save", act(PeopleAct::SaveRules(group_id.to_string())));
    rows.push(controls(vec![back, clear, save]));
    rows
}

// ---- remove a person ----

/// The question before an empty group is deleted for good: what it is, that it cannot be undone,
/// and archiving as the way to keep it. A phone's "Cancel" goes back to the group.
fn delete(ws: &Ws, app: &RefAny, id: &str) -> Vec<Dom> {
    let name = ws.workspace.groups.get(id).map_or_else(|| id.to_string(), group_name);
    let mut rows = vec![heading(&t_args("azworkspace-groups-delete-title", &[("name", Arg::from(name.as_str()))])), plain(&t("azworkspace-groups-delete-lead"))];
    rows.extend(said(ws));
    rows.push(pieces::block("font-size: 13px; font-weight: bold; padding: 8px 12px; border-radius: 6px; background: rgba(208, 58, 58, 0.18);", pieces::text(t("azworkspace-groups-delete-warning"))).with_id("workspace-group-delete-warning"));
    let back = button(app, "azworkspace-groups-cancel", "workspace-sheet-cancel", act(PeopleAct::Back(Some(id.to_string()))));
    rows.push(controls(vec![back, danger(app, "azworkspace-groups-delete-go", "workspace-group-delete-go", act(PeopleAct::DeleteGroup(id.to_string())))]));
    rows
}

/// What a groups file that was read holds, who signed it, and the button that replaces the groups
/// here by its ones. The button is off when the file is not newer than the groups here.
fn import(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let cancel = button(app, "azworkspace-groups-cancel", "workspace-sheet-cancel", crate::ws_groups_file::act(crate::ws_groups_file::FileAct::Cancel));
    let Some(file) = ws.groups_ui.file.as_ref() else {
        return vec![heading(&t("azworkspace-groups-import-title")), muted(&t("azworkspace-groups-import-nothing")), controls(vec![cancel])];
    };
    let there = &file.doc.groups;
    let here = &ws.workspace.groups;
    let mut rows = vec![
        heading(&t("azworkspace-groups-import-title")),
        plain(&t_args(
            "azworkspace-groups-import-lead",
            &[("groups", Arg::from(there.groups.len())), ("members", Arg::from(there.memberships.len())), ("rev", Arg::from(there.rev))],
        ))
        .with_id("workspace-import-lead"),
    ];
    if file.own_key {
        rows.push(muted(&t("azworkspace-groups-import-key-own")).with_id("workspace-import-key-own"));
    } else {
        rows.push(plain(&t("azworkspace-groups-import-key-other")).with_id("workspace-import-key-other"));
    }
    rows.push(ws_look::code(&file.key_id).with_id("workspace-import-key-id"));
    rows.extend(said(ws));
    let newer = crate::ws_groups_file::is_newer(ws, file);
    if newer {
        rows.push(
            pieces::block(
                "font-size: 13px; font-weight: bold; padding: 8px 12px; border-radius: 6px; background: rgba(208, 58, 58, 0.18);",
                pieces::text(t_args("azworkspace-groups-import-warning", &[("groups", Arg::from(here.groups.len())), ("members", Arg::from(here.memberships.len()))])),
            )
            .with_id("workspace-import-warning"),
        );
    } else {
        rows.push(muted(&t_args("azworkspace-groups-import-not-newer", &[("file", Arg::from(there.rev)), ("here", Arg::from(here.rev))])).with_id("workspace-import-not-newer"));
    }
    let go_act = crate::ws_groups_file::act(crate::ws_groups_file::FileAct::Import);
    let go = if newer { danger(app, "azworkspace-groups-import-go", "workspace-import-go", go_act) } else { ws_look::idle_button(app, "azworkspace-groups-import-go", "workspace-import-go", go_act, "azworkspace-groups-import-old") };
    rows.push(controls(vec![cancel, go]));
    rows
}

#[cfg(test)]
#[path = "ws_group_sheets_test.rs"]
mod ws_group_sheets_test;

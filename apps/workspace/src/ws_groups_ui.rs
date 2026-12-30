//! The Groups tab of People: the tree of the groups on the left, the open group on the right (its
//! name and kind, the buttons, its people, the rules that hold for it). On a phone the tree is
//! the page and the open group is a bottom sheet.
//!
//! Every button of a group is there only when the person who acts may press it; one that is off
//! says why. The model decides (`allowed_actions`); nothing here knows a rule of its own.

use azul::{prelude::*, str::String as AzString};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::Role,
    group_policy::Source,
    groups::{Closure, Group, GroupAction, GroupKind, GroupRole, GroupState},
};

use crate::{
    ws::{Field, Ws},
    ws_actions::Act,
    ws_groups::{self, group_name, person_name, GroupSheet, PeopleAct},
    ws_groups_file::FileAct,
    ws_look::{self, button, button_text, card, controls, heading, idle_button, muted, pressable, primary, primary_text},
    Manager,
};

fn s(text: &str) -> AzString {
    AzString::from(text)
}

/// A button of the people sections as an `Act`.
pub(crate) fn act(a: PeopleAct) -> Act {
    Act::People(a)
}

/// A small round-cornered label.
pub(crate) fn pill(text: &str, background: &str, colour: &str) -> Dom {
    pieces::block(
        &format!("font-size: 11px; font-weight: bold; padding: 1px 9px; border-radius: 10px; color: {colour}; background: {background}; flex-shrink: 0; white-space: nowrap; border: 1px solid rgba(127, 127, 127, 0.35);"),
        pieces::text(text),
    )
}

/// A quiet tag in a tint: "until 10 Mar", "no effect", "stricter".
pub(crate) fn tag(text: &str, tint: &str) -> Dom {
    pieces::block(&format!("font-size: 11px; padding: 1px 9px; border-radius: 10px; background: {tint}; flex-shrink: 0; white-space: nowrap;"), pieces::text(text))
}

/// The tint of a tag that asks to look.
pub(crate) const YELLOW: &str = "rgba(217, 164, 0, 0.25)";
/// The tint of a tag that says it is good.
pub(crate) const GREEN: &str = "rgba(46, 158, 79, 0.22)";
/// The tint of a tag that says it is over.
pub(crate) const GREY: &str = "rgba(127, 127, 127, 0.22)";
/// The tint of a row that is picked.
pub(crate) const PICKED: &str = "background: rgba(58, 90, 170, 0.16);";

fn kind_colour(kind: GroupKind) -> &'static str {
    match kind {
        GroupKind::Department => "#7a58b8",
        GroupKind::Team => "#4f78c4",
        GroupKind::Project => "#6e8f7c",
        GroupKind::Everyone => "#8a8a8a",
    }
}

/// The pill of a kind.
pub(crate) fn kind_pill(kind: GroupKind) -> Dom {
    pill(&ws_look::say(&kind.label()), kind_colour(kind), "#ffffff")
}

/// The pill of a role in a group: a member's is plain, an admin's and an owner's are filled.
pub(crate) fn role_pill(role: GroupRole) -> Dom {
    let (background, colour) = match role {
        GroupRole::Member => ("transparent", "inherit"),
        GroupRole::Admin => ("#3a5aaa", "#ffffff"),
        GroupRole::Owner => ("#22346e", "#ffffff"),
    };
    pill(&ws_look::say(&role.label()), background, colour)
}

/// A button that is pressed or not (one of a few choices).
pub(crate) fn chip(app: &RefAny, text: &str, id: &str, act: Act, on: bool) -> Dom {
    if on {
        primary_text(app, text, id, act)
    } else {
        button_text(app, text, id, act)
    }
}

/// A Material icon in the size of a line of text.
pub(crate) fn icon(name: &str) -> Dom {
    Dom::create_icon(s(name)).with_css("font-size: 18px; flex-shrink: 0; width: 18px;")
}

/// A Material icon in a colour.
pub(crate) fn icon_in(name: &str, colour: &str) -> Dom {
    Dom::create_icon(s(name)).with_css(format!("font-size: 18px; flex-shrink: 0; width: 18px; color: {colour};"))
}

/// The id of the button of a group (the id of a group is `grp-3`).
fn group_id(id: &str) -> String {
    format!("workspace-group-{id}")
}

// ---- the tree ----

/// One line of the tree.
struct Row<'a> {
    group: &'a Group,
    depth: usize,
    children: usize,
    folded: bool,
}

/// The groups from the top down, the folded ones without what is inside them. "Everyone" first.
fn rows(ws: &Ws) -> Vec<Row<'_>> {
    let mut top = ws.workspace.groups.top_level();
    top.sort_by_key(|g| g.kind != GroupKind::Everyone);
    let mut out = Vec::new();
    for group in top {
        walk(ws, group, 0, &mut out);
    }
    out
}

fn walk<'a>(ws: &'a Ws, group: &'a Group, depth: usize, out: &mut Vec<Row<'a>>) {
    if depth > ws.limits.group_depth + 1 {
        return;
    }
    let kids = ws.workspace.groups.children(&group.id);
    let folded = ws.groups_ui.folded.contains(&group.id);
    out.push(Row { group, depth, children: kids.len(), folded });
    if !folded {
        for kid in kids {
            walk(ws, kid, depth + 1, out);
        }
    }
}

/// The open group: the one chosen, else the first of the tree that is not "everyone", else
/// "everyone".
pub(crate) fn open_group(ws: &Ws) -> Option<String> {
    let known = |id: &str| ws.workspace.groups.get(id).is_some();
    ws.groups_ui
        .group
        .clone()
        .filter(|id| known(id))
        .or_else(|| ws.workspace.groups.groups.iter().find(|g| g.kind != GroupKind::Everyone).map(|g| g.id.clone()))
        .or_else(|| ws.workspace.groups.groups.first().map(|g| g.id.clone()))
}

fn tree_row(ws: &Ws, app: &RefAny, row: &Row<'_>, selected: bool, today: u32) -> Dom {
    let group = row.group;
    let archived = group.state == GroupState::Archived;
    let people = ws.workspace.members_of(&group.id, Closure::Effective, today).len();
    let fold = if row.children > 0 {
        let name = t(if row.folded { "azworkspace-groups-unfold" } else { "azworkspace-groups-fold" });
        pressable(app, icon(if row.folded { "chevron_right" } else { "expand_more" }), &name, act(PeopleAct::Fold(group.id.clone())))
            .with_id(format!("workspace-group-fold-{}", group.id).as_str())
    } else {
        Dom::create_div().with_css("width: 18px; flex-shrink: 0;")
    };
    let mut name = vec![pieces::block(if archived { "font-weight: bold; font-size: 14px; opacity: 0.6;" } else { "font-weight: bold; font-size: 14px;" }, pieces::text(group_name(group)))];
    if group.kind == GroupKind::Everyone {
        name.push(azul_appkit::help::help_mark(&t("azworkspace-groups-everyone-info")));
    } else if archived {
        name.push(muted(&ws_look::say(&group.state.label())));
    } else if let Some(end) = group.ends_on {
        name.push(muted(&t_args("azworkspace-groups-ends", &[("date", Arg::from(ws_groups::date_words(end)))])));
    }
    let mut inside = vec![];
    if group.kind == GroupKind::Everyone {
        inside.push(icon("lock"));
    }
    inside.push(pieces::column("gap: 1px; flex-grow: 1; min-width: 0px;", name));
    inside.push(kind_pill(group.kind));
    inside.push(pieces::block("font-size: 12px; min-width: 22px; text-align: right;", pieces::text(people.to_string())));
    let label = format!("{}, {}", group_name(group), ws_look::say(&group.kind.label()));
    let body = pressable(app, pieces::flex_row("gap: 8px; align-items: center; flex-grow: 1; min-width: 0px; padding: 4px 4px 4px 0px;", inside), &label, act(PeopleAct::OpenGroup(group.id.clone())))
        .with_id(group_id(&group.id).as_str());
    let indent = row.depth * 18;
    let tint = if selected { PICKED } else { "" };
    pieces::flex_row(&format!("gap: 4px; align-items: center; padding: 3px 8px 3px {}px; border-radius: 6px; min-width: 0px; {tint}", 6 + indent), vec![fold, body])
}

fn tree(ws: &Ws, app: &RefAny, open: Option<&str>) -> Dom {
    let today = ws.today();
    let mut children = vec![pieces::flex_row(
        "gap: 8px; align-items: baseline;",
        vec![
            pieces::block("font-size: 12px; flex-grow: 1;", pieces::text(t_args("azworkspace-groups-count", &[("count", Arg::from(ws.workspace.groups.groups.len()))]))),
            muted(&t("azworkspace-groups-counts-once")),
        ],
    )];
    for row in rows(ws) {
        let selected = !ws.phone && open == Some(row.group.id.as_str());
        children.push(tree_row(ws, app, &row, selected, today));
    }
    card("workspace-groups-tree", children)
}

// ---- the open group ----

/// A button of a group: pressed when the person may, off with the reason when not.
pub(crate) fn gbutton(app: &RefAny, label: &str, id: &str, act: Act, on: bool, reason: &str) -> Dom {
    if on {
        button(app, label, id, act)
    } else {
        idle_button(app, label, id, act, reason)
    }
}

/// The button that opens and closes the advanced settings of a page or a card, and how many of them differ from the defaults.
pub(crate) fn advanced_toggle(app: &RefAny, id: &str, open: bool, changed: usize, act: Act) -> Dom {
    let mut cells = vec![button(app, if open { "azworkspace-advanced-close" } else { "azworkspace-advanced-open" }, id, act)];
    if changed > 0 {
        cells.push(muted(&t_args("azworkspace-advanced-changed", &[("count", Arg::from(changed))])).with_id(format!("{id}-changed").as_str()));
    }
    controls(cells)
}

/// Why a group takes no new person or group.
fn why_not_now(group: &Group) -> &'static str {
    if group.state == GroupState::Archived {
        "azworkspace-groups-archived"
    } else {
        "azworkspace-groups-not-allowed"
    }
}

/// The buttons of a group, and a line that says why one of them is off.
fn buttons(ws: &Ws, app: &RefAny, group: &Group) -> Vec<Dom> {
    let id = group.id.as_str();
    let allowed = ws.allowed(Some(id));
    let may = |action: GroupAction| allowed.contains(&action);
    let active = group.state == GroupState::Active;
    let holds_groups = group.kind != GroupKind::Project;
    let mut row = vec![
        gbutton(app, "azworkspace-groups-add-person", &format!("workspace-group-add-{id}"), act(PeopleAct::Sheet(GroupSheet::Add { group: id.to_string() })), may(GroupAction::AddMember) && active, why_not_now(group)),
    ];
    if holds_groups {
        let sheet = GroupSheet::New { parent: Some(id.to_string()), rename: None };
        row.push(gbutton(app, "azworkspace-groups-add-group", &format!("workspace-group-inside-{id}"), act(PeopleAct::Sheet(sheet)), may(GroupAction::CreateGroup) && active, why_not_now(group)));
    }
    let rename = GroupSheet::New { parent: group.parent.clone(), rename: Some(id.to_string()) };
    row.push(gbutton(app, "azworkspace-groups-rename", &format!("workspace-group-rename-{id}"), act(PeopleAct::Sheet(rename)), may(GroupAction::RenameGroup), "azworkspace-groups-not-allowed"));
    row.push(gbutton(app, "azworkspace-groups-move", &format!("workspace-group-move-{id}"), act(PeopleAct::Sheet(GroupSheet::Move { group: id.to_string() })), may(GroupAction::MoveGroup), "azworkspace-groups-not-allowed"));
    let archive = active;
    row.push(gbutton(
        app,
        if archive { "azworkspace-groups-archive" } else { "azworkspace-groups-restore" },
        &format!("workspace-group-archive-{id}"),
        act(PeopleAct::Archive { group: id.to_string(), archive }),
        may(GroupAction::ArchiveGroup),
        "azworkspace-groups-not-allowed",
    ));
    // only an empty group is deleted: the model refuses the others, and the button says why it is off
    let empty = ws.workspace.groups.children(id).is_empty() && !ws.workspace.groups.memberships.iter().any(|m| m.group == id);
    let delete_ok = may(GroupAction::DeleteGroup);
    row.push(gbutton(
        app,
        "azworkspace-groups-delete",
        &format!("workspace-group-delete-{id}"),
        act(PeopleAct::Sheet(GroupSheet::Delete { group: id.to_string() })),
        delete_ok && empty,
        if delete_ok { "azworkspace-groups-not-empty" } else { "azworkspace-groups-not-allowed" },
    ));
    vec![controls(row)]
}

/// The end day of a project: when it ends, and the ways to move it.
fn end_row(ws: &Ws, app: &RefAny, group: &Group) -> Option<Dom> {
    if group.kind != GroupKind::Project {
        return None;
    }
    let id = group.id.as_str();
    let said = group.ends_on.map_or_else(|| t("azworkspace-groups-end-none"), |end| t_args("azworkspace-groups-ends", &[("date", Arg::from(ws_groups::date_words(end)))]));
    let mut row = vec![pieces::block("font-size: 13px; font-weight: bold;", pieces::text(said)).with_id(format!("workspace-group-end-{id}").as_str())];
    if ws.allowed(Some(id)).contains(&GroupAction::RenameGroup) {
        for (label, days) in [("azworkspace-groups-end-30", Some(30)), ("azworkspace-groups-end-90", Some(90)), ("azworkspace-groups-end-365", Some(365)), ("azworkspace-groups-end-clear", None)] {
            let name = format!("workspace-group-end-{id}-{}", days.map_or_else(|| "none".to_string(), |d: u32| d.to_string()));
            row.push(button(app, label, &name, act(PeopleAct::SetEnd { group: id.to_string(), days })));
        }
    }
    Some(controls(row))
}

/// One person of the list of members.
fn member_row(ws: &Ws, app: &RefAny, group: &Group, member: &azworkspace_core::groups::MemberView, index: usize, allowed: &[GroupAction]) -> Dom {
    let id = group.id.as_str();
    let direct = member.via.is_none();
    let mut lines = vec![pieces::block("font-weight: bold; font-size: 14px;", pieces::text(person_name(ws, &member.person)))];
    let address = ws.workspace.person(&member.person).and_then(azworkspace_core::admin_model::Person::address);
    lines.extend(address.map(|address| pieces::selectable(pieces::address(address))));
    if let Some(via) = member.via.as_deref().and_then(|v| ws.workspace.groups.get(v)) {
        lines.push(muted(&t_args("azworkspace-groups-via", &[("group", Arg::from(group_name(via)))])));
    } else if !member.added_by.is_empty() {
        lines.push(muted(&t_args(
            "azworkspace-groups-added",
            &[("by", Arg::from(person_name(ws, &member.added_by))), ("date", Arg::from(ws_groups::date_words(member.added_on)))],
        )));
    }
    let mut row = vec![pieces::column("gap: 1px; flex-grow: 1; min-width: 0px;", lines)];
    if direct && group.kind != GroupKind::Everyone {
        row.push(role_pill(member.role));
    }
    if let Some(end) = member.expires_on {
        row.push(tag(&t_args("azworkspace-groups-until-date", &[("date", Arg::from(ws_groups::date_words(end)))]), YELLOW));
    }
    let may_edit = if member.role >= GroupRole::Admin { allowed.contains(&GroupAction::SetMemberRole) } else { allowed.contains(&GroupAction::AddMember) };
    if direct && group.kind != GroupKind::Everyone && may_edit {
        let change = PeopleAct::ChangeMember { group: id.to_string(), person: member.person.clone() };
        row.push(button(app, "azworkspace-groups-change", &format!("workspace-group-change-{index}"), act(change)));
        row.push(button(app, "azworkspace-groups-remove", &format!("workspace-group-remove-{index}"), act(PeopleAct::RemoveMember { group: id.to_string(), person: member.person.clone() })));
    }
    let faded = if direct { "" } else { " opacity: 0.7;" };
    pieces::flex_row(&format!("gap: 8px; align-items: center; flex-wrap: wrap; padding: 6px 8px; border: 1px solid rgba(127, 127, 127, 0.3); border-radius: 6px; min-width: 0px;{faded}"), row)
        .with_id(format!("workspace-group-member-{index}").as_str())
}

fn members(ws: &Ws, app: &RefAny, group: &Group) -> Dom {
    let closure = if ws.groups_ui.direct_only { Closure::Direct } else { Closure::Effective };
    let list = ws.workspace.members_of(&group.id, closure, ws.today());
    let allowed = ws.allowed(Some(&group.id));
    let mut head = vec![pieces::block("font-weight: bold; font-size: 14px; flex-grow: 1;", pieces::text(t_args("azworkspace-groups-members", &[("count", Arg::from(list.len()))])))];
    if group.kind != GroupKind::Everyone && !ws.workspace.groups.children(&group.id).is_empty() {
        head.push(chip(app, &t("azworkspace-groups-inside"), "workspace-group-inside-toggle", act(PeopleAct::ToggleInside), !ws.groups_ui.direct_only));
    }
    let mut rows = vec![pieces::flex_row("gap: 8px; align-items: center;", head)];
    if list.is_empty() {
        rows.push(muted(&t("azworkspace-groups-no-members")));
    }
    for (i, member) in list.iter().enumerate() {
        rows.push(member_row(ws, app, group, member, i, &allowed));
    }
    pieces::column("gap: 6px;", rows).with_id(format!("workspace-group-members-{}", group.id).as_str())
}

/// The name of where the value of a rule comes from.
fn source_name(ws: &Ws, source: &Source) -> String {
    match source {
        Source::Workspace => t("azworkspace-groups-source-workspace"),
        Source::Group(id) => ws.workspace.groups.get(id).map_or_else(|| id.clone(), group_name),
    }
}

/// The table of the rules that hold for a group.
pub(crate) fn rules_table(ws: &Ws, group: &Group) -> Dom {
    let Some(effective) = ws.workspace.groups.effective_policy(&group.id) else {
        return Dom::create_div();
    };
    let mut rows = vec![pieces::flex_row(
        "gap: 8px; font-size: 11px; opacity: 0.7; padding: 0px 8px;",
        vec![
            pieces::block("flex-grow: 1; min-width: 0px;", pieces::text(t("azworkspace-groups-rules-rule"))),
            pieces::block("width: 38%; min-width: 0px;", pieces::text(t("azworkspace-groups-rules-holds"))),
            pieces::block("width: 26%; min-width: 0px;", pieces::text(t("azworkspace-groups-rules-from"))),
        ],
    )];
    for (i, row) in effective.rows.iter().enumerate() {
        let mut from = vec![pieces::block("font-size: 12px;", pieces::text(source_name(ws, &row.source)))];
        if row.held_back {
            from.push(tag(&t("azworkspace-groups-held-back"), YELLOW));
        } else if row.set_here {
            from.push(tag(&t("azworkspace-groups-stricter"), GREEN));
        }
        let mut label = vec![pieces::text(ws_look::say(&row.field.label()))];
        if !azworkspace_core::access::plan::RULES_AT_WORK.contains(&row.field) {
            label.push(tag(&t("azworkspace-access-rule-nowhere"), GREY));
        }
        let tint = if row.held_back || row.set_here { "background: rgba(217, 164, 0, 0.07);" } else { "" };
        rows.push(
            pieces::flex_row(
                &format!("gap: 8px; align-items: center; padding: 5px 8px; border-radius: 4px; {tint}"),
                vec![
                    pieces::column("flex-grow: 1; min-width: 0px; font-size: 12px; align-items: flex-start; gap: 2px;", label),
                    pieces::block("width: 38%; min-width: 0px; font-size: 12px; font-weight: bold;", pieces::text(ws_look::say(&row.value))),
                    pieces::column("width: 26%; min-width: 0px; gap: 2px; align-items: flex-start;", from),
                ],
            )
            .with_id(format!("workspace-group-rule-{}-{i}", group.id).as_str()),
        );
    }
    pieces::column("gap: 2px;", rows).with_id(format!("workspace-group-rules-{}", group.id).as_str())
}

/// How many rules of a group are held back by a group above.
pub(crate) fn held_back(ws: &Ws, group: &Group) -> usize {
    ws.workspace.groups.effective_policy(&group.id).map_or(0, |e| e.rows.iter().filter(|r| r.held_back).count())
}

/// The rules of a group: the table on a desktop, one row that opens it on a phone.
fn rules(ws: &Ws, app: &RefAny, group: &Group) -> Dom {
    let id = group.id.as_str();
    let held = held_back(ws, group);
    if ws.phone {
        let mut row = vec![pieces::block("font-weight: bold; font-size: 14px; flex-grow: 1;", pieces::text(t("azworkspace-groups-rules-title")))];
        if held > 0 {
            row.push(tag(&t_args("azworkspace-groups-held-count", &[("count", Arg::from(held))]), YELLOW));
        }
        row.push(icon("chevron_right"));
        let inside = pieces::flex_row("gap: 8px; align-items: center; padding: 10px 12px; border: 1px solid rgba(127, 127, 127, 0.3); border-radius: 6px;", row);
        return pressable(app, inside, &t("azworkspace-groups-rules-title"), act(PeopleAct::Sheet(GroupSheet::Rules { group: id.to_string(), edit: false })))
            .with_id(format!("workspace-group-rules-open-{id}").as_str());
    }
    let mut head = vec![pieces::block("font-weight: bold; font-size: 14px; flex-grow: 1;", pieces::text(t("azworkspace-groups-rules-title")))];
    if group.kind != GroupKind::Everyone {
        let on = ws.allowed(Some(id)).contains(&GroupAction::SetPolicy);
        head.push(gbutton(
            app,
            "azworkspace-groups-rules-edit",
            &format!("workspace-group-rules-edit-{id}"),
            act(PeopleAct::Sheet(GroupSheet::Rules { group: id.to_string(), edit: true })),
            on,
            "azworkspace-groups-not-allowed",
        ));
    }
    pieces::column("gap: 6px;", vec![pieces::flex_row("gap: 8px; align-items: center;", head), rules_table(ws, group)])
}

/// The open group: what a desktop shows beside the tree and a phone in its sheet.
pub(crate) fn detail(ws: &Ws, app: &RefAny, id: &str) -> Dom {
    let Some(group) = ws.workspace.groups.get(id) else {
        return card("workspace-group-detail", vec![muted(&t("azworkspace-groups-none-open"))]);
    };
    let path: Vec<String> = ws.workspace.groups.path_from_top(id).iter().filter(|g| g.id != id).map(|g| group_name(g)).collect();
    let mut children = Vec::new();
    if !path.is_empty() {
        children.push(muted(&path.join(" \u{203a} ")));
    }
    let mut title = vec![pieces::block("font-weight: bold; font-size: 20px;", pieces::text(group_name(group))), kind_pill(group.kind)];
    let state_tint = if group.state == GroupState::Active { GREEN } else { GREY };
    title.push(tag(&ws_look::say(&group.state.label()), state_tint));
    children.push(pieces::flex_row("gap: 8px; align-items: center; flex-wrap: wrap;", title));
    if group.kind != GroupKind::Everyone {
        children.extend(buttons(ws, app, group));
        let may = ws.allowed(None).contains(&azworkspace_core::groups::GroupAction::SetMemberRole);
        children.push(controls(vec![gbutton(app, "azworkspace-access-places", "workspace-group-places", act(PeopleAct::Sheet(GroupSheet::Places { group: group.id.clone() })), may, "azworkspace-groups-not-allowed")]));
    }
    children.extend(end_row(ws, app, group));
    children.push(members(ws, app, group));
    children.push(rules(ws, app, group));
    card("workspace-group-detail", children)
}

// ---- the guests ----

/// The switch for guests: whether a guest of a project counts for the groups above it. Everybody
/// sees it; only an owner of the workspace may turn it, and the others are told so.
fn guests_card(ws: &Ws, app: &RefAny) -> Dom {
    let up = ws.workspace.groups.guest_membership_goes_up;
    let owner = ws.actor_role() == Some(Role::Owner);
    let mut rows = vec![
        heading(&t("azworkspace-groups-guests-title")),
        crate::ws_runners_ui::switch(app, "workspace-guests-up", &t("azworkspace-groups-guests-switch"), up, act(PeopleAct::GuestsUp(!up)), owner),
        muted(&t(if up { "azworkspace-groups-guests-on" } else { "azworkspace-groups-guests-off" })).with_id("workspace-guests-note"),
    ];
    if !owner {
        rows.push(muted(&t("azworkspace-groups-guests-owner-only")).with_id("workspace-guests-not-allowed"));
    }
    card("workspace-guests", rows)
}

// ---- the groups file ----

/// The card of the groups file: write the groups into the shared folder, or read the file that is there and see what it holds before
/// anything is replaced. Without a folder it asks for one. Everybody sees the card; only an admin or an owner may press its buttons, and the
/// others are told so.
fn file_card(ws: &Ws, app: &RefAny) -> Dom {
    let may = crate::ws_groups_file::may(ws);
    let file_act = crate::ws_groups_file::act;
    let mut rows = vec![ws_look::heading_help(&t("azworkspace-groups-file-title"), &t("azworkspace-groups-file-info")).with_id("workspace-groups-file-title")];
    match ws.publish_folder() {
        Some(folder) if !ws.groups_ui.folder_open => {
            rows.push(muted(&t_args("azworkspace-publish-folder", &[("folder", Arg::from(folder.display().to_string().as_str()))])).with_id("workspace-groups-file-folder"));
            let reason = if ws.running > 0 { "azworkspace-busy" } else { "azworkspace-groups-not-allowed" };
            let on = ws.running == 0 && may;
            rows.push(controls(vec![
                gbutton(app, "azworkspace-groups-file-write", "workspace-groups-file-write", file_act(FileAct::Write), on, reason),
                gbutton(app, "azworkspace-groups-file-read", "workspace-groups-file-read", file_act(FileAct::Read), on, reason),
                gbutton(app, "azworkspace-publish-other-folder", "workspace-groups-file-other-folder", file_act(FileAct::Folder), may, "azworkspace-groups-not-allowed"),
            ]));
        }
        _ if may => {
            rows.extend(crate::ws_folder::question(app, &crate::ws_folder::known(ws), Field::SharedFolder, &ws.drafts.shared_folder, "workspace-groups-file-folder-field"));
            let mut buttons = vec![primary(app, "azworkspace-publish-give-folder", "workspace-groups-file-give-folder", file_act(FileAct::Keep))];
            // without a folder there is no other state to go back to
            if ws.publish_folder().is_some() {
                buttons.insert(0, button(app, "azworkspace-cancel", "workspace-groups-file-folder-cancel", file_act(FileAct::OldFolder)));
            }
            rows.push(controls(buttons));
        }
        _ => {}
    }
    if !may {
        rows.push(muted(&t("azworkspace-groups-not-allowed")).with_id("workspace-groups-file-not-allowed"));
    }
    card("workspace-groups-file", rows)
}

// ---- the page ----

/// The Groups tab.
pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let open = open_group(ws);
    let may_make = ws.allowed(None).contains(&GroupAction::CreateGroup);
    let new_sheet = GroupSheet::New { parent: None, rename: None };
    let mut children = vec![controls(vec![gbutton(app, "azworkspace-groups-new", "workspace-group-new", act(PeopleAct::Sheet(new_sheet)), may_make, "azworkspace-groups-not-allowed")])];
    if ws.workspace.groups.groups.len() <= 1 {
        children.push(muted(&t("azworkspace-groups-none-yet")));
    }
    let tree = tree(ws, app, open.as_deref());
    if ws.phone {
        children.push(tree);
    } else {
        let detail = open.as_deref().map(|id| detail(ws, app, id)).unwrap_or_else(Dom::create_div);
        children.push(pieces::flex_row(
            "gap: 14px; align-items: flex-start; min-width: 0px;",
            vec![pieces::column("width: 40%; min-width: 280px; flex-shrink: 0;", vec![tree]), pieces::column("flex-grow: 1; min-width: 0px;", vec![detail])],
        ));
    }
    // what is set once stands under what a person comes for
    children.push(guests_card(ws, app));
    children.push(file_card(ws, app));
    ws_look::frame_page("workspace-page-groups", children)
}

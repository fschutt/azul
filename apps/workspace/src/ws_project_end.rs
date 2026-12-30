//! The end day of a project in the window: when it is, the ways to move it, and the line that tells its owner before it comes.
//!
//! What the day does is the core crate's (`groups_end`): from then on only the owners of the project get in.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    checks::Level,
    groups::{Group, GroupAction, GroupCtx, GroupKind},
    groups_end::{EndStands, EndToTell},
    words::Words,
};

use crate::{
    ws::Ws,
    ws_groups::{date_words, group_name, PeopleAct},
    ws_groups_ui::act,
    ws_lines::{Line, Place},
    ws_look::{button, controls},
};

/// "Ends 5 Apr", and from that day on "Over since 5 Apr".
pub(crate) fn day_words(group: &Group, end: u32, today: u32) -> String {
    let key = if group.is_over(today) { "azworkspace-groups-over" } else { "azworkspace-groups-ends" };
    t_args(key, &[("date", Arg::from(date_words(end)))])
}

/// The end day of a project and the buttons that move it. `None`: the group is none, so it has no end.
pub(crate) fn row(ws: &Ws, app: &RefAny, group: &Group) -> Option<Dom> {
    if group.kind != GroupKind::Project {
        return None;
    }
    let id = group.id.as_str();
    let said = group.ends_on.map_or_else(|| t("azworkspace-groups-end-none"), |end| day_words(group, end, ws.today()));
    let mut row = vec![pieces::block("font-size: 13px; font-weight: bold;", pieces::text(said)).with_id(format!("workspace-group-end-{id}").as_str())];
    if ws.allowed(Some(id)).contains(&GroupAction::EndProject) {
        for (label, days) in [("azworkspace-groups-end-30", Some(30)), ("azworkspace-groups-end-90", Some(90)), ("azworkspace-groups-end-365", Some(365)), ("azworkspace-groups-end-clear", None)] {
            let name = format!("workspace-group-end-{id}-{}", days.map_or_else(|| "none".to_string(), |d: u32| d.to_string()));
            row.push(button(app, label, &name, act(PeopleAct::SetEnd { group: id.to_string(), days })));
        }
    }
    Some(controls(row))
}

/// The projects whose end the person here has to hear of. None of them is a fault, so the lines have no colour of one.
pub(crate) fn lines(ws: &Ws) -> Vec<Line> {
    let actor = ws.actor();
    let told = ws.workspace.ends_to_tell(&GroupCtx { actor: &actor, today: ws.today(), limits: &ws.limits });
    let line = |end: EndToTell| {
        let group = ws.workspace.groups.get(&end.group)?;
        let key = match end.stands {
            EndStands::Coming => "azworkspace-project-ends-line",
            EndStands::Passed => "azworkspace-project-over-line",
        };
        Some(Line {
            id: format!("project-end:{}:waiting", end.group),
            level: Level::Warn,
            source: group_name(group),
            words: Words::new(key).arg("date", date_words(end.day)).arg("count", end.people),
            fix: None,
            place: Place::Group(end.group),
        })
    };
    told.into_iter().filter_map(line).collect()
}

#[cfg(test)]
#[path = "ws_project_end_test.rs"]
mod ws_project_end_test;

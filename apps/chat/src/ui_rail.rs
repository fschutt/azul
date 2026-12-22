//! The teams at the left edge: the direct messages first, a line, a team under the other, the plus. A mark at the edge says which one is
//! shown and which has something new, the red number how much of it is for the person.

use azul::{dom::AccessibilityRole, prelude::*, str::String as AzString};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces::clickable_as,
};

use crate::{
    actions::{self, Action},
    ids,
    look::{count, div, icon, team_face, tipped},
    over::MenuOf,
    ui::{ChatApp, Facts},
};

/// The rail.
pub(crate) fn rail(s: &ChatApp, app: &RefAny, facts: &Facts) -> Dom {
    let home = s.team.is_none();
    let mut items = vec![
        item(
            app,
            div(if home { "c-team plain home on" } else { "c-team plain home" }, vec![icon("forum")]),
            &t("azchat-section-direct"),
            ids::RAIL_HOME,
            Action::Team(None),
            home,
            facts.unread_in(None),
        ),
        div("c-railline", Vec::new()),
    ];
    for (i, team) in s.index.teams.iter().enumerate() {
        items.push(item(
            app,
            team_face(&team.name, "c-team"),
            &team.name,
            ids::rail_team(i),
            Action::Team(Some(team.id.clone())),
            s.team.as_deref() == Some(team.id.as_str()),
            facts.unread_in(Some(&team.id)),
        ));
    }
    items.push(item(app, div("c-team plain add", vec![icon("add")]), &t("azchat-add"), ids::RAIL_ADD, Action::Menu(MenuOf::Add), false, (0, 0)));
    div("c-rail", items).with_id(ids::RAIL)
}

fn item(app: &RefAny, face: Dom, name: &str, id: AzString, action: Action, on: bool, unread: (usize, usize)) -> Dom {
    let spoken = if unread.0 > 0 {
        format!("{name}, {}", t_args("azchat-status-unread", &[("count", Arg::from(unread.0))]))
    } else {
        name.to_string()
    };
    let face = tipped(
        clickable_as(face.with_id(id), &spoken, AccessibilityRole::PageTab, actions::action_ref(app, action), actions::on_action),
        name.to_string(),
    );
    let mut parts = vec![face];
    if on || unread.0 > 0 {
        parts.push(div(if on { "c-mark tall" } else { "c-mark" }, Vec::new()));
    }
    if let Some(number) = count(unread.1) {
        // as wide as its figures: a box that hangs on one side of its place takes all the room there is
        let width = match unread.1 {
            0..=9 => 22,
            10..=99 => 28,
            _ => 36,
        };
        // it hangs over the corner of the tile and takes no room of the row, so the tile stays in the middle
        parts.push(div("c-railcount", vec![number]).with_css(format!("width: {width}px; margin-right: {}px;", 20 - width)));
    }
    div("c-railrow", parts)
}

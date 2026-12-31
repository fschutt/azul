use std::path::PathBuf;

use azworkspace_core::{groups::day_of, groups_ops::sample_with_groups, limits::Limits};

use super::*;
use crate::{
    has_id,
    ws::{Services, Sheet},
    ws_groups::{self, GroupSheet},
    ws_lines::Kind,
    ws_nav::{Section, View},
};

/// The day on which the sample is made. Its project "Release 2.0" ends 80 days later. Clara is an admin of it, and nobody owns it.
fn first_day() -> u32 {
    day_of(1_800_000_000)
}

fn window(today: u32) -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_groups(), Limits::default(), Services::sample(), None);
    ws.groups_ui.today = Some(today);
    ws
}

fn project(ws: &Ws) -> Group {
    ws.workspace.groups.groups.iter().find(|group| group.name == "Release 2.0").cloned().expect("the project")
}

fn person(ws: &Ws, name: &str) -> String {
    ws.workspace.people.iter().find(|person| person.name == name).map(|person| person.id.clone()).expect("a person")
}

fn go(ws: &mut Ws, act: PeopleAct) {
    let mut out = Vec::new();
    ws_groups::reduce(ws, act, &mut out);
}

#[test]
fn a_project_that_is_over_says_so_and_lists_who_waits_for_a_later_day() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(());
    let end = first_day() + 80;
    let ws = window(end - 1);
    let (group, held_out) = (project(&ws), format!("workspace-group-held-out-{}", project(&ws).id));
    assert_eq!(day_words(&group, end, end - 1), "Ends 5 Apr");
    assert_eq!(day_words(&group, end, end), "Over since 5 Apr");
    assert!(!has_id(&crate::ws_groups_ui::detail(&ws, &app, &group.id), &held_out));
    let ws = window(end);
    assert!(has_id(&crate::ws_groups_ui::detail(&ws, &app, &group.id), &held_out));
}

#[test]
fn an_admin_of_the_project_has_no_button_to_move_its_day() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(());
    let mut ws = window(first_day());
    let group = project(&ws);
    let button = format!("workspace-group-end-{}-90", group.id);
    assert!(row(&ws, &app, &group).is_some_and(|row| has_id(&row, &button)), "an owner of the workspace");
    ws.groups_ui.actor = Some(person(&ws, "Clara Example"));
    assert!(row(&ws, &app, &group).is_some_and(|row| !has_id(&row, &button)));
    go(&mut ws, PeopleAct::SetEnd { group: group.id.clone(), days: None });
    assert_eq!(project(&ws).ends_on, group.ends_on);
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-groups-not-allowed"));
}

#[test]
fn a_line_tells_of_the_end_a_week_before_and_opens_the_project() {
    let _words = crate::l10n::in_english();
    let end = first_day() + 80;
    let said = |today: u32| -> Vec<String> { lines(&window(today)).iter().map(|line| format!("{}: {}", line.source, crate::ws_look::say(&line.words))).collect() };
    assert!(said(end - 8).is_empty());
    assert_eq!(said(end - 7), ["Release 2.0: Ends 5 Apr. 1 person loses access then"], "Emil's own time ended before");
    assert_eq!(said(end), ["Release 2.0: Over since 5 Apr. 1 person has no access any more"]);
    let mut ws = window(end - 7);
    let line = lines(&ws).remove(0);
    assert_eq!(line.kind(), Kind::Begun, "it is no fault");
    assert!(ws.found_lines().contains(&line));
    let group = project(&ws).id;
    assert_eq!(line.place, Place::Group(group.clone()));
    for phone in [false, true] {
        ws.phone = phone;
        ws_groups::show(&mut ws, &group);
        assert_eq!((ws.section, ws.view(), ws.groups_ui.group.as_deref()), (Section::People, View::Groups, Some(group.as_str())));
        assert_eq!(ws.sheet == Sheet::Groups(GroupSheet::Detail { group: group.clone() }), phone);
    }
    // Clara is an admin of the project. She loses the access, and she cannot move the day.
    ws.groups_ui.actor = Some(person(&ws, "Clara Example"));
    assert!(lines(&ws).is_empty());
}

#[test]
fn nobody_new_is_put_into_a_project_that_is_over() {
    let mut ws = window(first_day() + 80);
    let (group, dora) = (project(&ws).id, person(&ws, "Dora Example"));
    go(&mut ws, PeopleAct::Sheet(GroupSheet::Add { group: group.clone() }));
    go(&mut ws, PeopleAct::PickPerson(dora));
    go(&mut ws, PeopleAct::AddMember(group));
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-groups-project-over"));
}

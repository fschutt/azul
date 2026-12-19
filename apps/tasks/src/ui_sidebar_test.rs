//! What the sidebar shows of the state: the rows the plan makes from the app's lists and tasks.

use std::sync::Arc;

use azul_pim::testing::TempDir;
use azul_storage::LocalDrive;

use super::*;
use crate::{model::Task, model::TaskList, state};

fn app() -> (Tasks, TempDir) {
    let dir = TempDir::create();
    let s = Tasks::new(Arc::new(LocalDrive::new(&dir.0)), dir.0.clone(), View::Smart(Smart::Today));
    (s, dir)
}

fn list(id: &str, name: &str, order: i64, group: &str) -> TaskList {
    let mut l = TaskList::new(id.into(), name.into(), order);
    l.group = group.into();
    l
}

fn task(id: &str, list: &str, now: chrono::NaiveDateTime) -> Task {
    Task::new(id.into(), list.into(), id.into(), now)
}

fn labels(sections: &[nav::NavSection], kind: nav::SectionKind) -> Vec<String> {
    sections
        .iter()
        .find(|s| s.kind == kind)
        .map(|s| s.rows.iter().map(|r| r.label.clone()).collect())
        .unwrap_or_default()
}

#[test]
fn the_sidebar_lists_the_smart_lists_the_lists_in_their_groups_and_the_tags() {
    let _words = crate::l10n::in_english();
    let (mut s, _dir) = app();
    let now = state::now();
    s.lists = vec![
        list("a", "Work", 1, ""),
        list("b", "Design", 2, "Launch"),
        list("c", "Website", 3, "Launch"),
    ];
    let mut t = task("t1", "a", now);
    t.add_tag("home");
    s.tasks.push(t);
    let sections = sections_of(&s, now, false);
    assert_eq!(
        labels(&sections, nav::SectionKind::Smart),
        vec!["Today", "Upcoming", "Scheduled", "Flagged", "All", "Completed"]
    );
    assert_eq!(
        labels(&sections, nav::SectionKind::Lists),
        vec!["Work", "Launch", "Design", "Website", "New list"]
    );
    assert_eq!(labels(&sections, nav::SectionKind::Tags), vec!["#home"]);
}

#[test]
fn the_row_of_the_shown_view_is_lit_and_a_missing_list_lights_none() {
    let _words = crate::l10n::in_english();
    let (mut s, _dir) = app();
    let now = state::now();
    s.lists = vec![list("a", "Work", 1, "")];
    s.view = View::List("a".into());
    let sections = sections_of(&s, now, false);
    let lit: Vec<&str> = sections
        .iter()
        .flat_map(|sec| sec.rows.iter().filter(|r| r.selected).map(|r| r.label.as_str()))
        .collect();
    assert_eq!(lit, vec!["Work"]);
    s.view = View::List("gone".into());
    let sections = sections_of(&s, now, false);
    assert!(sections.iter().all(|sec| sec.rows.iter().all(|r| !r.selected)));
}

#[test]
fn a_lists_count_is_its_open_tasks_and_completed_shows_none() {
    let _words = crate::l10n::in_english();
    let (mut s, _dir) = app();
    let now = state::now();
    s.lists = vec![list("a", "Work", 1, "")];
    s.tasks.push(task("t1", "a", now));
    let mut done = task("t2", "a", now);
    done.completed = Some(now);
    s.tasks.push(done);
    let sections = sections_of(&s, now, false);
    let work = sections.iter().find(|sec| sec.kind == nav::SectionKind::Lists).map(|sec| sec.rows[0].badge.clone());
    assert_eq!(work.as_deref(), Some("1"), "the completed task is not open");
    let completed = sections[0].rows.iter().find(|r| r.label == "Completed").map(|r| r.badge.clone());
    assert_eq!(completed.as_deref(), Some(""));
}

#[test]
fn a_folded_group_hides_its_lists() {
    let _words = crate::l10n::in_english();
    let (mut s, _dir) = app();
    let now = state::now();
    s.lists = vec![list("b", "Design", 2, "Launch")];
    s.folded_groups.insert("Launch".into());
    let sections = sections_of(&s, now, false);
    assert_eq!(labels(&sections, nav::SectionKind::Lists), vec!["Launch", "New list"]);
    assert_eq!(group_name(&s, 0).as_deref(), Some("Launch"));
    assert_eq!(group_name(&s, 1), None);
}

#[test]
fn the_dark_modes_list_colors_are_lighter_twins() {
    let _words = crate::l10n::in_english();
    let (mut s, _dir) = app();
    let now = state::now();
    s.lists = vec![list("a", "Work", 1, "")];
    let tint = |dark: bool| {
        sections_of(&s, now, dark)
            .iter()
            .find(|sec| sec.kind == nav::SectionKind::Lists)
            .and_then(|sec| sec.rows[0].tint)
    };
    assert_ne!(tint(false), tint(true));
    assert!(tint(false).is_some());
}

//! The quick group of a sidebar cut to the room of a window.

use azul::widgets::SidebarQuickAction;

use super::*;

fn sidebar_with(names: &[&str]) -> Sidebar {
    Sidebar::create().with_quick_access(names.iter().enumerate().map(|(i, name)| SidebarQuickAction::create(*name, "add").with_tag(i)).collect::<Vec<_>>())
}

fn names_of(sidebar: &Sidebar) -> Vec<String> {
    sidebar.quick_access.as_slice().iter().map(|q| q.label.as_str().to_string()).collect()
}

#[test]
fn a_sidebar_that_fits_is_left_as_it_is() {
    let note = RailNote::default();
    let sidebar = fit_to(sidebar_with(&["view", "size", "mark", "ink"]), 1, 5, "AzTest", &note);
    assert_eq!(names_of(&sidebar), ["view", "size", "mark", "ink"]);
}

#[test]
fn the_buttons_of_the_app_stay_and_the_first_of_the_others_go() {
    let note = RailNote::default();
    let sidebar = fit_to(sidebar_with(&["view", "size", "mark", "ink"]), 1, 3, "AzTest", &note);
    assert_eq!(names_of(&sidebar), ["view", "mark", "ink"]);
    let sidebar = fit_to(sidebar_with(&["view", "size", "mark", "ink"]), 1, 0, "AzTest", &note);
    assert_eq!(names_of(&sidebar), ["view"], "the app's own button stays even when the window holds none");
}

#[test]
fn a_group_without_buttons_of_the_app_keeps_the_last_ones() {
    let note = RailNote::default();
    let sidebar = fit_to(sidebar_with(&["fill", "percent", "undo", "function", "chart"]), 0, 3, "AzTest", &note);
    assert_eq!(names_of(&sidebar), ["undo", "function", "chart"]);
    let sidebar = fit_to(sidebar_with(&["fill", "percent", "undo", "function", "chart"]), 0, 0, "AzTest", &note);
    assert!(names_of(&sidebar).is_empty());
}

#[test]
fn what_stays_and_how_many_go() {
    let (sidebar, out) = kept(sidebar_with(&["search", "flag", "done", "new"]), 0, 2);
    assert_eq!((names_of(&sidebar), out), (vec![String::from("done"), String::from("new")], 2));
    assert_eq!(kept(sidebar_with(&["search", "new"]), 0, 2).1, 0);
}

#[test]
fn the_tags_of_the_kept_buttons_are_their_own() {
    let note = RailNote::default();
    let sidebar = fit_to(sidebar_with(&["a", "b", "c", "d"]), 0, 2, "AzTest", &note);
    let tags: Vec<usize> = sidebar.quick_access.as_slice().iter().map(|q| q.tag).collect();
    assert_eq!(tags, [2, 3], "a tap still names the button it was, not its place");
}

#[test]
fn the_note_has_seen_the_number_left_out() {
    let note = RailNote::default();
    let _ = fit_to(sidebar_with(&["a", "b", "c"]), 0, 1, "AzTest", &note);
    assert!(!note.changed(2), "said when the rail was cut");
    let _ = fit_to(sidebar_with(&["a", "b", "c"]), 0, 3, "AzTest", &note);
    assert!(!note.changed(0), "nothing to say when all fit again");
}

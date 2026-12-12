use super::*;

#[test]
fn a_split_shows_the_same_file_with_the_focus_in_the_new_pane_on_the_right() {
    let panes = Panes::split("src/main.rs", &7_u32);
    assert_eq!(panes.ident, "src/main.rs");
    assert_eq!(panes.view, 7);
    assert!(!panes.other_right, "the pane out of focus is the left one");
}

#[test]
fn a_swap_gives_the_other_pane_and_keeps_the_one_left() {
    let mut panes = Panes::split("a.rs", &1_u32);
    // the user is in "b.rs" (view 5) and moves the focus to the other pane
    let (ident, view) = panes.swap("b.rs", &5);
    assert_eq!((ident.as_str(), view), ("a.rs", 1));
    assert_eq!((panes.ident.as_str(), panes.view), ("b.rs", 5));
    assert!(panes.other_right, "the pane out of focus is now the right one");
    // and back
    let (ident, view) = panes.swap("a.rs", &2);
    assert_eq!((ident.as_str(), view), ("b.rs", 5));
    assert_eq!((panes.ident.as_str(), panes.view), ("a.rs", 2));
    assert!(!panes.other_right);
}

#[test]
fn every_command_has_its_own_name_label_and_icon() {
    let mut names: Vec<&str> = ALL.iter().map(|c| c.name()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), ALL.len());
    for c in ALL {
        assert!(c.label().starts_with("azcode-pane-"));
        assert!(!c.icon().is_empty());
        assert!(c.needs_file());
    }
}

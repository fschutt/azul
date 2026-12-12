use super::*;
use crate::l10n::in_english;

#[test]
fn the_pills_of_the_pictures() {
    let _words = in_english();
    assert_eq!(RepoTab::Code.label(None, false), "Code");
    assert_eq!(RepoTab::Issues.label(Some(42), false), "Issues 42");
    assert_eq!(RepoTab::Pulls.label(Some(7), false), "Pull requests 7");
    assert_eq!(RepoTab::Pulls.label(Some(7), true), "PRs 7");
    assert_eq!(RepoTab::Actions.label(None, false), "Actions");
    assert_eq!(RepoTab::Issues.label(Some(1234), false), "Issues 1,234");
}

#[test]
fn every_tab_has_a_name_and_an_icon_the_font_has() {
    let _words = in_english();
    assert_eq!(ALL.len(), 5);
    for tab in ALL {
        assert!(!tab.label(None, false).starts_with("azforge-"), "{tab:?} has no English name");
        assert!(!tab.icon().is_empty());
    }
}

#[test]
fn the_icons_are_material_icons() {
    let names: Vec<&str> = material_icons::ALL_ICONS.iter().map(material_icons::icon_to_html_name).collect();
    for tab in ALL {
        assert!(names.contains(&tab.icon()), "{} is no Material icon", tab.icon());
    }
}

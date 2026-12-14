use super::*;

#[test]
fn every_command_has_a_label_a_category_and_a_name_of_its_own() {
    let mut names: Vec<&str> = ACTIONS.iter().map(|a| a.name()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), ACTIONS.len(), "no two commands share a name");
    for &a in &ACTIONS {
        assert!(!a.label().is_empty() && !a.category().is_empty() && !a.icon().is_empty(), "{a:?}");
    }
    assert_eq!(Action::OpenFolder.keys(), "Mod+K Mod+O", "VSCode's chord");
    assert_eq!(Action::ToggleTerminal.keys(), "Ctrl+`");
}

#[test]
fn the_commands_that_act_on_the_file_in_front_are_the_ones_the_repository_page_holds_back() {
    for action in [
        Action::Undo,
        Action::Find,
        Action::GoToLine,
        Action::KillRegion,
        Action::FormatFile,
        Action::Text(TextCommand::KillLine),
        Action::Pane(PaneCommand::SplitRight),
        Action::Nav(NavCommand::GoToDefinition),
    ] {
        assert!(acts_on_file(action), "{action:?}");
    }
    for action in [
        Action::OpenFolder,
        Action::QuickOpen,
        Action::ShowExplorer,
        Action::Save,
        Action::ToggleTerminal,
        Action::Repo(RepoCommand::Hide),
        Action::Nav(NavCommand::GoToSymbol),
    ] {
        assert!(!acts_on_file(action), "{action:?}");
    }
}

#[test]
fn a_mac_shows_the_completion_key_the_system_leaves_to_the_app() {
    let shown = Action::Nav(NavCommand::Complete).keys();
    assert_eq!(shown, if cfg!(target_os = "macos") { "Alt+Escape" } else { "Ctrl+Space" });
    assert!(!cfg!(target_os = "macos") || !shown.contains("Space"), "Ctrl+Space is the input source switch of a Mac");
}

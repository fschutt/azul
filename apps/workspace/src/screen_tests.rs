//! The screen a start opens: the choice on a computer and on a phone, and that `--screen` wins.

use super::*;

#[test]
fn a_computer_opens_the_wizard_on_a_first_run_the_apps_when_some_are_installed_and_the_workspace_once_started() {
    assert_eq!(choose_screen(None, false, false, false, false), Screen::Wizard);
    assert_eq!(choose_screen(Some("auto"), false, false, false, false), Screen::Wizard);
    assert_eq!(choose_screen(None, false, true, false, false), Screen::Apps);
    assert_eq!(choose_screen(None, false, false, true, false), Screen::Apps);
    assert_eq!(choose_screen(None, true, true, false, false), Screen::Workspace);
    assert_eq!(choose_screen(None, true, false, true, false), Screen::Workspace);
}

#[test]
fn a_phone_opens_the_workspace_on_every_start_and_never_the_install_wizard() {
    for started_before in [false, true] {
        for any_app in [false, true] {
            for applying in [false, true] {
                assert_eq!(choose_screen(None, started_before, any_app, applying, true), Screen::Workspace, "{started_before} {any_app} {applying}");
                assert_eq!(choose_screen(Some("auto"), started_before, any_app, applying, true), Screen::Workspace);
            }
        }
    }
}

#[test]
fn the_screen_the_user_names_wins_on_both() {
    for on_phone in [false, true] {
        assert_eq!(choose_screen(Some("wizard"), true, true, true, on_phone), Screen::Wizard);
        assert_eq!(choose_screen(Some("apps"), false, false, false, on_phone), Screen::Apps);
        assert_eq!(choose_screen(Some("settings"), false, false, false, on_phone), Screen::Settings);
        assert_eq!(choose_screen(Some("workspace"), false, false, false, on_phone), Screen::Workspace);
    }
}

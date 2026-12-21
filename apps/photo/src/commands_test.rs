use super::*;

#[test]
fn what_takes_the_open_document_away_asks_first_and_an_edit_does_not() {
    for command in [
        Command::Open,
        Command::OpenSample,
        Command::OpenRecent("u".into()),
        Command::NewImageCreate,
        Command::CloseDocument,
    ] {
        assert!(leaves_document(&command), "{command:?} replaces the document");
    }
    for command in [Command::Save, Command::Place, Command::Sheet(Sheet::NewImage), Command::Undo] {
        assert!(!leaves_document(&command), "{command:?} keeps it");
    }
}

#[test]
fn the_start_page_runs_no_command_on_the_document_it_does_not_show() {
    for command in [Command::Undo, Command::Clear, Command::Save, Command::Sheet(Sheet::Export)] {
        assert!(!works_on_start(&command), "{command:?}");
    }
    for command in [Command::Open, Command::Sheet(Sheet::NewImage), Command::CloseSheet, Command::Settings] {
        assert!(works_on_start(&command), "{command:?}");
    }
}

#[test]
fn enter_is_the_ok_button_of_every_sheet_that_has_one() {
    assert_eq!(sheet_ok(Sheet::Export), Some(Command::ExportApply));
    assert_eq!(sheet_ok(Sheet::NewImage), Some(Command::NewImageCreate));
    assert_eq!(sheet_ok(Sheet::About), None);
}

#[test]
fn a_size_no_computer_holds_is_refused() {
    assert_eq!(size_from_form(1920.4, 1080.0), Some((1920, 1080)));
    assert_eq!(size_from_form(0.0, -3.0), Some((1, 1)));
    assert_eq!(size_from_form(f32::NAN, 10.0), Some((1, 10)));
    assert_eq!(size_from_form(16384.0, 16384.0), Some((16384, 16384)));
    assert_eq!(size_from_form(30000.0, 30000.0), None, "3.4 GiB for one layer");
}

#[test]
fn the_other_side_follows_in_proportion() {
    assert_eq!(in_proportion(960.0, 1920, 1080), 540.0);
    assert_eq!(in_proportion(540.0, 1080, 1920), 960.0);
    assert_eq!(in_proportion(1.0, 1920, 1080), 1.0, "never empty");
}

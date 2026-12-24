//! The bar's shell state without a window.

use super::*;

/// A fresh bar has run nothing, shows no output and has no lines to bring back.
#[test]
fn a_fresh_bar_runs_nothing() {
    let bar = CommandBar::default();
    assert!(!bar.running());
    assert!(bar.run.is_none());
    assert!(!bar.output_open);
    assert!(bar.notice.is_none());
    assert!(bar.bar.history().entries().is_empty());
}

/// The history file of an earlier version held the lines in the clear: it goes at the start, and a data tree that has none
/// is left alone.
#[test]
fn the_history_file_of_an_earlier_version_is_removed() {
    let dir = azul_storage::testing::TempDir::new("azdrive-old-history");
    let drive = LocalDrive::new(dir.path().to_path_buf());
    remove_old_history(&drive);
    drive.put(OLD_HISTORY_KEY, b"/sh export TOKEN=sesame\n").unwrap();
    drive.put(crate::SETTINGS_KEY, b"{}").unwrap();
    remove_old_history(&drive);
    assert!(drive.get(OLD_HISTORY_KEY).is_err());
    assert!(!dir.path().join(OLD_HISTORY_KEY).exists());
    assert!(drive.get(crate::SETTINGS_KEY).is_ok(), "the settings beside it stay");
}

/// No code of the bar writes a line to the disk: a line may hold a secret.
#[test]
fn no_line_of_the_bar_is_written_to_the_disk() {
    let source = include_str!("ui_command_bar.rs");
    for call in [".put(", ".put_from(", "fs::write", "durable::", "File::create"] {
        assert!(!source.contains(call), "ui_command_bar.rs calls {call}");
    }
}

/// The box around the output's TerminalView is positioned and fills the pane, so the absolute view fills that box
/// and not the window.
#[test]
fn the_output_view_sits_in_a_positioned_box_that_fills_the_pane() {
    assert!(OUTPUT_BODY.contains("position: relative;") && OUTPUT_BODY.contains("flex-grow: 1;"));
    assert!(!OUTPUT_GROUND.contains("position:") && OUTPUT_GROUND.contains("box-sizing: border-box;"));
}

/// A window with its own `--home` calls that folder `~` in the prompt of the output, not the user's home folder.
#[test]
fn the_home_drive_folder_is_what_the_prompt_calls_tilde() {
    let drive = Some(PathBuf::from("/data/Azlin/drive-home"));
    let user = Some(PathBuf::from("/home/runner"));
    let home = home_of(drive, user.clone());
    assert_eq!(home.as_deref(), Some(std::path::Path::new("/data/Azlin/drive-home")));
    let prompt = pane::tilde_folder(std::path::Path::new("/data/Azlin/drive-home/Garden"), home.as_deref());
    assert_eq!(prompt, "~/Garden");
    // A bucket has no folder: the user's home folder is the fallback.
    assert_eq!(home_of(None, user), Some(PathBuf::from("/home/runner")));
}

/// The root of the foot holds the window's key handler in every state; with nothing in it, it has no padding, no border and no ground, so
/// the window ends with its pane.
#[test]
fn a_root_with_nothing_in_it_takes_no_room() {
    let empty = root_css(false);
    assert_eq!(empty, "display: flex; flex-direction: column; flex-shrink: 0;");
    for word in ["padding", "border", "background", "min-height"] {
        assert!(!empty.contains(word), "{word} in {empty}");
    }
    assert_eq!(root_css(true), BAR, "with a line, an output or a notice the strip has its border and ground");
}

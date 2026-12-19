//! The bar's shell state without a window.

use super::*;

/// A fresh bar has run nothing, shows no output and keeps no history until the file is read.
#[test]
fn a_fresh_bar_runs_nothing() {
    let bar = CommandBar::default();
    assert!(!bar.running());
    assert!(bar.run.is_none());
    assert!(!bar.output_open);
    assert!(bar.notice.is_none());
    assert_eq!(bar.history_file, HistoryFile::Unread);
    assert!(bar.bar.history().entries().is_empty());
}

/// The box around the output's TerminalView is positioned and as tall as the pane, so the absolute view fills that box
/// and not the window.
#[test]
fn the_output_view_sits_in_a_positioned_box_of_the_panes_height() {
    let css = output_body_css();
    assert!(css.contains("position: relative;"), "{css}");
    assert!(css.contains(&format!("height: {OUTPUT_PX}px;")), "{css}");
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

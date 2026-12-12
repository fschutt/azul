//! The bar's host glue without a window: the history file of the old bar read as the new bar's lines.

use super::*;

#[test]
fn a_shell_line_of_the_old_bar_becomes_a_sh_command() {
    assert_eq!(migrate_history("git status\nls -la\n"), "/sh git status\n/sh ls -la\n");
    assert_eq!(migrate_history("/usr/bin/env ls\n"), "/sh /usr/bin/env ls\n", "a path to a program is a shell line");
}

#[test]
fn an_action_stays_a_colon_command_becomes_a_slash_command_and_a_search_is_dropped() {
    assert_eq!(migrate_history("/status\n/git log -1\n"), "/status\n/git log -1\n");
    assert_eq!(migrate_history(":options\n:new window\n"), "/options\n/new window\n");
    assert_eq!(migrate_history("?tax\n?\n"), "", "the recent searches keep the searches");
    assert_eq!(migrate_history("/\n"), "/help\n", "a bare slash was the list of actions");
}

#[test]
fn blank_lines_are_dropped_and_the_order_is_kept() {
    assert_eq!(migrate_history("ls\n\n:about\n  \nmake\n"), "/sh ls\n/about\n/sh make\n");
    assert_eq!(migrate_history(""), "");
}

#[test]
fn a_migrated_file_is_a_history_the_bar_walks() {
    let history = azul_appkit::command_bar_rules::History::from_text(&migrate_history("ls\n:about\n"), 10);
    assert_eq!(history.entries(), ["/sh ls", "/about"]);
}

#[test]
fn a_result_says_the_folder_it_is_in() {
    assert_eq!(result_folder("docs/notes.txt"), "docs");
    assert_eq!(result_folder("docs/sub/report.md"), "docs/sub");
    assert_eq!(result_folder("notes.txt"), "/", "a file at the root of its drive");
    assert_eq!(result_folder("docs/sub/"), "docs", "a folder's key ends with a slash: it is in its parent");
}

#[test]
fn a_result_of_this_pc_says_its_folder_in_its_drive() {
    let key = crate::find::pc_key("home", "docs/notes.txt");
    assert_eq!(result_folder(&key), "docs", "the drive's id is no part of the folder");
}

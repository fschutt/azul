use azlin_foreign_folder::hostile::{self, touch, write, Bed};

use super::*;

#[test]
fn the_branch_is_read_from_the_folder_its_parents_and_a_worktrees_git_file() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("src/deep/a", "")]);
    assert_eq!(branch(&top).as_deref(), Some("main"));
    assert_eq!(branch(&top.join("src/deep")).as_deref(), Some("main"), "a folder inside the repository");
    bed.git(&top, &["worktree", "add", "-q", "-b", "fix/input-bugs", "../second"]);
    assert_eq!(branch(&bed.path().join("second")).as_deref(), Some("fix/input-bugs"));
    bed.git(&top, &["checkout", "-q", "--detach"]);
    assert_eq!(branch(&top), Some(bed.git(&top, &["rev-parse", "--short=7", "HEAD"])));
    assert_eq!(branch(&bed.path()), None, "no repository");
}

#[test]
fn the_changes_of_a_repository_are_listed_with_the_place_of_the_folder() {
    let bed = Bed::new();
    let text = "a line that the rename keeps\n".repeat(20);
    let top = bed.repository("shop", &[("app/src/a", "one\n"), ("app/both", "one\n"), ("gone", ""), ("old", text.as_str())]);
    write(&top, "app/both", "two\n");
    std::fs::rename(top.join("old"), top.join("renamed")).expect("another name");
    bed.git(&top, &["add", "-A"]);
    write(&top, "app/both", "three\n");
    write(&top, "app/src/a", "two\n");
    std::fs::remove_file(top.join("gone")).expect("it was there");
    write(&top, "notes/x", "");
    // another time and the same text is no change
    touch(&top.join("renamed"));
    let Status::Repository { branch, changes, more, prefix } = status(&top.join("app")) else { panic!("a repository") };
    assert_eq!((branch.as_deref(), more, prefix.as_str()), (Some("main"), 0, "app/"));
    let lines: Vec<String> = changes.iter().map(|c| format!("{}{} {}", c.kind.letter(), if c.staged { "+" } else { "" }, c.path)).collect();
    assert_eq!(lines, ["M+ app/both", "M app/both", "M app/src/a", "D gone", "R+ renamed", "U notes/"]);
    assert_eq!(changes[4].from.as_deref(), Some("old"));
    let Status::Repository { prefix, .. } = status(&top) else { panic!("a repository") };
    assert_eq!(prefix, "");
}

/// The folder can come from the internet or from a shared drive, and its settings can name programs.
#[cfg(unix)]
#[test]
fn opening_a_folder_starts_no_program_that_the_folder_names() {
    let bed = Bed::new();
    let acts = hostile::repositories(&bed);
    for act in &acts {
        assert!(act.springs(), "{}: git itself starts no program", act.name);
        let _ = (branch(&act.folder), status(&act.folder));
        assert!(!act.started(), "{}", act.name);
    }
    // the folder of projects that holds them all
    for act in &acts {
        act.set();
    }
    assert!(matches!(status(&bed.path()), Status::Repositories(_)));
    for act in &acts {
        assert!(!act.started(), "{}", act.name);
    }
}

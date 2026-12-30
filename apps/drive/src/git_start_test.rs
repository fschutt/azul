//! Folders that somebody else wrote, and every way in which AzDrive meets git in them.

use std::{path::Path, process::Command};

use azcloud_kit::sync::session::SyncSetup;
use azlin_foreign_folder::{
    changes::Limits,
    hostile::{self, Bed},
    settings::Settings,
    start::{NoStart, IN_A_TERMINAL},
};
use azul_forge::model::ForgeKind;

use super::{hooks_of, hooks_with, may_start, synced_folders, Hooks, NoGit, Start, Words};
use crate::{
    bar_commands::{action_of, outcome, Outcome, COMMANDS},
    command_line::{invocation, Platform},
    git_repo, ui_git,
};

/// What the bar does with a line: a look at the folder, and then the shell. Whether the shell ran it.
fn runs(bed: &Bed, folder: &Path, line: &str, words: Words) -> bool {
    if may_start(folder, &[], line, words).is_err() {
        return false;
    }
    let run = invocation(line, folder, Some("/bin/sh"), Platform::Unix);
    let mut shell = Command::new(&run.program);
    shell.args(&run.args).envs(run.env).current_dir(&run.cwd).env("HOME", bed.path().join("home")).env("GIT_CONFIG_NOSYSTEM", "1");
    // drop: whether git was content is not the question
    let _ = shell.output().expect("the shell runs");
    true
}

/// The outcome of a command of the bar.
fn typed(name: &str, args: &str) -> Outcome {
    let command = COMMANDS.iter().find(|command| command.name == name).expect("a command of the bar");
    outcome(action_of(command.action).expect("its action"), args)
}

#[test]
fn no_way_to_git_starts_a_program_that_the_folder_names() {
    let bed = Bed::new();
    for act in hostile::repositories(&bed) {
        assert!(act.springs(), "{}: git itself starts no program", act.name);

        assert_eq!(typed("status", ""), Outcome::ShowStatus);
        let _ = git_repo::status(&act.folder, &Limits::default());
        assert!(!act.started(), "{}: /status", act.name);

        let Outcome::Run(log) = typed("log", "") else { panic!("the log is a line of ours") };
        let Outcome::Git(status) = typed("git", "status --short") else { panic!("these words are the person's") };
        let switch = format!("{IN_A_TERMINAL} switch --quiet --no-recurse-submodules other");
        let lines = [(log.as_str(), Words::Ours), (switch.as_str(), Words::Ours), (status.as_str(), Words::Typed), ("git status", Words::Typed), ("git diff", Words::Typed)];
        for (line, words) in lines {
            act.set();
            runs(&bed, &act.folder, line, words);
            assert!(!act.started(), "{}: {line}", act.name);
        }

        act.set();
        let _ = ui_git::checkout_pull(&act.folder, &[], ForgeKind::Github, 7);
        assert!(!act.started(), "{}: the check-out of a pull request", act.name);
    }
}

/// A hook needs no setting: a file in the repository is enough.
#[test]
fn a_hook_of_the_folder_does_not_run() {
    let bed = Bed::new();
    let top = bed.repository("hook", &[("a.txt", "one\n")]);
    let (program, marker) = bed.program("hook", "");
    std::fs::create_dir_all(top.join(".git/hooks")).unwrap();
    std::fs::copy(&program, top.join(".git/hooks/post-checkout")).unwrap();
    bed.git(&top, &["checkout", "-q", "-b", "by-git"]);
    assert!(std::fs::remove_file(&marker).is_ok(), "git itself starts the hook");
    assert!(runs(&bed, &top, "git checkout -q -b typed", Words::Typed));
    assert!(runs(&bed, &top, &format!("{IN_A_TERMINAL} switch --quiet --create ours"), Words::Ours));
    assert_eq!(bed.git(&top, &["branch", "--show-current"]), "ours", "both lines ran");
    assert!(!marker.exists());
}

/// A commit without its `pre-commit` looks like one that passed it.
#[test]
fn a_command_whose_hooks_do_not_run_says_so() {
    let bed = Bed::new();
    let top = bed.repository("hooks", &[("a.txt", "one\n")]);
    let with = |settings: &'static str, line: &str| {
        hooks_with(&top, &Start::Line(line.to_string(), Words::Typed), |_| Ok(Settings::read(settings).expect("settings of the test")))
    };
    let typed = |line: &str| with("", line);
    hostile::write(&top, ".git/hooks/pre-commit.sample", "");
    assert_eq!(typed("git commit -m x"), Hooks::NoneMissed, "a sample never runs");
    // the person has one folder of hooks for all repositories
    let for_all = "[core]\n\thooksPath = /home/ada/hooks\n[alias]\n\tci = commit -v\n\tst = status\n\tsave = ci\n";
    for (line, hooks) in [
        ("git commit -m x", Hooks::LeftOut),
        ("git ci -m x", Hooks::LeftOut),
        ("git CI -m x", Hooks::LeftOut),
        ("git save", Hooks::LeftOut),
        ("git st", Hooks::NoneMissed),
    ] {
        assert_eq!(with(for_all, line), hooks, "{line}");
    }
    assert_eq!(with("[core]\n\thooksPath = /dev/null\n", "git commit -m x"), Hooks::NoneMissed);

    hostile::write(&top, ".git/hooks/pre-commit", "#!/bin/sh\n");
    assert_eq!(typed("git commit -m x"), Hooks::LeftOut);
    assert_eq!(typed("make && git push"), Hooks::LeftOut);
    assert_eq!(typed(&format!("{IN_A_TERMINAL} commit -m x")), Hooks::LeftOut);
    assert_eq!(typed("git status"), Hooks::NoneMissed);
    assert_eq!(hooks_of(&top, &Start::Line("git switch other".into(), Words::Ours)), Hooks::NoneMissed);

    std::fs::remove_file(top.join(".git/hooks/pre-commit")).unwrap();
    bed.git(&top, &["config", "core.hooksPath", ".husky/_"]);
    assert_eq!(typed("git commit -m x"), Hooks::LeftOut, "the hooks are in a folder of their own");
}

/// The settings of a synced folder can be harmless now and name a program a second later.
#[test]
fn git_starts_in_no_folder_that_a_drive_writes_into() {
    let bed = Bed::new();
    let top = bed.repository("team/design", &[("a.txt", "one\n"), ("sub/b.txt", "two\n")]);
    let own = bed.repository("own", &[("a.txt", "one\n")]);
    let team = bed.path().join("team");
    let backup = SyncSetup { backup: true, ..SyncSetup::new("drive", "", &own) };
    let synced = synced_folders(&[SyncSetup::new("drive", "", &team), backup]);
    assert_eq!(synced, [team.clone()], "nothing comes down into a folder that is only backed up");

    let link = bed.path().join("link");
    std::os::unix::fs::symlink(&top, &link).unwrap();
    // the files are here, and the repository with its settings is in the synced folder
    bed.git(&top, &["worktree", "add", "-q", "-b", "beside", bed.path().join("beside").to_str().unwrap()]);
    for folder in [top.clone(), top.join("sub"), link, bed.path().join("beside")] {
        for words in [Words::Ours, Words::Typed] {
            assert_eq!(may_start(&folder, &synced, "git status", words), Err(NoGit::Synced(team.clone())), "{}", folder.display());
        }
        assert!(ui_git::checkout_pull(&folder, &synced, ForgeKind::Github, 7).is_err());
    }
    assert_eq!(may_start(&own, &synced, "git status", Words::Typed), Ok(()));
    assert_eq!(may_start(&bed.folder("no-repository"), &synced, "git init", Words::Typed), Ok(()));
}

#[test]
fn a_typed_word_that_the_folder_gives_a_meaning_is_refused() {
    let bed = Bed::new();
    let top = bed.repository("alias", &[("a.txt", "one\n")]);
    let (program, marker) = bed.program("alias", "");
    bed.git(&top, &["config", "alias.st", &format!("!{}", program.display())]);
    bed.git(&top, &["st"]);
    assert!(std::fs::remove_file(&marker).is_ok(), "git itself starts the alias");
    assert!(!runs(&bed, &top, "git st", Words::Typed));
    assert!(!marker.exists());
    let Outcome::Git(line) = typed("git", "st") else { panic!("these words are the person's") };
    for line in ["git st", "ls && git st", line.as_str()] {
        let why = may_start(&top, &[], line, Words::Typed);
        assert!(matches!(&why, Err(NoGit::Repository(NoStart::Names { setting, .. })) if setting == "alias.st"), "{line}: {why:?}");
    }
    // nobody has looked at the settings there
    assert_eq!(may_start(&top, &[], "cd part && git status", Words::Typed), Err(NoGit::AnotherFolder));
    assert_eq!(may_start(&top, &[], "git status", Words::Ours), Ok(()), "a word of git itself comes before an alias");
    bed.git(&top, &["config", "--unset", "alias.st"]);
    assert_eq!(may_start(&top, &[], "git status", Words::Typed), Ok(()));
    let why = may_start(&top, &[], "git --git-dir=part/.git status", Words::Typed);
    assert!(matches!(&why, Err(NoGit::Repository(NoStart::Command(_)))), "{why:?}");
}

#[test]
fn the_status_names_the_branch_and_the_changed_files() {
    let bed = Bed::new();
    let top = bed.repository("changes", &[("a.txt", "one\n"), ("b.txt", "two\n")]);
    hostile::write(&top, "a.txt", "another text\n");
    hostile::write(&top, "new/c.txt", "three\n");
    std::fs::remove_file(top.join("b.txt")).unwrap();
    bed.git(&top, &["add", "b.txt"]);
    let found = git_repo::status(&top, &Limits::default()).unwrap().expect("a repository");
    assert_eq!(found.info.head.branch(), Some("main"));
    let mut files = found.files;
    files.sort();
    assert_eq!(files, [" M a.txt", "?? new/", "D  b.txt"]);
    assert_eq!(found.more, 0);
    assert_eq!(git_repo::status(&bed.folder("none"), &Limits::default()), Ok(None));
}

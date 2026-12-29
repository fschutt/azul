use std::{
    fs,
    os::unix::fs::{symlink, PermissionsExt},
    path::Path,
};

use super::{check_command, check_text, path_in, NotStarted, PathIn, StartsFor};
use crate::{
    testdir::TestDir,
    tools::platform::{Account, Os, Platform, RootIs},
};

const ROOT: StartsFor = StartsFor::Job(Account::Root);

/// A disk of a test: the programs of the system, a script of root, and the folder of ada that everybody writes into.
fn disk(dir: &TestDir) -> Platform {
    let root_dir = dir.join("disk");
    for folder in ["usr/bin", "usr/local/sbin", "home/ada"] {
        fs::create_dir_all(root_dir.join(folder)).unwrap();
    }
    for file in ["usr/bin/sh", "usr/bin/tar", "usr/bin/env", "usr/bin/python3.12", "usr/local/sbin/dump", "home/ada/dump.sh"] {
        fs::write(root_dir.join(file), b"").unwrap();
    }
    symlink("/usr/bin/sh", root_dir.join("usr/local/sbin/run")).unwrap();
    for path in ["", "usr", "usr/bin", "usr/local", "usr/local/sbin", "home"] {
        fs::set_permissions(root_dir.join(path), fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::set_permissions(root_dir.join("home/ada"), fs::Permissions::from_mode(0o777)).unwrap();
    let root = RootIs::owner_of(&root_dir);
    Platform { os: Os::Linux, root, account: Account::Root, root_dir, exe: Path::new("/usr/bin/azdrive").to_path_buf() }
}

fn words(command: &[&str]) -> Vec<String> {
    command.iter().map(|word| (*word).to_string()).collect()
}

#[test]
fn root_starts_programs_and_files_that_only_root_can_change() {
    let dir = TestDir::new("started-root");
    let platform = disk(&dir);
    for command in [&["/usr/bin/tar", "-c", "."][..], &["/usr/local/sbin/dump"], &["/usr/bin/sh", "/usr/local/sbin/dump", "--all"]] {
        check_command(&platform, ROOT, &words(command)).unwrap_or_else(|why| panic!("{command:?}: {why}"));
    }
    for command in [
        &["/home/ada/dump.sh"][..],
        &["/usr/bin/sh", "/home/ada/dump.sh"],
        &["/usr/bin/tar", "--use-compress-program=/home/ada/dump.sh"],
        &["/usr/bin/tar", "-I/home/ada/dump.sh"],
        // nothing is there yet: ada makes it tomorrow
        &["/usr/bin/sh", "/home/ada/tomorrow.sh"],
        &["/usr/local/sbin/tomorrow"],
    ] {
        let why = check_command(&platform, ROOT, &words(command)).unwrap_err();
        assert!(matches!(why, NotStarted::Place { .. }), "{command:?}: {why}");
    }
    let why = check_command(&platform, ROOT, &words(&["tar", "-c", "."])).unwrap_err();
    assert!(matches!(why, NotStarted::NoFullPath(_)), "{why}");
    let why = check_command(&platform, ROOT, &words(&["/usr/bin/tar", "-c", "ada/x"])).unwrap_err();
    assert!(matches!(why, NotStarted::Relative(_)), "{why}");
}

#[test]
fn root_runs_no_text_and_no_program_through_another_one() {
    let dir = TestDir::new("started-text");
    let platform = disk(&dir);
    for command in [
        &["/usr/bin/sh", "-c", "/home/ada/dump.sh --all"][..],
        &["/usr/bin/sh", "-c", "dump"],
        &["/usr/bin/sh"],
        &["/usr/bin/python3.12", "-c", "x"],
        &["/usr/bin/env", "dump"],
        // a shell under another name
        &["/usr/local/sbin/run", "-c", "dump"],
    ] {
        let why = check_command(&platform, ROOT, &words(command)).unwrap_err();
        assert!(matches!(why, NotStarted::Interpreter(_)), "{command:?}: {why}");
    }
}

#[test]
fn a_text_of_plain_words_is_judged_as_a_command_and_another_one_is_refused() {
    let dir = TestDir::new("started-hook");
    let platform = disk(&dir);
    check_text(&platform, ROOT, "/usr/local/sbin/dump --all").unwrap();
    let why = check_text(&platform, ROOT, "/home/ada/dump.sh --all").unwrap_err();
    assert!(matches!(why, NotStarted::Place { .. }), "{why}");
    for text in ["/usr/local/sbin/dump; /home/ada/dump.sh", "/usr/local/sbin/dump $(x)", "/usr/local/sbin/dump\n/home/ada/dump.sh"] {
        let why = check_text(&platform, ROOT, text).unwrap_err();
        assert!(matches!(why, NotStarted::ShellText), "{text:?}: {why}");
    }
}

/// A job of the user postgres: a text gives nobody more rights, but a file of ada in it does.
#[test]
fn a_job_of_a_user_runs_a_text_without_a_path() {
    let dir = TestDir::new("started-user");
    let platform = disk(&dir);
    let postgres = StartsFor::Job(Account::User(platform.root.uid + 1));
    check_command(&platform, postgres, &words(&["/usr/bin/sh", "-c", "pg_dump shop | gzip"])).unwrap();
    check_text(&platform, postgres, "psql -c 'checkpoint'").unwrap();
    check_command(&platform, postgres, &words(&["/usr/bin/sh", "-c", "/home/ada/dump.sh"])).unwrap_err();
    check_text(&platform, postgres, "cd /home/ada && dump").unwrap_err();
    // what a person types is the business of this person
    check_command(&platform, StartsFor::Person, &words(&["sh", "-c", "./dump.sh"])).unwrap();
}

#[test]
fn the_path_in_an_argument_starts_at_the_top() {
    for (arg, path) in [
        ("--all", PathIn::NoPath),
        ("/srv/a", PathIn::FromTheTop("/srv/a")),
        ("--file=/srv/a", PathIn::FromTheTop("/srv/a")),
        ("-C/srv/a", PathIn::FromTheTop("/srv/a")),
        ("./a", PathIn::Relative),
        ("--file=../a", PathIn::Relative),
        ("host:/srv/a", PathIn::Relative),
        // the usual command of --post
        ("https://hc.example/x", PathIn::NoPath),
        ("--url=http://hc.example/x", PathIn::NoPath),
        ("https:/srv/a", PathIn::Relative),
    ] {
        assert_eq!(path_in(arg), path, "{arg}");
    }
}

#[test]
fn a_job_in_the_config_folder_of_the_system_is_one_of_the_system() {
    let dir = TestDir::new("started-for");
    let mut platform = disk(&dir);
    let system = Path::new("/etc/azdrive");
    let of = |platform: &Platform, path: &str| StartsFor::of_job(platform, Path::new(path), system);
    assert_eq!(of(&platform, "/root/.config/azdrive/jobs/a.job"), ROOT);
    platform.account = Account::User(7);
    assert_eq!(of(&platform, "/etc/azdrive/jobs/a.job"), StartsFor::Job(Account::User(7)));
    assert_eq!(of(&platform, "/home/ada/.config/azdrive/jobs/a.job"), StartsFor::Person);
}

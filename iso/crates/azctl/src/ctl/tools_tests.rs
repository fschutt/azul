//! How azctl finds the programs it still starts, and what a missing one reads like.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::*;

/// A file system that holds exactly `files`.
fn holds(files: &[&str]) -> impl Fn(&Path) -> bool {
    let set: BTreeSet<PathBuf> = files.iter().map(PathBuf::from).collect();
    move |p: &Path| set.contains(p)
}

#[test]
fn a_program_on_the_path_is_found_before_its_usual_places() {
    let dirs = [PathBuf::from("/home/me/bin"), PathBuf::from("/usr/bin")];
    let found = find_in(
        "ssh",
        &dirs,
        &holds(&["/home/me/bin/ssh", "/usr/bin/ssh"]),
        false,
    );
    assert_eq!(found, Some(PathBuf::from("/home/me/bin/ssh")));
}

#[test]
fn a_program_the_short_path_of_a_window_misses_is_found_in_its_usual_places() {
    // AzCtl started from the Finder gets /usr/bin:/bin:/usr/sbin:/sbin; Homebrew's git is elsewhere
    let mut dirs: Vec<PathBuf> = ["/usr/bin", "/bin"].iter().map(PathBuf::from).collect();
    dirs.extend(Program::Git.usual_dirs());
    let found = find_in("git", &dirs, &holds(&["/opt/homebrew/bin/git"]), false);
    assert_eq!(found, Some(PathBuf::from("/opt/homebrew/bin/git")));
}

#[test]
fn the_macos_git_stub_does_not_count_without_the_command_line_tools() {
    let dirs = [
        PathBuf::from("/usr/bin"),
        PathBuf::from("/opt/homebrew/bin"),
    ];
    // only the stub: it would open the installer's dialog and fail, so git is missing
    assert_eq!(find_in("git", &dirs, &holds(&["/usr/bin/git"]), true), None);
    // the stub and Homebrew's: Homebrew's
    assert_eq!(
        find_in(
            "git",
            &dirs,
            &holds(&["/usr/bin/git", "/opt/homebrew/bin/git"]),
            true
        ),
        Some(PathBuf::from("/opt/homebrew/bin/git"))
    );
    // with the Command Line Tools the stub runs their git
    assert_eq!(
        find_in(
            "git",
            &dirs,
            &holds(&[
                "/usr/bin/git",
                "/Library/Developer/CommandLineTools/usr/bin/git"
            ]),
            true
        ),
        Some(PathBuf::from("/usr/bin/git"))
    );
    // elsewhere /usr/bin/git is a git like any other
    assert_eq!(
        find_in("git", &dirs, &holds(&["/usr/bin/git"]), false),
        Some(PathBuf::from("/usr/bin/git"))
    );
}

#[test]
fn a_missing_program_is_an_error_that_names_it_what_needs_it_and_how_to_get_it() {
    let e = missing(Program::Git, "send the secrets store to its remote");
    let body = super::super::out::error_body(&e).error;
    assert_eq!(body.kind, super::super::out::NOT_CONFIGURED);
    assert!(body.message.contains("git"), "{}", body.message);
    assert!(
        body.message
            .contains("send the secrets store to its remote"),
        "{}",
        body.message
    );
    assert!(
        body.message.contains("install"),
        "no way to get it: {}",
        body.message
    );
    let e = missing(Program::Ssh, "copy the disk image to the rescue system");
    let body = super::super::out::error_body(&e).error;
    assert!(
        body.message.contains("OpenSSH") && body.message.contains("ssh"),
        "{}",
        body.message
    );
}

#[test]
fn a_program_on_the_runs_own_path_is_found_and_one_nowhere_is_the_named_error() {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join(Program::Scp.file_name());
    std::fs::write(&bin, "").unwrap();
    let io = crate::Io::new(std::io::sink(), std::io::sink()).with_var("PATH", dir.path());
    let (_run, _entered) = crate::ctx::begin(io);
    assert_eq!(find(Program::Scp).as_deref(), Some(bin.as_path()));
    assert!(command(Program::Scp, "copy node.toml").is_ok());

    let empty = tempfile::tempdir().unwrap();
    let io = crate::Io::new(std::io::sink(), std::io::sink()).with_var("PATH", empty.path());
    let (_run, _entered) = crate::ctx::begin(io);
    let usual_has_it = Program::Scp
        .usual_dirs()
        .iter()
        .any(|d| d.join(Program::Scp.file_name()).is_file());
    if !usual_has_it {
        let e = command(Program::Scp, "copy node.toml").expect_err("scp is nowhere");
        assert!(format!("{e:#}").contains("scp"), "{e:#}");
    }
}

#[test]
fn a_program_that_cannot_be_started_is_reported_with_its_name_and_purpose() {
    let dir = tempfile::tempdir().unwrap();
    let gone = dir.path().join("git-that-was-removed");
    let mut c = crate::ctx::command(&gone);
    let e = output(&mut c, Program::Git, "fetch the secrets store").expect_err("nothing to start");
    let text = format!("{e:#}");
    assert!(
        text.contains("git") && text.contains("fetch the secrets store"),
        "{text}"
    );
}

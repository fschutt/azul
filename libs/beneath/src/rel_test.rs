use std::ffi::OsStr;

use super::{is_git, read, Git, NoRel, Rel, WhyGit, WhyNot, MOST_NAMES};
use crate::name::{NameProblem, System};

fn on(system: System, path: &str) -> Result<String, WhyNot> {
    read(OsStr::new(path), system, Git::Refused).map(|rel| rel.to_string()).map_err(|no| no.why)
}

#[test]
fn a_path_stays_below_its_folder_on_every_system() {
    for system in System::ALL {
        assert_eq!(on(system, "a//./b/c.txt"), Ok("a/b/c.txt".to_string()));
        for (path, why) in [("", WhyNot::Empty), (".", WhyNot::Empty), ("./", WhyNot::Empty), ("/a", WhyNot::Absolute), ("//a", WhyNot::Absolute)] {
            assert_eq!(on(system, path), Err(why), "{path:?} on {}", system.label());
        }
        for path in ["..", "a/..", "a/../b", "a/b/../../../c"] {
            assert_eq!(on(system, path), Err(WhyNot::Climbs), "{path:?} on {}", system.label());
        }
        assert_eq!(on(system, "a\0b"), Err(WhyNot::Name(NameProblem::Nul)));
    }
}

#[test]
fn a_name_that_windows_reads_otherwise_is_refused_there_and_only_there() {
    let names = [
        ("C:x", NameProblem::Colon),
        ("a.txt:s", NameProblem::Colon),
        ("NUL", NameProblem::DeviceName),
        ("x/com1.txt", NameProblem::DeviceName),
        ("x.", NameProblem::TrailingDotOrSpace),
        ("x ", NameProblem::TrailingDotOrSpace),
    ];
    for (name, problem) in names {
        assert_eq!(on(System::Windows, name), Err(WhyNot::Name(problem)), "{name:?}");
        assert_eq!(on(System::Linux, name), Ok(name.to_string()));
    }
    // A backslash is a slash there. On Linux a program can have a file of such a name.
    assert_eq!(on(System::Windows, "a\\..\\b"), Err(WhyNot::Climbs));
    assert_eq!(on(System::Windows, "\\\\server\\x"), Err(WhyNot::Absolute));
    assert_eq!(on(System::Linux, "dev-disk\\x2d1"), Ok("dev-disk\\x2d1".to_string()));
}

#[test]
fn a_git_folder_is_refused_in_every_spelling_unless_the_path_says_why() {
    for name in [".git", ".GIT", ".Git.", ".git ", ".git. .", "GIT~1", "git~12", ".git::$INDEX_ALLOCATION", ".g\u{200c}it", "\u{feff}.git"] {
        assert!(is_git(name), "{name:?}");
        assert_eq!(on(System::Linux, &format!("a/{name}/config")), Err(WhyNot::Git), "{name:?}");
    }
    for name in [".github", ".gitignore", "git", "x.git", ".git-old", "git~", "git~a", "agit~1"] {
        assert!(!is_git(name), "{name:?}");
    }
    let config = Rel::parse_with_git(".git/config", WhyGit::RepositoryOfTheJob).unwrap();
    assert_eq!(config.to_string(), ".git/config");
    let hooks = Rel::parse_with_git("work", WhyGit::RepositoryOfTheJob).unwrap().and(".git").unwrap();
    assert_eq!(hooks.to_string(), "work/.git");
    assert_eq!(Rel::parse("work").unwrap().and(".git").unwrap_err().why, WhyNot::Git);
}

#[test]
fn one_more_name_is_one_name() {
    let folder = Rel::parse("a").unwrap();
    assert_eq!(folder.and("b").unwrap().to_string(), "a/b");
    assert_eq!(folder.and("b/c").unwrap_err(), NoRel { path: "a/b/c".to_string(), why: WhyNot::NotOne });
    assert_eq!(folder.and("..").unwrap_err().why, WhyNot::Climbs);
    let deepest = vec!["x"; MOST_NAMES].join("/");
    assert_eq!(Rel::parse(&deepest).unwrap().names().len(), MOST_NAMES);
    assert_eq!(Rel::parse(&deepest).unwrap().and("x").unwrap_err().why, WhyNot::TooDeep);
    assert_eq!(Rel::parse(format!("{deepest}/x")).unwrap_err().why, WhyNot::TooDeep);
}

#[cfg(unix)]
#[test]
fn a_name_that_is_no_text_is_a_name() {
    use std::os::unix::ffi::OsStrExt;
    let name = OsStr::from_bytes(b"caf\xe9.txt");
    assert_eq!(Rel::parse(name).unwrap().last(), name);
}

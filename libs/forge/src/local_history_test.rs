//! A clone's branches, commits and blame, read from git's own output; and that what goes to git is
//! checked first.

use std::path::PathBuf;

use azlin_foreign_folder::start::Before;

use super::*;
use crate::testkit::ScriptedSpawner;

const A: &str = "0123456789abcdef0123456789abcdef01234567";
const B: &str = "89abcdef0123456789abcdef0123456789abcdef";
const C: &str = "fedcba9876543210fedcba9876543210fedcba98";

fn dir() -> PathBuf {
    PathBuf::from("/work/api")
}

fn args(s: &ScriptedSpawner) -> Vec<String> {
    s.jobs().remove(0).args
}

#[test]
fn branches_and_tags_come_from_for_each_ref_and_an_annotated_tag_is_peeled() {
    let s = ScriptedSpawner::new();
    s.push_output(
        0,
        &format!("refs/heads/main\t{A}\t\nrefs/heads/feature/x\t{B}\t\nrefs/tags/v1.0\t{C}\t{A}\nrefs/tags/lightweight\t{B}\t\nrefs/remotes/o/main\t{A}\t\nbroken line\n"),
        "",
    );
    let d = dir();
    let before = Before::default();
    let local = Local { spawner: &s, dir: &d, program: "git", before: &before };
    let list = refs(&local).expect("refs");
    assert_eq!(list.len(), 4, "a remote-tracking ref and a broken line are left out");
    assert_eq!((list[0].name.as_str(), list[0].kind, list[0].sha.as_str()), ("main", RefKind::Branch, A));
    assert_eq!(list[1].name, "feature/x");
    assert_eq!((list[2].name.as_str(), list[2].kind, list[2].sha.as_str()), ("v1.0", RefKind::Tag, A), "peeled to the commit");
    assert_eq!(list[3].sha, B);
    assert_eq!(
        args(&s),
        vec!["-C", "/work/api", "for-each-ref", "--format=%(refname)%09%(objectname)%09%(*objectname)", "refs/heads", "refs/tags"]
    );
}

#[test]
fn commits_are_read_with_their_parents_author_time_and_whole_message() {
    let s = ScriptedSpawner::new();
    s.push_output(
        0,
        &format!(
            "{A}\u{1f}{B} {C}\u{1f}Mia K\u{1f}1796817600\u{1f}Merge branch 'x'\n\nWith a body.\n\u{1e}\n{B}\u{1f}\u{1f}Ada\u{1f}1796731200\u{1f}First\n\u{1e}\n"
        ),
        "",
    );
    let d = dir();
    let before = Before::default();
    let local = Local { spawner: &s, dir: &d, program: "git", before: &before };
    let list = commits(&local, "main", 30, 2).expect("commits");
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].sha, A);
    assert_eq!(list[0].parents, vec![B.to_string(), C.to_string()]);
    assert_eq!((list[0].author_name.as_str(), list[0].committed_at), ("Mia K", 1_796_817_600_000));
    assert_eq!(list[0].message, "Merge branch 'x'\n\nWith a body.");
    assert!(list[1].parents.is_empty());
    assert_eq!(
        args(&s),
        vec!["-C", "/work/api", "log", "-n2", "--skip=30", "--format=%H%x1f%P%x1f%an%x1f%ct%x1f%B%x1e", "main", "--"]
    );
}

#[test]
fn the_count_is_capped_and_never_zero() {
    let s = ScriptedSpawner::new();
    s.push_output(0, "", "");
    s.push_output(0, "", "");
    let d = dir();
    let before = Before::default();
    let local = Local { spawner: &s, dir: &d, program: "git", before: &before };
    commits(&local, "main", 0, 100_000).expect("commits");
    commits(&local, "main", 0, 0).expect("commits");
    let jobs = s.jobs();
    assert_eq!(jobs[0].args[3], format!("-n{MAX_COMMITS}"));
    assert_eq!(jobs[1].args[3], "-n1");
}

#[test]
fn a_revision_that_could_be_an_option_or_a_range_never_reaches_git() {
    let s = ScriptedSpawner::new();
    let d = dir();
    let before = Before::default();
    let local = Local { spawner: &s, dir: &d, program: "git", before: &before };
    for bad in ["", "--output=/etc/passwd", "-x", "a..b", "a b", "a;b", "a\nb"] {
        assert!(matches!(commits(&local, bad, 0, 10), Err(ForgeError::Limit(_))), "{bad:?}");
        assert!(matches!(blame(&local, bad, "src/lib.rs"), Err(ForgeError::Limit(_))), "{bad:?}");
    }
    for bad in ["", "/etc/passwd", "../x", "a/../b", "-p", "a\u{0}b"] {
        assert!(matches!(blame(&local, "main", bad), Err(ForgeError::Limit(_))), "{bad:?}");
    }
    assert!(s.jobs().is_empty());
}

#[test]
fn an_unknown_revision_is_gits_own_first_line() {
    let s = ScriptedSpawner::new();
    s.push_output(128, "", "fatal: bad revision 'nope'\n");
    let d = dir();
    let before = Before::default();
    let local = Local { spawner: &s, dir: &d, program: "git", before: &before };
    match commits(&local, "nope", 0, 10) {
        Err(ForgeError::Transport(why)) => assert_eq!(why, "fatal: bad revision 'nope'"),
        other => panic!("{other:?}"),
    }
}

fn porcelain() -> String {
    format!(
        "{A} 1 1 2\nauthor Ada\nauthor-mail <ada@example.com>\nauthor-time 1796731200\nauthor-tz +0000\nsummary First\nfilename src/lib.rs\n\tfn main() {{\n{A} 2 2\n\t    run();\n{B} 3 3 1\nauthor Mia K\nauthor-mail <mia@example.com>\nauthor-time 1796817600\nsummary Fix\nfilename src/lib.rs\n\t}}\n"
    )
}

#[test]
fn blame_gives_each_line_its_commit_author_and_time() {
    let s = ScriptedSpawner::new();
    s.push_output(0, &porcelain(), "");
    let d = dir();
    let before = Before::default();
    let local = Local { spawner: &s, dir: &d, program: "git", before: &before };
    let lines = blame(&local, "main", "src/lib.rs").expect("blame");
    assert_eq!(lines.len(), 3);
    assert_eq!((lines[0].line, lines[0].sha.as_str(), lines[0].author.as_str()), (1, A, "Ada"));
    assert_eq!(lines[0].text, "fn main() {");
    assert_eq!((lines[1].author.as_str(), lines[1].committed_at, lines[1].text.as_str()), ("Ada", 1_796_731_200_000, "    run();"));
    assert_eq!((lines[2].sha.as_str(), lines[2].author.as_str(), lines[2].committed_at), (B, "Mia K", 1_796_817_600_000));
    assert_eq!(args(&s), vec!["-C", "/work/api", "blame", "--porcelain", "main", "--", "src/lib.rs"]);
}

#[test]
fn a_failed_blame_says_gits_line_and_a_file_with_too_many_lines_is_refused_whole() {
    let s = ScriptedSpawner::new();
    s.push_output(128, "", "fatal: no such path 'x' in HEAD\n");
    let d = dir();
    let before = Before::default();
    let local = Local { spawner: &s, dir: &d, program: "git", before: &before };
    assert!(matches!(blame(&local, "HEAD", "x"), Err(ForgeError::Transport(w)) if w.contains("no such path")));
    let mut big = String::new();
    for n in 1..=(MAX_BLAME_LINES + 1) {
        big.push_str(&format!("{A} {n} {n}\n\tline\n"));
    }
    assert!(matches!(parse_blame(&big), Err(ForgeError::Limit(_))));
}

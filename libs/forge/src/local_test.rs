//! The check-out of a change: the exact git calls in order, what it refuses, and that nothing is
//! discarded or forced.

use std::path::PathBuf;

use super::*;
use crate::testkit::ScriptedSpawner;

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
const OLD: &str = "89abcdef0123456789abcdef0123456789abcdef";

fn run(
    spawner: &ScriptedSpawner,
    forge: ForgeKind,
    number: u64,
    remote: &str,
) -> Result<Checkout, ForgeError> {
    let dir = PathBuf::from("/work/api");
    let local = Local { spawner, dir: &dir, program: "git", before: &Before::default() };
    checkout_change(&local, remote, forge, number)
}

fn args(spawner: &ScriptedSpawner) -> Vec<Vec<String>> {
    spawner.jobs().into_iter().map(|j| j.args).collect()
}

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn the_refs_a_host_keeps_for_the_head_of_a_change() {
    assert_eq!(change_refs(ForgeKind::Github, 7), Some((String::from("refs/pull/7/head"), String::from("pr-7"))));
    assert_eq!(change_refs(ForgeKind::Forgejo, 7).map(|r| r.1), Some(String::from("pr-7")));
    assert_eq!(change_refs(ForgeKind::Gitlab, 12), Some((String::from("refs/merge-requests/12/head"), String::from("mr-12"))));
    assert_eq!(change_refs(ForgeKind::Bitbucket, 1), None);
}

#[test]
fn a_new_change_is_fetched_to_our_own_ref_and_switched_to_as_a_new_branch() {
    let s = ScriptedSpawner::new();
    s.push_output(0, "", ""); // status
    s.push_output(0, "", ""); // fetch
    s.push_output(0, &format!("{SHA}\n"), ""); // rev-parse of the fetched ref
    s.push_output(1, "", ""); // no local branch yet
    s.push_output(0, "", ""); // switch
    let done = run(&s, ForgeKind::Github, 7, "origin").expect("checkout");
    assert_eq!(
        done,
        Checkout { branch: String::from("pr-7"), created: true, commit: SHA.to_string(), fetched_ref: String::from("refs/forge/changes/7") }
    );
    assert_eq!(
        args(&s),
        vec![
            words(&["-C", "/work/api", "status", "--porcelain", "--ignore-submodules=all"]),
            words(&["-C", "/work/api", "fetch", "--no-tags", "--", "origin", "+refs/pull/7/head:refs/forge/changes/7"]),
            words(&["-C", "/work/api", "rev-parse", "--verify", "refs/forge/changes/7^{commit}"]),
            words(&["-C", "/work/api", "rev-parse", "--verify", "--quiet", "refs/heads/pr-7^{commit}"]),
            words(&["-C", "/work/api", "switch", "--quiet", "--create", "pr-7", "refs/forge/changes/7"]),
        ]
    );
}

#[test]
fn every_call_runs_with_no_prompt_and_in_the_c_locale() {
    let s = ScriptedSpawner::new();
    s.push_output(0, "", "");
    s.push_output(0, "", "");
    s.push_output(0, SHA, "");
    s.push_output(1, "", "");
    s.push_output(0, "", "");
    run(&s, ForgeKind::Gitlab, 3, "upstream").expect("checkout");
    for job in s.jobs() {
        assert_eq!(job.program, "git");
        assert!(job.env.contains(&(String::from("GIT_TERMINAL_PROMPT"), String::from("0"))));
        assert!(job.env.contains(&(String::from("LC_ALL"), String::from("C"))));
        assert!(job.stdin.is_empty());
    }
    assert!(args(&s)[1].contains(&String::from("+refs/merge-requests/3/head:refs/forge/changes/3")));
    assert_eq!(s.jobs()[1].timeout, FETCH_TIMEOUT);
}

#[test]
fn a_branch_that_is_behind_the_change_follows_it() {
    let s = ScriptedSpawner::new();
    s.push_output(0, "", "");
    s.push_output(0, "", "");
    s.push_output(0, SHA, "");
    s.push_output(0, OLD, ""); // the local branch is at an older commit
    s.push_output(0, "", ""); // merge-base --is-ancestor: yes
    s.push_output(0, "", ""); // switch
    s.push_output(0, "", ""); // merge --ff-only
    let done = run(&s, ForgeKind::Github, 7, "origin").expect("checkout");
    assert!(!done.created);
    let tail: Vec<Vec<String>> = args(&s).into_iter().skip(4).collect();
    assert_eq!(
        tail,
        vec![
            words(&["-C", "/work/api", "merge-base", "--is-ancestor", "refs/heads/pr-7", "refs/forge/changes/7"]),
            words(&["-C", "/work/api", "switch", "--quiet", "pr-7"]),
            words(&["-C", "/work/api", "merge", "--quiet", "--no-stat", "--ff-only", "refs/forge/changes/7"]),
        ]
    );
}

#[test]
fn a_branch_already_at_the_head_is_only_switched_to() {
    let s = ScriptedSpawner::new();
    s.push_output(0, "", "");
    s.push_output(0, "", "");
    s.push_output(0, SHA, "");
    s.push_output(0, SHA, "");
    s.push_output(0, "", "");
    run(&s, ForgeKind::Github, 7, "origin").expect("checkout");
    assert_eq!(s.jobs().len(), 5);
    assert_eq!(args(&s)[4], words(&["-C", "/work/api", "switch", "--quiet", "pr-7"]));
}

#[test]
fn a_branch_with_commits_of_its_own_is_left_alone() {
    let s = ScriptedSpawner::new();
    s.push_output(0, "", "");
    s.push_output(0, "", "");
    s.push_output(0, SHA, "");
    s.push_output(0, OLD, "");
    s.push_output(1, "", ""); // not an ancestor
    match run(&s, ForgeKind::Github, 7, "origin") {
        Err(ForgeError::Limit(why)) => assert!(why.contains("pr-7") && why.contains("rename"), "{why}"),
        other => panic!("{other:?}"),
    }
    let verbs: Vec<String> = args(&s).iter().map(|a| a[2].clone()).collect();
    assert!(!verbs.contains(&String::from("switch")) && !verbs.contains(&String::from("merge")));
}

#[test]
fn a_work_tree_with_changes_is_refused_before_anything_is_fetched() {
    let s = ScriptedSpawner::new();
    s.push_output(0, " M src/lib.rs\n", "");
    match run(&s, ForgeKind::Github, 7, "origin") {
        Err(ForgeError::Limit(why)) => assert!(why.contains("changes")),
        other => panic!("{other:?}"),
    }
    assert_eq!(s.jobs().len(), 1);
}

#[test]
fn a_failed_fetch_says_gits_own_first_line() {
    let s = ScriptedSpawner::new();
    s.push_output(0, "", "");
    s.push_output(128, "", "\nfatal: couldn't find remote ref refs/pull/9999/head\nmore\n");
    match run(&s, ForgeKind::Github, 9999, "origin") {
        Err(ForgeError::Transport(why)) => assert_eq!(why, "fatal: couldn't find remote ref refs/pull/9999/head"),
        other => panic!("{other:?}"),
    }
    assert_eq!(s.jobs().len(), 2);
}

#[test]
fn a_missing_git_and_a_timeout_are_said_plainly() {
    let s = ScriptedSpawner::new();
    s.push(Err(SpawnError::NotFound));
    assert!(matches!(run(&s, ForgeKind::Github, 7, "origin"), Err(ForgeError::Transport(w)) if w.contains("not installed")));
    let s = ScriptedSpawner::new();
    s.push(Ok(CliOutput::silent(crate::cli::End::OverTime(Duration::from_secs(1)))));
    assert!(matches!(run(&s, ForgeKind::Github, 7, "origin"), Err(ForgeError::Transport(w)) if w.contains("too long")));
}

#[test]
fn a_bad_remote_a_zero_number_or_a_host_without_change_refs_runs_nothing() {
    let s = ScriptedSpawner::new();
    for bad in ["", "-oProxyCommand=x", "a b", "a;b", "a..b"] {
        assert!(matches!(run(&s, ForgeKind::Github, 7, bad), Err(ForgeError::Limit(_))), "{bad:?}");
    }
    assert!(matches!(run(&s, ForgeKind::Github, 0, "origin"), Err(ForgeError::Limit(_))));
    assert!(matches!(run(&s, ForgeKind::Bitbucket, 7, "origin"), Err(ForgeError::Limit(_))));
    assert!(s.jobs().is_empty());
}

/// The folder can come from a shared drive, and its settings can name programs.
#[cfg(unix)]
#[test]
fn a_check_out_starts_no_program_that_the_folder_names() {
    use azlin_foreign_folder::hostile;
    let bed = hostile::Bed::new();
    let spawner = crate::cli::ProcessSpawner::default();
    for act in hostile::repositories(&bed) {
        assert!(act.springs(), "{}: git itself starts no program", act.name);
        let done = before_git(&act.folder).and_then(|before| {
            let local = Local { spawner: &spawner, dir: &act.folder, program: "git", before: &before };
            checkout_change(&local, "origin", ForgeKind::Github, 7)
        });
        assert!(done.is_err(), "{}: there is no such change", act.name);
        assert!(!act.started(), "{}", act.name);
    }
}

#[test]
fn a_change_is_checked_out_with_the_real_git() {
    let bed = azlin_foreign_folder::hostile::Bed::new();
    let from = bed.repository("from", &[("a", "one\n")]);
    bed.git(&from, &["switch", "-q", "-c", "work"]);
    bed.git(&from, &["commit", "-q", "--allow-empty", "-m", "the change"]);
    let commit = bed.git(&from, &["rev-parse", "HEAD"]);
    bed.git(&from, &["update-ref", "refs/pull/7/head", "HEAD"]);
    bed.git(&from, &["switch", "-q", "main"]);
    bed.git(&bed.path(), &["clone", "-q", "from", "mine"]);
    let mine = bed.path().join("mine");
    let before = before_git(&mine).expect("a usual clone");
    let spawner = crate::cli::ProcessSpawner::default();
    let local = Local { spawner: &spawner, dir: &mine, program: "git", before: &before };
    let first = checkout_change(&local, "origin", ForgeKind::Github, 7).expect("checkout");
    assert_eq!((first.branch.as_str(), first.created, first.commit.as_str()), ("pr-7", true, commit.as_str()));
    let again = checkout_change(&local, "origin", ForgeKind::Github, 7).expect("checkout");
    assert!(!again.created);
    assert_eq!(bed.git(&mine, &["branch", "--show-current"]), "pr-7");
}

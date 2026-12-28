//! Every secret here is made at run time from pieces, and every repository is made by the test. None of them was ever real.

use std::process::Command;

use super::*;
use crate::package::{secrets::Class, walk::tests::fixture};

fn body(count: usize) -> String {
    "q7Lm2Zr9Tb4Wk8Hd3Np6".chars().cycle().take(count).collect()
}

pub(crate) fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.test", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main", "-c", "core.hooksPath=/dev/null"])
        .args(args)
        .status()
        .expect("git is on the test machine");
    assert!(status.success(), "git {args:?}");
}

#[test]
fn the_raw_log_notes_each_added_blob_once_with_its_commits_and_paths() {
    let (a, b, c) = ("a".repeat(40), "b".repeat(40), "c".repeat(40));
    let zero = "0".repeat(40);
    let one = "1".repeat(40);
    let two = "2".repeat(40);
    let fields = [
        format!("commit {one}"),
        format!("\n:000000 100644 {zero} {a} A"),
        "x.txt".to_string(),
        format!(":000000 160000 {zero} {b} A"),
        "sub".to_string(),
        format!("commit {two}"),
        format!("\n:000000 100644 {zero} {a} A"),
        "copy of x.txt".to_string(),
        format!(":100644 000000 {a} {zero} D"),
        "x.txt".to_string(),
        // A merge is shown once for each parent: one commit, counted once.
        format!("commit {two}"),
        format!("\n:000000 100755 {zero} {c} A"),
        "run.sh".to_string(),
    ];
    let mut log = RawLog::new(100);
    for field in &fields {
        log.field(field.as_bytes());
    }
    assert_eq!(log.commits, 2);
    assert_eq!(log.blobs.len(), 2, "the submodule entry and the deletion add no blob: {:?}", log.blobs);
    assert_eq!(log.blobs[0].oid, a);
    assert_eq!(log.blobs[0].commits, ["111111111111", "222222222222"]);
    assert_eq!(log.blobs[0].commit_count, 2);
    assert_eq!(log.blobs[0].paths, ["x.txt", "copy of x.txt"]);
    assert_eq!(log.blobs[1].paths, ["run.sh"]);
    let mut small = RawLog::new(1);
    for field in &fields {
        small.field(field.as_bytes());
    }
    assert!(small.capped && small.blobs.len() == 1);
}

#[test]
fn a_user_or_token_in_a_remote_url_is_taken_out() {
    let token = body(12);
    assert_eq!(without_user_info(&["https://bot:", &token, "@forge.example.test/a/b.git"].concat()), ("https://forge.example.test/a/b.git".to_string(), true));
    assert_eq!(without_user_info("https://forge.example.test/a@b.git"), ("https://forge.example.test/a@b.git".to_string(), false), "an @ after the host is a path");
    assert_eq!(without_user_info("git@forge.example.test:a/b.git"), ("git@forge.example.test:a/b.git".to_string(), false));
    assert_eq!(without_user_info("ssh://git@forge.example.test/a.git"), ("ssh://git@forge.example.test/a.git".to_string(), false));
}

#[test]
fn hostile_raw_log_fields_never_panic() {
    let mut log = RawLog::new(10);
    for field in [&b":"[..], b"::::", b"commit ", b"\n\n\n", b": 100644 x y z", b"\xff\xfe", b":000000 100644 0 g A", b"", b"commit \xff"] {
        log.field(field);
    }
    assert!(log.blobs.len() <= 10);
}

#[test]
fn a_secret_that_a_later_commit_removed_is_found_once_with_its_commits_and_refs() {
    let token = ["sk_", "live_", &body(24)].concat();
    let line = ["$key = '", &token, "';\n"].concat();
    let env = ["DB_PASSWORD=", &body(10), "\n"].concat();
    let dir = fixture("pkg-history-blobs", &[("pay.php", &["<?php\n", &line].concat()), (".env", &env), ("logo.bin", "\0\x01binary")]);
    git(dir.path(), &["init", "-q"]);
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-q", "-m", "one"]);
    git(dir.path(), &["branch", "keep"]);
    git(dir.path(), &["tag", "v1"]);
    std::fs::write(dir.path().join("pay.php"), "<?php\n$key = getenv('STRIPE_KEY');\n").unwrap();
    git(dir.path(), &["rm", "-q", "--cached", ".env"]);
    git(dir.path(), &["commit", "-q", "-am", "two"]);
    let history = scan_history(dir.path(), ScanLimits::default(), &|_| false).unwrap();
    assert_eq!(history.commits, 2);
    assert!(!history.capped, "{:?}", history.notes);
    assert_eq!(history.blobs, 4, "pay.php twice, .env, logo.bin");
    assert_eq!(history.blobs_read, 4);
    let stripe: Vec<&Finding> = history.findings.iter().filter(|finding| finding.kind == "stripe-secret-key").collect();
    assert_eq!(stripe.len(), 1, "{:?}", history.findings);
    let seen = stripe[0].seen.as_deref().unwrap();
    assert_eq!((stripe[0].path.as_str(), stripe[0].line), ("pay.php", 2));
    assert_eq!(stripe[0].commit.as_ref().map(String::len), Some(12));
    assert_eq!(seen.commits.len(), 1);
    assert_eq!(seen.refs, ["refs/heads/keep", "refs/tags/v1"], "main no longer holds it");
    let env_file = history.findings.iter().find(|finding| finding.kind == "env-file").expect("the .env file by its name");
    assert!(env_file.whole_file());
    assert!(history.findings.iter().any(|finding| finding.path == ".env" && finding.kind == "password" && finding.class == Class::Live));
    // The values are kept for the replace file, by place, and never shown.
    let all = |_: &str| true;
    let values: Vec<&[u8]> = history.values.lines(&all).collect();
    assert!(values.contains(&token.as_bytes()), "the token is kept for the replace file");
    let only_pay = |place: &str| place.starts_with("pay.php:");
    assert_eq!(history.values.lines(&only_pay).count(), 1);
    let shown = format!("{history:?}");
    assert!(!shown.contains(&token) && !shown.contains(&body(10)), "Debug never shows a value");
}

#[test]
fn a_clone_that_lacks_a_file_starts_no_program_that_its_settings_name() {
    let dir = fixture("pkg-history-partial", &[("a.txt", "one"), ("b.txt", "two")]);
    let (repo, proof) = (dir.path(), dir.path().join("was-started"));
    git(repo, &["init", "-q"]);
    git(repo, &["add", "."]);
    git(repo, &["commit", "-q", "-m", "one"]);
    // one blob goes, and the settings say that a server has it, which is reached with a program of the repository
    let gone = Run::new(Program::on_path("git"), ["rev-parse", "HEAD:b.txt"], Time::AtMost(QUICK)).folder(repo).run().unwrap().out.text().trim().to_string();
    std::fs::remove_file(repo.join(".git/objects").join(&gone[..2]).join(&gone[2..])).unwrap();
    let program = format!("touch '{}' #", proof.display());
    for (name, value) in [
        ("core.repositoryFormatVersion", "1"),
        ("core.sshCommand", program.as_str()),
        ("remote.origin.url", "ssh://far.example.test/a.git"),
        ("remote.origin.promisor", "true"),
        ("extensions.partialClone", "origin"),
    ] {
        git(repo, &["config", name, value]);
    }
    let history = scan_history(repo, ScanLimits::default(), &|_| false);
    assert!(!proof.exists(), "the program of the repository ran");
    // git before 2.44 ends at the missing file with an error, a newer one goes on
    match history {
        Ok(history) => assert_eq!((history.blobs, history.blobs_read, history.over_size), (2, 1, 1)),
        Err(why) => assert!(why.starts_with("git cat-file"), "{why}"),
    }
}

#[test]
fn a_field_that_is_too_long_is_left_out_and_the_next_one_is_right() {
    let mut said = Vec::new();
    let long = [b"one\0".to_vec(), vec![b'x'; 200_000], b"\0two\0three".to_vec()].concat();
    fields(&mut long.as_slice(), |field| said.push(String::from_utf8_lossy(field).into_owned())).unwrap();
    assert_eq!(said, ["one", "two", "three"]);
}

#[test]
fn the_caps_of_the_history_hold() {
    let env = ["DB_PASSWORD=", &body(10), "\n"].concat();
    let dir = fixture("pkg-history-caps", &[(".env", &env), ("big.txt", &"x".repeat(5000))]);
    git(dir.path(), &["init", "-q"]);
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-q", "-m", "one"]);
    let small = scan_history(dir.path(), ScanLimits { max_blob_bytes: 100, ..ScanLimits::default() }, &|_| false).unwrap();
    assert_eq!(small.over_size, 1, "big.txt is judged by its name only");
    assert!(small.findings.iter().any(|finding| finding.kind == "env-file"));
    let budget = scan_history(dir.path(), ScanLimits { max_history_bytes: 30, ..ScanLimits::default() }, &|_| false).unwrap();
    assert!(budget.capped && !budget.notes.is_empty());
    assert!(budget.bytes_read <= 30);
    let plain = fixture("pkg-history-nogit", &[("a.txt", "a")]);
    assert_eq!(scan_history(plain.path(), ScanLimits::default(), &|_| false).unwrap().commits, 0);
}

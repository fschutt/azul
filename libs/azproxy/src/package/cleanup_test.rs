//! Every secret here is made at run time from pieces, and every repository is made by the test. None of them was ever real.

#[path = "../../../../scripts/ci/leave_out.rs"]
mod leave_out;

use leave_out::{leave_out, Needs};
use std::{os::unix::fs::PermissionsExt, process::Command};

use super::*;
use crate::package::{
    history::{scan_history, tests::git},
    secrets::{scan_file, Class, ScanLimits},
    walk::tests::fixture,
};

fn body(count: usize) -> String {
    "q7Lm2Zr9Tb4Wk8Hd3Np6".chars().cycle().take(count).collect()
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn shell_quotes_and_names() {
    assert_eq!(sh("a b"), "'a b'");
    assert_eq!(sh("it's"), "'it'\\''s'");
    assert_eq!(secret_name("db-password"), "DB_PASSWORD");
    assert_eq!(secret_name("github-token"), "GITHUB_TOKEN");
    assert!(rotation("stripe-secret-key").contains("roll the key"));
    assert_eq!(replace_line(b"abc"), b"abc==>***REMOVED***\n");
    assert_eq!(replace_line(b"regex:a.b"), b"regex:regex\\:a\\.b==>***REMOVED***\n");
}

#[test]
fn no_findings_no_commands() {
    let dir = fixture("pkg-cleanup-none", &[("a.txt", "a")]);
    let values = Values::default();
    let input = Input { repo: dir.path(), host: "old.example.test", findings: &[], values: &values, filter_repo: true, private_dir: &dir.path().join("private"), remote: None };
    let plan = plan(&input).unwrap();
    assert!(plan.text.is_empty() && plan.files.is_empty());
}

/// A repository with a token in pay.php (removed by the second commit), a .env (removed too) and a password in README.md (still there).
fn leaky_repo(what: &str) -> (azul_storage::testing::TempDir, String, String, String) {
    let token = ["sk_", "live_", &body(24)].concat();
    let env_value = body(11);
    let readme_value = ["R", &body(9)].concat();
    let dir = fixture(
        what,
        &[
            ("pay.php", &["<?php\n$key = '", &token, "';\n"].concat()),
            (".env", &["APP_NAME=x\nDB_PASSWORD=", &env_value, "\n"].concat()),
            ("README.md", &["# Setup\n\nDB_PASSWORD=", &readme_value, "\n"].concat()),
        ],
    );
    git(dir.path(), &["init", "-q"]);
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-q", "-m", "one"]);
    std::fs::write(dir.path().join("pay.php"), "<?php\n$key = getenv('STRIPE_SECRET');\n").unwrap();
    git(dir.path(), &["rm", "-q", "--cached", ".env"]);
    std::fs::remove_file(dir.path().join(".env")).unwrap();
    git(dir.path(), &["commit", "-q", "-am", "two"]);
    (dir, token, env_value, readme_value)
}

fn findings_of(repo: &Path) -> (Vec<Finding>, Values) {
    let history = scan_history(repo, ScanLimits::default(), &|_| false).unwrap();
    let mut all = scan_file("README.md", &std::fs::read(repo.join("README.md")).unwrap(), ScanLimits::default());
    all.extend(history.findings);
    all.retain(|finding| finding.class == Class::Live);
    (all, history.values)
}

#[test]
fn the_commands_name_every_step_and_never_a_value() {
    let (dir, token, env_value, readme_value) = leaky_repo("pkg-cleanup-plan");
    let (all, values) = findings_of(dir.path());
    let findings: Vec<&Finding> = all.iter().collect();
    let private = dir.path().join("private");
    let remote = Some(crate::package::history::without_user_info(&["https://bot:", &body(12), "@forge.example.test/site.git"].concat()));
    for filter_repo in [true, false] {
        let input = Input { repo: dir.path(), host: "old.example.test", findings: &findings, values: &values, filter_repo, private_dir: &private, remote: remote.clone() };
        let plan = plan(&input).unwrap();
        for part in ["1. Rotate first", "does not un-leak", "stripe-secret-key", "2. Take it out of the tree", "README.md:3", "getenv('DB_PASSWORD')", "3. Rewrite the history", "--mirror", "4. After the rewrite", "git push --force --all 'https://forge.example.test/site.git'", "clone again", "rotate it"] {
            assert!(plan.text.contains(part), "{part} in:\n{}", plan.text);
        }
        for secret in [&token, &env_value, &readme_value, &body(12)] {
            assert!(!plan.text.contains(secret.as_str()) && !plan.script.contains(secret.as_str()), "a value is printed");
        }
        assert!(plan.script.starts_with("#!/bin/sh\n") && plan.script.contains("exit 1\n"), "the script stops until it is read");
        assert!(plan.script.contains("# git push --force"), "the push stays a comment");
        if filter_repo {
            assert!(plan.text.contains("git filter-repo --replace-text") && plan.text.contains("--invert-paths --path '.env'"), "{}", plan.text);
            let replace = private.join("replace-text.txt");
            assert_eq!(mode(&replace), 0o600);
            let text = std::fs::read_to_string(&replace).unwrap();
            assert!(text.contains(&[token.as_str(), "==>***REMOVED***"].concat()) && text.contains(&readme_value));
        } else {
            assert!(plan.text.contains("git filter-branch --force --index-filter"), "{}", plan.text);
            assert_eq!(mode(&private.join("index-filter.sh")), 0o600);
            assert_eq!(mode(&private.join("values.txt")), 0o600);
        }
    }
}

fn run(dir: &Path, line: &str) {
    let status = Command::new("sh").arg("-c").arg(line).current_dir(dir).env("GIT_CONFIG_NOSYSTEM", "1").status().unwrap();
    assert!(status.success(), "{line}");
}

fn history_text(repo: &Path) -> String {
    let output = Command::new("git").arg("-C").arg(repo).args(["log", "--all", "-p", "--no-color", "--no-ext-diff", "--no-textconv"]).output().unwrap();
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The fallback commands, run for real on a generated repository: afterwards no commit of any ref holds a value or the .env file.
#[test]
fn the_filter_branch_commands_clean_a_generated_repository() {
    if Command::new("perl").arg("-e1").status().map_or(true, |status| !status.success()) {
        leave_out(Needs::Perl, "perl does not start");
        return;
    }
    let (dir, token, env_value, readme_value) = leaky_repo("pkg-cleanup-run");
    git(dir.path(), &["branch", "old", "HEAD~1"]);
    git(dir.path(), &["tag", "v1", "HEAD~1"]);
    let (all, values) = findings_of(dir.path());
    let findings: Vec<&Finding> = all.iter().filter(|finding| finding.commit.is_some()).collect();
    let private = dir.path().join("private");
    let input = Input { repo: dir.path(), host: "old.example.test", findings: &findings, values: &values, filter_repo: false, private_dir: &private, remote: None };
    let plan = plan(&input).unwrap();
    let before = history_text(dir.path());
    assert!(before.contains(&token) && before.contains(&env_value));
    // Step 3 of the script, without the guard: the clone, the filter, the backup refs; then the gc of step 4.
    let commands: Vec<&str> = plan.script.lines().skip_while(|line| !line.starts_with("# 3.")).filter(|line| !line.starts_with('#') && !line.trim().is_empty()).collect();
    assert!(commands.iter().any(|line| line.contains("filter-branch")), "{}", plan.script);
    let mirror = std::path::PathBuf::from(format!("{}.rewrite.git", dir.path().display()));
    for line in &commands {
        let at = if line.starts_with("git clone") || line.starts_with("cd ") { dir.path().to_path_buf() } else { mirror.clone() };
        if line.starts_with("cd ") {
            continue;
        }
        run(&at, line);
    }
    let after = history_text(&mirror);
    assert!(!after.is_empty());
    for secret in [&token, &env_value, &readme_value] {
        assert!(!after.contains(secret.as_str()), "a value is still in the history");
    }
    let files = Command::new("git").arg("-C").arg(&mirror).args(["log", "--all", "--name-only", "--format="]).output().unwrap();
    assert!(!String::from_utf8_lossy(&files.stdout).lines().any(|line| line == ".env"), "the .env file is gone from every commit");
    let refs = Command::new("git").arg("-C").arg(&mirror).args(["for-each-ref", "--format=%(refname)"]).output().unwrap();
    let refs = String::from_utf8_lossy(&refs.stdout).into_owned();
    assert!(refs.contains("refs/heads/old") && refs.contains("refs/tags/v1") && !refs.contains("refs/original"), "{refs}");
    let _ = std::fs::remove_dir_all(&mirror);
}

/// The names in a repository are chosen by its authors, and the person runs the script. A line end in a name begins no command.
#[test]
fn a_name_with_a_line_end_begins_no_command_in_the_script() {
    let dir = fixture("pkg-cleanup-name", &[("a.txt", "a")]);
    let values = Values::default();
    let key = format!("<?php $key = '{}{}';", ["sk_", "live_"].concat(), body(28));
    let findings = scan_file("a\ntouch owned #.php", key.as_bytes(), ScanLimits::default());
    let live: Vec<&Finding> = findings.iter().filter(|finding| finding.class == Class::Live).collect();
    assert_eq!(live.len(), 1);
    let input = Input { repo: dir.path(), host: "old.example.test", findings: &live, values: &values, filter_repo: true, private_dir: &dir.path().join("private"), remote: Some(("https://example.org/a\ntouch owned".to_string(), false)) };
    let plan = plan(&input).unwrap();
    for text in [&plan.text, &plan.script] {
        // the one place where the name has its line end is the command git add, inside the quotes
        assert_eq!(text.matches("\ntouch owned").count(), 1, "{text}");
        assert!(text.contains("git add -- 'a\ntouch owned #.php'"), "{text}");
    }
}

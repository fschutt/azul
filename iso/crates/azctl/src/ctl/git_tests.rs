//! A repository's own git work in-process, as the secrets store does it: a repository, commits
//! of the store's files, the time each file last changed. No test here starts a program.

use std::collections::BTreeSet;
use std::path::Path;

use super::*;

/// The store's own files: ctl/secrets.rs's predicate itself, not a copy of it (TESTREVIEW27
/// git_tests.rs:10).
fn store_file(path: &str) -> bool {
    super::super::secrets::is_store_file(path)
}

fn write(dir: &Path, rel: &str, text: &str) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// The paths of the files HEAD's commit holds.
fn committed(dir: &Path) -> BTreeSet<String> {
    let repo = gix::open(dir).unwrap();
    let tree = repo.head_tree_id().unwrap().detach();
    files_of(&repo, tree).unwrap().into_keys().collect()
}

fn set(paths: &[&str]) -> BTreeSet<String> {
    paths.iter().map(|p| p.to_string()).collect()
}

fn at(seconds: i64) -> gix::date::Time {
    gix::date::Time::new(seconds, 0)
}

#[test]
fn a_new_store_is_a_git_repository_made_without_a_git_program() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("secrets");
    init(&store).unwrap();
    assert!(store.join(".git").is_dir());
    let repo = gix::open(&store).expect("a repository");
    assert!(repo.workdir().is_some(), "with a work tree");
    assert!(repo.head().unwrap().is_unborn(), "and no commit yet");
    // once made, it is left as it is
    init(&store).unwrap();
}

#[test]
fn a_commit_takes_the_store_files_and_nothing_a_desktop_leaves_beside_them() {
    let dir = tempfile::tempdir().unwrap();
    init(dir.path()).unwrap();
    write(dir.path(), ".age-recipients", "age1example\n");
    write(dir.path(), "README.md", "# azlin secrets\n");
    write(dir.path(), "trial/provider-dc1.yaml.age", "x");
    write(dir.path(), "live/cloudflare.yaml.age", "y");
    write(dir.path(), ".DS_Store", "finder");
    write(
        dir.path(),
        "trial/provider-dc1.yaml.age~",
        "an editor's backup",
    );
    assert!(commit_at(dir.path(), "secrets: init", &store_file, at(1_000)).unwrap());
    assert_eq!(
        committed(dir.path()),
        set(&[
            ".age-recipients",
            "README.md",
            "live/cloudflare.yaml.age",
            "trial/provider-dc1.yaml.age"
        ])
    );
}

/// TESTREVIEW27 (git_tests.rs:10): the secrets store's own commit (`secrets::commit`, what every
/// `secrets set` pushes to the remote) takes the encrypted files, the recipients and the README,
/// and never a plaintext secret left beside them: a decrypted `provider.yaml`, a `.env`, an
/// editor's `.age.tmp` or `.yaml` copy.
#[test]
fn the_secrets_store_never_commits_a_plaintext_secret() {
    let dir = tempfile::tempdir().unwrap();
    init(dir.path()).unwrap();
    write(dir.path(), ".age-recipients", "age1example\n");
    write(dir.path(), "README.md", "# azlin secrets\n");
    write(
        dir.path(),
        "trial/provider.yaml.age",
        "age-encryption.org/v1 ...",
    );
    write(
        dir.path(),
        "live/token-server.yaml.age",
        "age-encryption.org/v1 ...",
    );
    for (plain, text) in [
        ("trial/provider.yaml", "api_token: plaintext-secret\n"),
        (".env", "AZLIN_SECRET_TRIAL_TOKEN_MASTER=g0:plaintext\n"),
        ("trial/x.yaml.age.tmp", "token_master: plaintext\n"),
        ("live/token-server.yaml", "token_master: plaintext\n"),
        (
            "live/token-server.yaml.age.orig",
            "token_master: plaintext\n",
        ),
    ] {
        write(dir.path(), plain, text);
    }
    assert!(super::super::secrets::commit(dir.path(), "secrets: set").unwrap());
    assert_eq!(
        committed(dir.path()),
        set(&[
            ".age-recipients",
            "README.md",
            "live/token-server.yaml.age",
            "trial/provider.yaml.age"
        ])
    );
    // a plaintext secret changed later is still not taken
    write(dir.path(), "trial/provider.yaml", "api_token: another\n");
    assert!(
        !super::super::secrets::commit(dir.path(), "again").unwrap(),
        "a commit of nothing but a plaintext change"
    );
}

#[test]
fn a_commit_without_a_change_makes_none_and_a_change_or_a_deletion_makes_one() {
    let dir = tempfile::tempdir().unwrap();
    init(dir.path()).unwrap();
    assert!(
        !commit_at(dir.path(), "nothing yet", &store_file, at(1_000)).unwrap(),
        "an empty store has nothing to commit"
    );
    write(dir.path(), "trial/a.yaml.age", "1");
    write(dir.path(), "trial/b.yaml.age", "1");
    assert!(commit_at(dir.path(), "first", &store_file, at(1_000)).unwrap());
    assert!(
        !commit_at(dir.path(), "again", &store_file, at(2_000)).unwrap(),
        "nothing changed"
    );
    write(dir.path(), "trial/a.yaml.age", "2");
    assert!(commit_at(dir.path(), "a changed", &store_file, at(3_000)).unwrap());
    std::fs::remove_file(dir.path().join("trial/b.yaml.age")).unwrap();
    assert!(commit_at(dir.path(), "b deleted", &store_file, at(4_000)).unwrap());
    assert_eq!(committed(dir.path()), set(&["trial/a.yaml.age"]));
}

#[test]
fn a_file_the_history_holds_stays_tracked_whatever_its_name() {
    let dir = tempfile::tempdir().unwrap();
    init(dir.path()).unwrap();
    write(dir.path(), "notes.txt", "kept by hand");
    // a file the store does not keep is not added ...
    write(dir.path(), "trial/a.yaml.age", "1");
    assert!(commit_at(dir.path(), "first", &store_file, at(1_000)).unwrap());
    assert!(!committed(dir.path()).contains("notes.txt"));
    // ... but one the history already holds (added by hand with git) is followed
    let keep_notes = |p: &str| store_file(p) || p == "notes.txt";
    assert!(commit_at(dir.path(), "notes", &keep_notes, at(2_000)).unwrap());
    write(dir.path(), "notes.txt", "changed by hand");
    assert!(commit_at(dir.path(), "notes changed", &store_file, at(3_000)).unwrap());
    assert!(committed(dir.path()).contains("notes.txt"));
}

#[test]
fn each_file_last_changed_when_the_newest_commit_that_changed_it_was_made() {
    let dir = tempfile::tempdir().unwrap();
    init(dir.path()).unwrap();
    write(dir.path(), "trial/a.yaml.age", "1");
    commit_at(dir.path(), "a", &store_file, at(1_000)).unwrap();
    write(dir.path(), "trial/b.yaml.age", "1");
    commit_at(dir.path(), "b", &store_file, at(2_000)).unwrap();
    write(dir.path(), "trial/a.yaml.age", "2");
    commit_at(dir.path(), "a again", &store_file, at(3_000)).unwrap();
    write(dir.path(), "trial/c.yaml.age", "not committed yet");
    let names = vec![
        "trial/a.yaml.age".to_string(),
        "trial/b.yaml.age".to_string(),
        "trial/c.yaml.age".to_string(),
    ];
    let changes = last_changes(dir.path(), &names).unwrap();
    assert_eq!(changes.get("trial/a.yaml.age"), Some(&3_000));
    assert_eq!(changes.get("trial/b.yaml.age"), Some(&2_000));
    assert_eq!(changes.get("trial/c.yaml.age"), None, "no commit holds it");
}

#[test]
fn a_store_without_a_commit_has_no_dates_and_a_folder_that_is_no_repository_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    init(dir.path()).unwrap();
    assert!(last_changes(dir.path(), &["trial/a.yaml.age".to_string()])
        .unwrap()
        .is_empty());
    let plain = tempfile::tempdir().unwrap();
    let e =
        last_changes(plain.path(), &["trial/a.yaml.age".to_string()]).expect_err("no repository");
    assert!(
        format!("{e:#}").contains(&plain.path().display().to_string()),
        "{e:#}"
    );
}

#[test]
fn the_index_holds_what_the_commit_holds_so_git_finds_the_work_tree_clean() {
    let dir = tempfile::tempdir().unwrap();
    init(dir.path()).unwrap();
    write(dir.path(), ".age-recipients", "age1example\n");
    write(dir.path(), "trial/a.yaml.age", "1");
    commit_at(dir.path(), "first", &store_file, at(1_000)).unwrap();
    let repo = gix::open(dir.path()).unwrap();
    let index = repo.open_index().expect("an index was written");
    let in_index: BTreeSet<String> = index
        .entries()
        .iter()
        .map(|e| e.path(&index).to_string())
        .collect();
    assert_eq!(in_index, committed(dir.path()));
}

#[test]
fn the_commits_are_azctls_whoever_the_computer_says_it_is() {
    let dir = tempfile::tempdir().unwrap();
    init(dir.path()).unwrap();
    write(dir.path(), "trial/a.yaml.age", "1");
    commit_at(dir.path(), "secrets: set trial/a.x", &store_file, at(1_234)).unwrap();
    let repo = gix::open(dir.path()).unwrap();
    let head = repo.head_commit().unwrap();
    let who = head.committer().unwrap();
    assert_eq!(who.name, "azctl");
    assert_eq!(who.email, "azctl@localhost");
    assert_eq!(head.time().unwrap().seconds, 1_234);
    assert_eq!(head.message_raw().unwrap(), "secrets: set trial/a.x");
}

#[test]
fn the_remote_of_a_clone_is_read_from_its_configuration() {
    let dir = tempfile::tempdir().unwrap();
    init(dir.path()).unwrap();
    assert!(!has_remote(dir.path()).unwrap());
    assert_eq!(remote_url(dir.path(), "origin").unwrap(), None);
    let config = dir.path().join(".git").join("config");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("[remote \"origin\"]\n\turl = git@github.com:acme/secrets.git\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n");
    std::fs::write(&config, text).unwrap();
    assert!(has_remote(dir.path()).unwrap());
    assert_eq!(
        remote_url(dir.path(), "origin").unwrap().as_deref(),
        Some("git@github.com:acme/secrets.git")
    );
}

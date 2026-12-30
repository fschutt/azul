use super::*;
use crate::action_bed::{commit, run_git, scratch, serve};
use std::cell::RefCell;

fn server(root: &Path, files: &[(&str, &str)]) -> (GitHub, String) {
    serve(root, "acme/tool", files)
}

fn named(action: &str, version: &str) -> Named {
    Named::parse(action, version).unwrap()
}

#[test]
fn an_action_is_named_by_its_repository_its_folder_and_a_version() {
    let one = named("github/codeql-action/init", "v3");
    assert_eq!((one.repository.as_str(), one.path.as_str(), one.is_pinned()), ("github/codeql-action", "init", false));
    assert_eq!(one.text(), "github/codeql-action/init@v3");
    assert!(named("actions/checkout", "8558fd74291d67161a8a78ce36a881fa63b766a9").is_pinned());
    assert!(!named("a/b", "refs/heads/main").is_pinned());
    for (action, version) in [
        ("checkout", "v4"),
        ("/checkout", "v4"),
        ("a/b/../../c", "v4"),
        ("a/b//c", "v4"),
        ("a/.git", "v4"),
        ("-a/b", "v4"),
        ("a b/c", "v4"),
        ("a/b", ""),
        ("a/b", "--upload-pack=x"),
        ("a/b", "v4:refs/heads/x"),
        ("a/b", "v 4"),
        ("https://example.test/a/b", "v4"),
        // a shortened commit names nothing for sure
        ("a/b", "8558fd7"),
    ] {
        assert!(Named::parse(action, version).is_err(), "{action}@{version}");
    }
}

#[test]
fn a_signed_tag_means_its_commit_and_a_tag_goes_before_a_branch() {
    let (a, b, c) = ("a".repeat(40), "b".repeat(40), "c".repeat(40));
    let answer = format!("{a}\trefs/heads/v1\n{b}\trefs/tags/v1\n{c}\trefs/tags/v1^{{}}\n");
    assert_eq!(commit_in(&answer, "v1"), Some(Points::Tag(c)));
    assert_eq!(commit_in(&answer, "refs/heads/v1"), Some(Points::Branch(a.clone())));
    assert_eq!(commit_in(&format!("{a}\trefs/heads/main\n"), "main"), Some(Points::Branch(a)));
    assert_eq!(commit_in("", "v1"), None);
    assert_eq!(commit_in("xyz\trefs/tags/v1\n", "v1"), None);
}

#[test]
fn an_action_is_fetched_at_its_commit_and_kept() {
    let root = scratch("fetch");
    let (source, first) = server(&root, &[("action.yml", "name: first\n"), ("dist/index.js", "1"), ("sub/action.yaml", "name: sub\n")]);
    let repository = root.join("server/acme/tool");
    run_git(&repository, &["tag", "-a", "v1", "-m", "v1"]);
    let shelf = Shelf { root: root.join("shelf"), source: &source, record: None, names_hold: None };
    let kept = shelf.fetch(&named("acme/tool", "v1")).unwrap();
    assert_eq!(kept.commit, first);
    assert_eq!(kept.meta_text().unwrap(), "name: first\n");
    assert_eq!(shelf.fetch(&named("acme/tool/sub", "v1")).unwrap().meta_text().unwrap(), "name: sub\n");
    let into = root.join("into");
    fs::create_dir_all(&into).unwrap();
    kept.unpack(Worker::locked(), &into).unwrap();
    assert_eq!(fs::read_to_string(into.join("dist/index.js")).unwrap(), "1");
    assert!(!into.join(".git").exists());
    // a commit that is kept needs no server
    let gone = GitHub { server: "file:///there/is/no/server".to_string() };
    let shelf = Shelf { root: root.join("shelf"), source: &gone, record: None, names_hold: None };
    assert_eq!(shelf.fetch(&named("acme/tool", &first)).unwrap().digest, kept.digest);
    assert!(shelf.fetch(&named("acme/tool", "v1")).unwrap_err().contains("acme/tool@v1"));
    assert!(shelf.fetch(&named("acme/tool", &"0".repeat(40))).is_err());
}

#[test]
fn an_action_that_does_not_exist_or_has_no_file_is_named() {
    let root = scratch("none");
    let (source, _) = server(&root, &[("Dockerfile", "FROM x\n"), ("deep/readme", "x")]);
    let shelf = Shelf { root: root.join("shelf"), source: &source, record: None, names_hold: None };
    assert!(shelf.fetch(&named("acme/tool", "v9")).unwrap_err().contains("no tag and no branch v9"));
    assert!(shelf.fetch(&named("acme/other", "v9")).is_err());
    let kept = shelf.fetch(&named("acme/tool", "main")).unwrap();
    assert!(kept.meta_text().unwrap_err().contains("Docker"));
    assert!(shelf.fetch(&named("acme/tool/deep", "main")).unwrap().meta_text().unwrap_err().contains("no action.yml"));
}

#[test]
fn a_kept_file_that_was_changed_is_fetched_again_and_never_unpacked() {
    let root = scratch("changed");
    let (source, first) = server(&root, &[("action.yml", "name: first\n")]);
    let shelf = Shelf { root: root.join("shelf"), source: &source, record: None, names_hold: None };
    let kept = shelf.fetch(&named("acme/tool", &first)).unwrap();
    let mut bytes = fs::read(&kept.file).unwrap();
    let at = bytes.windows(5).position(|part| part == b"first").unwrap();
    bytes[at] = b'x';
    fs::write(&kept.file, &bytes).unwrap();
    let into = root.join("into");
    fs::create_dir_all(&into).unwrap();
    assert!(kept.unpack(Worker::locked(), &into).unwrap_err().contains("changed since"));
    assert_eq!(fs::read_dir(&into).unwrap().count(), 0);
    let again = shelf.fetch(&named("acme/tool", &first)).unwrap();
    assert_eq!(again.meta_text().unwrap(), "name: first\n");
}

/// Names another commit each time it is asked.
struct Moving {
    inner: GitHub,
    commits: RefCell<Vec<String>>,
}

impl Source for Moving {
    fn commit_of(&self, _: &str, _: &str) -> Result<Points, String> {
        self.commits.borrow_mut().pop().map(Points::Tag).ok_or_else(|| "asked too often".to_string())
    }

    fn files(&self, repository: &str, commit: &str, to: &Path) -> Result<(), String> {
        self.inner.files(repository, commit, to)
    }
}

#[test]
fn a_run_takes_a_tag_for_one_commit_also_when_it_moves() {
    let root = scratch("moving");
    let (inner, first) = server(&root, &[("action.yml", "name: first\n")]);
    let second = commit(&root.join("server/acme/tool"), &[("action.yml", "name: second\n")]);
    let source = Moving { inner, commits: RefCell::new(vec![second.clone(), second.clone(), first.clone()]) };
    let record = root.join("run/actions.txt");
    let of_run = Shelf { root: root.join("shelf"), source: &source, record: Some(record.clone()), names_hold: None };
    assert_eq!(of_run.fetch(&named("acme/tool", "v1")).unwrap().commit, first);
    assert_eq!(of_run.fetch(&named("acme/tool", "v1")).unwrap().commit, first, "the second job of the run");
    assert_eq!(fs::read_to_string(&record).unwrap(), format!("acme/tool@v1 {first}\n"));
    // the next run asks again
    let next = Shelf { root: root.join("shelf"), source: &source, record: Some(root.join("next/actions.txt")), names_hold: None };
    let why = next.fetch(&named("acme/tool", "v1")).unwrap_err();
    assert!(why.contains("held") && why.contains(&first) && why.contains(&second), "a moved tag starts nothing: {why}");
    assert!(!next.record.as_ref().unwrap().exists());
    assert_eq!(crate::action_tags::approve(&root.join("shelf"), &named("acme/tool", "v1"), &source, false, &mut |_| crate::person::Answer::Yes), Ok(0));
    source.commits.borrow_mut().push(second.clone());
    assert_eq!(next.fetch(&named("acme/tool", "v1")).unwrap().commit, second);
    // a check takes the answer of the last hours
    let check = Shelf { root: root.join("shelf"), source: &source, record: None, names_hold: Some(Duration::from_secs(3600)) };
    assert_eq!(check.fetch(&named("acme/tool", "v1")).unwrap().commit, second);
}

#[cfg(unix)]
#[test]
fn a_link_that_leads_out_of_the_action_refuses_it() {
    let root = scratch("links");
    let repository = root.join("server/acme/tool");
    fs::create_dir_all(&repository).unwrap();
    run_git(&repository, &["init", "-q"]);
    std::os::unix::fs::symlink("/etc/passwd", repository.join("data")).unwrap();
    let (source, commit) = server(&root, &[("action.yml", "name: x\n")]);
    let shelf = Shelf { root: root.join("shelf"), source: &source, record: None, names_hold: None };
    let kept = shelf.fetch(&named("acme/tool", &commit)).unwrap();
    let into = root.join("into");
    fs::create_dir_all(&into).unwrap();
    assert!(kept.unpack(Worker::locked(), &into).unwrap_err().contains("out of the folder"));
}

#[test]
fn an_action_yml_over_the_limit_is_refused_before_it_is_read() {
    let root = scratch("large");
    let text = format!("name: x\n# {}\n", "y".repeat(LARGEST_META as usize));
    let (source, commit) = server(&root, &[("action.yml", text.as_str())]);
    let shelf = Shelf { root: root.join("shelf"), source: &source, record: None, names_hold: None };
    assert!(shelf.fetch(&named("acme/tool", &commit)).unwrap().meta_text().unwrap_err().contains("larger than 1024 KiB"));
}

#[test]
fn the_actions_used_longest_ago_go_first() {
    let root = scratch("trim");
    let (source, first) = server(&root, &[("action.yml", "name: first\n")]);
    let second = commit(&root.join("server/acme/tool"), &[("action.yml", "name: second\n")]);
    let shelf = Shelf { root: root.join("shelf"), source: &source, record: None, names_hold: None };
    let old = shelf.fetch(&named("acme/tool", &first)).unwrap();
    let new = shelf.fetch(&named("acme/tool", &second)).unwrap();
    fs::OpenOptions::new().append(true).open(&old.file).unwrap().set_modified(SystemTime::UNIX_EPOCH).unwrap();
    let size = fs::metadata(&new.file).unwrap().len();
    assert_eq!(shelf.trim(size), 1);
    assert!(!old.file.exists() && new.file.exists());
}

#[test]
fn the_note_of_a_run_is_beside_the_codes_of_its_jobs() {
    assert_eq!(record_of_run(Some(Path::new("/s/ci/abc/build.code"))), Some(PathBuf::from("/s/ci/abc/actions.txt")));
    assert_eq!(record_of_run(None), None);
}

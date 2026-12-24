use std::{fs, process::Command};

use super::*;
use crate::scratch::Scratch;

fn scratch(name: &str) -> Scratch {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-approve-{name}-{}", std::process::id())));
    fs::create_dir_all(root.join("store")).unwrap();
    fs::create_dir_all(root.join("work")).unwrap();
    root
}

fn git(at: &Path, args: &[&str]) {
    let out = Command::new("git").arg("-C").arg(at).args(["-c", "user.name=a", "-c", "user.email=a@example.com", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

fn file(hosts: &[&str]) -> String {
    json!({"version": 1, "network": {"allow": hosts}}).to_string()
}

fn yes(_: &str) -> Option<bool> {
    Some(true)
}

#[test]
fn a_line_is_approved_once_for_one_repository_and_a_new_one_is_asked() {
    let root = scratch("once");
    let (store, work) = (root.join("store"), root.join("work"));
    git(&work, &["init", "-q", "-b", "main"]);
    git(&work, &["remote", "add", "origin", "https://github.com/Acme/Site.git"]);
    fs::write(work.join("azci.json"), file(&["a.example"])).unwrap();
    let loaded = load(&store, &work, None).unwrap();
    assert_eq!((loaded.repository.as_str(), loaded.rules.asks.len()), ("github.com/acme/site", 0));
    assert_eq!(loaded.notes, ["not approved, so it does nothing: reach a.example (azci config approve)"]);
    assert_eq!(approve(&store, &work, &loaded, None, false, &mut yes), Ok(0));
    let loaded = load(&store, &work, None).unwrap();
    assert!(loaded.rules.waiting.is_empty() && loaded.rules.asks.len() == 1 && loaded.notes.is_empty());
    // the same line in a clone of another repository is not approved
    git(&work, &["remote", "set-url", "origin", "https://github.com/acme/other.git"]);
    assert_eq!(load(&store, &work, None).unwrap().rules.waiting.len(), 1);
    git(&work, &["remote", "set-url", "origin", "git@github.com:acme/site.git"]);
    fs::write(work.join("azci.json"), file(&["a.example", "b.example"])).unwrap();
    let loaded = load(&store, &work, None).unwrap();
    assert_eq!(loaded.rules.waiting.iter().map(Ask::to_string).collect::<Vec<_>>(), ["reach b.example"]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let kept = fs::read_dir(store.join("approved")).unwrap().flatten().find(|e| e.path().extension().is_some_and(|x| x == "json")).unwrap();
        assert_eq!(kept.metadata().unwrap().permissions().mode() & 0o077, 0);
    }
}

#[test]
fn the_results_go_beside_the_commits_when_somebody_asked_for_it_and_the_switch_goes_before_the_file() {
    let root = scratch("results");
    let (store, work) = (root.join("store"), root.join("work"));
    git(&work, &["init", "-q", "-b", "main"]);
    let now = || load(&store, &work, None).unwrap().commit_status;
    let switch = |to: Switch| Approvals::of(&store, &work).unwrap().switch_commit_status(to).unwrap();
    assert_eq!(now(), CommitStatus::NotAsked);
    fs::write(work.join("azci.json"), r#"{"version": 1, "commit_status": true}"#).unwrap();
    assert_eq!(now(), CommitStatus::Waits, "whoever commits can only ask");
    assert_eq!(approve(&store, &work, &load(&store, &work, None).unwrap(), None, false, &mut yes), Ok(0));
    assert_eq!(now(), CommitStatus::InFile);
    switch(Switch::Off);
    assert_eq!(now(), CommitStatus::Switched(Switch::Off));
    // the approval is still there, and a line that is approved later leaves the switch as it is
    fs::write(work.join("azci.json"), r#"{"version": 1, "commit_status": true, "network": {"allow": ["a.example"]}}"#).unwrap();
    assert_eq!(approve(&store, &work, &load(&store, &work, None).unwrap(), None, false, &mut yes), Ok(0));
    assert_eq!((now(), Approvals::of(&store, &work).unwrap().lines.len()), (CommitStatus::Switched(Switch::Off), 2));
    fs::remove_file(work.join("azci.json")).unwrap();
    switch(Switch::On);
    assert!(now().is_on(), "the switch needs no azci.json");
    assert_eq!(forget(&store, &work, &mut yes), Ok(0));
    assert_eq!(now(), CommitStatus::NotAsked);
    // a word that this azci does not know is no answer
    switch(Switch::On);
    let kept = Approvals::of(&store, &work).unwrap().file;
    fs::write(&kept, fs::read_to_string(&kept).unwrap().replace("\"on\"", "\"often\"")).unwrap();
    assert!(load(&store, &work, None).is_err());
}

#[test]
fn nobody_approves_by_the_way() {
    let root = scratch("who");
    let (store, work) = (root.join("store"), root.join("work"));
    git(&work, &["init", "-q", "-b", "main"]);
    fs::write(work.join("azci.json"), file(&["a.example"])).unwrap();
    let loaded = load(&store, &work, None).unwrap();
    let code = code_of(&loaded.repository, &["reach a.example".to_string()]);
    // no terminal, a no, a wrong code, and an agent that types the right one with nobody there
    assert!(approve(&store, &work, &loaded, None, false, &mut |_| None).unwrap_err().contains(&code));
    assert!(approve(&store, &work, &loaded, None, false, &mut |_| Some(false)).is_err());
    assert!(approve(&store, &work, &loaded, Some("0011223344"), false, &mut yes).is_err());
    assert!(approve(&store, &work, &loaded, Some(&code), true, &mut |_| None).is_err());
    assert!(!store.join("approved").exists());
    assert_eq!(approve(&store, &work, &loaded, Some(&code), false, &mut |_| panic!("the code is enough")), Ok(0));
    assert_eq!(load(&store, &work, None).unwrap().rules.asks.len(), 1);
    // a person takes everything back, and nobody else
    assert!(forget(&store, &work, &mut |_| None).is_err() && forget(&store, &work, &mut |_| Some(false)).is_err());
    assert_eq!(load(&store, &work, None).unwrap().rules.asks.len(), 1);
    assert_eq!(forget(&store, &work, &mut yes), Ok(0));
    assert!(!load(&store, &work, None).unwrap().known);
    Approvals::of(&store, &work).unwrap().add(&["reach a.example".to_string()]).unwrap();
    // a list that was tampered with is no list
    let kept = Approvals::of(&store, &work).unwrap().file;
    fs::write(&kept, "{}").unwrap();
    assert!(load(&store, &work, None).is_err());
}

#[test]
fn for_a_pull_request_the_file_of_the_branch_it_goes_to_counts() {
    let root = scratch("pull");
    let (store, work) = (root.join("store"), root.join("work"));
    git(&work, &["init", "-q", "-b", "main"]);
    fs::write(work.join("azci.json"), file(&["a.example"])).unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "one"]);
    let mut approvals = Approvals::of(&store, &work).unwrap();
    approvals.add(&["reach a.example".to_string(), "reach old.example".to_string()]).unwrap();
    git(&work, &["checkout", "-q", "-b", "change"]);
    // the pull request asks for a host that was approved long ago and is no longer in the file of main
    fs::write(work.join("azci.json"), file(&["old.example"])).unwrap();
    let hosts = |loaded: &Loaded| loaded.rules.asks.iter().map(Ask::to_string).collect::<Vec<_>>();
    assert_eq!(hosts(&load(&store, &work, None).unwrap()), ["reach old.example"]);
    let at = RunRef::parse("refs/pull/7/merge").unwrap().between(Some("main"), Some("change")).unwrap();
    let loaded = load(&store, &work, Some(Some(&at))).unwrap();
    assert_eq!((hosts(&loaded), loaded.notes.len()), (vec!["reach a.example".to_string()], 1));
    for at in [None, Some(RunRef::parse("refs/pull/7/merge").unwrap()), Some(RunRef::parse("refs/pull/7/merge").unwrap().between(Some("gone"), None).unwrap())] {
        let loaded = load(&store, &work, Some(at.as_ref())).unwrap();
        assert!(hosts(&loaded).is_empty() && loaded.notes[0].contains("--base BRANCH"), "{:?}", loaded.notes);
    }
}

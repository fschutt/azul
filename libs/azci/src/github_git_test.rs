//! A real git against the door of a job.

use std::{process::Command, sync::Arc};

use serde_json::json;

use super::*;
use crate::{
    door::{Door, Setup},
    github_api::tests::{bed, git, Bed},
    github_rights::Rights,
};

struct Nowhere;

impl crate::door_out::World for Nowhere {
    fn send(&self, call: crate::door_out::Sending<'_>) -> Result<crate::door_out::Came, String> {
        Err(format!("{} is not here", call.host))
    }
}

/// A job folder that is a clone of the bed as a checkout has it, and the door.
struct Job {
    bed: crate::scratch::Scratch,
    door: Door,
    pass: crate::door::Pass,
}

impl Job {
    fn new(bed: Bed) -> Job {
        let Bed { root, local } = bed;
        git(&root, &["clone", "-q", "--no-local", local.root.to_str().unwrap(), "job"]);
        let work = root.join("job");
        git(&work, &["remote", "set-url", "origin", "https://github.com/Acme/Site.git"]);
        let (vault, _) = crate::door_secrets::Vault::new(&crate::secrets::Values::new(), &BTreeMap::new(), std::collections::BTreeSet::new()).unwrap();
        let setup = Setup { rules: crate::azci_json::Rules::default().of_job(&crate::azci_json::Who::Command), vault: Arc::new(vault), own: Default::default(), provider: Some(Box::new(local)), world: Box::new(Nowhere), log: None, token: "ghs_run".to_string(), straight: false, public_only: false, allow_write: None };
        let door = Door::open("git", 600, setup).unwrap();
        let pass = door.step(1, "git", false, false).unwrap();
        std::fs::write(root.join("ca.pem"), door.certificate()).unwrap();
        Job { bed: root, door, pass }
    }

    /// Runs git in the job: whether it ended well, and what it said.
    fn git(&self, words: &[&str]) -> (bool, String) {
        let mut command = Command::new("git");
        command.env("GIT_TERMINAL_PROMPT", "0").env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_CONFIG_GLOBAL", "/dev/null").env("HOME", "/dev/null").env("LC_ALL", "C");
        let proxy = format!("http://azci:{}@{}", self.pass.word.trim_start_matches("Bearer "), self.door.address());
        let out = command
            .arg("-C")
            .arg(self.bed.join("job"))
            .args(["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "-c", "commit.gpgsign=false"])
            .args(words)
            .env("https_proxy", proxy)
            .env_remove("no_proxy")
            .env_remove("NO_PROXY")
            .env("GIT_SSL_CAINFO", self.bed.join("ca.pem"))
            .output()
            .unwrap();
        (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }

    fn good(&self, words: &[&str]) -> String {
        let (good, said) = self.git(words);
        assert!(good, "{words:?}: {said}");
        said
    }

    fn api(&self, path: &str) -> Value {
        crate::github_api::tests::again(&self.bed).get(path)
    }
}

#[test]
fn a_branch_that_a_job_pushes_is_on_this_machine_and_nowhere_else() {
    let job = Job::new(bed("push"));
    job.good(&["checkout", "-q", "-b", "bump"]);
    std::fs::write(job.bed.join("job/new.txt"), "new\n").unwrap();
    job.good(&["add", "."]);
    job.good(&["commit", "-q", "-m", "Bump"]);
    let head = job.good(&["rev-parse", "HEAD"]).trim().to_string();
    let said = job.good(&["push", "-u", "origin", "bump"]);
    assert!(said.contains("[new branch]") && said.contains("To https://github.com/Acme/Site.git"), "{said}");
    // the next command and the next job see it, and the clone of the person is as it was
    assert!(job.good(&["ls-remote", "origin", "refs/heads/bump"]).starts_with(&head));
    assert_eq!(job.good(&["rev-parse", "refs/remotes/origin/bump"]).trim(), head);
    assert!(!git(&job.bed.join("work"), &["branch", "-a", "--list"]).contains("bump"));
    let step = job.door.end(&job.pass);
    assert_eq!(step.wrote.iter().next().unwrap(), &format!("the branch bump at {}, pushed to this machine: nothing went to GitHub", &head[..10]));
    let pull = job.api("/git/ref/heads/bump");
    assert_eq!(pull["object"]["sha"], head.as_str());
    assert_eq!((job.api("/compare/change...bump")["ahead_by"].clone(), job.api("/commits/bump")["commit"]["message"].clone()), (json!(1), json!("Bump")));
}

#[test]
fn a_push_is_refused_as_github_refuses_it() {
    let mut other = bed("push-no");
    other.local.rights = Rights::Writes(vec!["issues".to_string()]);
    let job = Job::new(other);
    let (good, said) = job.git(&["push", "origin", "HEAD:refs/heads/x"]);
    assert!(!good && said.contains("Permission to Acme/Site.git denied to github-actions[bot].") && said.contains("403"), "{said}");
    let (good, said) = job.git(&["push", "https://x-access-token:ghp_wrong@github.com/Acme/Site.git", "HEAD:refs/heads/x"]);
    assert!(!good && !said.contains("[new branch]"), "{said}");
    let mut pull = bed("push-pull");
    pull.local.pull = true;
    assert!(!Job::new(pull).git(&["push", "origin", "HEAD:refs/heads/x"]).0, "the run of a pull request");

    let job = Job::new(bed("push-old"));
    // behind the branch: git says it itself, with the words of GitHub's client
    job.good(&["push", "-q", "https://x-access-token:ghs_run@github.com/Acme/Site.git", "change:refs/heads/x"]);
    let (good, said) = job.git(&["push", "origin", "change~1:refs/heads/x"]);
    assert!(!good && said.contains("[rejected]") && said.contains("non-fast-forward"), "{said}");
    job.good(&["push", "-q", "--force", "origin", "change~1:refs/heads/x"]);
    let (good, said) = job.git(&["push", "origin", "HEAD:refs/notes/x", "HEAD:refs/heads/y"]);
    assert!(!good && said.contains("[remote rejected]") && said.contains("branches and tags with plain names"), "{said}");
    let (good, said) = job.git(&["push", "origin", "HEAD:refs/pull/7/head"]);
    assert!(!good, "{said}");
    job.good(&["push", "origin", ":refs/heads/x"]);
    assert_eq!(job.good(&["ls-remote", "origin", "refs/heads/x", "refs/heads/y"]).trim(), "");
}

#[test]
fn tags_and_what_is_fetched_are_those_of_this_run() {
    let job = Job::new(bed("push-tag"));
    job.good(&["tag", "-a", "v9", "-m", "Nine"]);
    job.good(&["push", "origin", "v9"]);
    let tag = job.good(&["rev-parse", "v9"]).trim().to_string();
    assert_eq!(job.api("/git/ref/tags/v9")["object"], json!({"type": "tag", "sha": tag, "url": format!("https://api.github.com/repos/Acme/Site/git/tags/{tag}")}));
    assert_eq!(job.api(&format!("/git/tags/{tag}"))["message"], "Nine");
    // the pull request of the event, a commit by its id, and a clone that knows nothing yet
    job.good(&["fetch", "-q", "origin", "pull/7/head"]);
    assert_eq!(job.good(&["rev-parse", "FETCH_HEAD"]), job.good(&["rev-parse", "change"]));
    let main = job.good(&["rev-parse", "origin/main"]).trim().to_string();
    job.good(&["init", "-q", "../empty"]);
    job.good(&["-C", "../empty", "fetch", "-q", "--depth=1", "https://github.com/Acme/Site", &main]);
    let from = job.good(&["-C", "../empty", "rev-parse", "FETCH_HEAD"]);
    assert_eq!(from.trim(), main);
    // from such a cut clone a push arrives, too
    job.good(&["-C", "../empty", "checkout", "-q", "FETCH_HEAD"]);
    job.good(&["-C", "../empty", "commit", "-q", "--allow-empty", "-m", "on top"]);
    job.good(&["-C", "../empty", "push", "-q", "https://github.com/Acme/Site", "HEAD:refs/heads/cut"]);
    assert_eq!(job.api("/compare/main...cut")["ahead_by"], 1);
}

#[test]
fn a_question_that_git_would_not_ask_ends_without_a_panic() {
    let bed = bed("push-odd");
    let ask = |method: &str, path: &str, body: &[u8]| bed.ask(method, &format!("https://github.com/acme/site{path}"), &[("Authorization", "token ghs_run")], body).unwrap().status;
    assert_eq!(ask("GET", "/info/refs", b""), 403);
    assert_eq!(ask("GET", "/info/refs?service=git-shell", b""), 403);
    for body in [&b""[..], b"0000", b"0"] {
        assert!(matches!(ask("POST", "/git-receive-pack", body), 200 | 400), "{body:?}");
    }
    for body in [&b"zzzz"[..], b"0003", b"ffff", b"0009hello", b"0004", b"00a0short"] {
        assert!(matches!(ask("POST", "/git-receive-pack", body), 200 | 400 | 413), "{body:?}");
    }
    assert!(ask("POST", "/git-upload-pack", b"garbage") >= 400);
}

#[test]
fn what_no_branch_leads_to_goes_to_no_job() {
    let job = Job::new(bed("push-private"));
    let work = job.bed.join("work");
    let private = git(&work, &["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "not shown to anybody"]);
    std::fs::write(work.join("a.txt"), "in work\n").unwrap();
    let file = git(&work, &["hash-object", "-w", "a.txt"]);
    git(&work, &["stash", "-q"]);
    let stash = git(&work, &["rev-parse", "stash"]);
    for id in [&private, &file, &stash] {
        for version in ["protocol.version=2", "protocol.version=0"] {
            let (good, said) = job.git(&["-c", version, "fetch", "origin", id]);
            assert!(!good && !said.contains("FETCH_HEAD"), "{version}: {said}");
        }
        assert!(!job.git(&["cat-file", "-e", id]).0);
    }
    // an older commit of a branch is no secret
    job.good(&["fetch", "-q", "origin", &git(&work, &["rev-parse", "main"])]);
    let bed = crate::github_api::tests::again(&job.bed);
    let refs = bed.ask("GET", "https://github.com/acme/site/info/refs?service=git-receive-pack", &[], b"").unwrap();
    let text = String::from_utf8_lossy(&refs.body).into_owned();
    assert!(text.contains("refs/heads/main") && !text.contains(".have") && !text.contains(&stash), "{text}");
    assert_eq!(bed.call("GET", "/commits/stash", &Value::Null).status, 404);
}

#[test]
fn the_next_run_starts_where_the_clone_is() {
    let job = Job::new(bed("push-next"));
    job.good(&["checkout", "-q", "main"]);
    job.good(&["commit", "-q", "--allow-empty", "-m", "of the first run"]);
    job.good(&["push", "-q", "origin", "main"]);
    let main = git(&job.bed.join("work"), &["rev-parse", "main"]);
    let run = |name: &str| {
        let mut next = crate::github_api::tests::again(&job.bed);
        next.local.facts.set("ref", "refs/heads/main".to_string());
        next.local.facts.set("sha", main.clone());
        next.local.run = Some(name.to_string());
        next
    };
    let at = |bed: &Bed| {
        let refs = bed.ask("GET", "https://github.com/acme/site/info/refs?service=git-upload-pack", &[], b"").unwrap();
        let text = String::from_utf8_lossy(&refs.body).into_owned();
        text.lines().find(|line| line.ends_with(" refs/heads/main")).map(|line| line[4..44].to_string()).unwrap()
    };
    assert_ne!(at(&run("run-1")), main, "a later job of the run that pushed");
    assert_eq!(at(&run("run-2")), main);
    // what the clone has fetched since takes the place of what was pushed here, for good
    job.good(&["push", "-q", "origin", "HEAD:refs/heads/side"]);
    let work = job.bed.join("work");
    git(&work, &["branch", "side", "change"]);
    at(&run("run-3"));
    git(&work, &["branch", "-D", "side"]);
    let (_, said) = job.git(&["ls-remote", "origin", "refs/heads/side"]);
    assert_eq!(said.trim(), "");
}

#[test]
fn a_branch_and_a_folder_of_its_name_break_nothing() {
    let refs = |names: &[&str]| -> BTreeMap<String, String> { names.iter().map(|name| (format!("refs/heads/{name}"), "1".to_string())).collect() };
    let kept = |names: &[&str], own: Option<&str>| {
        let mut all = refs(names);
        without_collisions(&mut all, own);
        all.into_keys().map(|name| name["refs/heads/".len()..].to_string()).collect::<Vec<_>>()
    };
    assert_eq!(kept(&["a", "a-b", "a/b", "a/b/c", "b/c"], None), ["a", "a-b", "b/c"]);
    assert_eq!(kept(&["a", "a/b", "a/c", "b"], Some("refs/heads/a/b")), ["a/b", "a/c", "b"]);
    assert_eq!(kept(&["a", "a/b"], Some("refs/heads/gone")), ["a"]);
    // a job cannot make such a pair over the API either
    let bed = bed("push-pair");
    let main = git(&bed.root.join("work"), &["rev-parse", "main"]);
    for name in ["main/x", "v1"] {
        let full = if name == "v1" { "refs/tags/v1".to_string() } else { format!("refs/heads/{name}") };
        assert_eq!(bed.call("POST", "/git/refs", &json!({"ref": full, "sha": main})).status, 422, "{name}");
    }
}

#[test]
fn a_checkout_that_keeps_no_login_pushes_with_one_only() {
    let mut other = bed("push-login");
    other.local.no_login = true;
    let job = Job::new(other);
    let (good, said) = job.git(&["push", "origin", "HEAD:refs/heads/x"]);
    assert!(!good && said.contains("could not read Username"), "{said}");
    job.good(&["ls-remote", "origin"]);
    job.good(&["push", "https://x-access-token:ghs_run@github.com/Acme/Site", "HEAD:refs/heads/x"]);
}

#[test]
fn a_person_may_push_what_the_token_of_the_run_may_not() {
    let mut bed = bed("push-person");
    bed.local.rights = Rights::Writes(Vec::new());
    let ask = |login: &str| bed.ask("GET", "https://github.com/acme/site/info/refs?service=git-receive-pack", &[("Authorization", login)], b"").unwrap().status;
    assert_eq!((ask("token ghs_run"), ask("token person")), (403, 200));
}

#[test]
fn a_small_push_takes_no_more_memory_than_it_may() {
    let job = Job::new(bed("push-large"));
    let depot = Command::new("git").env(LARGEST_IN_MEMORY.0, LARGEST_IN_MEMORY.1).args(["--version"]).output().unwrap();
    assert!(depot.status.success(), "git reads the limit");
    let mut command = Command::new("git");
    let said = git::fed(command.arg("-C").arg(job.bed.join("work")).env(LARGEST_IN_MEMORY.0, "1k").args(["hash-object", "-t", "tree", "--literally", "-w", "--stdin"]), "0".repeat(100_000).as_bytes());
    assert!(matches!(said, Err(git::Trouble::Ended { code: Some(_), .. })), "git holds itself to the limit: {said:?}");
}

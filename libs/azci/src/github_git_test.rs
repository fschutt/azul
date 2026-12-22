//! A real git against the door of a job.

use std::sync::Arc;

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
        let setup = Setup { rules: Default::default(), vault: Arc::new(vault), own: Default::default(), provider: Some(Box::new(local)), world: Box::new(Nowhere), log: None, token: "ghs_run".to_string(), straight: false };
        let door = Door::open("git", 600, setup).unwrap();
        let pass = door.step(1, "git", false, false).unwrap();
        std::fs::write(root.join("ca.pem"), door.certificate()).unwrap();
        Job { bed: root, door, pass }
    }

    /// Runs git in the job: whether it ended well, and what it said.
    fn git(&self, words: &[&str]) -> (bool, String) {
        let mut command = Command::new("git");
        repo_steps::without_settings(&mut command);
        let proxy = format!("http://azci:{}@{}", self.pass.word.trim_start_matches("Bearer "), self.door.address());
        let out = command
            .arg("-C")
            .arg(self.bed.join("job"))
            .args(["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "-c", "commit.gpgsign=false"])
            .args(words)
            .env("HTTPS_PROXY", proxy)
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

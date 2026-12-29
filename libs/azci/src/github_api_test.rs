//! GitHub's API as a client sees it, against a repository and a store of the test.

use std::fs;

use super::*;
use crate::{door_http::{Head, Length}, end::Final, job::Code, scratch::Scratch};

pub struct Bed {
    pub root: Scratch,
    pub local: Local,
}

pub fn git(at: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(at).args(["-c", "user.name=Ada", "-c", "user.email=ada@example.com", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

pub fn bed(name: &str) -> Bed {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-github-{name}-{}", std::process::id())));
    let work = root.join("work");
    fs::create_dir_all(work.join(".github/workflows")).unwrap();
    fs::write(work.join(".github/workflows/ci.yml"), "name: The CI\non:\n  push:\n  workflow_dispatch:\n    inputs:\n      mode: {}\n      dry: { type: boolean }\n      level: { type: choice, options: [low, high], default: low }\njobs: {}\n").unwrap();
    fs::write(work.join("a.txt"), "one\n").unwrap();
    git(&work, &["init", "-q", "-b", "main"]);
    git(&work, &["remote", "add", "origin", "https://github.com/Acme/Site.git"]);
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "first"]);
    git(&work, &["tag", "v1/a"]);
    git(&work, &["checkout", "-q", "-b", "change"]);
    fs::write(work.join("b.txt"), "two\nthree\n").unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "second\n\nmore"]);
    let store = Store::open_at(root.join("store")).unwrap();
    let mut facts = Facts::default();
    facts.set("sha", git(&work, &["rev-parse", "HEAD"]));
    let (base, head) = (git(&work, &["rev-parse", "main"]), git(&work, &["rev-parse", "change"]));
    facts.event = Some(json!({"pull_request": {"number": 7, "title": "A change", "labels": [{"name": "old"}], "base": {"sha": base, "ref": "main"}, "head": {"sha": head, "ref": "change"}}}));
    let local = Local { store, clone: work.clone(), root: work, repository: "Acme/Site".to_string(), origin: Some("github.com/acme/site".to_string()), rights: Rights::All, facts, token: "ghs_run".to_string(), pull: false, no_login: false, kept_for: crate::standing::KeptFor::Main, run: Some("run-1".to_string()), dispatch: Box::new(|file, reference, inputs| Ok(format!("{file}|{reference}|{inputs:?}"))) };
    Bed { root, local }
}

/// The same bed for another run: what jobs have left is there.
pub fn again(root: &Path) -> Bed {
    let mut facts = Facts::default();
    facts.set("sha", git(&root.join("work"), &["rev-parse", "HEAD"]));
    let local = Local { store: Store::open_at(root.join("store")).unwrap(), root: root.join("work"), clone: root.join("work"), repository: "Acme/Site".to_string(), origin: Some("github.com/acme/site".to_string()), rights: Rights::All, facts, token: "ghs_run".to_string(), pull: false, no_login: false, kept_for: crate::standing::KeptFor::Main, run: Some("run-1".to_string()), dispatch: Box::new(|_, _, _| Err("no".to_string())) };
    Bed { root: Scratch::new(root.join("again")), local }
}

pub struct Got {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub wrote: Option<String>,
    pub unknown: Option<String>,
}

impl Got {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }

    pub fn header(&self, name: &str) -> &str {
        self.headers.iter().find(|(there, _)| there == name).map_or("", |(_, value)| value)
    }
}

impl Bed {
    /// `None`: the call is not about the repository.
    pub fn ask(&self, method: &str, url: &str, headers: &[(&str, &str)], body: &[u8]) -> Option<Got> {
        let rest = url.strip_prefix("https://").unwrap();
        let (host, target) = rest.split_once('/').unwrap();
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let headers_of: Vec<(String, String)> = headers.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())).collect();
        let headers: Vec<(String, String)> = headers.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())).collect();
        let head = Head { method: method.to_string(), target: format!("/{target}"), headers, length: Length::None, keep: false };
        let read = |text: &str| crate::door_http::decoded(text, true).unwrap();
        let query = query.split('&').filter_map(|pair| pair.split_once('=')).map(|(name, value)| (read(name), read(value))).collect();
        let asked = Asked { host, method, parts: path.split('/').map(|part| crate::door_http::decoded(part, false).unwrap()).collect(), query, head: &head, person: headers_of.iter().any(|(name, value)| name == "Authorization" && value.contains("person")) };
        let provided = self.local.answer(&asked, &mut &body[..])?;
        let (status, headers, body) = match provided.reply {
            Reply::Whole(answer) => (answer.status, answer.headers, answer.body),
            Reply::File { headers, mut file, bytes } => {
                let mut body = Vec::new();
                file.read_to_end(&mut body).unwrap();
                assert_eq!(body.len() as u64, bytes);
                (200, headers, body)
            }
        };
        Some(Got { status, headers, body, wrote: provided.wrote, unknown: provided.unknown })
    }

    pub fn call(&self, method: &str, path: &str, body: &Value) -> Got {
        let text = if body.is_null() { String::new() } else { body.to_string() };
        self.ask(method, &format!("https://api.github.com/repos/acme/site{path}"), &[("Authorization", "Bearer ghs_run")], text.as_bytes()).unwrap()
    }

    pub fn get(&self, path: &str) -> Value {
        let got = self.call("GET", path, &Value::Null);
        assert_eq!(got.status, 200, "{path}: {}", String::from_utf8_lossy(&got.body));
        got.json()
    }

    /// Asks for a file, and goes where the answer leads.
    pub fn fetch(&self, url: &str, headers: &[(&str, &str)]) -> Vec<u8> {
        let got = self.ask("GET", url, headers, b"").unwrap();
        if got.status == 302 {
            let to = got.header("Location").to_string();
            let got = self.ask("GET", &to, &[], b"").unwrap();
            assert_eq!(got.status, 200, "{to}");
            return got.body;
        }
        assert_eq!(got.status, 200, "{url}");
        got.body
    }

    /// A run of the store with one job that has an artifact, as `azci run` leaves it.
    pub fn run(&self, branch: &str, end: Final, artifact: &str) -> Code {
        let (code, dir) = crate::ci_run::new_run(&self.local.store).unwrap();
        crate::runs_view::note_run(&dir, "ci:push", &self.local.root, Some(branch), &["build"], json!({"kept_for": if branch == "main" { KeptFor::Main } else { KeptFor::Side(format!("refs/heads/{branch}")) }, "origin": "github.com/acme/site", "sha": "abc", "event_name": "push", "files": [".github/workflows/ci.yml"], "name": "The CI"}));
        let art = crate::ci_run::art_of(&dir, "build").join(artifact);
        fs::create_dir_all(&art).unwrap();
        fs::write(art.join("out.txt"), format!("made by {branch}")).unwrap();
        fs::create_dir_all(dir.join("logs")).unwrap();
        fs::write(dir.join("logs/build.log"), "the log\n").unwrap();
        fs::write(dir.join("run.json"), crate::end::tests::summary("ci.yml", &[("build", end, Vec::new())]).to_string()).unwrap();
        code
    }
}

#[test]
fn the_token_of_the_run_counts_and_no_other() {
    let bed = bed("token");
    let url = "https://api.github.com/repos/Acme/Site";
    let status = |method: &str, header: &str| bed.ask(method, url, &[("Authorization", header)], b"{}").unwrap().status;
    let basic = |text: &str| format!("Basic {}", crate::cache_goprog::base64_encode(text.as_bytes()));
    for good in ["Bearer ghs_run", "token ghs_run", &basic("x-access-token:ghs_run"), &basic("ghs_run:")] {
        assert_eq!(status("GET", good), 200, "{good}");
    }
    for bad in ["Bearer ghs_ru", "Bearer ghs_run2", "Bearer ", &basic("ghs:x")] {
        assert_eq!(status("GET", bad), 401, "{bad}");
    }
    assert_eq!(bed.ask("GET", url, &[], b"").unwrap().status, 200, "reading needs none");
    assert_eq!(bed.ask("POST", &format!("{url}/releases"), &[], b"{}").unwrap().status, 401);
    assert!(bed.ask("GET", "https://api.github.com/repos/other/thing", &[], b"").is_none(), "another repository is for the rules of the network");
    assert!(bed.ask("GET", "https://github.com/other/thing/releases/download/v1/a", &[], b"").is_none());
    assert_eq!(bed.ask("POST", "https://api.github.com/repos/other/thing/issues", &[("Authorization", "Bearer ghs_run")], b"{}").unwrap().status, 501);
}

#[test]
fn what_is_not_known_is_said_by_name_and_never_made_up() {
    let bed = bed("unknown");
    for (method, path, name) in [
        ("GET", "/issues/3/events", "GET repos/{repo}/issues/{n}/events"),
        ("PUT", "/actions/secrets/X", "PUT repos/{repo}/actions/secrets"),
        ("POST", "/pulls/3/comments", "POST repos/{repo}/pulls/{n}/comments"),
    ] {
        let got = bed.call(method, path, &json!({}));
        assert_eq!((got.status, got.unknown.clone()), (501, Some(format!("no answer for {name}"))), "{method} {path}");
        assert!(got.json()["message"].as_str().unwrap().contains("nothing was done") && got.wrote.is_none());
    }
}

#[test]
fn a_command_in_a_worktree_is_answered_out_of_the_folder_of_the_repository() {
    let mut bed = bed("common");
    let (head, main) = (git(&bed.local.root, &["rev-parse", "HEAD"]), git(&bed.local.root, &["rev-parse", "main"]));
    let tree = bed.root.join("tree");
    git(&bed.local.root, &["worktree", "add", "-q", "--detach", tree.to_str().unwrap(), "main"]);
    // what git says in the worktree does not count: a job beside the command can have changed it
    fs::write(tree.join(".git"), "gitdir: /nowhere\n").unwrap();
    bed.local.clone = bed.local.root.join(".git");
    bed.local.root = tree;
    bed.local.facts.set("sha", main.clone());
    assert_eq!((bed.local.commit_in_the_clone("HEAD"), bed.local.commit_in_the_clone("change")), (Some(main), Some(head)));
    assert_eq!(bed.get("/commits/change")["files"][0]["filename"], "b.txt");
}

#[test]
fn commits_branches_tags_and_files_come_from_the_clone() {
    let bed = bed("git");
    let head = git(&bed.local.root, &["rev-parse", "HEAD"]);
    let commit = bed.get("/commits/change");
    assert_eq!((commit["sha"].as_str(), commit["commit"]["message"].as_str(), commit["commit"]["author"]["name"].as_str(), commit["parents"].as_array().unwrap().len()), (Some(head.as_str()), Some("second\n\nmore"), Some("Ada"), 1));
    assert_eq!(commit["files"][0]["filename"], "b.txt");
    let first = bed.get("/commits/v1%2Fa");
    assert_eq!((&first["commit"]["message"], first["files"].as_array().unwrap().len()), (&json!("first"), 2));
    assert_eq!(bed.get("/git/ref/heads/change")["object"]["sha"], json!(head));
    assert_eq!(bed.get("/git/ref/tags/v1/a")["ref"], "refs/tags/v1/a");
    assert_eq!(bed.get("/branches").as_array().unwrap().len(), 2);
    assert_eq!(bed.get("")["default_branch"], "main");
    assert_eq!(bed.get("/contents/b.txt?ref=change")["content"], json!(crate::cache_goprog::base64_encode(b"two\nthree\n")));
    let names = |path: &str| bed.get(path).as_array().unwrap().iter().map(|one| format!("{} {}", one["type"].as_str().unwrap(), one["path"].as_str().unwrap())).collect::<Vec<_>>();
    assert_eq!((names("/contents/.github?ref=change"), names("/contents/?ref=change")), (vec!["dir .github/workflows".to_string()], vec!["dir .github".to_string(), "file a.txt".to_string(), "file b.txt".to_string()]));
    assert_eq!(bed.get("/pulls/7/files")[0]["patch"], "@@ -0,0 +1,2 @@\n+two\n+three");
    let raw = bed.ask("GET", "https://api.github.com/repos/acme/site/contents/a.txt", &[("Accept", "application/vnd.github.raw+json")], b"").unwrap();
    assert_eq!(raw.body, b"one\n");
    for bad in ["/commits/--help", "/commits/main..change", "/commits/none", "/git/ref/heads/none", "/contents/b.txt", "/commits/HEAD@%7B1%7D"] {
        assert_eq!(bed.call("GET", bad, &Value::Null).status, 404, "{bad}");
    }
}

#[test]
fn the_pull_request_of_the_run_is_known_with_its_files_and_labels() {
    let mut bed = bed("pull");
    assert_eq!(bed.get("/pulls/7")["title"], "A change");
    assert_eq!(bed.get("/pulls/7/files"), json!([{"filename": "b.txt", "status": "added", "additions": 2, "deletions": 0, "changes": 2, "patch": "@@ -0,0 +1,2 @@\n+two\n+three"}]));
    let names = |value: Value| value.as_array().unwrap().iter().map(|one| one["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(names(bed.get("/issues/7/labels")), ["old"]);
    let got = bed.call("POST", "/issues/7/labels", &json!({"labels": ["web", "api"]}));
    assert_eq!((names(got.json()), got.wrote.as_deref()), (vec!["api".to_string(), "old".to_string(), "web".to_string()], Some("the labels of #7: api, old, web, kept on this machine")));
    assert_eq!(bed.call("DELETE", "/issues/7/labels/web", &Value::Null).status, 200);
    assert_eq!(bed.call("DELETE", "/issues/7/labels/web", &Value::Null).status, 404);
    assert_eq!(names(bed.get("/issues/7/labels")), ["api", "old"]);
    // of another issue only GitHub knows the labels
    assert!(bed.call("GET", "/issues/7/labels", &Value::Null).unknown.is_none() && bed.call("GET", "/issues/8/labels", &Value::Null).unknown.is_some());
    // the run of a pull request comments and labels, and starts and releases nothing
    bed.local.pull = true;
    assert_eq!(bed.call("PUT", "/issues/7/labels", &json!({"labels": []})).status, 200);
    for (path, body) in [("/releases", json!({"tag_name": "v2"})), ("/actions/workflows/ci.yml/dispatches", json!({"ref": "main"}))] {
        let got = bed.call("POST", path, &body);
        assert!(got.status == 403 && got.unknown.unwrap().contains("in the run of a pull request"), "{path}");
    }
}

#[test]
fn a_call_that_the_workflow_asked_no_right_for_is_refused() {
    let mut bed = bed("rights");
    let release = |bed: &Bed, tag: &str| bed.call("POST", "/releases", &json!({"tag_name": tag}));
    bed.local.rights = Rights::Writes(vec!["issues".to_string()]);
    let got = release(&bed, "v1");
    assert_eq!((got.status, got.wrote, got.unknown), (403, None, None), "GitHub says the same");
    assert_eq!(bed.call("POST", "/issues/7/comments", &json!({"body": "x"})).status, 201);
    bed.local.rights = Rights::Writes(vec!["contents".to_string()]);
    assert_eq!((release(&bed, "v1").status, release(&bed, "v2").unknown), (201, None));
    // a workflow without `permissions:` may read; a write and the start of a run are refused
    bed.local.rights = Rights::Unsaid;
    assert_eq!(bed.call("GET", "/releases", &Value::Null).status, 200);
    for (path, body) in [("/releases", json!({"tag_name": "v3"})), ("/issues/7/comments", json!({"body": "x"})), ("/actions/workflows/ci.yml/dispatches", json!({"ref": "main"}))] {
        let got = bed.call("POST", path, &body);
        assert_eq!((got.status, got.wrote, got.unknown.as_deref()), (403, None, Some(UNSAID)), "{path}");
    }
}

#[test]
fn an_empty_answer_says_that_only_this_machine_was_asked() {
    let bed = bed("empty");
    for path in ["/releases", "/releases/latest", "/releases/tags/v9", "/actions/runs", "/actions/runs/7", "/actions/runs/7/artifacts", "/issues/9/comments", "/commits/main/statuses", ""] {
        assert!(bed.call("GET", path, &Value::Null).unknown.is_some_and(|text| text.starts_with("no ") || text.starts_with("the ")), "{path}");
    }
    bed.call("POST", "/releases", &json!({"tag_name": "v1"}));
    let run = bed.run("main", Final::Passed, "site");
    for path in ["/releases".to_string(), "/releases/latest".to_string(), "/actions/runs".to_string(), format!("/actions/runs/{}/artifacts", run.value()), "/commits/main".to_string()] {
        assert_eq!(bed.call("GET", &path, &Value::Null).unknown, None, "{path}");
    }
}

#[test]
fn a_comment_is_kept_found_again_changed_and_removed() {
    let bed = bed("comments");
    assert_eq!(bed.get("/issues/7/comments"), json!([]));
    let made = bed.call("POST", "/issues/7/comments", &json!({"body": "<!-- mark --> hello"}));
    assert_eq!((made.status, made.wrote.as_deref()), (201, Some("a comment on #7, kept on this machine")));
    bed.call("POST", "/issues/8/comments", &json!({"body": "other"}));
    let list = bed.get("/issues/7/comments");
    assert_eq!((list.as_array().unwrap().len(), list[0]["body"].as_str(), list[0]["user"]["login"].as_str()), (1, Some("<!-- mark --> hello"), Some("github-actions[bot]")));
    let id = list[0]["id"].as_u64().unwrap();
    assert!(id < 1 << 53, "JavaScript reads it whole");
    assert_eq!(bed.call("PATCH", &format!("/issues/comments/{id}"), &json!({"body": "new"})).json()["body"], "new");
    assert_eq!(bed.get(&format!("/issues/comments/{id}"))["body"], "new");
    assert_eq!(bed.call("DELETE", &format!("/issues/comments/{id}"), &Value::Null).status, 204);
    assert_eq!(bed.call("GET", &format!("/issues/comments/{id}"), &Value::Null).status, 404);
    assert_eq!(bed.call("POST", "/issues/7/comments", &json!({})).status, 422);
    assert_eq!(bed.call("POST", "/issues/7/comments", &json!({"body": "x".repeat(LONGEST_COMMENT + 1)})).status, 422);
    assert_eq!(bed.call("POST", "/issues/7/comments", &json!({"body": "x".repeat(300 << 10)})).status, 413);
    let many = format!("{{\"body\": \"a\", \"b\": [{}0]}}", "{\"\":0},".repeat(MOST_VALUES));
    assert_eq!(bed.ask("POST", "https://api.github.com/repos/acme/site/issues/7/comments", &[("Authorization", "Bearer ghs_run")], many.as_bytes()).unwrap().status, 400);
    assert_eq!(bed.ask("POST", "https://api.github.com/repos/acme/site/issues/7/comments", &[("Authorization", "Bearer ghs_run")], b"no json").unwrap().status, 400);
}

#[test]
fn a_status_is_kept_for_its_commit() {
    let bed = bed("statuses");
    let head = bed.local.facts.field("sha").unwrap().to_string();
    let made = bed.call("POST", &format!("/statuses/{head}"), &json!({"state": "success", "context": "lint"}));
    assert_eq!((made.status, made.wrote.as_deref()), (201, Some("the status lint: success, kept on this machine")));
    assert_eq!(bed.get("/commits/change/statuses")[0]["state"], "success");
    assert_eq!(bed.call("POST", &format!("/statuses/{head}"), &json!({"state": "great"})).status, 422);
}

#[test]
fn a_list_has_pages_a_mark_and_the_number_of_calls_that_are_left() {
    let bed = bed("pages");
    for at in 0..5 {
        bed.call("POST", "/issues/1/comments", &json!({"body": format!("{at}")}));
    }
    let got = bed.call("GET", "/issues/1/comments?per_page=2&page=2&since=a%20b", &Value::Null);
    assert_eq!(got.json().as_array().unwrap().iter().map(|one| one["body"].as_str().unwrap()).collect::<Vec<_>>(), ["2", "3"]);
    let link = got.header("Link");
    let next = "<https://api.github.com/repos/acme/site/issues/1/comments?per_page=2&since=a%20b&page=3>; rel=\"next\"";
    assert!(link.contains(next) && link.contains("page=1>; rel=\"first\"") && link.contains("page=3>; rel=\"last\"") && link.contains("page=1>; rel=\"prev\""), "{link}");
    assert_eq!(got.header("X-RateLimit-Remaining"), "5000");
    let mark = got.header("ETag").to_string();
    let again = bed.ask("GET", "https://api.github.com/repos/acme/site/issues/1/comments?per_page=2&page=2&since=a%20b", &[("If-None-Match", &format!("W/{mark}"))], b"").unwrap();
    assert_eq!((again.status, again.body.len()), (304, 0));
    assert_eq!(bed.call("GET", "/issues/1/comments?per_page=100000&page=0", &Value::Null).json().as_array().unwrap().len(), 5);
}

#[test]
fn a_record_that_is_full_makes_room_and_stays_readable() {
    let bed = bed("full");
    let file = bed.local.folder().join("comments.json");
    fs::create_dir_all(bed.local.folder()).unwrap();
    let one = json!({"id": 1, "issue": 7, "body": "x".repeat(LARGEST_RECORD - 1000)});
    fs::write(&file, json!([one]).to_string()).unwrap();
    assert_eq!(bed.call("POST", "/issues/7/comments", &json!({"body": "y".repeat(2000)})).status, 201, "the oldest made room");
    assert_eq!(bed.get("/issues/7/comments").as_array().unwrap().len(), 1);
    assert_eq!(bed.get("/issues/8/comments"), json!([]));
}

#[test]
fn two_repositories_never_share_a_folder() {
    let mut bed = bed("folders");
    let mut folders = std::collections::BTreeSet::new();
    for name in ["a/b", "A/B", "a-b/c", "a/b-c", "a.b/c", "a_b/c", "../x"] {
        bed.local.repository = name.to_string();
        let folder = bed.local.folder();
        assert_eq!(folder.parent().unwrap(), bed.local.store.root.join("github"), "{name}");
        folders.insert(folder);
    }
    assert_eq!(folders.len(), 6, "only a/b and A/B are one");
}

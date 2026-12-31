//! The command lines of `gh` that people write into their workflows, with the real `gh` against the answers of azci.
//!
//! `testdata/gh_lines.json` has the most frequent ones of 7,624 public workflow files, as people wrote them, with the requests that gh 2.106.1 makes for
//! each: they are asked again here. `run_the_lines` starts a gh for a list of lines and writes such a file; it needs both, so nobody runs it by accident:
//! `AZCI_TEST_GH=/path/gh AZCI_TEST_GH_LINES=lines.json AZCI_TEST_GH_SAID=said.json cargo test --features real-gh-tests run_the_lines`

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use serde_json::{json, Value};

use super::{
    tests::{bed, git, Bed},
    Local, Provided, Provider, Reply,
};
use crate::{
    azci_json::Rules,
    door::{Asked, Door, Setup},
    door_out::{Came, Sending, World},
    door_own::Own,
    door_secrets::Vault,
    secrets::Values,
};

/// The answers, and a list of what was asked.
struct Heard {
    local: Local,
    asks: Arc<Mutex<Vec<Value>>>,
}

impl Provider for Heard {
    fn takes(&self, asked: &Asked<'_>) -> bool {
        self.local.takes(asked)
    }

    fn answer(&self, asked: &Asked<'_>, body: &mut dyn Read) -> Option<Provided> {
        let mut sent = Vec::new();
        let _ = body.take(16 << 20).read_to_end(&mut sent);
        let provided = self.local.answer(asked, &mut &sent[..]);
        let status = provided.as_ref().map(|one| match &one.reply {
            Reply::Whole(answer) => answer.status,
            Reply::File { .. } => 200,
        });
        self.asks.lock().unwrap().push(json!({
            "method": asked.head.method, "host": asked.host, "target": asked.head.target, "accept": asked.head.header("accept"), "body": String::from_utf8_lossy(&sent), "status": status,
            "unknown": provided.as_ref().and_then(|one| one.unknown.clone()), "wrote": provided.as_ref().and_then(|one| one.wrote.clone()),
        }));
        provided
    }
}

/// No host but those that azci answers for.
struct Nowhere;

impl World for Nowhere {
    fn send(&self, call: Sending<'_>) -> Result<Came, String> {
        Err(format!("{} is not here", call.host))
    }
}

/// A repository in which every line finds what it speaks of, and the names of those things.
fn full_bed(name: &str, line: &Value) -> (Bed, Vec<(&'static str, String)>) {
    let mut bed = bed(name);
    let work = bed.local.root.clone();
    git(&work, &["checkout", "-q", "-b", "next", "main"]);
    fs::write(work.join("c.txt"), "four\n").unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "third"]);
    for tag in ["v1.0.0", "v2.0.0"] {
        git(&work, &["tag", "-a", tag, "-m", tag, "main"]);
    }
    let words: Vec<&str> = line["argv"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    // a job that makes a pull request is on the branch that it has pushed
    let makes = words.starts_with(&["pr", "create"]);
    git(&work, &["checkout", "-q", if makes { "next" } else { "change" }]);
    for branch in ["main", "change", "next"] {
        git(&work, &["update-ref", &format!("refs/remotes/origin/{branch}"), branch]);
        git(&work, &["config", &format!("branch.{branch}.remote"), "origin"]);
        git(&work, &["config", &format!("branch.{branch}.merge"), &format!("refs/heads/{branch}")]);
    }
    let sha = git(&work, &["rev-parse", "change"]);
    // the line stands in a workflow of the repository, which nobody has committed here
    fs::write(work.join(".git/info/exclude"), "in.json\nline.yml\nout\n").unwrap();
    fs::write(work.join(".github/workflows/line.yml"), format!("name: line\non: push\njobs: {{}}\n# {}\n# gh {}\n", line["line"].as_str().or(line["as"].as_str()).unwrap_or(""), quoted(&words))).unwrap();
    fs::write(work.join("in.json"), json!({"body": "text", "title": "text", "state": "success", "labels": ["bug"], "head": "next", "base": "main", "ref": "refs/heads/made", "sha": sha, "tag_name": "v2.0.0", "context": "text", "event_type": "text"}).to_string()).unwrap();
    for (key, value) in [("repository", "Acme/Site"), ("ref", "refs/heads/change"), ("event_name", "push"), ("actor", "ada")] {
        bed.local.facts.set(key, value.to_string());
    }
    let pull = &mut bed.local.facts.event.as_mut().unwrap()["pull_request"];
    for (key, value) in [("body", json!("A text")), ("state", json!("open")), ("draft", json!(false)), ("merged", json!(false)), ("user", json!({"login": "ada", "type": "User"})), ("created_at", json!("2026-12-01T10:00:00Z")), ("updated_at", json!("2026-12-01T10:00:00Z")), ("html_url", json!("https://github.com/Acme/Site/pull/7")), ("author_association", json!("MEMBER")), ("assignees", json!([]))] {
        pull[key] = value;
    }
    for side in ["base", "head"] {
        pull[side]["repo"] = json!({"full_name": "Acme/Site", "name": "Site", "owner": {"login": "Acme"}, "default_branch": "main", "fork": false});
    }
    let run = bed.run("change", crate::end::Final::Passed, "dist").value().to_string();
    let first = |path: &str, list: &str| bed.get(path)[list][0]["id"].to_string();
    let release = bed.call("POST", "/releases", &json!({"tag_name": "v1.0.0", "name": "One"})).json()["id"].to_string();
    let asset = bed.ask("POST", &format!("https://uploads.github.com/repos/acme/site/releases/{release}/assets?name=app.bin"), &[("Authorization", "token ghs_run")], b"app").unwrap().json()["id"].to_string();
    bed.call("POST", &format!("/statuses/{sha}"), &json!({"state": "success", "context": "build"}));
    let review = bed.call("POST", "/pulls/7/reviews", &json!({"event": "COMMENT", "body": "text"})).json()["id"].to_string();
    let names = vec![
        ("{review}", review),
        ("{tag}", git(&bed.local.root, &["rev-parse", "v1.0.0"])),
        ("{sha}", sha),
        ("{job}", first(&format!("/actions/runs/{run}/jobs"), "jobs")),
        ("{artifact}", first(&format!("/actions/runs/{run}/artifacts"), "artifacts")),
        ("{run}", run),
        ("{release}", release),
        ("{asset}", asset),
        ("{comment}", bed.call("POST", "/issues/7/comments", &json!({"body": "## A comment"})).json()["id"].to_string()),
        ("{issue}", bed.call("POST", "/issues", &json!({"title": "An issue", "labels": ["bug"]})).json()["number"].to_string()),
    ];
    (bed, names)
}

fn with_names(text: &str, names: &[(&'static str, String)]) -> String {
    names.iter().fold(text.to_string(), |text, (name, value)| text.replace(name, value))
}

/// The way back: what one bed calls so is another number in the next.
fn without_names(text: &str, names: &[(&'static str, String)]) -> String {
    names.iter().filter(|(_, value)| value.len() > 5).fold(text.to_string(), |text, (name, value)| text.replace(value, name))
}

/// The words as one line of a script.
fn quoted(words: &[&str]) -> String {
    words.iter().map(|word| if word.contains([' ', '\n', '$']) { format!("'{}'", word.replace('\n', " ")) } else { (*word).to_string() }).collect::<Vec<_>>().join(" ")
}

/// Runs one line in a bed of its own: how it ended, what it printed, what it asked.
fn run_line(gh: &Path, line: &Value) -> Value {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let (bed, names) = full_bed(&format!("line-{}", COUNT.fetch_add(1, Ordering::Relaxed)), line);
    let (work, home) = (bed.local.root.clone(), bed.root.join("home"));
    fs::create_dir_all(&home).unwrap();
    let asks = Arc::new(Mutex::new(Vec::new()));
    let (vault, _) = Vault::new(&Values::new(), &std::collections::BTreeMap::new(), std::collections::BTreeSet::new()).unwrap();
    let setup = Setup { rules: Rules::default().of_job(&crate::azci_json::Who::Command), vault: Arc::new(vault), own: Own::default(), provider: Some(Box::new(Heard { local: bed.local, asks: asks.clone() })), world: Box::new(Nowhere), log: None, token: "ghs_run".to_string(), straight: false, public_only: false, allow_write: None };
    let door = Door::open("lines", 600, setup).unwrap();
    let pass = door.step(1, "gh", false, false).unwrap();
    fs::write(home.join("ca.pem"), door.certificate()).unwrap();
    let words: Vec<String> = line["argv"].as_array().unwrap().iter().map(|word| with_names(word.as_str().unwrap(), &names)).collect();
    let (out, errors) = (home.join("out"), home.join("err"));
    // `gh auth login --with-token` reads the token, and refuses to when there is one in its environment
    let logs_in = words.starts_with(&["auth".to_string(), "login".to_string()]);
    fs::write(home.join("token"), "ghs_run").unwrap();
    let mut command = Command::new(gh);
    command
        .args(&words)
        .current_dir(&work)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &home)
        .env("GH_TELEMETRY", "false")
        .env("GITHUB_ACTIONS", "true")
        .env("GITHUB_REPOSITORY", "Acme/Site")
        .env("HTTPS_PROXY", format!("http://azci:{}@{}", pass.word.trim_start_matches("Bearer "), door.address()))
        .env("SSL_CERT_FILE", home.join("ca.pem"))
        .stdin(fs::File::open(if logs_in { home.join("token") } else { work.join("in.json") }).unwrap())
        .stdout(Stdio::from(fs::File::create(&out).unwrap()))
        .stderr(Stdio::from(fs::File::create(&errors).unwrap()));
    if !logs_in {
        command.env("GH_TOKEN", "ghs_run");
    }
    let mut child = command.spawn().unwrap();
    let began = Instant::now();
    let exit = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status.code();
        }
        if began.elapsed() > Duration::from_secs(20) {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    door.end(&pass);
    let text = |file: &PathBuf| fs::read(file).map(|bytes| String::from_utf8_lossy(&bytes[..bytes.len().min(3000)]).into_owned()).unwrap_or_default();
    let mut asks = asks.lock().unwrap().clone();
    for ask in &mut asks {
        for key in ["target", "body"] {
            ask[key] = json!(without_names(ask[key].as_str().unwrap_or(""), &names));
        }
    }
    json!({"id": line["id"], "exit": exit, "out": text(&out), "err": text(&errors), "asks": asks})
}

#[test]
fn the_lines_that_people_write_most_are_answered() {
    let lines: Vec<Value> = serde_json::from_str(include_str!("../testdata/gh_lines.json")).unwrap();
    assert!(lines.len() >= 30);
    for line in &lines {
        let shown = line["line"].as_str().unwrap();
        let (bed, names) = full_bed(&format!("again-{}", line["id"]), line);
        for ask in line["asks"].as_array().unwrap() {
            let text = |key: &str| with_names(ask[key].as_str().unwrap_or(""), &names);
            let url = format!("https://{}{}", text("host"), text("target"));
            let headers = [("Authorization", "token ghs_run"), ("Accept", ask["accept"].as_str().unwrap_or("*/*"))];
            let got = bed.ask(&text("method"), &url, &headers, text("body").as_bytes()).unwrap_or_else(|| panic!("{shown}: {url} is for another"));
            assert_eq!(json!(got.status), ask["status"], "{shown}: {url}: {}", got.json());
            let unknown = got.unknown.clone().unwrap_or_default();
            assert!(!unknown.starts_with("no answer") && got.json()["errors"].is_null(), "{shown}: {url}: {unknown}");
        }
    }
}

#[test]
#[cfg_attr(not(feature = "real-gh-tests"), ignore = "needs a gh and a list of lines")]
fn run_the_lines() {
    let of = |name: &str| PathBuf::from(std::env::var_os(name).unwrap_or_else(|| panic!("{name} is not set")));
    let gh = of("AZCI_TEST_GH");
    let lines: Vec<Value> = serde_json::from_slice(&fs::read(of("AZCI_TEST_GH_LINES")).unwrap()).unwrap();
    let (next, said) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| {
                while let Some(line) = lines.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let one = run_line(&gh, line);
                    said.lock().unwrap().push(one);
                }
            });
        }
    });
    fs::write(of("AZCI_TEST_GH_SAID"), json!(said.into_inner().unwrap()).to_string()).unwrap();
}

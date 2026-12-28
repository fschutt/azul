use serde_json::{json, Value};

use super::*;
use crate::{end::{Agreed, Cause, Final, Left, Standing}, github_api::tests::{bed, Bed}};

#[test]
fn a_run_is_told_with_its_jobs_and_its_artifact_comes_as_a_zip() {
    let bed = bed("runs");
    let old = bed.run("main", Final::Passed, "site");
    let new = bed.run("change", Final::Failed("step 1 make: exit 2".to_string()), "other");
    let id = old.value();
    let run = bed.get(&format!("/actions/runs/{id}"));
    assert_eq!((&run["id"], &run["status"], &run["conclusion"], &run["head_branch"], &run["event"], &run["name"]), (&json!(id), &json!("completed"), &json!("success"), &json!("main"), &json!("push"), &json!("The CI")));
    assert_eq!(bed.get(&format!("/actions/runs/{}", new.value()))["conclusion"], "failure");
    let list = bed.get("/actions/runs?branch=main&status=success");
    assert_eq!((&list["total_count"], &list["workflow_runs"][0]["id"]), (&json!(1), &json!(id)));
    assert_eq!(bed.get("/actions/workflows/ci.yml/runs?status=failure")["workflow_runs"][0]["id"], json!(new.value()));
    let jobs = bed.get(&format!("/actions/runs/{id}/jobs"));
    let job = &jobs["jobs"][0];
    assert_eq!((&job["name"], &job["conclusion"], &job["run_id"]), (&json!("build"), &json!("success"), &json!(id)));
    assert_eq!(bed.get(&format!("/actions/jobs/{}", job["id"]))["name"], "build");
    assert_eq!(bed.fetch(&format!("https://api.github.com/repos/acme/site/actions/jobs/{}/logs", job["id"]), &[]), b"the log\n");

    let artifacts = bed.get(&format!("/actions/runs/{id}/artifacts"));
    let one = &artifacts["artifacts"][0];
    assert_eq!((&artifacts["total_count"], &one["name"], &one["size_in_bytes"], &one["workflow_run"]["id"]), (&json!(1), &json!("site"), &json!(12), &json!(id)));
    assert!(one["id"].as_u64().unwrap() < 1 << 53);
    let url = one["archive_download_url"].as_str().unwrap().to_string();
    // the client of GitHub's own actions wants to be led on
    assert_eq!(bed.ask("GET", &url, &[], b"").unwrap().status, 302);
    let zip = bed.fetch(&url, &[]);
    assert!(zip.starts_with(b"PK\x03\x04") && zip.windows(7).any(|part| part == b"out.txt"));
    assert_eq!(bed.get("/actions/artifacts?name=site")["total_count"], json!(1));
    assert_eq!(bed.get(&format!("/actions/runs/{}/artifacts", new.value()))["artifacts"][0]["name"], "other");
    assert!(std::fs::read_dir(bed.local.store.root.join("ci-door")).unwrap().next().is_none(), "no zip stays behind");
    let logs = bed.fetch(&format!("https://api.github.com/repos/acme/site/actions/runs/{id}/logs"), &[]);
    assert!(logs.windows(9).any(|part| part == b"build.log"));
}

#[test]
fn a_run_that_did_not_end_with_0_is_not_told_as_green() {
    let bed = bed("not-green");
    let left = Left { number: Some(2), step: "ship".to_string(), cause: Cause::Publishes, what: "npm publish".to_string(), agreed: Agreed::No };
    let partly = bed.run("main", Final::Partly(vec![left]), "site");
    let blocked = bed.run("main", Final::Blocked("no machine has a GPU".to_string()), "site");
    // the job passed, and a file of the run did not arrive
    let passed = bed.run("main", Final::Passed, "site");
    let file = bed.local.store.root.join("ci").join(passed.to_string()).join("run.json");
    let mut summary: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    summary["missing"] = json!(["dist/app.zip"]);
    std::fs::write(&file, summary.to_string()).unwrap();
    for run in [partly, blocked, passed] {
        assert_eq!(bed.get(&format!("/actions/runs/{}", run.value()))["conclusion"], "failure");
    }
    assert_eq!(bed.get("/actions/runs?status=success")["total_count"], json!(0));
}

#[test]
fn a_run_of_another_repository_is_not_there() {
    let bed = bed("foreign-runs");
    let run = bed.run("main", Final::Passed, "site");
    let about = bed.local.store.root.join("ci").join(run.to_string()).join("about.json");
    let text = std::fs::read_to_string(&about).unwrap().replace("github.com/acme/site", "github.com/acme/secret");
    std::fs::write(&about, text).unwrap();
    for path in [format!("/actions/runs/{}", run.value()), format!("/actions/runs/{}/artifacts", run.value()), "/actions/runs/0".to_string(), "/actions/runs/x".to_string(), "/actions/artifacts/1/zip".to_string()] {
        assert_eq!(bed.call("GET", &path, &Value::Null).status, 404, "{path}");
    }
    assert_eq!(bed.get("/actions/runs")["total_count"], json!(0));
    assert_eq!(bed.get("/actions/artifacts")["total_count"], json!(0));
}

#[test]
fn a_workflow_is_started_by_its_file_its_name_or_its_number() {
    let bed = bed("dispatch");
    let workflow = bed.get("/actions/workflows/ci.yml");
    assert_eq!((&workflow["name"], &workflow["path"]), (&json!("The CI"), &json!(".github/workflows/ci.yml")));
    for one in ["ci.yml".to_string(), workflow["id"].to_string()] {
        let got = bed.call("POST", &format!("/actions/workflows/{one}/dispatches"), &json!({"ref": "main", "inputs": {"mode": "fast", "dry": true}}));
        assert_eq!(got.status, 204);
        assert_eq!(got.wrote.unwrap(), r#"the run .github/workflows/ci.yml|refs/heads/main|[("dry", "true"), ("mode", "fast")] of .github/workflows/ci.yml on refs/heads/main, started on this machine"#);
    }
    for (path, body, status) in [("none.yml", json!({"ref": "main"}), 404), ("ci.yml", json!({"ref": "none"}), 422), ("ci.yml", json!({}), 422), ("ci.yml", json!({"ref": "main", "inputs": {"a": [1]}}), 422), ("ci.yml", json!({"ref": "main", "inputs": {"typo": "x"}}), 422), ("ci.yml", json!({"ref": "main", "inputs": {"dry": "yes"}}), 422), ("ci.yml", json!({"ref": "main", "inputs": {"level": "none"}}), 422), ("..%2Fci.yml", json!({"ref": "main"}), 404)] {
        assert_eq!(bed.call("POST", &format!("/actions/workflows/{path}/dispatches"), &body).status, status, "{path} {body}");
    }
}

#[test]
fn a_run_starts_on_a_branch_of_the_origin_or_a_tag_and_on_nothing_else() {
    let mut bed = bed("dispatch-ref");
    let work = bed.local.root.clone();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git").arg("-C").arg(&work).args(["-c", "user.name=a", "-c", "user.email=a@example.com"]).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?} {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let main = git(&["rev-parse", "main"]);
    git(&["update-ref", "refs/remotes/origin/main", &main]);
    // `gh pr checkout` leaves the change of a stranger as a branch of the clone, `git fetch` as a ref of its own
    git(&["update-ref", "refs/pull/7/head", "change"]);
    let status = |bed: &crate::github_api::tests::Bed, name: &str| bed.call("POST", "/actions/workflows/ci.yml/dispatches", &json!({"ref": name})).status;
    for good in ["main", "refs/heads/main", "v1/a", "refs/tags/v1/a"] {
        assert_eq!(status(&bed, good), 204, "{good}");
    }
    let change = git(&["rev-parse", "change"]);
    for bad in ["change", "refs/heads/change", &change, &change[..10], "HEAD", "refs/pull/7/head", "refs/remotes/origin/main", "origin/main", "main~0"] {
        assert_eq!(status(&bed, bad), 422, "{bad}");
    }
    // the owner has started this run on the branch: a job of it may go on there
    bed.local.facts.set("ref", "refs/heads/change".to_string());
    assert_eq!(status(&bed, "change"), 204);
    // a file that no dispatch starts
    std::fs::write(work.join(".github/workflows/ci.yml"), "on: push\njobs: {}\n").unwrap();
    git(&["commit", "-q", "-a", "-m", "no dispatch"]);
    assert_eq!((status(&bed, "change"), status(&bed, "main")), (422, 204), "the file of the ref counts");
}

#[test]
fn a_run_that_has_ended_is_not_told_to_stop() {
    let bed = bed("cancel");
    let run = bed.run("main", Final::Passed, "site");
    let dir = bed.local.store.root.join("ci").join(run.to_string());
    // the number of a process that belongs to somebody else by now
    std::fs::write(dir.join("build.pid"), std::process::id().to_string()).unwrap();
    assert_eq!(bed.call("POST", &format!("/actions/runs/{}/cancel", run.value()), &Value::Null).status, 409);
    assert!(!dir.join("cancelled").exists());
}

#[test]
fn a_run_that_goes_on_is_not_told_as_ended() {
    let bed = bed("going");
    let run = bed.run("main", Final::Passed, "site");
    std::fs::remove_file(bed.local.store.root.join("ci").join(run.to_string()).join("run.json")).unwrap();
    let told = bed.get(&format!("/actions/runs/{}", run.value()));
    assert_eq!((&told["status"], &told["conclusion"]), (&json!("in_progress"), &Value::Null));
    assert_eq!(Standing::Blocked.answer(), ("completed", Some("failure")), "a job that could not run is not green");
    assert_eq!(Standing::Lost.answer(), ("completed", Some("failure")));
}

#[test]
fn the_artifact_of_a_pull_request_is_given_only_to_a_job_that_names_the_run() {
    let mut bed = bed("others");
    let stranger = bed.run("change", Final::Passed, "site");
    let got = bed.call("GET", "/actions/artifacts?name=site", &Value::Null);
    assert_eq!((got.json()["total_count"].clone(), got.unknown.as_deref()), (json!(0), Some(OF_OTHERS)));
    assert_eq!(bed.call("GET", "/actions/artifacts?name=else", &Value::Null).unknown.as_deref().filter(|text| *text == OF_OTHERS), None, "there is none of this name");
    let own = bed.run("main", Final::Passed, "site");
    let ids = |bed: &Bed| bed.get("/actions/artifacts")["artifacts"].as_array().unwrap().iter().map(|one| one["workflow_run"]["id"].as_u64().unwrap()).collect::<Vec<_>>();
    assert_eq!(ids(&bed), [own.value()]);
    assert_eq!(bed.get(&format!("/actions/runs/{}/artifacts", stranger.value()))["total_count"], json!(1), "the job says whose it wants");
    // the branch itself finds its own and the one of main, and a run that does not say whose it is is in no list
    bed.local.kept_for = KeptFor::Side("refs/heads/change".to_string());
    assert_eq!(ids(&bed).len(), 2);
    let about = bed.local.store.root.join("ci").join(own.to_string()).join("about.json");
    let text = std::fs::read_to_string(&about).unwrap().replace("kept_for", "kept_by");
    std::fs::write(&about, text).unwrap();
    assert_eq!(ids(&bed), [stranger.value()]);
}

use super::*;
use crate::github_api::tests::{bed, git, Bed};

fn status(bed: &Bed, method: &str, path: &str, body: Value) -> u16 {
    bed.call(method, path, &body).status
}

#[test]
fn two_branches_are_compared_as_github_does() {
    let bed = bed("compare");
    let said = bed.get("/compare/main...acme:change");
    assert_eq!((&said["status"], &said["ahead_by"], &said["behind_by"], &said["files"][0]["filename"], &said["commits"][0]["commit"]["message"]), (&json!("ahead"), &json!(1), &json!(0), &json!("b.txt"), &json!("second\n\nmore")));
    assert_eq!(said["merge_base_commit"]["sha"], said["base_commit"]["sha"]);
    assert_eq!((bed.get("/compare/change...main")["status"].clone(), bed.get("/compare/main...main")["status"].clone()), (json!("behind"), json!("identical")));
    assert_eq!((status(&bed, "GET", "/compare/main...none", Value::Null), status(&bed, "GET", "/compare/main...other:change", Value::Null), status(&bed, "GET", "/compare/main", Value::Null)), (404, 501, 404));
}

#[test]
fn the_history_and_the_objects_of_the_clone_are_told() {
    let bed = bed("history");
    let subjects = |path: &str| bed.get(path).as_array().unwrap().iter().map(|one| one["commit"]["message"].as_str().unwrap().lines().next().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!((subjects("/commits?sha=change"), subjects("/commits"), subjects("/commits?sha=change&path=b.txt"), subjects("/commits?sha=change&since=2099-01-01")), (vec!["second".to_string(), "first".to_string()], vec!["first".to_string()], vec!["second".to_string()], vec![]));
    assert_eq!(subjects("/pulls/7/commits"), ["second"]);
    assert_eq!((status(&bed, "GET", "/commits?author=ada", Value::Null), status(&bed, "GET", "/commits?since=--output%3Dx", Value::Null)), (501, 422));
    // a day without a time begins at its beginning
    let first: u64 = git(&bed.local.root, &["show", "-s", "--format=%ct", "main"]).parse().unwrap();
    let day = &crate::clock::iso_time(first * 1000)[..10];
    assert_eq!(subjects(&format!("/commits?sha=change&since={day}")).len(), 2);
    let sha = bed.local.facts.field("sha").unwrap().to_string();
    assert_eq!(bed.get(&format!("/commits/{sha}/pulls"))[0]["number"], 7);
    assert_eq!(bed.get("/commits/main/pulls"), json!([]));
    assert_eq!(bed.get(&format!("/git/commits/{sha}"))["message"], "second\n\nmore");
    git(&bed.local.root, &["tag", "-a", "v2", "-m", "Two"]);
    let tag = bed.get("/git/ref/tags/v2");
    assert_eq!(tag["object"]["type"], "tag");
    let object = bed.get(&format!("/git/tags/{}", tag["object"]["sha"].as_str().unwrap()));
    assert_eq!((&object["tag"], &object["message"], &object["object"]["sha"]), (&json!("v2"), &json!("Two"), &json!(sha)));
    assert_eq!((bed.get("/git/matching-refs/tags/v").as_array().unwrap().len(), status(&bed, "GET", "/git/ref/main", Value::Null), status(&bed, "GET", "/git/tags/v2", Value::Null)), (2, 404, 404));
}

#[test]
fn a_ref_that_a_job_makes_is_a_line_here_and_the_clone_stays_as_it_is() {
    let bed = bed("refs");
    let (main, change) = (git(&bed.local.root, &["rev-parse", "main"]), git(&bed.local.root, &["rev-parse", "change"]));
    let made = bed.call("POST", "/git/refs", &json!({"ref": "refs/heads/made", "sha": change}));
    assert!(made.status == 201 && made.wrote.unwrap().contains("nothing was pushed"));
    assert_eq!((bed.get("/git/ref/heads/made")["object"]["sha"].clone(), bed.get("/commits/made")["sha"].clone(), bed.get("/branches").as_array().unwrap().len()), (json!(change), json!(change), 3));
    assert_eq!(status(&bed, "POST", "/pulls", json!({"title": "t", "head": "made", "base": "main"})), 201);
    assert!(!git(&bed.local.root, &["branch", "--list"]).contains("made"));
    for (method, path, body, says) in [
        ("POST", "/git/refs", json!({"ref": "refs/heads/made", "sha": change}), 422),
        ("POST", "/git/refs", json!({"ref": "refs/heads/x", "sha": "1".repeat(40)}), 422),
        ("POST", "/git/refs", json!({"ref": "refs/heads/../x", "sha": change}), 422),
        ("POST", "/git/refs", json!({"ref": "refs/pull/1/head", "sha": change}), 422),
        ("POST", "/git/refs", json!({"ref": format!("refs/heads/{main}"), "sha": change}), 422),
        ("PATCH", "/git/refs/heads/change", json!({"sha": main}), 422),
        ("PATCH", "/git/refs/heads/none", json!({"sha": main}), 422),
        ("PATCH", "/git/refs/heads/change", json!({"sha": main, "force": true}), 200),
        ("DELETE", "/git/refs/heads/made", Value::Null, 204),
        ("DELETE", "/git/refs/heads/made", Value::Null, 422),
        ("DELETE", "/git/refs/tags/v1/a", Value::Null, 204),
    ] {
        assert_eq!(status(&bed, method, path, body.clone()), says, "{method} {path} {body}");
    }
    assert_eq!((bed.get("/git/ref/heads/change")["object"]["sha"].clone(), bed.get("/tags")), (json!(main), json!([])));
    // a run starts on what the clone has, and says so
    let started = bed.call("POST", "/actions/workflows/ci.yml/dispatches", &json!({"ref": "change"}));
    assert!(started.status == 501 && started.unknown.unwrap().contains("moved here") && started.wrote.is_none());
    // a push has moved the branch since: what the job wrote is old
    git(&bed.local.root, &["commit", "-q", "--allow-empty", "-m", "third"]);
    let now = git(&bed.local.root, &["rev-parse", "change"]);
    assert_eq!((bed.get("/git/ref/heads/change")["object"]["sha"].clone(), bed.get("/commits/change")["sha"].clone()), (json!(now), json!(now)));
}

#[test]
fn a_ref_of_a_name_that_only_this_clone_has_is_read_again() {
    let bed = bed("refs-far");
    let (main, change) = (git(&bed.local.root, &["rev-parse", "main"]), git(&bed.local.root, &["rev-parse", "change"]));
    git(&bed.local.root, &["update-ref", "refs/remotes/origin/main", "main"]);
    assert_eq!(status(&bed, "GET", "/git/ref/heads/change", Value::Null), 404, "it was never pushed");
    assert_eq!(status(&bed, "POST", "/git/refs", json!({"ref": "refs/heads/change", "sha": main})), 201);
    assert_eq!(bed.get("/git/ref/heads/change")["object"]["sha"], json!(main));
    // it was pushed since
    git(&bed.local.root, &["update-ref", "refs/remotes/origin/change", "change"]);
    assert_eq!((bed.get("/git/ref/heads/change")["object"]["sha"].clone(), bed.local.branch("change")), (json!(change.clone()), Some((change, true))));
}

/// The clone of the person holds branches that nobody else has seen. A job that knows or guesses a name, or tries the first letters of ids one after the
/// other, gets the answer of GitHub: it is not there.
#[test]
fn a_job_is_told_of_no_branch_that_the_person_never_published() {
    let bed = bed("unpublished");
    let work = bed.local.root.clone();
    let run = git(&work, &["rev-parse", "change"]);
    git(&work, &["update-ref", "refs/remotes/origin/main", "main"]);
    git(&work, &["checkout", "-q", "-b", "offer", "main"]);
    std::fs::write(work.join("offer.txt"), "the price for acme").unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "an offer"]);
    let offer = git(&work, &["rev-parse", "offer"]);
    let paths = ["offer", "refs/heads/offer", &offer, &offer[..7]].map(|name| [format!("/commits/{name}"), format!("/contents/offer.txt?ref={name}"), format!("/compare/main...{name}")]).concat();
    let answers = |bed: &Bed| paths.iter().map(|path| status(bed, "GET", path, Value::Null)).collect::<Vec<_>>();
    assert!(answers(&bed).iter().all(|status| *status == 404), "{:?}", paths.iter().zip(answers(&bed)).collect::<Vec<_>>());
    assert_eq!(status(&bed, "GET", &format!("/git/commits/{offer}"), Value::Null), 404);
    // no name for it can be made here either
    assert_eq!(status(&bed, "POST", "/git/refs", json!({"ref": "refs/heads/mine", "sha": offer})), 422);
    // the commit of the run and the history of the origin are told, by name and by id
    assert_eq!(["change", "main", &run, &run[..7]].map(|name| status(&bed, "GET", &format!("/commits/{name}"), Value::Null)), [200; 4]);
    // it was published since
    git(&work, &["update-ref", "refs/remotes/origin/offer", "offer"]);
    assert_eq!((status(&bed, "GET", "/commits/offer", Value::Null), status(&bed, "GET", &format!("/commits/{offer}"), Value::Null)), (200, 200));
}

/// A tag that the person made for themselves shows its files as a branch does, by the API and to a git of the job.
#[test]
fn a_job_is_told_of_no_tag_beside_the_branches_of_the_origin() {
    let bed = bed("private-tag");
    let work = bed.local.root.clone();
    git(&work, &["update-ref", "refs/remotes/origin/main", "main"]);
    git(&work, &["checkout", "-q", "-b", "offer", "main"]);
    std::fs::write(work.join("offer.txt"), "the price for acme").unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "an offer"]);
    git(&work, &["tag", "draft"]);
    git(&work, &["tag", "-a", "-m", "for acme", "signed"]);
    let object = git(&work, &["rev-parse", "refs/tags/signed"]);
    let main = git(&work, &["rev-parse", "main"]);
    git(&work, &["checkout", "-q", "main"]);
    git(&work, &["branch", "-q", "-D", "offer"]);
    let paths = ["draft", "refs/tags/draft", "signed"].map(|name| [format!("/commits/{name}"), format!("/contents/offer.txt?ref={name}"), format!("/compare/main...{name}")]).concat();
    let paths: Vec<String> = paths.into_iter().chain(["/git/ref/tags/draft".to_string(), "/git/ref/tags/signed".to_string(), format!("/git/tags/{object}")]).collect();
    let answers = || paths.iter().map(|path| status(&bed, "GET", path, Value::Null)).collect::<Vec<_>>();
    assert!(answers().iter().all(|status| *status == 404), "{:?}", paths.iter().zip(answers()).collect::<Vec<_>>());
    // the lists, and the refs that a git of the job is shown
    let names = || bed.get("/tags").as_array().unwrap().iter().map(|one| one["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(names(), ["v1/a"]);
    assert_eq!(bed.local.objects("tags").into_iter().map(|(name, ..)| name).collect::<Vec<_>>(), ["v1/a"]);
    // a tag of the history of the origin is told as before
    assert_eq!((status(&bed, "GET", "/commits/v1/a", Value::Null), status(&bed, "GET", "/git/ref/tags/v1/a", Value::Null)), (200, 200));
    // the name is free for the job, and means what the job made of it
    assert_eq!(status(&bed, "POST", "/git/refs", json!({"ref": "refs/tags/draft", "sha": main})), 201);
    assert_eq!((bed.get("/git/ref/tags/draft")["object"]["sha"].as_str(), names().contains(&"draft".to_string())), (Some(main.as_str()), true));
    // it was published since
    git(&work, &["update-ref", "refs/remotes/origin/offer", "signed^{commit}"]);
    assert_eq!((status(&bed, "GET", "/commits/signed", Value::Null), status(&bed, "GET", &format!("/git/tags/{object}"), Value::Null)), (200, 200));
}

#[test]
fn a_commit_is_told_whatever_is_in_its_names() {
    let bed = bed("odd-commit");
    git(&bed.local.root, &["-c", "user.name=a\u{1e}b", "commit", "-q", "--allow-empty", "-m", "third\u{1e}x\n\n\u{1e}\n"]);
    let said = bed.get("/compare/main...change");
    assert_eq!((said["ahead_by"].clone(), said["commits"].as_array().unwrap().len(), said["commits"][1]["commit"]["message"].as_str().unwrap().lines().next()), (json!(2), 2, Some("third\u{1e}x")));
}

#[test]
fn the_patches_of_a_large_change_are_left_out_with_a_word() {
    let bed = bed("large-patch");
    std::fs::write(bed.local.root.join("large.txt"), "0123456789abcdef\n".repeat(400_000)).unwrap();
    std::fs::write(bed.local.root.join("d e \u{e4}.txt"), "x\n").unwrap();
    git(&bed.local.root, &["add", "d e \u{e4}.txt"]);
    git(&bed.local.root, &["commit", "-q", "-m", "small"]);
    let files = bed.get("/compare/main...change")["files"].clone();
    assert!(files.as_array().unwrap().iter().any(|one| one["filename"] == "d e \u{e4}.txt" && one["patch"] == "@@ -0,0 +1 @@\n+x"), "{files}");
    git(&bed.local.root, &["add", "large.txt"]);
    git(&bed.local.root, &["commit", "-q", "-m", "large"]);
    let got = bed.call("GET", "/compare/main...change", &Value::Null);
    assert!(got.unknown.unwrap().contains("patches of so large a change") && got.body.len() < 100_000);
}

#[test]
fn labels_reactions_checks_and_statuses_are_read_as_they_were_written() {
    let bed = bed("small");
    let made = bed.call("POST", "/labels", &json!({"name": "size/XS", "color": "#7ee081", "description": "small"}));
    assert_eq!((made.status, made.json()["color"].clone()), (201, json!("7ee081")));
    let again = bed.call("POST", "/labels", &json!({"name": "Size/xs"}));
    assert_eq!((again.status, again.json()["errors"][0]["code"].clone()), (422, json!("already_exists")));
    assert_eq!(bed.call("PATCH", "/labels/size%2FXS", &json!({"new_name": "small"})).json()["description"], "small");
    let names = || bed.get("/labels").as_array().unwrap().iter().map(|one| one["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(names(), ["old", "small"]);
    assert_eq!((status(&bed, "DELETE", "/labels/old", Value::Null), names().len(), status(&bed, "DELETE", "/labels/old", Value::Null)), (204, 1, 404));

    let eyes = json!({"content": "eyes"});
    assert_eq!((status(&bed, "POST", "/issues/comments/5/reactions", eyes.clone()), status(&bed, "POST", "/issues/comments/5/reactions", eyes), status(&bed, "POST", "/issues/7/reactions", json!({"content": "shrug"}))), (201, 200, 422));
    let one = bed.get("/issues/comments/5/reactions")[0]["id"].to_string();
    assert_eq!((status(&bed, "DELETE", &format!("/issues/comments/5/reactions/{one}"), Value::Null), bed.get("/issues/comments/5/reactions")), (204, json!([])));

    let sha = bed.local.facts.field("sha").unwrap().to_string();
    let check = bed.call("POST", "/check-runs", &json!({"name": "lint", "head_sha": sha})).json();
    assert_eq!(check["status"], "queued");
    assert_eq!(bed.call("PATCH", &format!("/check-runs/{}", check["id"]), &json!({"conclusion": "success"})).json()["status"], "completed");
    assert_eq!((bed.get("/commits/change/check-runs?check_name=lint")["check_runs"][0]["conclusion"].clone(), bed.get("/commits/change/check-runs?check_name=x")["total_count"].clone()), (json!("success"), json!(0)));
    assert_eq!(bed.get("/commits/change/status")["state"], "pending");
    for state in ["failure", "success"] {
        bed.call("POST", &format!("/statuses/{sha}"), &json!({"state": state, "context": "x"}));
    }
    assert_eq!((bed.get("/commits/change/status")["state"].clone(), bed.get("/commits/change/status")["total_count"].clone()), (json!("success"), json!(1)), "the newest of a context counts");
}

#[test]
fn a_review_is_written_and_taken_back_and_people_are_kept() {
    let mut bed = bed("review");
    let one = bed.call("POST", "/pulls/7/reviews", &json!({"event": "REQUEST_CHANGES", "body": "no"})).json();
    assert_eq!(bed.get("/pulls/7/reviews")[0]["state"], "CHANGES_REQUESTED");
    assert_eq!(bed.call("PUT", &format!("/pulls/7/reviews/{}/dismissals", one["id"]), &json!({"message": "x"})).json()["state"], "DISMISSED");
    assert_eq!((status(&bed, "POST", "/pulls/7/reviews", json!({"event": "COMMENT"})), status(&bed, "POST", "/pulls/7/reviews", json!({"event": "MERGE"}))), (422, 422));
    bed.call("POST", "/issues/7/assignees", &json!({"assignees": ["ada", "bob"]}));
    assert_eq!(bed.call("DELETE", "/issues/7/assignees", &json!({"assignees": ["bob"]})).json()["assignees"], json!([{"login": "ada"}]));
    bed.call("POST", "/pulls/7/requested_reviewers", &json!({"reviewers": ["eve"]}));
    assert_eq!(bed.get("/pulls/7/requested_reviewers")["users"], json!([{"login": "eve"}]));
    // who may write is known of whoever pushed, and of nobody else
    assert_eq!(status(&bed, "GET", "/collaborators/ada/permission", Value::Null), 501);
    bed.local.facts.set("actor", "Ada".to_string());
    bed.local.facts.set("event_name", "push".to_string());
    assert_eq!((bed.get("/collaborators/ada/permission")["permission"].clone(), status(&bed, "GET", "/collaborators/bob/permission", Value::Null)), (json!("write"), 501));
    bed.local.pull = true;
    assert_eq!((status(&bed, "GET", "/collaborators/ada/permission", Value::Null), status(&bed, "POST", "/pulls/7/reviews", json!({"event": "APPROVE"})), status(&bed, "POST", "/issues/7/reactions", json!({"content": "eyes"}))), (501, 403, 201));
}

#[test]
fn an_artifact_that_a_job_deletes_is_told_no_more_and_its_files_stay() {
    let bed = bed("artifact-gone");
    let code = bed.run("change", crate::end::Final::Passed, "dist");
    let list = || bed.get(&format!("/actions/runs/{}/artifacts", code.value()));
    let id = list()["artifacts"][0]["id"].to_string();
    assert_eq!(status(&bed, "DELETE", &format!("/actions/artifacts/{id}"), Value::Null), 204);
    assert_eq!((list()["total_count"].clone(), status(&bed, "DELETE", &format!("/actions/artifacts/{id}"), Value::Null)), (json!(0), 404));
    assert!(crate::ci_run::art_of(&bed.local.store.root.join("ci").join(code.to_string()), "build").join("dist/out.txt").exists());
    assert_eq!((bed.get("/actions/caches")["total_count"].clone(), status(&bed, "DELETE", "/actions/caches?key=x", Value::Null), status(&bed, "POST", "/actions/runs/1/rerun", Value::Null)), (json!(0), 404, 501));
}

#[test]
fn notes_of_a_release_are_its_commits() {
    let bed = bed("notes");
    git(&bed.local.root, &["tag", "v2", "change"]);
    let notes = bed.call("POST", "/releases/generate-notes", &json!({"tag_name": "v2"})).json();
    let text = notes["body"].as_str().unwrap();
    assert!(text.starts_with("## What's Changed\n* second by Ada in https://github.com/Acme/Site/commit/") && text.ends_with("/compare/v1/a...v2") && !text.contains("first"), "{text}");
    // since a tag that a job has made here
    bed.call("POST", "/git/refs", &json!({"ref": "refs/tags/v1.5", "sha": git(&bed.local.root, &["rev-parse", "main"])}));
    assert!(bed.call("POST", "/releases/generate-notes", &json!({"tag_name": "v2", "previous_tag_name": "v1.5"})).json()["body"].as_str().unwrap().contains("second"));
    let made = bed.call("POST", "/releases", &json!({"tag_name": "v2", "body": "Own.", "generate_release_notes": true}));
    assert!(made.status == 201 && made.unknown.is_some() && made.json()["body"].as_str().unwrap().starts_with("Own.\n\n## What's Changed"));
}

#[test]
fn what_github_says_without_a_repository() {
    let bed = bed("beside");
    let ask = |path: &str| bed.ask("GET", &format!("https://api.github.com/{path}"), &[("Authorization", "token ghs_run")], b"");
    assert_eq!((ask("users/github-actions[bot]").unwrap().json()["id"].clone(), ask("").unwrap().status), (json!(41_898_282), 200));
    assert!(ask("users/ada").is_none() && ask("orgs/acme/packages").is_none(), "the network of the job decides");
}

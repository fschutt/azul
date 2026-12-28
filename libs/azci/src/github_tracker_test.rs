use serde_json::{json, Value};

use super::*;
use crate::github_api::tests::{bed, git, Bed, Got};

fn graphql(bed: &Bed, query: &str, variables: Value) -> (Value, Got) {
    let got = bed.ask("POST", "https://api.github.com/graphql", &[("Authorization", "token ghs_run")], json!({"query": query, "variables": variables}).to_string().as_bytes()).unwrap();
    assert_eq!(got.status, 200);
    (got.json(), got)
}

/// The bed with a branch that has no pull request.
fn bed_with_next(name: &str) -> Bed {
    let bed = bed(name);
    git(&bed.local.root, &["branch", "next", "change"]);
    bed
}

#[test]
fn a_pull_request_that_a_job_makes_is_found_again_by_every_way_to_ask() {
    let bed = bed_with_next("make-pull");
    let made = bed.call("POST", "/pulls", &json!({"title": "Update", "head": "acme:next", "base": "main", "body": "text"}));
    assert_eq!((made.status, made.wrote.as_deref()), (201, Some("the pull request #1000001 \"Update\", kept on this machine: nothing was pushed")));
    assert!(made.unknown.unwrap().contains("lets a workflow make pull requests"));
    assert_eq!(bed.get("/pulls/1000001")["head"]["ref"], "next");
    let numbers = |path: &str| bed.get(path).as_array().unwrap().iter().map(|one| one["number"].as_u64().unwrap()).collect::<Vec<_>>();
    assert_eq!(numbers("/pulls?state=open"), [1_000_001, 7], "with the one of the event");
    assert_eq!((numbers("/pulls?head=acme:next"), numbers("/pulls?head=other:next"), numbers("/pulls?direction=asc")), (vec![1_000_001], vec![], vec![7, 1_000_001]));
    // a pull request is an issue too
    assert!(bed.get("/issues")[0]["pull_request"]["url"].as_str().unwrap().ends_with("/pulls/1000001"));
    git(&bed.local.root, &["branch", "same", "main"]);
    for (body, why) in [
        (json!({"title": "Again", "head": "next", "base": "main"}), "already exists for next"),
        (json!({"title": "Again", "head": "change", "base": "main"}), "already exists for change"),
        (json!({"head": "next", "base": "main"}), "title is missing"),
        (json!({"title": "x", "head": "none", "base": "main"}), "no branch"),
        (json!({"title": "x", "head": "v1/a", "base": "main"}), "no branch"),
        (json!({"title": "x", "head": "HEAD", "base": "main"}), "no branch"),
        (json!({"title": "x", "head": "--upload-pack=x", "base": "main"}), "no branch"),
        (json!({"title": "x", "head": "same", "base": "main"}), "No commits between main and same"),
    ] {
        let got = bed.call("POST", "/pulls", &body);
        assert!(got.status == 422 && got.wrote.is_none() && got.json()["message"].as_str().unwrap().contains(why), "{body}: {}", got.json());
    }
    assert_eq!(bed.call("POST", "/pulls", &json!({"title": "x", "head": "other:next", "base": "main"})).status, 501, "a fork");
    // as gh pr list and gh pr view ask
    let (said, got) = graphql(&bed, "query($owner: String!, $repo: String!, $head: String, $states: [PullRequestState!]) { repository(owner: $owner, name: $repo) { pullRequests(states: $states, headRefName: $head, first: 1, orderBy: {field: CREATED_AT, direction: DESC}) { totalCount nodes { number title state isDraft additions changedFiles files(first: 5) { nodes { path additions } } } } } }", json!({"owner": "acme", "repo": "site", "head": "next", "states": ["OPEN"]}));
    assert_eq!(said["data"]["repository"]["pullRequests"], json!({"totalCount": 1, "nodes": [{"number": 1_000_001, "title": "Update", "state": "OPEN", "isDraft": false, "additions": 2, "changedFiles": 1, "files": {"nodes": [{"path": "b.txt", "additions": 2}]}}]}));
    assert!(got.unknown.unwrap().contains("pull requests"));
    assert_eq!(bed.call("PATCH", "/pulls/1000001", &json!({"base": "none"})).status, 422);
    assert_eq!(bed.call("PATCH", "/pulls/1000001", &json!({"state": "closed", "title": "Done"})).json()["title"], "Done");
    assert_eq!(numbers("/pulls"), [7]);
    let got = bed.call("PATCH", "/pulls/99", &json!({"state": "closed"}));
    assert!(got.status == 501 && got.wrote.is_none() && got.json()["message"].as_str().unwrap().contains("nothing was done"));
}

#[test]
fn what_a_job_changes_about_the_pull_request_of_the_event_counts_until_something_happens_at_github() {
    let mut bed = bed("overlay");
    let got = bed.call("PATCH", "/pulls/7", &json!({"state": "closed", "title": "Done"}));
    assert_eq!((got.status, got.wrote.as_deref(), got.json()["title"].clone()), (200, Some("the pull request #7, changed on this machine"), json!("Done")));
    let (said, _) = graphql(&bed, "{ repository(owner: \"acme\", name: \"site\") { pullRequest(number: 7) { title state headRefName } } }", Value::Null);
    assert_eq!(said["data"]["repository"]["pullRequest"], json!({"title": "Done", "state": "CLOSED", "headRefName": "change"}));
    assert_eq!((bed.get("/pulls/7")["state"].clone(), bed.get("/pulls").as_array().unwrap().len(), bed.local.facts.event.as_ref().unwrap()["pull_request"]["title"].clone()), (json!("closed"), 0, json!("A change")));
    graphql(&bed, "mutation { updatePullRequest(input: {pullRequestId: \"PR_7\", body: \"new\"}) { pullRequest { body } } }", Value::Null);
    assert_eq!((bed.get("/pulls/7")["title"].clone(), bed.get("/pulls/7")["body"].clone()), (json!("Done"), json!("new")), "one change after the other");
    bed.call("POST", "/issues/7/labels", &json!({"labels": ["ci-ok"]}));
    bed.call("POST", "/issues/7/assignees", &json!({"assignees": ["ada"]}));
    assert_eq!(bed.get("/pulls/7")["labels"], json!([{"name": "ci-ok"}, {"name": "old"}]));
    // somebody has given it a label at GitHub since
    let pull = &mut bed.local.facts.event.as_mut().unwrap()["pull_request"];
    (pull["updated_at"], pull["labels"], pull["assignees"]) = (json!("2026-12-22T10:00:00Z"), json!([{"name": "breaking"}]), json!([{"login": "bob"}]));
    assert_eq!((bed.get("/pulls/7")["title"].clone(), bed.get("/pulls").as_array().unwrap().len()), (json!("A change"), 1));
    assert_eq!((bed.get("/pulls/7")["labels"].clone(), bed.get("/issues/7/labels")[0]["name"].clone(), bed.get("/pulls/7")["assignees"].clone()), (json!([{"name": "breaking"}]), json!("breaking"), json!([{"login": "bob"}])));
    let (said, _) = graphql(&bed, "{ repository(owner: \"acme\", name: \"site\") { pullRequest(number: 7) { assignees(first: 9) { nodes { login } } labels(first: 9) { nodes { name } } } } }", Value::Null);
    assert_eq!(said["data"]["repository"]["pullRequest"], json!({"assignees": {"nodes": [{"login": "bob"}]}, "labels": {"nodes": [{"name": "breaking"}]}}));
    // the next change begins with what is there now
    assert_eq!(bed.call("POST", "/issues/7/assignees", &json!({"assignees": ["eve"]})).json()["assignees"], json!([{"login": "bob"}, {"login": "eve"}]));
}

#[test]
fn reviews_people_a_lock_and_the_wish_to_merge_are_read_again() {
    let bed = bed("people");
    let pull = |fields: &str| graphql(&bed, &format!("{{ repository(owner: \"acme\", name: \"site\") {{ pullRequest(number: 7) {{ {fields} }} }} }}"), Value::Null).0["data"]["repository"]["pullRequest"].clone();
    let change = |name: &str, more: &str| graphql(&bed, &format!("mutation {{ {name}(input: {{{more}}}) {{ __typename }} }}"), Value::Null);
    let (_, got) = change("addPullRequestReview", "pullRequestId: \"PR_7\", event: APPROVE, body: \"fine\"");
    assert!(got.wrote.unwrap().contains("a review of #7, APPROVED") && got.unknown.unwrap().contains("approve pull requests"));
    assert_eq!(pull("reviews(first: 5) { nodes { state body author { login } } }")["reviews"]["nodes"], json!([{"state": "APPROVED", "body": "fine", "author": {"login": "github-actions"}}]));
    change("replaceActorsForAssignable", "assignableId: \"PR_7\", actorLogins: [\"ada\", \"bob\"]");
    change("requestReviewsByLogin", "pullRequestId: \"PR_7\", userLogins: [\"eve\"], botLogins: [], teamSlugs: [], union: true");
    let (said, _) = graphql(&bed, "mutation LockLockable($input:LockLockableInput!){lockLockable(input: $input){lockedRecord{locked}}}", json!({"input": {"lockableId": "PR_7", "lockReason": "SPAM"}}));
    assert_eq!(said["data"]["lockLockable"]["lockedRecord"]["locked"], true);
    assert!(change("enablePullRequestAutoMerge", "pullRequestId: \"PR_7\", mergeMethod: SQUASH").1.wrote.unwrap().contains("nothing is merged"));
    assert_eq!(pull("locked activeLockReason assignees(first: 9) { nodes { login } } reviewRequests(first: 9) { nodes { requestedReviewer { __typename ... on User { login } } } } autoMergeRequest { mergeMethod enabledBy { login } }"), json!({
        "locked": true, "activeLockReason": "SPAM", "assignees": {"nodes": [{"login": "ada"}, {"login": "bob"}]}, "reviewRequests": {"nodes": [{"requestedReviewer": {"__typename": "User", "login": "eve"}}]},
        "autoMergeRequest": {"mergeMethod": "SQUASH", "enabledBy": {"login": "github-actions"}},
    }));
    assert_eq!(bed.get("/pulls/7")["assignees"], json!([{"login": "ada"}, {"login": "bob"}]));
    change("disablePullRequestAutoMerge", "pullRequestId: \"PR_7\"");
    assert_eq!(pull("autoMergeRequest { mergeMethod }"), json!({"autoMergeRequest": null}));
    let (said, got) = change("mergePullRequest", "pullRequestId: \"PR_7\"");
    assert!(said["errors"][0]["message"].as_str().unwrap().contains("azci moves no branch") && got.wrote.is_none());
}

#[test]
fn the_checks_of_a_pull_request_are_the_jobs_of_this_machine_and_what_was_written() {
    let bed = bed("rollup");
    let sha = bed.local.facts.field("sha").unwrap().to_string();
    let ask = || graphql(&bed, "{ repository(owner: \"acme\", name: \"site\") { pullRequest(number: 7) { statusCheckRollup: commits(last: 1) { nodes { commit { statusCheckRollup { contexts(first: 100) { nodes { __typename ... on CheckRun { name status conclusion } ... on StatusContext { context state } } } } } } } } } }", Value::Null).0["data"]["repository"]["pullRequest"]["statusCheckRollup"]["nodes"][0]["commit"]["statusCheckRollup"].clone();
    assert_eq!(ask(), Value::Null);
    bed.call("POST", &format!("/statuses/{sha}"), &json!({"state": "success", "context": "lint"}));
    bed.call("POST", "/check-runs", &json!({"name": "size", "head_sha": sha, "conclusion": "failure"}));
    assert_eq!(ask()["contexts"]["nodes"], json!([{"__typename": "CheckRun", "name": "size", "status": "COMPLETED", "conclusion": "FAILURE"}, {"__typename": "StatusContext", "context": "lint", "state": "SUCCESS"}]));
}

#[test]
fn a_search_finds_what_this_machine_knows() {
    let bed = bed("search");
    bed.call("POST", "/issues", &json!({"title": "Release branch not green: main", "labels": ["release-freeze"]}));
    let find = |query: &str| {
        let (said, _) = graphql(&bed, "query($q: String!, $limit: Int!) { search(query: $q, type: ISSUE, last: $limit) { issueCount nodes { ... on Issue { number } ... on PullRequest { number } } } }", json!({"q": query, "limit": 30}));
        if said["data"].is_null() { said["errors"][0]["message"].clone() } else { said["data"]["search"]["nodes"].clone() }
    };
    let one = json!([{"number": 1_000_001}]);
    assert_eq!(find("( in:title \"not green\" ) repo:acme/site state:open type:issue"), one);
    assert_eq!(find("label:release-freeze repo:acme/site"), one);
    assert_eq!(find("( head:chan ) base:main repo:acme/site state:open type:pr"), json!([{"number": 7}]));
    assert_eq!(find("repo:acme/site sort:created-asc"), json!([{"number": 7}, {"number": 1_000_001}]));
    assert!(find("repo:other/thing is:pr").as_str().unwrap().contains("another repository"));
    assert!(find("repo:acme/site review-requested:ada").as_str().unwrap().contains("review-requested:ada of a search is not known"));
    let rest = bed.ask("GET", "https://api.github.com/search/issues?q=repo%3Aacme%2Fsite+is%3Aissue", &[("Authorization", "token ghs_run")], b"").unwrap();
    assert_eq!((rest.json()["total_count"].clone(), rest.json()["items"][0]["number"].clone()), (json!(1), json!(1_000_001)));
}

#[test]
fn what_is_given_and_not_kept_is_told() {
    let bed = bed("not-kept");
    let made = bed.call("POST", "/issues", &json!({"title": "x", "labels": ["bug", {"name": "web"}], "assignees": ["ada"], "milestone": null, "milestone_id": 1}));
    assert_eq!((made.status, made.json()["labels"].clone(), made.unknown.as_deref()), (201, json!([{"name": "bug"}, {"name": "web"}]), Some("milestone_id is not kept here")));
    let (said, got) = graphql(&bed, "mutation($input: UpdateIssueInput!) { updateIssue(input: $input) { __typename issue { labels(first: 9) { nodes { name } } } } }", json!({"input": {"id": "I_1000001", "labelIds": ["L_web"], "milestoneId": "M_1"}}));
    assert_eq!(said["data"]["updateIssue"], json!({"__typename": "UpdateIssuePayload", "issue": {"labels": {"nodes": [{"name": "web"}]}}}));
    assert!(got.wrote.is_some() && got.unknown.unwrap().contains("milestoneId is not kept here"));
    assert_eq!((bed.get("/issues?labels=web").as_array().unwrap().len(), bed.get("/issues?labels=bug").as_array().unwrap().len()), (1, 0));
    assert_eq!(bed.call("GET", "/issues?assignee=ada", &Value::Null).status, 501, "a filter that is not known gives nothing");
    let list = |filter: &str| graphql(&bed, &format!("{{ repository(owner: \"acme\", name: \"site\") {{ issues(first: 9, {filter}) {{ totalCount }} }} }}"), Value::Null).0;
    assert_eq!(list("labels: [\"bug\"]")["data"]["repository"]["issues"]["totalCount"], 0);
    assert_eq!(list("filterBy: {createdBy: \"ada\"}")["data"]["repository"]["issues"]["totalCount"], 0);
    assert!(list("filterBy: {mentioned: \"ada\"}")["errors"][0]["message"].as_str().unwrap().contains("filterBy.mentioned"));
}

#[test]
fn a_diff_is_a_diff_and_never_an_empty_one() {
    let mut bed = bed("pull-diff");
    let ask = |bed: &Bed, path: &str, form: &str| bed.ask("GET", &format!("https://api.github.com/repos/acme/site{path}"), &[("Authorization", "token ghs_run"), ("Accept", form)], b"").unwrap();
    let diff = String::from_utf8(ask(&bed, "/pulls/7", "application/vnd.github.v3.diff").body).unwrap();
    assert!(diff.starts_with("diff --git a/b.txt b/b.txt") && diff.contains("+three"), "{diff}");
    assert!(String::from_utf8(ask(&bed, "/pulls/7", "application/vnd.github.patch").body).unwrap().contains("Subject: [PATCH] second"));
    assert_eq!((ask(&bed, "/pulls/99", "application/vnd.github.diff").status, ask(&bed, "/commits/main", "application/vnd.github.diff").status), (404, 501));
    // the commits of a fork that nobody has fetched
    bed.local.facts.event.as_mut().unwrap()["pull_request"]["head"]["sha"] = json!("1".repeat(40));
    let got = ask(&bed, "/pulls/7", "application/vnd.github.v3.diff");
    assert!(got.status == 501 && got.unknown.is_some());
    let of = |fields: &str| graphql(&bed, &format!("{{ repository(owner: \"acme\", name: \"site\") {{ pullRequest(number: 7) {{ {fields} }} }} }}"), Value::Null);
    for fields in ["files(first: 1) { nodes { path } }", "commits(first: 1) { nodes { commit { oid } } }"] {
        let (said, got) = of(fields);
        assert!(said["data"].is_null() && got.unknown.is_some(), "{said}");
    }
    let (said, got) = of("title additions commits { totalCount }");
    assert_eq!(said["data"]["repository"]["pullRequest"], json!({"title": "A change", "additions": null, "commits": {"totalCount": null}}));
    assert!(got.unknown.unwrap().contains("not in this clone"));
}

#[test]
fn one_run_does_not_fill_the_tracker_and_the_oldest_go() {
    let mut bed = bed("tracker-full");
    for at in 0..MOST_OF_A_RUN {
        assert_eq!(bed.call("POST", "/issues", &json!({"title": format!("{at}")})).status, 201);
    }
    assert_eq!(bed.call("POST", "/issues", &json!({"title": "more"})).status, 403);
    bed.local.facts.set("run_id", "2".to_string());
    assert_eq!(bed.call("POST", "/issues", &json!({"title": "next run"})).json()["number"], FIRST + MOST_OF_A_RUN as u64);
    let mut list: Vec<Value> = (0..4).map(|at| json!({"at": at})).collect();
    make_room(&mut list, 3);
    assert_eq!(list, [json!({"at": 2}), json!({"at": 3})]);
    let mut large: Vec<Value> = (0..5).map(|at| json!("x".repeat((4 + at) << 20))).collect();
    make_room(&mut large, 100);
    assert_eq!(large.len(), 2, "no more than half of what a record may have");
}

#[test]
fn a_comment_and_labels_by_graphql_are_those_of_the_rest_calls() {
    let bed = bed("graphql-comment");
    let (said, _) = graphql(&bed, "query { repository(owner: \"Acme\", name: \"site\") { pullRequest(number: 7) { id title headRefName commits(first: 100) { totalCount nodes { commit { messageHeadline } } } labels(first: 100) { nodes { name } } } } }", Value::Null);
    let pull = &said["data"]["repository"]["pullRequest"];
    assert_eq!((&pull["id"], &pull["title"], &pull["commits"]["nodes"][0]["commit"]["messageHeadline"], &pull["labels"]["nodes"][0]["name"]), (&json!("PR_7"), &json!("A change"), &json!("second"), &json!("old")));
    let (said, got) = graphql(&bed, "mutation CommentCreate($input:AddCommentInput!){addComment(input: $input){commentEdge{node{url}}}}", json!({"input": {"subjectId": "PR_7", "body": "hello"}}));
    assert!(said["data"]["addComment"]["commentEdge"]["node"]["url"].as_str().unwrap().starts_with("https://github.com/Acme/Site/issues/7#issuecomment-"), "{said}");
    assert_eq!((got.wrote.as_deref(), got.unknown), (Some("a comment on #7, kept on this machine"), None));
    assert_eq!(bed.get("/issues/7/comments")[0]["body"], "hello");
    graphql(&bed, "mutation($input: AddLabelsToLabelableInput!) { addLabelsToLabelable(input: $input) { __typename } }", json!({"input": {"labelableId": "PR_7", "labelIds": ["L_new"]}}));
    assert_eq!(bed.get("/issues/7/labels").as_array().unwrap().len(), 2);
    let node = bed.get("/issues/7/comments")[0]["node_id"].clone();
    let (said, _) = graphql(&bed, "mutation($id: ID!) { minimizeComment(input: {subjectId: $id, classifier: RESOLVED}) { minimizedComment { isMinimized } } }", json!({"id": node}));
    assert_eq!(said["data"]["minimizeComment"]["minimizedComment"]["isMinimized"], true);
    // `gh pr comment --edit-last`, and `--delete-last`
    let other = bed.call("POST", "/issues/7/comments", &json!({"body": "last"})).json()["node_id"].clone();
    let (said, _) = graphql(&bed, "mutation($input: UpdateIssueCommentInput!) { updateIssueComment(input: $input) { issueComment { body } } }", json!({"input": {"id": other, "body": "newer"}}));
    assert_eq!((said["data"]["updateIssueComment"]["issueComment"]["body"].clone(), bed.get("/issues/7/comments")[1]["body"].clone()), (json!("newer"), json!("newer")));
    graphql(&bed, "mutation($id: ID!) { deleteIssueComment(input: {id: $id}) { clientMutationId } }", json!({"id": other}));
    assert_eq!(bed.get("/issues/7/comments").as_array().unwrap().len(), 1);
    let (said, got) = graphql(&bed, "{ repository(owner: \"acme\", name: \"site\") { pullRequest(number: 7) { comments(last: 1) { nodes { body minimizedReason } } reviews(first: 1) { totalCount } } } }", Value::Null);
    assert_eq!(said["data"]["repository"]["pullRequest"]["comments"]["nodes"][0]["minimizedReason"], "resolved");
    assert_eq!(said["data"]["repository"]["pullRequest"]["comments"]["nodes"][0]["body"], "hello");
    let unsure = got.unknown.unwrap();
    assert!(unsure.contains("comments") && unsure.contains("reviews"), "{unsure}");
}

#[test]
fn a_draft_is_found_by_its_tag_as_gh_asks_for_it() {
    let bed = bed("graphql-draft");
    let id = bed.call("POST", "/releases", &json!({"tag_name": "v1", "draft": true})).json()["id"].clone();
    let query = "query RepositoryReleaseByTag($name:String!$owner:String!$tagName:String!){repository(owner: $owner, name: $name){release(tagName: $tagName){databaseId,isDraft}}}";
    let ask = |tag: &str| graphql(&bed, query, json!({"owner": "acme", "name": "site", "tagName": tag})).0["data"]["repository"]["release"].clone();
    assert_eq!((ask("v1"), ask("v2")), (json!({"databaseId": id, "isDraft": true}), Value::Null));
}

#[test]
fn what_graphql_cannot_answer_is_an_error_and_told() {
    let bed = bed("graphql-error");
    for (query, why) in [
        ("{ repository(owner: \"other\", name: \"thing\") { name } }", "another repository"),
        ("{ repository(owner: \"acme\", name: \"site\") { pullRequest(number: 99) { id } } }", "number of 99"),
        ("{ repository(owner: \"acme\", name: \"site\") { discussions(first: 1) { totalCount } } }", "discussions is not known"),
        ("mutation { mergePullRequest(input: {pullRequestId: \"PR_7\"}) { clientMutationId } }", "azci moves no branch"),
        ("mutation { transferIssue(input: {issueId: \"I_7\"}) { clientMutationId } }", "transferIssue is not known"),
        ("mutation { closePullRequest(input: {pullRequestId: \"PR_99\"}) { clientMutationId } }", "azci knows no #99"),
        ("{", "ends early"),
    ] {
        let (said, got) = graphql(&bed, query, Value::Null);
        assert!(said["data"].is_null() && said["errors"][0]["message"].as_str().unwrap().contains(why), "{query}: {said}");
        assert!(got.unknown.is_some() && got.wrote.is_none(), "{query}");
    }
}

#[test]
fn a_change_needs_the_right_that_its_kind_needs() {
    let mut bed = bed_with_next("graphql-rights");
    let comment = "mutation { addComment(input: {subjectId: \"PR_7\", body: \"x\"}) { subject { id } } }";
    let pull = "mutation { createPullRequest(input: {title: \"t\", headRefName: \"next\", baseRefName: \"main\"}) { pullRequest { number } } }";
    let issue = "mutation { createIssue(input: {title: \"t\"}) { issue { number } } }";
    let refused = |bed: &Bed, query: &str| {
        let (said, got) = graphql(bed, query, Value::Null);
        let refused = said["errors"][0]["type"] == "FORBIDDEN";
        assert_eq!(refused, got.wrote.is_none(), "{said}");
        refused
    };
    let writes = |scopes: &[&str]| crate::github_rights::Rights::Writes(scopes.iter().map(|scope| (*scope).to_string()).collect());
    bed.local.rights = writes(&[]);
    assert!(refused(&bed, comment) && refused(&bed, pull) && refused(&bed, issue));
    bed.local.rights = writes(&["issues"]);
    assert!(!refused(&bed, comment) && refused(&bed, pull) && !refused(&bed, issue));
    // the run of a pull request writes comments and labels, by every way
    (bed.local.rights, bed.local.pull) = (crate::github_rights::Rights::All, true);
    assert!(!refused(&bed, comment) && refused(&bed, pull) && refused(&bed, issue));
    assert_eq!((bed.call("POST", "/issues", &json!({"title": "t"})).status, bed.call("PATCH", "/issues/1000001", &json!({"title": "t"})).status, bed.call("POST", "/issues/7/labels", &json!({"labels": ["a"]})).status), (403, 403, 200));
    (bed.local.rights, bed.local.pull) = (crate::github_rights::Rights::Unsaid, false);
    assert!(refused(&bed, comment) && graphql(&bed, comment, Value::Null).1.unknown.unwrap().contains("permissions:"));
}

#[test]
fn the_token_of_a_person_counts_here_and_nobody_knows_what_it_may() {
    let mut bed = bed("person");
    bed.local.rights = crate::github_rights::Rights::Writes(Vec::new());
    let ask = |bed: &Bed, token: &str| bed.ask("POST", "https://api.github.com/repos/acme/site/releases", &[("Authorization", token)], b"{\"tag_name\": \"v1\"}").unwrap();
    assert_eq!(ask(&bed, "Bearer ghs_run").status, 403);
    let got = ask(&bed, "Bearer person");
    assert!(got.status == 201 && got.wrote.is_some() && got.unknown.is_some());
    assert_eq!(ask(&bed, "Bearer other").status, 401);
    let read = bed.ask("GET", "https://api.github.com/repos/acme/site/tags", &[("Authorization", "token person")], b"").unwrap();
    assert!(read.status == 200 && read.unknown.unwrap().contains("rights of the token"), "it may have ended");
    // in the run of a pull request it does no more than the token of the run
    bed.local.pull = true;
    assert_eq!(ask(&bed, "Bearer person").status, 403);
}

#[test]
fn a_question_that_costs_too_much_ends_with_an_error() {
    let bed = bed("graphql-work");
    let many: String = (0..1500).map(|at| format!("a{at}: ref(qualifiedName: \"main\") {{ name }} ")).collect();
    let (said, _) = graphql(&bed, &format!("{{ repository(owner: \"acme\", name: \"site\") {{ {many} }} }}"), Value::Null);
    assert!(said["errors"][0]["message"].as_str().unwrap().contains("too much of this machine"), "{said}");
    // what is asked again costs nothing again
    let many: String = (0..1000).map(|at| format!("a{at}: pullRequest(number: 7) {{ additions }} ")).collect();
    let (said, _) = graphql(&bed, &format!("{{ repository(owner: \"acme\", name: \"site\") {{ {many} }} }}"), Value::Null);
    assert_eq!(said["data"]["repository"]["a999"]["additions"], 2);
}

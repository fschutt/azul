//! Tests of the Forgejo provider: on answers a real Forgejo 17.0.3 gave (`fixtures/forgejo17.json`), and
//! on the stand-in, whose shapes are held to the same recording.

use serde_json::json;

use super::*;
use crate::error::ForgeError;
use crate::model::{ItemState, ReviewState};
use crate::provider::AttachedTo;
use crate::standin_forgejo::{ForgejoStandIn, World, FORGEJO_HOST};
use crate::transport::ApiRoot;

const NOW: i64 = 1_790_000_000_000;

fn recorded() -> Value {
    serde_json::from_str(include_str!("fixtures/forgejo17.json")).expect("the recording")
}

fn repo() -> RepoPath {
    RepoPath::new("mia", "shop")
}

fn on(world: World) -> ForgejoProvider {
    let server = ForgejoStandIn::new(world);
    let root = ApiRoot::forgejo(FORGEJO_HOST).expect("root");
    ForgejoProvider::new(Session::new(Box::new(server.api()), root), FORGEJO_HOST)
}

#[test]
fn a_real_answer_becomes_the_neutral_model() {
    let r = recorded();
    let mut notes = Notes::default();
    let issue = item_from(r["issue"].clone(), ItemKind::Issue, &mut notes).expect("issue");
    assert_eq!((issue.number, issue.kind, issue.state), (4, ItemKind::Issue, ItemState::Open));
    assert_eq!(issue.author.as_ref().and_then(|u| u.id.as_deref()), Some("1"));
    assert!(issue.created_at > 0 && issue.change.is_none());

    let pull = item_from(r["pull"].clone(), ItemKind::Change, &mut notes).expect("pull");
    let change = pull.change.expect("branches");
    assert_eq!((change.base.name.as_str(), change.head.name.as_str()), ("main", "feature/2"));
    assert_eq!((change.head.repo, change.draft, change.head.sha.len()), (None, false, 40));

    let review = review_from(r["reviews"][0].clone(), &mut notes).expect("review");
    assert_eq!((review.state, review.body.as_str()), (ReviewState::Approved, "review 2"));
    let threads = threads_from(vec![r["review_comments"][0].clone()], &mut notes);
    let anchor = threads[0].origin.as_ref().expect("a place");
    assert_eq!((anchor.path.as_str(), anchor.end_line, anchor.side), ("src/file2.txt", Some(3), Side::New));
    assert_eq!((threads[0].resolved, anchor.commit.len()), (Some(false), 40));

    let release = github::release_from(&r["releases"][0], &mut notes).expect("release");
    assert!(release.assets[0].size > 0 && release.assets[0].url.starts_with("https://forge.bed/mia/shop/releases/download/"));
    let run = run_from(&r["runs"]["workflow_runs"][0]).expect("run");
    assert_eq!((run.name.as_str(), run.state, run.started_at), ("ci.yml", CheckState::Queued, None));
    assert_eq!(job_from(&r["jobs"][0]).expect("job").name, "one");
    assert!(notes.is_empty());
    let all = format!("{issue:?}{:?}{review:?}{threads:?}{release:?}{run:?}", pull.author);
    assert!(!all.contains('@'), "no address of a person is taken");
}

/// The keys and the types of `made` that differ from `real`.
fn differences(real: &Value, made: &Value, at: &str, out: &mut Vec<String>) {
    match (real, made) {
        (Value::Object(r), Value::Object(m)) => {
            for (key, value) in m {
                match r.get(key) {
                    Some(real) => differences(real, value, &format!("{at}.{key}"), out),
                    None => out.push(format!("{at}.{key} is made up")),
                }
            }
        }
        (Value::Array(r), Value::Array(m)) => {
            if let (Some(r), Some(m)) = (r.first(), m.first()) {
                differences(r, m, &format!("{at}[]"), out);
            }
        }
        // A field that is null on one side has its other type on another entry.
        (Value::Null, _) | (_, Value::Null) => {}
        (r, m) if std::mem::discriminant(r) != std::mem::discriminant(m) => out.push(format!("{at} has another type")),
        _ => {}
    }
}

#[test]
fn the_stand_in_sends_what_a_real_server_sends() {
    let real = recorded();
    let server = ForgejoStandIn::new(World::big(NOW, 30, 6, 4));
    let ask = |path: &str| -> Value {
        json(&crate::transport::ApiTransport::send(&server.api(), &ApiRequest::get(path)).expect("send")).expect("json")
    };
    let first = |v: Value, has: &str| -> Value {
        v.as_array()
            .and_then(|l| l.iter().find(|e| e.get(has).is_some_and(|x| !x.is_null() && *x != json!([]))))
            .cloned()
            .expect(has)
    };
    let list = "?state=all&limit=50";
    let mut out = Vec::new();
    for (name, real, made) in [
        ("user", &real["user"], ask("user")),
        ("repo", &real["repo"], ask("repos/mia/shop")),
        ("issue", &real["issue"], first(ask(&format!("repos/mia/shop/issues{list}&type=issues")), "assets")),
        ("pull", &real["pull"], ask("repos/mia/shop/pulls/32")),
        ("comment", &real["comments"][0], first(ask("repos/mia/shop/issues/comments?limit=50"), "assets")),
        ("review", &real["reviews"][0], ask("repos/mia/shop/pulls/32/reviews")[0].clone()),
        ("on code", &real["review_comments"][0], ask("repos/mia/shop/pulls/32/reviews/700200/comments")[0].clone()),
        ("release", &real["releases"][0], ask("repos/mia/shop/releases")[0].clone()),
    ] {
        differences(real, &made, name, &mut out);
    }
    assert_eq!(out, Vec::<String>::new());
}

#[test]
fn the_items_come_newest_update_first_without_the_other_kind() {
    let mut p = on(World::big(NOW, 70, 6, 1));
    let filter = ItemFilter {
        state: StateFilter::All,
        ..ItemFilter::default()
    };
    let one = p.items(&repo(), ItemKind::Issue, &filter, 1).expect("page 1");
    let two = p.items(&repo(), ItemKind::Issue, &filter, 2).expect("page 2");
    assert_eq!((one.items.len(), one.has_next, two.items.len(), two.has_next), (50, true, 20, false));
    let times: Vec<i64> = one.items.iter().chain(&two.items).map(|i| i.updated_at).collect();
    assert!(times.windows(2).all(|w| w[0] >= w[1]));
    let pulls = p.items(&repo(), ItemKind::Change, &filter, 1).expect("pulls");
    assert_eq!(pulls.items.len(), 6);
    assert!(pulls.items.iter().any(|i| i.state == ItemState::Merged));
    let draft = p.item(&repo(), ItemKind::Change, 75).expect("draft").change.expect("change");
    assert_eq!((draft.draft, draft.merge_state), (true, MergeState::Draft));
    // The author another forge brought is the one the record names, without the id of the importer.
    let brought = p.item(&repo(), ItemKind::Issue, 50).expect("issue");
    let author = brought.author.expect("author");
    assert_eq!((author.login.as_str(), author.id, brought.locked), ("old-hand", None, true));
    let labelled = p.item(&repo(), ItemKind::Issue, 4).expect("issue");
    assert_eq!(labelled.labels[0].color.as_deref(), Some("d73a4a"));
    assert_eq!(labelled.assignees[0].name.as_deref(), Some("Ben"));
}

#[test]
fn the_comments_on_one_line_are_one_thread_and_a_request_is_no_review() {
    let mut p = on(World::big(NOW, 2, 4, 1));
    let reviews = p.reviews(&repo(), 4).expect("reviews");
    let states: Vec<ReviewState> = reviews.iter().map(|r| r.state).collect();
    assert_eq!(states, [ReviewState::ChangesRequested, ReviewState::Commented, ReviewState::Dismissed]);
    let threads = p.threads(&repo(), 4).expect("threads");
    let shape: Vec<(Option<u32>, usize, Option<bool>)> = threads
        .iter()
        .map(|t| (t.origin.as_ref().and_then(|a| a.end_line), t.comments.len(), t.resolved))
        .collect();
    assert_eq!(shape, [(Some(3), 2, Some(true)), (Some(7), 1, Some(false))]);
    assert_eq!(threads[0].comments[1].body, "because");
}

#[test]
fn a_file_that_is_in_no_text_is_found_on_its_comment() {
    let mut p = on(World::big(NOW, 30, 0, 0));
    let on_comments = p.attached(&repo(), AttachedTo::Comments, 1).expect("list").items;
    assert_eq!(on_comments.iter().map(|a| (a.number, a.name.as_str())).collect::<Vec<_>>(), [(1, "log.txt"), (26, "log.txt"), (26, "log.txt")]);
    let on_items = p.attached(&repo(), AttachedTo::Items, 1).expect("list").items;
    assert_eq!(on_items.len(), 5);
    assert_eq!(on_items[0].size, Some(930));
}

#[test]
fn a_diff_is_split_by_file_and_its_own_lines_are_no_headers() {
    let diff = "diff --git a/a.txt b/a.txt\nindex 1..2 100644\n--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n line\n--- a/fake\n+++ b/fake\n rest\n\
                diff --git a/gone b/gone\ndeleted file mode 100644\n--- a/gone\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n\\ No newline at end of file\n\
                diff --git \"a/\\303\\244 b\" \"b/\\303\\244 b\"\n--- \"a/\\303\\244 b\"\n+++ \"b/\\303\\244 b\"\n@@ -0,0 +1,2 @@\n+1\n+2\n\
                diff --git a/bin b/bin\nBinary files a/bin and b/bin differ\n";
    let files = split_diff(diff);
    assert_eq!(files.keys().map(String::as_str).collect::<Vec<_>>(), ["a.txt", "gone", "ä b"]);
    assert_eq!(files["a.txt"], "@@ -1,3 +1,3 @@\n line\n--- a/fake\n+++ b/fake\n rest\n");
    assert!(files["gone"].ends_with("\\ No newline at end of file\n"));
    // Odd input ends, and says nothing wrong.
    for odd in ["", "@@", "@@ -x +y @@\n", "+++ b/x\n", "diff --git \n@@ -9999999999999999999999,1 +1 @@", "--- \"a/\\", "--- \"a/\\77"] {
        let _ = split_diff(odd);
    }
}

#[test]
fn what_the_api_lacks_is_refused_with_a_reason() {
    let mut p = on(World::big(NOW, 1, 1, 0));
    let writer = p.writer().expect("writes");
    for error in [
        writer.set_thread_resolved(&repo(), 2, "1", true).expect_err("no call"),
        writer.rerun(&repo(), "1", crate::write::Rerun::Failed).expect_err("no call"),
    ] {
        assert!(matches!(&error, ForgeError::Limit(why) if why.contains("Forgejo has no API for")), "{error}");
    }
    let extras = p.extras().expect("extras");
    assert!(matches!(extras.installations(), Err(ForgeError::Limit(_))));
    assert!(matches!(extras.search(Some(&repo()), crate::extras::SearchScope::Code, "x", 1), Err(ForgeError::Limit(_))));
}

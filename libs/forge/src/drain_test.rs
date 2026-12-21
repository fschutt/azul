use std::sync::Arc;

use super::*;
use crate::fold::ThreadView;
use crate::github::GithubProvider;
use crate::http::Session;
use crate::model::Label;
use crate::standin::StandIn;
use crate::testkit::{api_reply, FakeHasher};
use crate::time::parse_iso8601_ms;
use crate::transport::{ApiReply, ApiRequest, ApiRoot, ApiTransport, TransportKind};

fn now() -> i64 {
    parse_iso8601_ms("2026-12-09T12:00:00Z").unwrap_or(0)
}

/// The stand-in, with a way to make some paths fail.
struct Door {
    inner: Arc<StandIn>,
    fail: Vec<(&'static str, u16)>,
}

impl ApiTransport for Door {
    fn kind(&self) -> TransportKind {
        TransportKind::Http
    }
    fn send(&self, request: &ApiRequest) -> Result<ApiReply, ForgeError> {
        for (path, status) in &self.fail {
            if request.path.contains(path) {
                return Ok(api_reply(*status, &[], "{\"message\":\"nope\"}"));
            }
        }
        self.inner.send(request)
    }
}

fn provider_with(fail: Vec<(&'static str, u16)>) -> GithubProvider {
    let door = Door {
        inner: Arc::new(StandIn::payments_api(now())),
        fail,
    };
    GithubProvider::new(
        Session::new(Box::new(door), ApiRoot::github_com()),
        "github.com",
    )
}

fn provider() -> GithubProvider {
    provider_with(Vec::new())
}

fn repo() -> RepoPath {
    RepoPath::new("acme", "payments-api")
}

fn ctx() -> DrainContext {
    DrainContext::new(ForgeKind::Github, "github.com", repo())
}

struct Data {
    item: Item,
    comments: Vec<Comment>,
    reviews: Vec<Review>,
    threads: Vec<Thread>,
}

impl Data {
    fn record(&self) -> ItemRecord<'_> {
        ItemRecord {
            item: &self.item,
            comments: &self.comments,
            reviews: &self.reviews,
            threads: &self.threads,
        }
    }
}

fn read(p: &mut GithubProvider, kind: ItemKind, number: u64) -> Data {
    let item = p.item(&repo(), kind, number).expect("item");
    let comments = p
        .comments(&repo(), kind, number, 1)
        .expect("comments")
        .items;
    let (reviews, threads) = if kind == ItemKind::Change {
        (
            p.reviews(&repo(), number).expect("reviews"),
            p.threads(&repo(), number).expect("threads"),
        )
    } else {
        (Vec::new(), Vec::new())
    };
    Data {
        item,
        comments,
        reviews,
        threads,
    }
}

/// Plans one item against `set` and puts the packs in.
fn put(set: &mut PackSet, data: &Data) -> ItemPlan {
    let plan = plan_item(&ctx(), &data.record(), set, &FakeHasher::new()).expect("plan");
    for s in &plan.packs {
        set.insert(s.id.clone(), s.pack.clone());
    }
    plan
}

/// The thread whose first comment says `first`.
fn thread_of<'a>(e: &'a Entity, first: &str) -> &'a ThreadView {
    e.threads
        .iter()
        .find(|t| t.comments.first().is_some_and(|c| c.body == first))
        .expect("thread")
}

fn names(set: &BTreeSet<String>) -> Vec<&str> {
    set.iter().map(String::as_str).collect()
}

#[test]
fn an_identity_is_the_numeric_id_the_login_or_ghost() {
    let with_id = User {
        login: String::from("mia-k"),
        id: Some(String::from("101")),
        ..User::default()
    };
    let without = User {
        login: String::from("old-bot"),
        id: None,
        ..User::default()
    };
    let empty_id = User {
        login: String::from("odd"),
        id: Some(String::new()),
        ..User::default()
    };
    assert_eq!(
        identity("github.com", Some(&with_id)),
        "import:github.com:101"
    );
    assert_eq!(
        identity("github.com", Some(&without)),
        "import:github.com:old-bot"
    );
    assert_eq!(
        identity("github.com", Some(&empty_id)),
        "import:github.com:odd"
    );
    assert_eq!(identity("github.com", None), "import:github.com:ghost");
    assert_eq!(ctx().forge_identity(), "import:github.com:forge");
}

#[test]
fn an_item_is_its_key_in_the_forges_words() {
    assert_eq!(ctx().key(ItemKind::Issue, 412), "acme/payments-api#412");
    let gl = DrainContext::new(
        ForgeKind::Gitlab,
        "gitlab.com",
        RepoPath::new("grp/sub", "app"),
    );
    assert_eq!(gl.key(ItemKind::Change, 7), "grp/sub/app!7");
    assert_eq!(gl.key(ItemKind::Issue, 7), "grp/sub/app#7");
}

#[test]
fn an_issue_is_a_birth_one_birth_per_comment_and_one_content_pack() {
    let mut p = provider();
    let data = read(&mut p, ItemKind::Issue, 412);
    assert!(!data.comments.is_empty());
    let mut set = PackSet::new();
    let plan = put(&mut set, &data);
    assert!(plan.created);
    assert_eq!(plan.packs.len(), 1 + data.comments.len() + 1);

    let e = fold(&set, &plan.entity).expect("entity");
    assert!(e.complete);
    assert_eq!(e.kind, EntityKind::Issue);
    assert_eq!(e.number, Some(412));
    assert_eq!(e.title, data.item.title);
    assert_eq!(e.body, data.item.body);
    assert_eq!(e.state, ItemState::Open);
    assert_eq!(names(&e.labels), vec!["bug", "k8s"]);
    assert_eq!(e.assignees.len(), 2);
    assert!(e.assignees.contains("import:github.com:101"));
    assert_eq!(e.milestone.as_deref(), Some("v1.15"));
    assert_eq!(e.author, identity("github.com", data.item.author.as_ref()));
    assert_eq!(e.created, u64::try_from(data.item.created_at).unwrap());
    assert_eq!(
        e.source
            .as_ref()
            .map(|s| (s.forge.as_str(), s.host.as_str(), s.remote_id.as_str())),
        Some(("github", "github.com", "acme/payments-api#412"))
    );
    let bodies: Vec<&str> = e.comments.iter().map(|c| c.body.as_str()).collect();
    let wanted: Vec<&str> = data.comments.iter().map(|c| c.body.as_str()).collect();
    assert_eq!(bodies, wanted);
    for (view, c) in e.comments.iter().zip(&data.comments) {
        assert_eq!(view.author, identity("github.com", c.author.as_ref()));
        assert_eq!(
            view.source.as_ref().map(|s| s.remote_id.clone()),
            Some(format!("acme/payments-api#412/c{}", c.id))
        );
    }
    assert!(e.problems.is_empty(), "{:?}", e.problems);
    // The people are listed once each, with the forge's own words.
    let ids: Vec<&str> = plan.people.iter().map(|p| p.id.as_str()).collect();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(ids, sorted);
    assert!(plan.people.iter().any(|p| p.login == "mia-k" && !p.bot));
}

#[test]
fn a_second_run_with_nothing_new_writes_nothing() {
    let mut p = provider();
    let data = read(&mut p, ItemKind::Issue, 412);
    let mut set = PackSet::new();
    put(&mut set, &data);
    let before = set.len();
    let again = put(&mut set, &data);
    assert!(!again.created);
    assert!(again.packs.is_empty());
    assert_eq!(set.len(), before);
}

#[test]
fn a_change_on_the_forge_is_one_small_content_pack() {
    let mut p = provider();
    let mut data = read(&mut p, ItemKind::Issue, 412);
    let mut set = PackSet::new();
    let first = put(&mut set, &data);

    data.item.title = String::from("Retry storms when the ledger answers 503");
    data.item.state = ItemState::Closed;
    data.item.updated_at += 60_000;
    data.item.labels.retain(|l| l.name != "k8s");
    data.item.labels.push(Label {
        name: String::from("wontfix"),
        ..Label::default()
    });
    if let Some(c) = data.comments.first_mut() {
        c.body = String::from("I can reproduce it, edited");
    }
    let next = put(&mut set, &data);
    assert!(!next.created);
    assert_eq!(next.packs.len(), 1, "one content pack, no new births");
    let ops = &next.packs[0].pack.ops;
    assert!(ops.iter().any(|o| matches!(o, Op::SetTitle(_))));
    assert!(ops.iter().any(|o| matches!(
        o,
        Op::SetState {
            state: ItemState::Closed,
            ..
        }
    )));
    assert!(ops
        .iter()
        .any(|o| matches!(o, Op::Label { name, add: false } if name == "k8s")));
    assert!(ops
        .iter()
        .any(|o| matches!(o, Op::Label { name, add: true } if name == "wontfix")));
    assert!(!ops
        .iter()
        .any(|o| matches!(o, Op::Label { name, .. } if name == "bug")));
    assert_eq!(
        ops.iter().filter(|o| matches!(o, Op::Edit { .. })).count(),
        1
    );

    let e = fold(&set, &first.entity).expect("entity");
    assert_eq!(e.title, "Retry storms when the ledger answers 503");
    assert_eq!(e.state, ItemState::Closed);
    assert_eq!(names(&e.labels), vec!["bug", "wontfix"]);
    assert_eq!(e.comments.len(), data.comments.len(), "no comment twice");
    assert_eq!(e.comments[0].body, "I can reproduce it, edited");
    assert!(e.comments[0].edited);
    assert!(e.problems.is_empty(), "{:?}", e.problems);

    // And that is the end of it.
    assert!(put(&mut set, &data).packs.is_empty());
}

#[test]
fn a_comment_that_came_later_is_one_birth_and_one_edit() {
    let mut p = provider();
    let mut data = read(&mut p, ItemKind::Issue, 412);
    let mut set = PackSet::new();
    let first = put(&mut set, &data);
    let mut extra = data.comments[0].clone();
    extra.id = String::from("99999");
    extra.body = String::from("A late comment.");
    extra.created_at += 3_600_000;
    data.comments.push(extra);
    data.item.updated_at += 3_600_000;
    let next = put(&mut set, &data);
    assert_eq!(next.packs.len(), 2);
    let e = fold(&set, &first.entity).expect("entity");
    assert_eq!(e.comments.len(), data.comments.len());
    assert_eq!(
        e.comments
            .iter()
            .filter(|c| c.body == "A late comment.")
            .count(),
        1
    );
}

#[test]
fn two_devices_that_drain_the_same_forge_make_the_same_packs() {
    let mut p = provider();
    let data = read(&mut p, ItemKind::Issue, 412);
    let mut a = PackSet::new();
    let mut b = PackSet::new();
    let pa = put(&mut a, &data);
    let pb = put(&mut b, &data);
    let ids_a: Vec<&HashId> = pa.packs.iter().map(|s| &s.id).collect();
    let ids_b: Vec<&HashId> = pb.packs.iter().map(|s| &s.id).collect();
    assert_eq!(ids_a, ids_b);
    assert_eq!(a, b);
}

#[test]
fn a_device_that_saw_an_older_state_adds_no_second_copy() {
    let mut p = provider();
    let old = read(&mut p, ItemKind::Issue, 412);
    let mut new = read(&mut p, ItemKind::Issue, 412);
    new.item.title = String::from("The newer title");
    new.item.updated_at += 120_000;
    if let Some(c) = new.comments.get_mut(1) {
        c.body = String::from("edited after the first drain");
    }

    let mut a = PackSet::new();
    let mut b = PackSet::new();
    let entity = put(&mut a, &old).entity;
    put(&mut b, &new);
    let ea = fold(&a, &entity).expect("a");
    assert_eq!(ea.title, old.item.title);

    let mut merged = a.clone();
    merged.merge(&b);
    let e = fold(&merged, &entity).expect("merged");
    assert_eq!(e.title, "The newer title");
    assert_eq!(
        e.comments.len(),
        old.comments.len(),
        "one birth per comment on both devices"
    );
    assert_eq!(e.comments[1].body, "edited after the first drain");
    assert!(e.problems.is_empty(), "{:?}", e.problems);
    // The other way round gives the same issue.
    let mut other = b.clone();
    other.merge(&a);
    assert_eq!(fold(&other, &entity).expect("other"), e);
}

#[test]
fn a_pull_request_has_branches_reviews_and_threads() {
    let mut p = provider();
    let data = read(&mut p, ItemKind::Change, 431);
    assert!(!data.reviews.is_empty());
    assert_eq!(data.threads.len(), 2);
    let mut set = PackSet::new();
    let plan = put(&mut set, &data);
    let e = fold(&set, &plan.entity).expect("entity");
    assert_eq!(e.kind, EntityKind::Pull);
    assert_eq!(e.number, Some(431));
    let info = e.pull.as_ref().expect("pull info");
    assert_eq!(info.base, "main");
    assert_eq!(info.head, "tom-r/backoff");
    assert!(info
        .head_sha
        .as_deref()
        .is_some_and(|s| s.starts_with("9d41c07")));
    assert!(!info.draft);
    assert_eq!(e.reviews.len(), data.reviews.len());
    assert_eq!(e.reviews[0].state, data.reviews[0].state);
    assert_eq!(e.reviews[0].body, data.reviews[0].body);
    assert_eq!(e.threads.len(), 2);
    let first = thread_of(&e, "Should the cap be configurable?");
    assert_eq!(first.anchor.path, "internal/client.go");
    assert_eq!(first.anchor.side, crate::model::Side::New);
    assert_eq!(
        first.anchor.end_line,
        Some(47),
        "the line of the first comment, from original_line"
    );
    let texts: Vec<&str> = first.comments.iter().map(|c| c.body.as_str()).collect();
    assert_eq!(
        texts,
        vec![
            "Should the cap be configurable?",
            "A constant for now. It is one line to change."
        ]
    );
    assert_eq!(
        thread_of(&e, "This loop reads better with the early return.")
            .comments
            .len(),
        1
    );
    assert_eq!(e.comments.len(), data.comments.len());
    assert!(e.problems.is_empty(), "{:?}", e.problems);
    // Run again: nothing.
    assert!(put(&mut set, &data).packs.is_empty());
}

#[test]
fn a_draft_pull_request_is_a_draft() {
    let mut p = provider();
    let data = read(&mut p, ItemKind::Change, 430);
    let mut set = PackSet::new();
    let plan = put(&mut set, &data);
    let e = fold(&set, &plan.entity).expect("entity");
    assert!(e.pull.as_ref().is_some_and(|i| i.draft));
}

#[test]
fn a_merged_pull_request_is_merged() {
    let mut p = provider();
    let data = read(&mut p, ItemKind::Change, 420);
    let mut set = PackSet::new();
    let plan = put(&mut set, &data);
    assert_eq!(
        fold(&set, &plan.entity).expect("entity").state,
        ItemState::Merged
    );
}

#[test]
fn a_review_nobody_submitted_is_not_copied() {
    let mut p = provider();
    let mut data = read(&mut p, ItemKind::Change, 431);
    data.reviews.push(Review {
        id: String::from("777"),
        state: ReviewState::Pending,
        body: String::from("my private draft"),
        ..Review::default()
    });
    let mut set = PackSet::new();
    let plan = put(&mut set, &data);
    let e = fold(&set, &plan.entity).expect("entity");
    assert_eq!(e.reviews.len(), data.reviews.len() - 1);
    assert!(e.reviews.iter().all(|v| v.body != "my private draft"));
}

#[test]
fn a_discussion_without_a_place_in_the_code_is_a_plain_comment() {
    let mut p = provider();
    let mut data = read(&mut p, ItemKind::Change, 431);
    data.threads = vec![Thread {
        id: String::from("t"),
        anchor: None,
        origin: None,
        comments: vec![Comment {
            id: String::from("5001"),
            body: String::from("A note on the whole change."),
            created_at: data.item.created_at + 1000,
            updated_at: data.item.created_at + 1000,
            ..Comment::default()
        }],
        ..Thread::default()
    }];
    let mut set = PackSet::new();
    let plan = put(&mut set, &data);
    let e = fold(&set, &plan.entity).expect("entity");
    assert!(e.threads.is_empty());
    assert!(e
        .comments
        .iter()
        .any(|c| c.body == "A note on the whole change."));
}

#[test]
fn a_resolved_thread_is_resolved_and_can_be_reopened() {
    let first = "Should the cap be configurable?";
    let mut p = provider();
    let mut data = read(&mut p, ItemKind::Change, 431);
    let which = data
        .threads
        .iter()
        .position(|t| t.comments.first().is_some_and(|c| c.body == first))
        .expect("thread");
    data.threads[which].resolved = Some(true);
    let mut set = PackSet::new();
    let plan = put(&mut set, &data);
    let e = fold(&set, &plan.entity).expect("entity");
    assert!(thread_of(&e, first).resolved);
    assert!(put(&mut set, &data).packs.is_empty());
    data.threads[which].resolved = Some(false);
    data.item.updated_at += 1000;
    let next = put(&mut set, &data);
    assert_eq!(next.packs.len(), 1);
    let e = fold(&set, &plan.entity).expect("entity");
    assert!(!thread_of(&e, first).resolved);
}

#[test]
fn an_item_the_user_deleted_here_stays_deleted() {
    let mut p = provider();
    let mut data = read(&mut p, ItemKind::Issue, 412);
    let mut set = PackSet::new();
    let plan = put(&mut set, &data);
    let e = fold(&set, &plan.entity).expect("entity");
    let local = Pack::follow(
        &e,
        "me",
        9_999_999_999_999,
        vec![Op::Delete {
            target: Target::Body,
        }],
    );
    let sealed = seal(local, &FakeHasher::new(), None).unwrap();
    set.insert(sealed.id, sealed.pack);
    assert!(fold(&set, &plan.entity).expect("entity").deleted);
    data.item.title = String::from("changed on the forge");
    data.item.updated_at += 1000;
    assert!(put(&mut set, &data).packs.is_empty());
}

#[test]
fn a_comment_the_user_deleted_here_is_not_written_again() {
    let mut p = provider();
    let mut data = read(&mut p, ItemKind::Issue, 412);
    let mut set = PackSet::new();
    let plan = put(&mut set, &data);
    let e = fold(&set, &plan.entity).expect("entity");
    let victim = e.comments[0].id.clone();
    let local = Pack::follow(
        &e,
        "me",
        9_999_999_999_999,
        vec![Op::Delete {
            target: Target::Op(victim),
        }],
    );
    let sealed = seal(local, &FakeHasher::new(), None).unwrap();
    set.insert(sealed.id, sealed.pack);
    data.comments[0].body = String::from("changed on the forge");
    data.item.updated_at += 1000;
    assert!(put(&mut set, &data).packs.is_empty());
    assert!(fold(&set, &plan.entity).expect("entity").comments[0].deleted);
}

#[test]
fn a_long_text_is_cut_and_the_cut_is_said_and_the_next_run_is_quiet() {
    let mut p = provider();
    let mut data = read(&mut p, ItemKind::Issue, 412);
    data.item.body = "x".repeat(MAX_BODY_LEN + 10);
    let mut set = PackSet::new();
    let plan = put(&mut set, &data);
    assert!(plan.notes.0.iter().any(|n| n.what == "body"));
    assert_eq!(
        fold(&set, &plan.entity).expect("entity").body.len(),
        MAX_BODY_LEN
    );
    assert!(put(&mut set, &data).packs.is_empty());
}

fn full_drain(p: &mut GithubProvider) -> (PackSet, RepoDrain) {
    let mut set = PackSet::new();
    let out = drain_repo(
        p,
        &ctx(),
        &mut set,
        &FakeHasher::new(),
        RepoState::default(),
        &DrainOptions::default(),
    );
    (set, out)
}

fn count(p: &mut GithubProvider, kind: ItemKind) -> usize {
    p.items(
        &repo(),
        kind,
        &ItemFilter {
            state: StateFilter::All,
            ..ItemFilter::default()
        },
        1,
    )
    .expect("items")
    .items
    .len()
}

#[test]
fn a_repository_is_drained_issues_then_pull_requests() {
    let mut p = provider();
    let issues = count(&mut p, ItemKind::Issue);
    let changes = count(&mut p, ItemKind::Change);
    assert!(issues > 0 && changes > 0);
    let (set, out) = full_drain(&mut p);
    assert_eq!(out.issues.items, issues);
    assert_eq!(out.changes.items, changes);
    assert_eq!(out.issues.created, issues);
    assert_eq!(out.changes.created, changes);
    assert!(out.issues.failed.is_empty() && out.changes.failed.is_empty());
    assert!(out.issues.stopped.is_none() && out.changes.stopped.is_none());
    assert_eq!(set.entities().len(), issues + changes);
    assert_eq!(out.issues.packs.len() + out.changes.packs.len(), set.len());
    assert!(out.issues.state.watermark.is_some());
    assert!(out.issues.state.resume.is_none());
    for id in set.entities() {
        let e = fold(&set, &id).expect("entity");
        assert!(e.complete, "{}", id.alg.0);
        assert!(e.problems.is_empty(), "{:?}", e.problems);
    }
}

#[test]
fn a_second_drain_stops_at_the_watermark() {
    let mut p = provider();
    let (mut set, out) = full_drain(&mut p);
    let state = RepoState {
        issues: out.issues.state.clone(),
        changes: out.changes.state.clone(),
    };
    let before = set.len();
    let again = drain_repo(
        &mut p,
        &ctx(),
        &mut set,
        &FakeHasher::new(),
        state,
        &DrainOptions::default(),
    );
    assert_eq!(again.issues.items + again.changes.items, 0);
    assert!(again.issues.packs.is_empty() && again.changes.packs.is_empty());
    assert_eq!(set.len(), before);
    assert_eq!(again.issues.state.watermark, out.issues.state.watermark);
}

#[test]
fn a_watermark_in_the_middle_copies_only_the_newer_items() {
    let mut p = provider();
    let list = p
        .items(
            &repo(),
            ItemKind::Issue,
            &ItemFilter {
                state: StateFilter::All,
                ..ItemFilter::default()
            },
            1,
        )
        .expect("items")
        .items;
    let mut times: Vec<i64> = list.iter().map(|i| i.updated_at).collect();
    times.sort_unstable();
    times.reverse();
    let cut = times[3];
    let newer = list.iter().filter(|i| i.updated_at > cut).count();
    let mut set = PackSet::new();
    let options = DrainOptions {
        state: DrainState {
            watermark: Some(cut),
            ..DrainState::default()
        },
        ..DrainOptions::default()
    };
    let out = drain(
        &mut p,
        &ctx(),
        ItemKind::Issue,
        &mut set,
        &FakeHasher::new(),
        &options,
    );
    assert_eq!(out.items, newer);
    assert_eq!(out.state.watermark, times.first().copied());
}

#[test]
fn an_item_that_fails_is_listed_and_retried_next_time() {
    let mut set = PackSet::new();
    let mut p = provider_with(vec![("pulls/430", 404)]);
    let changes = count(&mut p, ItemKind::Change);
    let out = drain(
        &mut p,
        &ctx(),
        ItemKind::Change,
        &mut set,
        &FakeHasher::new(),
        &DrainOptions::default(),
    );
    assert_eq!(out.items, changes - 1);
    assert_eq!(
        out.failed,
        vec![Failure {
            number: 430,
            key: String::from("acme/payments-api#430"),
            code: "not-found"
        }]
    );
    assert!(out.stopped.is_none());
    assert_eq!(out.state.retry, vec![430]);
    assert!(
        out.state.watermark.is_some(),
        "one bad item does not hold the rest back"
    );

    // The forge works again: the retry list is done first and then empty.
    let mut healthy = provider();
    let options = DrainOptions {
        state: out.state.clone(),
        ..DrainOptions::default()
    };
    let next = drain(
        &mut healthy,
        &ctx(),
        ItemKind::Change,
        &mut set,
        &FakeHasher::new(),
        &options,
    );
    assert_eq!(next.items, 1);
    assert!(next.failed.is_empty());
    assert!(next.state.retry.is_empty());
    assert_eq!(set.entities().len(), changes);
}

#[test]
fn a_rate_limit_stops_the_run_and_the_next_run_goes_on_where_it_stopped() {
    let mut p = provider_with(vec![("pulls/427", 429)]);
    let mut set = PackSet::new();
    let out = drain(
        &mut p,
        &ctx(),
        ItemKind::Change,
        &mut set,
        &FakeHasher::new(),
        &DrainOptions::default(),
    );
    assert!(matches!(out.stopped, Some(ForgeError::RateLimited { .. })));
    assert!(out.items > 0 && out.items < 7);
    assert_eq!(
        out.state.watermark, None,
        "not finished: the watermark stays"
    );
    let resume = out.state.resume.expect("a place to start again");
    assert!(resume.high > resume.cursor);

    let mut healthy = provider();
    let options = DrainOptions {
        state: out.state.clone(),
        ..DrainOptions::default()
    };
    let rest = drain(
        &mut healthy,
        &ctx(),
        ItemKind::Change,
        &mut set,
        &FakeHasher::new(),
        &options,
    );
    assert!(rest.stopped.is_none());
    // Also the last one: the set holds it as of that time. Another item of the same time would be
    // read, because the set does not hold it.
    assert_eq!(
        rest.skipped,
        out.items,
        "what the first run did is not read again"
    );
    assert_eq!(rest.items + rest.skipped, 7);
    assert!(rest.state.resume.is_none());
    assert!(rest.state.watermark.is_some());

    // The two runs together are one run.
    let mut whole = PackSet::new();
    let mut p2 = provider();
    drain(
        &mut p2,
        &ctx(),
        ItemKind::Change,
        &mut whole,
        &FakeHasher::new(),
        &DrainOptions::default(),
    );
    assert_eq!(set, whole);
}

#[test]
fn the_most_items_of_a_run_is_a_cap_with_a_note() {
    let mut p = provider();
    let mut set = PackSet::new();
    let options = DrainOptions {
        max_items: 3,
        ..DrainOptions::default()
    };
    let out = drain(
        &mut p,
        &ctx(),
        ItemKind::Issue,
        &mut set,
        &FakeHasher::new(),
        &options,
    );
    assert_eq!(out.items, 3);
    assert!(out
        .notes
        .0
        .iter()
        .any(|n| n.what == "items" && n.limit == 3));
    assert!(out.state.resume.is_some());
    assert_eq!(out.state.watermark, None);

    let next = drain(
        &mut p,
        &ctx(),
        ItemKind::Issue,
        &mut set,
        &FakeHasher::new(),
        &DrainOptions {
            state: out.state.clone(),
            ..DrainOptions::default()
        },
    );
    assert!(next.state.resume.is_none());
    assert!(next.state.watermark.is_some());
    let total = count(&mut p, ItemKind::Issue);
    assert_eq!(next.skipped, out.items);
    assert_eq!(next.items + next.skipped, total);
}

#[test]
fn the_dry_run_counts_from_the_lists_and_prices_the_run() {
    let mut p = provider();
    let s = survey(&mut p, &ctx(), MAX_PAGES).expect("survey");
    assert_eq!(s.issues as usize, count(&mut p, ItemKind::Issue));
    assert_eq!(s.changes as usize, count(&mut p, ItemKind::Change));
    assert_eq!(s.list_requests, 2);
    assert!(s.comments > 0 && s.with_comments > 0);
    let roomy = RateState {
        remaining: Some(4800),
        ..RateState::default()
    };
    let e = estimate(&s, &roomy);
    assert_eq!(e.items, s.issues + s.changes);
    assert!(e.requests >= s.list_requests + s.changes * 3);
    assert!(e.bytes > 0 && e.seconds > 0);
    assert!(!e.over_quota);
    let tight = RateState {
        remaining: Some(5),
        ..RateState::default()
    };
    assert!(estimate(&s, &tight).over_quota);
    assert!(
        !estimate(&s, &RateState::default()).over_quota,
        "unknown quota is not over"
    );
}

#[test]
fn the_dry_run_gives_the_providers_error() {
    let mut p = provider_with(vec![("pulls", 404)]);
    assert_eq!(
        survey(&mut p, &ctx(), MAX_PAGES).unwrap_err(),
        ForgeError::NotFound
    );
}

use std::sync::Arc;

use super::*;
use crate::caps::{Cap, Capabilities, ALL};
use crate::drain::DrainOptions;
use crate::github::GithubProvider;
use crate::http::Session;
use crate::migrate::copy;
use crate::numbers::Want;
use crate::ops::{seal, Op, Pack};
use crate::provider::RepoPath;
use crate::standin::StandIn;
use crate::testkit::{FakeHasher, MemRepo};
use crate::time::parse_iso8601_ms;
use crate::transport::ApiRoot;

fn now() -> i64 {
    parse_iso8601_ms("2026-12-09T12:00:00Z").unwrap_or(0)
}

fn host() -> GithubProvider {
    GithubProvider::new(
        Session::new(
            Box::new(Arc::new(StandIn::payments_api(now()))),
            ApiRoot::github_com(),
        ),
        "github.com",
    )
}

fn ctx() -> DrainContext {
    DrainContext::new(
        ForgeKind::Github,
        "github.com",
        RepoPath::new("acme", "payments-api"),
    )
}

fn hasher() -> FakeHasher {
    FakeHasher::new()
}

fn repo() -> RepoPath {
    RepoPath::new("acme", "payments-api")
}

/// The stand-in copied into a store, and the offline provider that reads it back.
fn copied() -> (OfflineProvider, ShardStore<MemRepo>) {
    let mut store = ShardStore::new(MemRepo::new());
    let mut provider = host();
    copy(
        &mut provider,
        &ctx(),
        &mut store,
        &hasher(),
        &DrainOptions::default(),
        2_000,
    )
    .expect("copy");
    let offline = OfflineProvider::load(&store, &hasher(), &ctx()).expect("load");
    (offline, store)
}

fn all<P: Provider>(p: &mut P, kind: ItemKind, filter: &ItemFilter) -> Vec<Item> {
    let mut out = Vec::new();
    for page in 1..=10 {
        let got = p.items(&repo(), kind, filter, page).expect("page");
        out.extend(got.items);
        if !got.has_next {
            break;
        }
    }
    out
}

fn numbers(items: &[Item]) -> Vec<u64> {
    let mut n: Vec<u64> = items.iter().map(|i| i.number).collect();
    n.sort_unstable();
    n
}

fn open(sort: SortBy) -> ItemFilter {
    ItemFilter {
        sort,
        ..ItemFilter::default()
    }
}

fn state(state: StateFilter) -> ItemFilter {
    ItemFilter {
        state,
        ..ItemFilter::default()
    }
}

fn names(users: &[User]) -> Vec<String> {
    let mut n: Vec<String> = users.iter().map(|u| u.login.clone()).collect();
    n.sort();
    n
}

fn label_names(item: &Item) -> Vec<String> {
    let mut n: Vec<String> = item.labels.iter().map(|l| l.name.clone()).collect();
    n.sort();
    n
}

#[test]
fn the_copy_lists_what_the_host_listed() {
    let (mut offline, _store) = copied();
    assert_eq!(offline.counts(), (10, 7));
    assert!(offline.notes().is_empty());
    assert_eq!(offline.drained_ms(), Some(2_000));

    let mut github = host();
    for kind in [ItemKind::Issue, ItemKind::Change] {
        let mut want = all(&mut github, kind, &state(StateFilter::All));
        let mut got = all(&mut offline, kind, &state(StateFilter::All));
        want.sort_by_key(|i| i.number);
        got.sort_by_key(|i| i.number);
        assert_eq!(numbers(&got), numbers(&want), "{kind:?}");
        for (w, g) in want.iter().zip(&got) {
            let at = format!("{kind:?} {}", w.number);
            assert_eq!(g.kind, w.kind, "{at}");
            assert_eq!(g.display_ref, w.display_ref, "{at}");
            assert_eq!(g.title, w.title, "{at}");
            assert_eq!(g.body, w.body, "{at}");
            assert_eq!(g.state, w.state, "{at}");
            assert_eq!(g.locked, w.locked, "{at}");
            assert_eq!(label_names(g), label_names(w), "{at}");
            assert_eq!(names(&g.assignees), names(&w.assignees), "{at}");
            assert_eq!(
                g.author.as_ref().map(|a| a.login.clone()),
                w.author.as_ref().map(|a| a.login.clone()),
                "{at}"
            );
            assert_eq!(
                g.milestone.as_ref().map(|m| m.title.clone()),
                w.milestone.as_ref().map(|m| m.title.clone()),
                "{at}"
            );
        }
    }
}

#[test]
fn a_pull_request_keeps_its_branches_and_its_draft_flag() {
    let (mut offline, _store) = copied();
    let mut github = host();
    for number in [431, 430, 420] {
        let want = github
            .item(&repo(), ItemKind::Change, number)
            .expect("host item");
        let got = offline
            .item(&repo(), ItemKind::Change, number)
            .expect("offline item");
        let (want, got) = (
            want.change.expect("host change"),
            got.change.expect("offline change"),
        );
        assert_eq!(got.draft, want.draft, "{number}");
        assert_eq!(got.head.name, want.head.name, "{number}");
        assert_eq!(got.base.name, want.base.name, "{number}");
    }
    let issue = offline.item(&repo(), ItemKind::Issue, 412).expect("issue");
    assert!(issue.change.is_none(), "an issue has no change data");
}

#[test]
fn merged_pull_requests_are_closed_ones_and_open_ones_are_open() {
    let (mut offline, _store) = copied();
    let pulls =
        |f: StateFilter, o: &mut OfflineProvider| numbers(&all(o, ItemKind::Change, &state(f)));
    assert_eq!(
        pulls(StateFilter::Open, &mut offline),
        vec![427, 428, 430, 431]
    );
    assert_eq!(
        pulls(StateFilter::Closed, &mut offline),
        vec![410, 415, 420]
    );
    assert_eq!(pulls(StateFilter::All, &mut offline).len(), 7);
    let merged = offline
        .item(&repo(), ItemKind::Change, 420)
        .expect("merged pull");
    assert_eq!(merged.state, ItemState::Merged);
    let issues =
        |f: StateFilter, o: &mut OfflineProvider| numbers(&all(o, ItemKind::Issue, &state(f)));
    assert_eq!(issues(StateFilter::Open, &mut offline).len(), 7);
    assert_eq!(
        issues(StateFilter::Closed, &mut offline),
        vec![360, 372, 380]
    );
}

#[test]
fn the_filters_of_the_list_work_on_the_copy() {
    let (mut offline, _store) = copied();
    let by_label = ItemFilter {
        labels: vec![String::from("BUG")],
        ..ItemFilter::default()
    };
    assert_eq!(
        numbers(&all(&mut offline, ItemKind::Issue, &by_label)),
        vec![391, 409, 412],
        "open issues with the label, the case does not matter"
    );
    let both = ItemFilter {
        labels: vec![String::from("bug"), String::from("k8s")],
        ..ItemFilter::default()
    };
    assert_eq!(
        numbers(&all(&mut offline, ItemKind::Issue, &both)),
        vec![391, 412],
        "all labels must be there"
    );
    let by_author = ItemFilter {
        author: Some(String::from("tom-r")),
        ..ItemFilter::default()
    };
    assert_eq!(
        numbers(&all(&mut offline, ItemKind::Issue, &by_author)),
        vec![366, 409]
    );
    let by_assignee = ItemFilter {
        assignee: Some(String::from("mia-k")),
        ..ItemFilter::default()
    };
    assert_eq!(
        numbers(&all(&mut offline, ItemKind::Issue, &by_assignee)),
        vec![398, 412]
    );
}

#[test]
fn the_list_sorts_and_turns_around() {
    let (mut offline, _store) = copied();
    let most = all(&mut offline, ItemKind::Issue, &open(SortBy::Comments));
    assert_eq!(most.first().map(|i| i.number), Some(412), "three comments");
    assert_eq!(most.get(1).map(|i| i.number), Some(409), "one comment");
    let mut oldest_first = open(SortBy::Comments);
    oldest_first.ascending = true;
    let mut turned = all(&mut offline, ItemKind::Issue, &oldest_first);
    turned.reverse();
    assert_eq!(numbers(&turned), numbers(&most));
    assert_eq!(
        turned.iter().map(|i| i.number).collect::<Vec<_>>(),
        most.iter().map(|i| i.number).collect::<Vec<_>>(),
        "ascending is exactly the other way round"
    );
}

#[test]
fn a_page_past_the_end_is_empty_and_has_no_next() {
    let (mut offline, _store) = copied();
    let page = offline
        .items(&repo(), ItemKind::Issue, &ItemFilter::default(), 2)
        .expect("page 2");
    assert!(page.items.is_empty());
    assert!(!page.has_next);
    let zero = offline
        .items(&repo(), ItemKind::Issue, &ItemFilter::default(), 0)
        .expect("page 0 is page 1");
    assert_eq!(zero.items.len(), 7);
}

#[test]
fn the_conversation_reads_back_in_order() {
    let (mut offline, _store) = copied();
    let mut github = host();
    for number in [412, 431, 409] {
        let want = github
            .comments(&repo(), ItemKind::Issue, number, 1)
            .expect("host comments");
        let kind = if number == 431 {
            ItemKind::Change
        } else {
            ItemKind::Issue
        };
        let got = offline
            .comments(&repo(), kind, number, 1)
            .expect("offline comments");
        let bodies =
            |p: &Page<Comment>| -> Vec<String> { p.items.iter().map(|c| c.body.clone()).collect() };
        assert_eq!(bodies(&got), bodies(&want), "{number}");
        assert!(!got.has_next);
        let authors = |p: &Page<Comment>| -> Vec<Option<String>> {
            p.items
                .iter()
                .map(|c| c.author.as_ref().map(|a| a.login.clone()))
                .collect()
        };
        assert_eq!(authors(&got), authors(&want), "{number}");
    }
    let page = offline
        .comments(&repo(), ItemKind::Issue, 412, 1)
        .expect("comments");
    assert_eq!(page.items.len(), 3);
    let ids: Vec<&str> = page.items.iter().map(|c| c.id.as_str()).collect();
    assert!(ids.iter().all(|id| id.contains(':')), "{ids:?}");
    let mut unique = ids.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), 3, "every comment has its own id");
}

#[test]
fn the_comment_count_is_what_the_copy_holds() {
    let (mut offline, _store) = copied();
    let item = offline
        .item(&repo(), ItemKind::Issue, 412)
        .expect("issue 412");
    assert_eq!(item.comment_count, 3);
    let page = offline
        .comments(&repo(), ItemKind::Issue, 412, 1)
        .expect("comments");
    assert_eq!(page.items.len() as u32, item.comment_count);
}

#[test]
fn reviews_and_code_threads_read_back() {
    let (mut offline, _store) = copied();
    let reviews = offline.reviews(&repo(), 431).expect("reviews");
    assert_eq!(reviews.len(), 1);
    let review = reviews.first().expect("one review");
    assert_eq!(review.state, ReviewState::Approved);
    assert_eq!(
        review.author.as_ref().map(|a| a.login.as_str()),
        Some("lena-w")
    );
    assert!(review.body.starts_with("Looks good."));

    let change = offline
        .item(&repo(), ItemKind::Change, 431)
        .expect("pull 431")
        .change
        .expect("change data");
    assert_eq!(change.approvals.count, 1);
    assert_eq!(names(&change.approvals.by), vec![String::from("lena-w")]);

    let threads = offline.threads(&repo(), 431).expect("threads");
    assert_eq!(threads.len(), 2, "one with a reply and one alone");
    let discussed = threads
        .iter()
        .find(|t| {
            t.comments
                .first()
                .is_some_and(|c| c.body.contains("cap be configurable"))
        })
        .expect("the thread of the cap");
    assert_eq!(discussed.comments.len(), 2);
    assert!(discussed
        .comments
        .get(1)
        .is_some_and(|c| c.body.starts_with("A constant for now")));
    let anchor = discussed.anchor.as_ref().expect("anchor");
    assert_eq!(anchor.path, "internal/client.go");
    assert!(discussed.resolved.is_some());

    let none = offline.reviews(&repo(), 430).expect("reviews of 430");
    assert!(none.is_empty());
    assert!(offline.threads(&repo(), 430).expect("threads").is_empty());
}

#[test]
fn what_the_refs_do_not_hold_is_not_found() {
    let (mut offline, _store) = copied();
    let r = repo();
    assert!(matches!(offline.refs(&r), Err(ForgeError::NotFound)));
    assert!(matches!(
        offline.tree(&r, "main", ""),
        Err(ForgeError::NotFound)
    ));
    assert!(matches!(
        offline.file(&r, "main", "README.md"),
        Err(ForgeError::NotFound)
    ));
    assert!(matches!(offline.languages(&r), Err(ForgeError::NotFound)));
    assert!(matches!(offline.releases(&r, 1), Err(ForgeError::NotFound)));
    assert!(matches!(
        offline.commits(&r, "main", None, 1),
        Err(ForgeError::NotFound)
    ));
    assert!(matches!(
        offline.commit(&r, "9d41c07"),
        Err(ForgeError::NotFound)
    ));
    assert!(matches!(
        offline.change_commits(&r, 431, 1),
        Err(ForgeError::NotFound)
    ));
    assert!(matches!(
        offline.change_files(&r, 431, 1),
        Err(ForgeError::NotFound)
    ));
    assert!(matches!(
        offline.checks(&r, "9d41c07"),
        Err(ForgeError::NotFound)
    ));
    assert!(matches!(
        offline.runs(&r, None, 1),
        Err(ForgeError::NotFound)
    ));
    assert!(matches!(
        offline.run_jobs(&r, "1"),
        Err(ForgeError::NotFound)
    ));
    assert!(matches!(
        offline.job_log(&r, "1"),
        Err(ForgeError::NotFound)
    ));
    assert_eq!(offline.commit_count(&r, "main").expect("count"), None);
}

#[test]
fn an_item_the_copy_does_not_have_is_not_found() {
    let (mut offline, _store) = copied();
    let r = repo();
    assert!(matches!(
        offline.item(&r, ItemKind::Issue, 9_999),
        Err(ForgeError::NotFound)
    ));
    assert!(
        matches!(
            offline.item(&r, ItemKind::Change, 412),
            Err(ForgeError::NotFound)
        ),
        "412 is an issue"
    );
    assert!(matches!(
        offline.item(&r, ItemKind::Issue, 431),
        Err(ForgeError::NotFound)
    ));
    assert!(matches!(
        offline.comments(&r, ItemKind::Issue, 9_999, 1),
        Err(ForgeError::NotFound)
    ));
    assert!(matches!(
        offline.reviews(&r, 412),
        Err(ForgeError::NotFound)
    ));
    assert!(matches!(
        offline.threads(&r, 9_999),
        Err(ForgeError::NotFound)
    ));
}

#[test]
fn the_repository_page_says_how_many_issues_are_open() {
    let (mut offline, _store) = copied();
    let about = offline.repo(&repo()).expect("repo");
    assert_eq!(about.host, "github.com");
    assert_eq!(about.owner, "acme");
    assert_eq!(about.name, "payments-api");
    assert_eq!(about.open_issues, 7);
}

#[test]
fn an_empty_store_is_an_empty_copy_that_was_never_drained() {
    let store = ShardStore::new(MemRepo::new());
    let mut offline = OfflineProvider::load(&store, &hasher(), &ctx()).expect("load");
    assert_eq!(offline.counts(), (0, 0));
    assert_eq!(offline.drained_ms(), None);
    let page = offline
        .items(&repo(), ItemKind::Issue, &state(StateFilter::All), 1)
        .expect("page");
    assert!(page.items.is_empty());
    assert!(!page.has_next);
}

fn born_here(title: &str, nonce: u8) -> Pack {
    Pack {
        kind: EntityKind::Issue,
        entity: None,
        author: String::from("me"),
        lamport: 1_800_000_000_000,
        parents: Vec::new(),
        ops: vec![Op::Create {
            title: title.to_string(),
            body: String::from("written offline"),
            number: None,
            nonce: vec![nonce],
            pull: None,
        }],
        source: None,
    }
}

#[test]
fn an_item_born_here_is_listed_once_it_has_a_number() {
    let mut store = ShardStore::new(MemRepo::new());
    let sealed = seal(born_here("Offline idea", 1), &hasher(), None).expect("seal");
    store
        .append(std::slice::from_ref(&sealed))
        .expect("append");

    let before = OfflineProvider::load(&store, &hasher(), &ctx()).expect("load");
    assert_eq!(before.counts(), (0, 0), "no number yet, not listed");
    assert_eq!(
        before
            .notes()
            .0
            .iter()
            .map(|n| (n.what, n.seen))
            .collect::<Vec<_>>(),
        vec![("items without a number", 1)]
    );

    store
        .assign_numbers_local(
            &[Want {
                entity: sealed.id.clone(),
                kind: EntityKind::Issue,
                author: String::from("me"),
            }],
            0,
            2_000,
        )
        .expect("assign");
    let mut after = OfflineProvider::load(&store, &hasher(), &ctx()).expect("load");
    assert_eq!(after.counts(), (1, 0));
    assert!(after.notes().is_empty());
    let items = all(&mut after, ItemKind::Issue, &ItemFilter::default());
    let item = items.first().expect("one issue");
    assert_eq!(item.title, "Offline idea");
    assert_eq!(item.body, "written offline");
    assert_eq!(item.state, ItemState::Open);
    assert_eq!(item.display_ref, format!("#{}", item.number));
    assert_eq!(
        item.author.as_ref().map(|a| a.login.as_str()),
        Some("me"),
        "an author without a record in the people shows by its id"
    );
}

#[test]
fn the_op_text_is_the_pack_id_and_the_index() {
    let sealed = seal(born_here("x", 2), &hasher(), None).expect("seal");
    let op = OpRef {
        pack: sealed.id.clone(),
        index: 3,
    };
    assert_eq!(op_text(&op), format!("{}:3", id_text(&sealed.id)));
}

#[test]
fn the_offline_preset_offers_nothing_the_refs_cannot_do() {
    let caps = Capabilities::offline();
    for c in ALL {
        assert_eq!(caps.get(c), Cap::No, "{c:?}");
        assert!(!caps.offers(c), "{c:?}");
    }
}

#[test]
fn a_page_of_comments_holds_a_hundred() {
    assert_eq!(skipped(1, COMMENTS_PER_PAGE), 0);
    assert_eq!(skipped(0, COMMENTS_PER_PAGE), 0);
    assert_eq!(skipped(2, COMMENTS_PER_PAGE), 100);
    assert_eq!(skipped(3, PER_PAGE), 60);
    assert_eq!(skipped(u32::MAX, usize::MAX), usize::MAX, "no overflow");
}

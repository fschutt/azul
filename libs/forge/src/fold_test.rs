use super::*;

use azlin_cbor::{IntMapBuilder, Value};

use crate::algs::SHA384;
use crate::model::Side;
use crate::ops::seal;
use crate::testkit::FakeHasher;

struct World {
    hasher: FakeHasher,
    set: PackSet,
}

fn pk(
    kind: EntityKind,
    entity: Option<&HashId>,
    author: &str,
    lamport: u64,
    parents: &[&HashId],
    ops: Vec<Op>,
) -> Pack {
    Pack {
        kind,
        entity: entity.cloned(),
        author: author.to_string(),
        lamport,
        parents: parents.iter().map(|p| (*p).clone()).collect(),
        ops,
        source: None,
    }
}

impl World {
    fn new() -> Self {
        World {
            hasher: FakeHasher::new(),
            set: PackSet::new(),
        }
    }

    fn add(&mut self, pack: Pack) -> HashId {
        let sealed = seal(pack, &self.hasher, None).unwrap();
        let id = sealed.id.clone();
        self.set.insert(id.clone(), sealed.pack);
        id
    }

    fn create(&mut self, lamport: u64, title: &str) -> HashId {
        self.add(pk(
            EntityKind::Issue,
            None,
            "alice",
            lamport,
            &[],
            vec![Op::Create {
                title: title.to_string(),
                body: String::from("body"),
                number: Some(7),
                nonce: Vec::new(),
                pull: None,
            }],
        ))
    }

    fn create_pull(&mut self, lamport: u64) -> HashId {
        self.add(pk(
            EntityKind::Pull,
            None,
            "alice",
            lamport,
            &[],
            vec![Op::Create {
                title: String::from("Fix the flicker"),
                body: String::new(),
                number: Some(3),
                nonce: Vec::new(),
                pull: Some(PullInfo {
                    base: String::from("main"),
                    head: String::from("fix"),
                    head_sha: None,
                    draft: true,
                }),
            }],
        ))
    }

    fn follow(
        &mut self,
        entity: &HashId,
        author: &str,
        lamport: u64,
        parents: &[&HashId],
        ops: Vec<Op>,
    ) -> HashId {
        let kind = self.set.get(entity).map_or(EntityKind::Issue, |p| p.kind);
        self.add(pk(kind, Some(entity), author, lamport, parents, ops))
    }

    fn fold(&self, entity: &HashId) -> Entity {
        fold(&self.set, entity).unwrap()
    }
}

fn items(set: &PackSet) -> Vec<(HashId, Pack)> {
    set.packs
        .iter()
        .map(|(id, p)| (id.clone(), p.clone()))
        .collect()
}

fn set_of(items: &[(HashId, Pack)]) -> PackSet {
    let mut set = PackSet::new();
    for (id, pack) in items {
        set.insert(id.clone(), pack.clone());
    }
    set
}

fn label(name: &str, add: bool) -> Op {
    Op::Label {
        name: name.to_string(),
        add,
    }
}

fn comment(body: &str) -> Op {
    Op::Comment {
        body: body.to_string(),
        reply_to: None,
    }
}

fn at(pack: &HashId, index: u32) -> OpRef {
    OpRef {
        pack: pack.clone(),
        index,
    }
}

fn anchor() -> Anchor {
    Anchor {
        commit: String::from("abc123"),
        path: String::from("src/lib.rs"),
        side: Side::New,
        start_line: Some(4),
        end_line: None,
        context: vec![String::from("let x = 1;")],
    }
}

fn has_problem(e: &Entity, kind: &ProblemKind) -> bool {
    e.problems.iter().any(|p| &p.kind == kind)
}

#[test]
fn a_created_issue_reads_back() {
    let mut w = World::new();
    let c = w.create(1000, "Crash");
    let e = w.fold(&c);
    assert_eq!(e.id, c);
    assert_eq!(e.kind, EntityKind::Issue);
    assert!(e.complete);
    assert!(!e.deleted);
    assert_eq!(e.title, "Crash");
    assert_eq!(e.body, "body");
    assert_eq!(e.number, Some(7));
    assert_eq!(e.author, "alice");
    assert_eq!(e.created, 1000);
    assert_eq!(e.lamport_max, 1000);
    assert_eq!(e.state, ItemState::Open);
    assert_eq!(e.heads, vec![c.clone()]);
    assert!(e.problems.is_empty());
}

#[test]
fn an_unknown_entity_is_none() {
    let w = World::new();
    assert!(fold(
        &w.set,
        &HashId {
            alg: SHA384,
            digest: vec![1; 48]
        }
    )
    .is_none());
}

#[test]
fn the_last_title_wins_whatever_the_arrival_order() {
    let mut w = World::new();
    let c = w.create(1000, "Start");
    w.follow(
        &c,
        "bob",
        2000,
        &[&c],
        vec![Op::SetTitle(String::from("One"))],
    );
    w.follow(
        &c,
        "carol",
        3000,
        &[&c],
        vec![Op::SetTitle(String::from("Two"))],
    );
    let all = items(&w.set);
    let mut reversed = all.clone();
    reversed.reverse();
    let a = fold(&set_of(&all), &c).unwrap();
    let b = fold(&set_of(&reversed), &c).unwrap();
    assert_eq!(a.title, "Two");
    assert_eq!(a, b);
}

#[test]
fn equal_clocks_are_ordered_by_the_pack_id() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    let a = w.follow(
        &c,
        "bob",
        2000,
        &[&c],
        vec![Op::SetTitle(String::from("A"))],
    );
    let b = w.follow(
        &c,
        "carol",
        2000,
        &[&c],
        vec![Op::SetTitle(String::from("B"))],
    );
    let winner = if a > b { "A" } else { "B" };
    assert_eq!(w.fold(&c).title, winner);
    let mut reversed = items(&w.set);
    reversed.reverse();
    assert_eq!(fold(&set_of(&reversed), &c).unwrap().title, winner);
}

#[test]
fn fields_take_the_last_value() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    w.follow(
        &c,
        "bob",
        2000,
        &[&c],
        vec![
            Op::SetState {
                state: ItemState::Closed,
                reason: Some(String::from("completed")),
            },
            Op::Milestone(Some(String::from("v1"))),
            Op::Lock {
                locked: true,
                reason: Some(String::from("heated")),
            },
        ],
    );
    let mid = w.fold(&c);
    assert_eq!(mid.state, ItemState::Closed);
    assert_eq!(mid.state_reason.as_deref(), Some("completed"));
    assert_eq!(mid.milestone.as_deref(), Some("v1"));
    assert!(mid.locked);
    assert_eq!(mid.lock_reason.as_deref(), Some("heated"));

    w.follow(
        &c,
        "carol",
        3000,
        &[&c],
        vec![
            Op::SetState {
                state: ItemState::Open,
                reason: None,
            },
            Op::Milestone(None),
            Op::Lock {
                locked: false,
                reason: None,
            },
            Op::Number(9),
        ],
    );
    let e = w.fold(&c);
    assert_eq!(e.state, ItemState::Open);
    assert_eq!(e.state_reason, None);
    assert_eq!(e.milestone, None);
    assert!(!e.locked);
    assert_eq!(e.number, Some(9));
}

#[test]
fn a_remove_covers_the_add_it_saw() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    let a = w.follow(&c, "bob", 2000, &[&c], vec![label("bug", true)]);
    assert!(w.fold(&c).labels.contains("bug"));
    w.follow(&c, "carol", 3000, &[&a], vec![label("bug", false)]);
    assert!(w.fold(&c).labels.is_empty());
}

#[test]
fn a_remove_that_did_not_see_the_add_loses_to_it() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    // Both follow the creation; neither saw the other. The remove is even later by the clock.
    w.follow(&c, "bob", 2000, &[&c], vec![label("bug", true)]);
    w.follow(&c, "carol", 9000, &[&c], vec![label("bug", false)]);
    assert!(w.fold(&c).labels.contains("bug"));
}

#[test]
fn an_add_after_a_remove_brings_the_label_back() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    let a = w.follow(&c, "bob", 2000, &[&c], vec![label("bug", true)]);
    let r = w.follow(&c, "carol", 3000, &[&a], vec![label("bug", false)]);
    w.follow(&c, "bob", 4000, &[&r], vec![label("bug", true)]);
    assert!(w.fold(&c).labels.contains("bug"));
}

#[test]
fn a_parent_with_a_later_clock_does_not_count_as_seen() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    let add = w.follow(&c, "bob", 3000, &[&c], vec![label("bug", true)]);
    // The remove names the add as its parent but has an earlier clock: a broken or hostile
    // writer. The add is not counted as seen, so it survives, and the fold says why.
    let remove = w.follow(&c, "carol", 2000, &[&add], vec![label("bug", false)]);
    let e = w.fold(&c);
    assert!(e.labels.contains("bug"));
    assert!(e.problems.contains(&Problem {
        pack: remove,
        index: 0,
        kind: ProblemKind::ParentNotEarlier(add)
    }));
    let mut reversed = items(&w.set);
    reversed.reverse();
    assert_eq!(fold(&set_of(&reversed), &c).unwrap(), e);
}

#[test]
fn inside_one_pack_the_order_of_ops_counts() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    w.follow(
        &c,
        "bob",
        2000,
        &[&c],
        vec![
            label("gone", true),
            label("gone", false),
            label("back", false),
            label("back", true),
        ],
    );
    let e = w.fold(&c);
    assert!(!e.labels.contains("gone"));
    assert!(e.labels.contains("back"));
}

#[test]
fn a_remove_of_what_was_never_added_does_nothing() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    w.follow(&c, "bob", 2000, &[&c], vec![label("ghost", false)]);
    assert!(w.fold(&c).labels.is_empty());
}

#[test]
fn assignees_and_links_are_sets_too() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    let a = w.follow(
        &c,
        "bob",
        2000,
        &[&c],
        vec![
            Op::Assignee {
                who: String::from("import:github.com:1"),
                add: true,
            },
            Op::Assignee {
                who: String::from("import:github.com:2"),
                add: true,
            },
            Op::Link {
                kind: LinkKind::Closes,
                to: String::from("#12"),
                add: true,
            },
            Op::Link {
                kind: LinkKind::Blocks,
                to: String::from("#13"),
                add: true,
            },
        ],
    );
    w.follow(
        &c,
        "carol",
        3000,
        &[&a],
        vec![
            Op::Assignee {
                who: String::from("import:github.com:2"),
                add: false,
            },
            Op::Link {
                kind: LinkKind::Blocks,
                to: String::from("#13"),
                add: false,
            },
        ],
    );
    let e = w.fold(&c);
    assert_eq!(
        e.assignees.iter().cloned().collect::<Vec<_>>(),
        vec![String::from("import:github.com:1")]
    );
    assert_eq!(
        e.links.iter().cloned().collect::<Vec<_>>(),
        vec![(LinkKind::Closes, String::from("#12"))]
    );
}

fn react(target: Target, content: &str, add: bool) -> Op {
    Op::React {
        target,
        content: content.to_string(),
        add,
    }
}

#[test]
fn reactions_belong_to_the_person_who_gave_them() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    let a = w.follow(
        &c,
        "alice",
        2000,
        &[&c],
        vec![react(Target::Body, "+1", true)],
    );
    w.follow(
        &c,
        "bob",
        2100,
        &[&c],
        vec![react(Target::Body, "+1", true)],
    );
    let both = w.fold(&c);
    let who = both
        .reactions
        .get(&Target::Body)
        .and_then(|m| m.get("+1"))
        .unwrap();
    assert_eq!(who.len(), 2);
    w.follow(
        &c,
        "alice",
        3000,
        &[&a],
        vec![react(Target::Body, "+1", false)],
    );
    let one = w.fold(&c);
    let who = one
        .reactions
        .get(&Target::Body)
        .and_then(|m| m.get("+1"))
        .unwrap();
    assert_eq!(
        who.iter().cloned().collect::<Vec<_>>(),
        vec![String::from("bob")]
    );
}

#[test]
fn a_reaction_to_a_comment_that_is_not_there_is_a_problem() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    let p = w.follow(
        &c,
        "alice",
        2000,
        &[&c],
        vec![react(Target::Op(at(&hid(40), 0)), "+1", true)],
    );
    let e = w.fold(&c);
    assert!(e.reactions.is_empty());
    assert!(e.problems.contains(&Problem {
        pack: p,
        index: 0,
        kind: ProblemKind::BadTarget
    }));
}

fn hid(n: u8) -> HashId {
    HashId {
        alg: SHA384,
        digest: vec![n; 48],
    }
}

#[test]
fn comments_are_listed_in_clock_order() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    w.follow(&c, "bob", 3000, &[&c], vec![comment("second")]);
    w.follow(&c, "carol", 2000, &[&c], vec![comment("first")]);
    let e = w.fold(&c);
    let bodies: Vec<&str> = e.comments.iter().map(|c| c.body.as_str()).collect();
    assert_eq!(bodies, vec!["first", "second"]);
    assert_eq!(e.comments.first().map(|c| c.author.as_str()), Some("carol"));
}

#[test]
fn an_edit_changes_a_comment_and_marks_it() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    let k = w.follow(&c, "bob", 2000, &[&c], vec![comment("typo")]);
    w.follow(
        &c,
        "bob",
        3000,
        &[&k],
        vec![Op::Edit {
            target: Target::Op(at(&k, 0)),
            text: String::from("fixed"),
        }],
    );
    let e = w.fold(&c);
    let view = e.comments.first().unwrap();
    assert_eq!(view.body, "fixed");
    assert!(view.edited);
    assert!(!view.deleted);
}

#[test]
fn a_deleted_comment_stays_a_tombstone() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    let k = w.follow(&c, "bob", 2000, &[&c], vec![comment("oops")]);
    let d = w.follow(
        &c,
        "bob",
        3000,
        &[&k],
        vec![Op::Delete {
            target: Target::Op(at(&k, 0)),
        }],
    );
    w.follow(
        &c,
        "bob",
        4000,
        &[&d],
        vec![Op::Edit {
            target: Target::Op(at(&k, 0)),
            text: String::from("back again"),
        }],
    );
    let e = w.fold(&c);
    let view = e.comments.first().unwrap();
    assert!(view.deleted);
    assert_eq!(view.body, "");
    assert_eq!(e.comments.len(), 1);
}

#[test]
fn an_edit_of_something_that_is_not_there_is_a_problem() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    let p = w.follow(
        &c,
        "bob",
        2000,
        &[&c],
        vec![
            Op::Edit {
                target: Target::Op(at(&hid(41), 3)),
                text: String::from("x"),
            },
            Op::Delete {
                target: Target::Op(at(&hid(41), 3)),
            },
            Op::Resolve {
                thread: at(&hid(41), 3),
                resolved: true,
            },
        ],
    );
    let e = w.fold(&c);
    for index in 0..3 {
        assert!(e.problems.contains(&Problem {
            pack: p.clone(),
            index,
            kind: ProblemKind::BadTarget
        }));
    }
}

#[test]
fn the_description_can_be_edited_and_the_whole_item_deleted() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    let a = w.follow(
        &c,
        "alice",
        2000,
        &[&c],
        vec![Op::Edit {
            target: Target::Body,
            text: String::from("new text"),
        }],
    );
    assert_eq!(w.fold(&c).body, "new text");
    let d = w.follow(
        &c,
        "alice",
        3000,
        &[&a],
        vec![Op::Delete {
            target: Target::Body,
        }],
    );
    assert!(w.fold(&c).deleted);
    w.follow(
        &c,
        "alice",
        4000,
        &[&d],
        vec![Op::Edit {
            target: Target::Body,
            text: String::from("after the delete"),
        }],
    );
    let e = w.fold(&c);
    assert!(e.deleted);
    assert_eq!(e.body, "new text");
}

#[test]
fn a_thread_gathers_its_replies_and_can_be_resolved_and_reopened() {
    let mut w = World::new();
    let c = w.create_pull(1000);
    let t = w.follow(
        &c,
        "bob",
        2000,
        &[&c],
        vec![Op::Thread {
            anchor: anchor(),
            body: String::from("why?"),
        }],
    );
    let tref = at(&t, 0);
    let r = w.follow(
        &c,
        "alice",
        3000,
        &[&t],
        vec![Op::Comment {
            body: String::from("because"),
            reply_to: Some(tref.clone()),
        }],
    );
    let e = w.fold(&c);
    assert_eq!(e.threads.len(), 1);
    assert!(e.comments.is_empty());
    let thread = e.threads.first().unwrap();
    assert_eq!(thread.anchor, anchor());
    assert!(!thread.resolved);
    let bodies: Vec<&str> = thread.comments.iter().map(|c| c.body.as_str()).collect();
    assert_eq!(bodies, vec!["why?", "because"]);

    let done = w.follow(
        &c,
        "bob",
        4000,
        &[&r],
        vec![Op::Resolve {
            thread: tref.clone(),
            resolved: true,
        }],
    );
    assert!(w.fold(&c).threads.first().unwrap().resolved);
    w.follow(
        &c,
        "alice",
        5000,
        &[&done],
        vec![Op::Resolve {
            thread: tref,
            resolved: false,
        }],
    );
    assert!(!w.fold(&c).threads.first().unwrap().resolved);
}

#[test]
fn a_deleted_thread_is_marked_with_its_first_comment() {
    let mut w = World::new();
    let c = w.create_pull(1000);
    let t = w.follow(
        &c,
        "bob",
        2000,
        &[&c],
        vec![Op::Thread {
            anchor: anchor(),
            body: String::from("why?"),
        }],
    );
    w.follow(
        &c,
        "bob",
        3000,
        &[&t],
        vec![Op::Delete {
            target: Target::Op(at(&t, 0)),
        }],
    );
    let e = w.fold(&c);
    let thread = e.threads.first().unwrap();
    assert!(thread.deleted);
    assert!(thread.comments.first().unwrap().deleted);
    assert_eq!(thread.comments.first().unwrap().body, "");
}

#[test]
fn a_reply_to_a_missing_thread_is_a_problem_and_is_not_shown() {
    let mut w = World::new();
    let c = w.create_pull(1000);
    let p = w.follow(
        &c,
        "alice",
        2000,
        &[&c],
        vec![Op::Comment {
            body: String::from("lost"),
            reply_to: Some(at(&hid(42), 0)),
        }],
    );
    let e = w.fold(&c);
    assert!(e.comments.is_empty());
    assert!(e.threads.is_empty());
    assert!(e.problems.contains(&Problem {
        pack: p,
        index: 0,
        kind: ProblemKind::BadTarget
    }));
}

#[test]
fn reviews_are_listed_and_can_be_edited() {
    let mut w = World::new();
    let c = w.create_pull(1000);
    let r = w.follow(
        &c,
        "bob",
        2000,
        &[&c],
        vec![Op::Review {
            state: ReviewState::ChangesRequested,
            body: String::from("please fix"),
            commit: Some(String::from("abc123")),
        }],
    );
    let a = w.follow(
        &c,
        "carol",
        3000,
        &[&r],
        vec![Op::Review {
            state: ReviewState::Approved,
            body: String::from("lgtm"),
            commit: None,
        }],
    );
    w.follow(
        &c,
        "bob",
        4000,
        &[&a],
        vec![Op::Edit {
            target: Target::Op(at(&r, 0)),
            text: String::from("please fix the flicker"),
        }],
    );
    let e = w.fold(&c);
    assert_eq!(e.reviews.len(), 2);
    let first = e.reviews.first().unwrap();
    assert_eq!(first.state, ReviewState::ChangesRequested);
    assert_eq!(first.body, "please fix the flicker");
    assert!(first.edited);
    assert_eq!(first.commit.as_deref(), Some("abc123"));
    assert_eq!(
        e.reviews.get(1).map(|v| v.state),
        Some(ReviewState::Approved)
    );
}

#[test]
fn attachments_are_listed_and_can_be_deleted() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    let a = w.follow(
        &c,
        "bob",
        2000,
        &[&c],
        vec![
            Op::Attach {
                name: String::from("a.png"),
                mime: String::from("image/png"),
                size: 10,
                digest: None,
                url: Some(String::from("https://example.test/a.png")),
            },
            Op::Attach {
                name: String::from("b.png"),
                mime: String::from("image/png"),
                size: 20,
                digest: Some(hid(5)),
                url: None,
            },
        ],
    );
    w.follow(
        &c,
        "bob",
        3000,
        &[&a],
        vec![Op::Delete {
            target: Target::Op(at(&a, 1)),
        }],
    );
    let e = w.fold(&c);
    assert_eq!(e.attachments.len(), 2);
    assert!(!e.attachments.first().unwrap().deleted);
    assert!(e.attachments.get(1).unwrap().deleted);
    assert!(e.problems.is_empty());
}

#[test]
fn merged_is_for_pull_requests_and_a_draft_flag_too() {
    let mut w = World::new();
    let issue = w.create(1000, "T");
    let p = w.follow(
        &issue,
        "bob",
        2000,
        &[&issue],
        vec![
            Op::SetState {
                state: ItemState::Merged,
                reason: None,
            },
            Op::Draft(true),
            Op::Head(String::from("abc")),
        ],
    );
    let e = w.fold(&issue);
    assert_eq!(e.state, ItemState::Open);
    assert!(e.pull.is_none());
    for (index, code) in [(0, 6), (1, 17), (2, 18)] {
        assert!(e.problems.contains(&Problem {
            pack: p.clone(),
            index,
            kind: ProblemKind::WrongKind(code)
        }));
    }

    let pull = w.create_pull(1000);
    let first = w.fold(&pull);
    assert!(first.pull.as_ref().unwrap().draft);
    w.follow(
        &pull,
        "bob",
        2000,
        &[&pull],
        vec![
            Op::Draft(false),
            Op::Head(String::from("0123abcd")),
            Op::SetState {
                state: ItemState::Merged,
                reason: None,
            },
        ],
    );
    let e = w.fold(&pull);
    assert_eq!(e.kind, EntityKind::Pull);
    assert_eq!(e.state, ItemState::Merged);
    let info = e.pull.unwrap();
    assert!(!info.draft);
    assert_eq!(info.head_sha.as_deref(), Some("0123abcd"));
    assert_eq!(info.base, "main");
    assert!(e.problems.is_empty());
}

#[test]
fn an_unknown_op_is_reported_and_the_rest_still_folds() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    let raw = IntMapBuilder::new()
        .put(1, Value::Uint(99))
        .build()
        .unwrap();
    let p = w.follow(
        &c,
        "bob",
        2000,
        &[&c],
        vec![Op::Unknown { code: 99, raw }, label("bug", true)],
    );
    let e = w.fold(&c);
    assert!(e.labels.contains("bug"));
    assert!(e.problems.contains(&Problem {
        pack: p,
        index: 0,
        kind: ProblemKind::UnknownOp(99)
    }));
}

#[test]
fn a_missing_parent_is_reported_and_the_pack_is_still_read() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    let lost = hid(55);
    let p = w.follow(&c, "bob", 2000, &[&lost], vec![label("bug", true)]);
    let e = w.fold(&c);
    assert!(e.labels.contains("bug"));
    assert!(e.problems.contains(&Problem {
        pack: p,
        index: 0,
        kind: ProblemKind::MissingParent(lost)
    }));
}

#[test]
fn an_entity_without_its_creating_pack_is_partial() {
    let mut w = World::new();
    let ghost = hid(77);
    let p = w.add(pk(
        EntityKind::Issue,
        Some(&ghost),
        "bob",
        2000,
        &[],
        vec![label("x", true), comment("hello")],
    ));
    let e = fold(&w.set, &ghost).unwrap();
    assert!(!e.complete);
    assert_eq!(e.title, "");
    assert!(e.labels.contains("x"));
    assert_eq!(e.comments.len(), 1);
    assert!(has_problem(&e, &ProblemKind::NoCreate));
    assert_eq!(e.heads, vec![p]);
}

#[test]
fn a_create_that_is_not_the_first_op_is_stray() {
    let mut w = World::new();
    let c = w.create(1000, "Real");
    let p = w.follow(
        &c,
        "mallory",
        2000,
        &[&c],
        vec![Op::Create {
            title: String::from("Fake"),
            body: String::new(),
            number: None,
            nonce: Vec::new(),
            pull: None,
        }],
    );
    let e = w.fold(&c);
    assert_eq!(e.title, "Real");
    assert!(e.problems.contains(&Problem {
        pack: p,
        index: 0,
        kind: ProblemKind::StrayCreate
    }));
}

#[test]
fn a_creating_pack_without_a_create_is_not_complete() {
    let mut w = World::new();
    let id = w.add(pk(
        EntityKind::Issue,
        None,
        "bob",
        1000,
        &[],
        vec![label("x", true)],
    ));
    let e = fold(&w.set, &id).unwrap();
    assert!(!e.complete);
    assert!(has_problem(&e, &ProblemKind::NoCreate));
    assert!(e.labels.contains("x"));
}

#[test]
fn a_pack_of_the_other_kind_is_skipped() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    let p = w.add(pk(
        EntityKind::Pull,
        Some(&c),
        "bob",
        2000,
        &[&c],
        vec![label("bug", true)],
    ));
    let e = w.fold(&c);
    assert!(e.labels.is_empty());
    assert!(e.problems.contains(&Problem {
        pack: p,
        index: 0,
        kind: ProblemKind::KindMismatch
    }));
}

#[test]
fn two_entities_in_one_set_fold_apart() {
    let mut w = World::new();
    let a = w.create(1000, "First");
    let b = w.create(1001, "Second");
    w.follow(&a, "bob", 2000, &[&a], vec![label("only-a", true)]);
    w.follow(&b, "bob", 2000, &[&b], vec![label("only-b", true)]);
    assert_eq!(
        w.fold(&a).labels.iter().next().map(String::as_str),
        Some("only-a")
    );
    assert_eq!(
        w.fold(&b).labels.iter().next().map(String::as_str),
        Some("only-b")
    );
    let mut ids = w.set.entities();
    let mut expected = vec![a, b];
    ids.sort();
    expected.sort();
    assert_eq!(ids, expected);
}

#[test]
fn the_heads_are_the_packs_nobody_follows() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    let a = w.follow(&c, "bob", 2000, &[&c], vec![comment("a")]);
    let b = w.follow(&c, "carol", 2000, &[&c], vec![comment("b")]);
    let mut both = vec![a.clone(), b.clone()];
    both.sort();
    assert_eq!(w.fold(&c).heads, both);
    let d = w.follow(&c, "dave", 3000, &[&a, &b], vec![comment("d")]);
    assert_eq!(w.fold(&c).heads, vec![d]);
}

#[test]
fn a_new_pack_follows_the_heads_and_the_clock() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    let k = w.follow(&c, "bob", 2000, &[&c], vec![comment("a")]);
    let e = w.fold(&c);

    let soon = Pack::follow(&e, "me", 1500, vec![label("x", true)]);
    assert_eq!(soon.lamport, 2001);
    assert_eq!(soon.parents, vec![k.clone()]);
    assert_eq!(soon.entity, Some(c.clone()));
    assert_eq!(soon.kind, EntityKind::Issue);

    let late = Pack::follow(&e, "me", 5000, vec![label("x", true)]);
    assert_eq!(late.lamport, 5000);

    let id = w.add(late);
    assert_eq!(w.fold(&c).heads, vec![id]);
}

#[test]
fn an_imported_pack_twice_is_one_pack_and_keeps_its_source() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    let mut p = pk(
        EntityKind::Issue,
        Some(&c),
        "import:github.com:1001",
        1_700_000_000_000,
        &[&c],
        vec![comment("from github")],
    );
    p.source = Some(Source {
        forge: String::from("github"),
        host: String::from("github.com"),
        remote_id: String::from("IC_1"),
        updated_at: 1_700_000_000_000,
    });
    let again = p.clone();
    let id = w.add(p);
    assert_eq!(w.set.len(), 2);
    let id2 = w.add(again);
    assert_eq!(id, id2);
    assert_eq!(w.set.len(), 2);
    let e = w.fold(&c);
    let view = e.comments.first().unwrap();
    assert_eq!(
        view.source.as_ref().map(|s| s.remote_id.as_str()),
        Some("IC_1")
    );
    assert_eq!(view.author, "import:github.com:1001");
}

#[test]
fn the_union_of_two_sets_is_the_merge() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    let a = w.follow(&c, "bob", 2000, &[&c], vec![label("bug", true)]);
    w.follow(&c, "carol", 2500, &[&c], vec![comment("hi")]);
    w.follow(
        &c,
        "dave",
        3000,
        &[&a],
        vec![label("bug", false), Op::SetTitle(String::from("New"))],
    );
    let all = items(&w.set);
    let reference = w.fold(&c);

    // The creator's device has the first half; the other device has the rest and shares the create.
    let (left, right) = all.split_at(2);
    let mut one = set_of(left);
    let mut two = set_of(right);
    two.insert(c.clone(), w.set.get(&c).unwrap().clone());
    let theirs = two.clone();
    let added = one.merge(&theirs);
    assert!(added >= 1);
    assert_eq!(fold(&one, &c).unwrap(), reference);
    // The other way round.
    two.merge(&set_of(left));
    assert_eq!(fold(&two, &c).unwrap(), reference);
    assert_eq!(one, two);
    // Merging again changes nothing.
    assert_eq!(one.merge(&theirs), 0);
    assert_eq!(one.len(), all.len());
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % (n.max(1) as u64)).unwrap_or(0)
    }

    fn shuffle<T>(&mut self, list: &mut [T]) {
        for i in (1..list.len()).rev() {
            let j = self.below(i + 1);
            list.swap(i, j);
        }
    }
}

/// A made-up history: `n` packs, each following one to three earlier ones (not only the heads, so
/// there are concurrent edits), with clocks that tie on purpose.
fn scenario(seed: u64, n: usize) -> (World, HashId) {
    let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut w = World::new();
    let entity = w.create(1000, "Start");
    let mut ids = vec![entity.clone()];
    let mut clocks = vec![1000_u64];
    let mut comments: Vec<OpRef> = Vec::new();
    let names = ["bug", "ui", "perf"];
    for i in 0..n {
        let mut parents: Vec<HashId> = Vec::new();
        let mut top = 0;
        for _ in 0..=rng.below(3) {
            let k = rng.below(ids.len());
            if let Some(id) = ids.get(k) {
                if !parents.contains(id) {
                    parents.push(id.clone());
                }
                top = top.max(clocks.get(k).copied().unwrap_or(0));
            }
        }
        let lamport = top + 1 + rng.below(3) as u64;
        let mut ops = vec![comment(&format!("c{i}"))];
        for _ in 0..rng.below(3) {
            let name = names.get(rng.below(names.len())).copied().unwrap_or("bug");
            let add = rng.below(2) == 0;
            let op = match rng.below(9) {
                0 | 1 => label(name, add),
                2 => Op::Assignee {
                    who: format!("user{}", rng.below(3)),
                    add,
                },
                3 => Op::SetTitle(format!("t{}", rng.below(4))),
                4 => Op::SetState {
                    state: if add {
                        ItemState::Open
                    } else {
                        ItemState::Closed
                    },
                    reason: None,
                },
                5 => react(Target::Body, "+1", add),
                6 => match comments.get(rng.below(comments.len().max(1))) {
                    Some(r) => Op::Edit {
                        target: Target::Op(r.clone()),
                        text: format!("e{}", rng.below(5)),
                    },
                    None => label(name, add),
                },
                7 => Op::Milestone(if add {
                    Some(format!("m{}", rng.below(3)))
                } else {
                    None
                }),
                _ => match comments.get(rng.below(comments.len().max(1))) {
                    Some(r) => react(Target::Op(r.clone()), "heart", add),
                    None => label(name, add),
                },
            };
            ops.push(op);
        }
        let author = format!("user{}", rng.below(4));
        let parent_refs: Vec<&HashId> = parents.iter().collect();
        let id = w.follow(&entity, &author, lamport, &parent_refs, ops);
        comments.push(OpRef {
            pack: id.clone(),
            index: 0,
        });
        ids.push(id);
        clocks.push(lamport);
    }
    (w, entity)
}

#[test]
fn any_arrival_order_gives_the_same_issue() {
    for seed in 1..=25 {
        let (w, entity) = scenario(seed, 40);
        let reference = w.fold(&entity);
        assert_eq!(reference.comments.len(), 40, "seed {seed}");
        assert!(
            reference.problems.is_empty(),
            "seed {seed}: {:?}",
            reference.problems
        );
        let mut rng = Rng(seed + 1000);
        let mut all = items(&w.set);
        for round in 0..6 {
            rng.shuffle(&mut all);
            let got = fold(&set_of(&all), &entity).unwrap();
            assert_eq!(got, reference, "seed {seed} round {round}");
        }
    }
}

#[test]
fn any_split_and_union_gives_the_same_issue() {
    for seed in 1..=25 {
        let (w, entity) = scenario(seed, 40);
        let reference = w.fold(&entity);
        let mut rng = Rng(seed + 5000);
        let mut left = PackSet::new();
        let mut right = PackSet::new();
        for (id, pack) in items(&w.set) {
            // A pack may be on one device, the other, or both.
            match rng.below(3) {
                0 => {
                    left.insert(id, pack);
                }
                1 => {
                    right.insert(id, pack);
                }
                _ => {
                    left.insert(id.clone(), pack.clone());
                    right.insert(id, pack);
                }
            }
        }
        let mut a = left.clone();
        a.merge(&right);
        let mut b = right.clone();
        b.merge(&left);
        assert_eq!(a, b, "seed {seed}");
        assert_eq!(fold(&a, &entity).unwrap(), reference, "seed {seed}");
        assert_eq!(fold(&b, &entity).unwrap(), reference, "seed {seed}");
    }
}

/// The strict ancestors of `id`, found by growing the set until it stops growing. A different way
/// from the one the fold uses.
fn oracle_past(set: &PackSet, id: &HashId) -> BTreeSet<HashId> {
    let mut known: BTreeSet<HashId> = set
        .get(id)
        .map(|p| p.parents.iter().cloned().collect())
        .unwrap_or_default();
    loop {
        let mut grown = known.clone();
        for k in &known {
            if let Some(p) = set.get(k) {
                grown.extend(p.parents.iter().cloned());
            }
        }
        if grown == known {
            return known;
        }
        known = grown;
    }
}

/// The labels by the definition: present when some add has no remove that saw it.
fn oracle_labels(set: &PackSet, entity: &HashId) -> BTreeSet<String> {
    let mut adds: Vec<(String, HashId, usize)> = Vec::new();
    let mut removes: Vec<(String, HashId, usize)> = Vec::new();
    for (id, pack) in &set.packs {
        if pack.entity.as_ref() != Some(entity) {
            continue;
        }
        for (i, op) in pack.ops.iter().enumerate() {
            if let Op::Label { name, add } = op {
                let rec = (name.clone(), id.clone(), i);
                if *add {
                    adds.push(rec);
                } else {
                    removes.push(rec);
                }
            }
        }
    }
    let mut out = BTreeSet::new();
    for (name, apack, aindex) in &adds {
        let covered = removes.iter().any(|(rname, rpack, rindex)| {
            rname == name
                && if rpack == apack {
                    rindex > aindex
                } else {
                    oracle_past(set, rpack).contains(apack)
                }
        });
        if !covered {
            out.insert(name.clone());
        }
    }
    out
}

#[test]
fn the_labels_are_what_the_definition_says() {
    let mut seen_some = false;
    let mut seen_none = false;
    for seed in 1..=40 {
        let (w, entity) = scenario(seed, 30);
        let e = w.fold(&entity);
        assert_eq!(e.labels, oracle_labels(&w.set, &entity), "seed {seed}");
        seen_some |= !e.labels.is_empty();
        seen_none |= e.labels.len() < 3;
    }
    // The scenarios are not all the same trivial answer.
    assert!(seen_some);
    assert!(seen_none);
}

#[test]
fn the_fold_is_the_same_when_run_twice() {
    let (w, entity) = scenario(7, 30);
    assert_eq!(w.fold(&entity), w.fold(&entity));
}

#[test]
fn an_insert_of_a_known_pack_is_reported_as_not_new() {
    let mut w = World::new();
    let c = w.create(1000, "T");
    let pack = w.set.get(&c).unwrap().clone();
    assert!(!w.set.insert(c, pack));
    assert_eq!(w.set.len(), 1);
    assert!(!w.set.is_empty());
}

#[test]
fn a_long_chain_folds_without_trouble() {
    // A thousand edits in a row: the past of the last remove is the whole chain.
    let mut w = World::new();
    let c = w.create(1000, "T");
    let mut last = c.clone();
    for i in 0..1000_u64 {
        let ops = if i % 2 == 0 {
            vec![label("flip", true)]
        } else {
            vec![label("flip", false)]
        };
        last = w.follow(&c, "bob", 2000 + i, &[&last], ops);
    }
    let e = w.fold(&c);
    // The last op of the chain is a remove (index 999 is odd), and it saw everything.
    assert!(e.labels.is_empty());
    assert_eq!(e.heads, vec![last]);
    assert_eq!(e.lamport_max, 2999);
}

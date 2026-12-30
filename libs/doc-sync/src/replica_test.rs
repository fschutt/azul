//! The property suite: random edits of several people, every fault there is, and at the end one document.

use std::sync::Arc;

use crate::{
    merge3,
    op::{Kind, Owner, Place, Value},
    outside::Nobody,
    session::Pace,
    sim::{body, person, slides, tick, Rng, World},
    state::{Role, ITEMS_ALL, LIVE},
    Attrs, Node, Refused, Replica, Unsent,
};

/// One world: `steps` random things happen to `people`, then everything calms down and is compared.
fn run(seed: u64, people: u8, steps: u64, chaos: bool) -> [u64; 3] {
    let mut w = World::new(seed, people);
    let mut rng = Rng(seed ^ 0xabcdef);
    if chaos {
        let mut s = w.shared.borrow_mut();
        (s.noise, s.faults) = (4 + rng.below(20), 5 + rng.below(30));
    }
    // Every second world snapshots and lets go all the time: what takes months takes minutes there.
    if seed % 2 == 1 {
        w.set_pace(Pace {
            line_every: rng.below(3_000),
            snapshot_every: 2 + rng.below(12),
            keep: [0, 5_000, 30_000][rng.below(3) as usize],
            patience: 2_000 + rng.below(60_000),
            page: 2 + rng.below(12) as usize,
        });
    }
    let roles = chaos && seed % 3 == 0;
    let loud = TRACE.with(std::cell::Cell::get);
    for step in 0..steps {
        let site = rng.below(u64::from(people)) as usize;
        w.shared.borrow_mut().now += rng.below(900);
        let what = rng.below(100);
        if loud {
            println!("-- {step}: site {site}, {what}, line {}; {}", w.replica(site).line(), w.trace.join("; "));
            w.trace.clear();
        }
        if rng.one_in(40) {
            w.check_snapshot(site);
        }
        // Whoever may not write waits; what they typed before that waits with them.
        if roles && site > 0 && rng.one_in(60) {
            let role = [Role::Edit, Role::Edit, Role::View, Role::Comment, Role::None][rng.below(5) as usize];
            w.change_role(site, role);
            tick(&mut w.sites[site]);
        }
        match what {
            0..=54 if !w.may_edit(site) || w.replica(site).role() < Role::Edit => {}
            0..=54 => w.edit(site),
            55..=94 => {
                tick(&mut w.sites[site]);
            }
            95 if chaos => w.crash(site),
            96 if chaos => {
                let mut s = w.shared.borrow_mut();
                s.log_up[site] = !s.log_up[site];
            }
            97 if chaos => {
                let mut s = w.shared.borrow_mut();
                s.island[site] = rng.below(2);
            }
            98 if chaos => w.sites[site].files.fail = rng.one_in(3),
            99 if chaos && rng.one_in(4) => w.shared.borrow_mut().now += 86_400_000 * rng.below(60),
            _ => {}
        }
        if loud {
            println!("   now {:?} pending {:?} waiting {} role", w.replica(site).me(), w.replica(site).steps_from(0), w.replica(site).is_waiting());
            w.own_there(site);
        }
    }
    if loud {
        println!("-- end: {}", w.trace.join("; "));
    }
    w.loud = loud;
    w.settle();
    w.check();
    w.counts
}

/// The shortest run of a seed that fails, with everything that happened:
/// `DOCSYNC_SEED=5 cargo test -- --ignored shortest`
#[test]
#[cfg_attr(not(feature = "tests-by-hand"), ignore = "for a seed that failed")]
fn shortest() {
    let seed: u64 = std::env::var("DOCSYNC_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    let people = 3 + (seed % 3) as u8;
    let red = |steps: u64| std::panic::catch_unwind(|| run(seed, people, steps, seed % 4 != 0)).is_err();
    std::panic::set_hook(Box::new(|_| {}));
    let steps = (1..600).find(|s| red(*s));
    let _hook = std::panic::take_hook();
    println!("seed {seed}: {steps:?} steps");
    TRACE.with(|t| t.set(true));
    if let Some(steps) = steps {
        let _counts = run(seed, people, steps, seed % 4 != 0);
    }
}

thread_local! {
    static TRACE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn worlds(count: u64, steps: u64, from: u64) {
    let (mut red, mut all) = (Vec::new(), [0u64; 3]);
    for seed in from..from + count {
        let people = 3 + (seed % 3) as u8;
        match std::panic::catch_unwind(|| run(seed, people, steps, seed % 4 != 0)) {
            Ok(counts) => all.iter_mut().zip(counts).for_each(|(a, c)| *a += c),
            Err(_) => {
                eprintln!("^ seed {seed}, {people} people, {steps} steps");
                red.push(seed);
            }
        }
        if red.len() == 8 {
            break;
        }
    }
    assert!(red.is_empty(), "red seeds: {red:?}");
    println!("{count} worlds: {} went on from a snapshot, {} did steps again, {} lines let go of", all[0], all[1], all[2]);
    assert!(all.iter().all(|n| *n > count / 4), "the worlds do not test what they should: {all:?}");
}

#[test]
fn everybody_ends_with_the_same_document_and_nothing_is_lost() {
    worlds(120, 250, 1);
}

/// `DOCSYNC_WORLDS=4000 DOCSYNC_STEPS=300 DOCSYNC_SEED=1 cargo test --release -- --ignored long`
#[test]
#[cfg_attr(not(feature = "tests-by-hand"), ignore = "takes hours")]
fn long_run() {
    let var = |name: &str, or: u64| std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(or);
    worlds(var("DOCSYNC_WORLDS", 4_000), var("DOCSYNC_STEPS", 300), var("DOCSYNC_SEED", 1_000_000));
}

fn text(w: &World, site: usize) -> String {
    w.replica(site).read().texts.get("body").into_iter().flatten().map(|b| b.text()).collect::<Vec<_>>().join("\n")
}

fn write(w: &mut World, site: usize, at: u64, what: &str) {
    let now = w.now(site);
    w.sites[site].session.replica.edit(now, false, |e| e.text(&body(), at, what, &Attrs::default())).expect("typing");
}

#[test]
fn words_typed_at_one_place_do_not_mix() {
    let mut w = World::new(1, 3);
    w.settle();
    for (site, word) in [(0, "hello "), (1, "world "), (2, "again ")] {
        for (k, c) in word.chars().enumerate() {
            write(&mut w, site, k as u64, &c.to_string());
        }
    }
    w.settle();
    w.check();
    let all = text(&w, 0);
    for word in ["hello ", "world ", "again "] {
        assert!(all.contains(word), "{all}");
    }
    assert_eq!(all.len(), 18);
}

#[test]
fn undo_takes_back_the_own_steps_and_nothing_else() {
    let mut w = World::new(2, 3);
    write(&mut w, 0, 0, "one two three");
    w.settle();
    write(&mut w, 0, 4, "X");
    w.settle();
    // Another person types inside and deletes some, while the first formats and deletes.
    write(&mut w, 1, 5, "Y");
    let now = w.now(0);
    w.sites[0].session.replica.edit(now, false, |e| e.delete(&body(), 0, 4)).expect("deletes 'one '");
    w.settle();
    assert_eq!(text(&w, 0), "XYtwo three");
    assert!(w.sites[0].session.replica.undo(now));
    w.settle();
    assert_eq!(text(&w, 0), "one XYtwo three", "the deletion is taken back, Y stays");
    assert!(w.sites[0].session.replica.undo(now));
    w.settle();
    assert_eq!(text(&w, 1), "one Ytwo three", "X is taken back, Y stays");
    assert!(w.sites[0].session.replica.redo(now));
    assert!(w.sites[0].session.replica.redo(now));
    assert!(!w.sites[0].session.replica.redo(now));
    w.settle();
    w.check();
    assert_eq!(text(&w, 2), "XYtwo three");
    assert!(!w.sites[2].session.replica.undo(now), "who did nothing has nothing to take back");
}

#[test]
fn what_two_people_deleted_stays_deleted_when_one_takes_it_back() {
    let mut w = World::new(3, 2);
    write(&mut w, 0, 0, "abc");
    w.settle();
    for site in 0..2 {
        let now = w.now(site);
        w.sites[site].session.replica.edit(now, false, |e| e.delete(&body(), 1, 1)).expect("deletes");
    }
    w.settle();
    let now = w.now(0);
    assert!(w.sites[0].session.replica.undo(now));
    w.settle();
    assert_eq!(text(&w, 0), "ac", "the other one's deletion stands");
    assert!(w.sites[1].session.replica.undo(now + 1));
    w.settle();
    assert_eq!(text(&w, 0), "abc");
}

#[test]
fn an_edit_that_is_refused_in_the_middle_leaves_nothing() {
    let mut w = World::new(5, 2);
    write(&mut w, 0, 0, "abc");
    let (now, before) = (w.now(0), w.replica(0).read());
    let too_long: Attrs = Arc::new([(Arc::from("link"), Value::text(&"x".repeat(3_000)))].into());
    for _ in 0..3 {
        let done = w.sites[0].session.replica.edit(now, true, |e| {
            e.text(&body(), 3, "def", &Attrs::default())?;
            e.text(&body(), 0, "g", &too_long)
        });
        assert_eq!(done, Err(Refused::TooBig));
        assert_eq!(w.replica(0).read(), before);
    }
    write(&mut w, 0, 3, "d");
    w.settle();
    w.check();
    assert_eq!(text(&w, 1), "abcd");
}

#[test]
fn a_copy_that_was_left_has_only_what_the_log_has_not() {
    let mut w = World::new(6, 2);
    write(&mut w, 0, 0, "one ");
    w.settle();
    // The second one sees what the first one types, types, too, and is closed before anything of it is in the log.
    write(&mut w, 0, 4, "two ");
    let mut copy = w.replica(1).clone();
    for change in w.replica(0).steps_from(0) {
        assert!(copy.hear(change, Role::Edit));
    }
    copy.edit(w.now(1), false, |e| e.text(&body(), 8, "mine", &Attrs::default())).expect("typing");
    w.settle();
    let Unsent::Some { others, mine } = copy.unsent(w.replica(0)) else { panic!("it has a word of its own") };
    let both = merge3(&others, &mine, &w.replica(0).read()).expect("they fit").node;
    assert_eq!(both.texts["body"].iter().map(|b| b.text()).collect::<String>(), "one two mine", "nothing is there twice");
    // Its line came into the log all the same.
    w.sites[1].session.replica = copy.clone();
    w.settle();
    assert_eq!(text(&w, 0), "one two mine");
    assert_eq!(copy.unsent(w.replica(0)), Unsent::Nothing);
}

#[test]
fn a_cell_two_people_write_keeps_both_values_until_somebody_decides() {
    let mut w = World::new(4, 3);
    let now = w.now(0);
    let list = Place::new(Owner::Root, Kind::List, "slides");
    let id = w.sites[0].session.replica.edit(now, false, |e| e.items(&list, 0, 1)).expect("an item");
    w.settle();
    for (site, v) in [(0, "a"), (1, "b"), (2, "c")] {
        let now = w.now(site);
        w.sites[site].session.replica.edit(now, false, |e| e.set(Owner::Item(id), "t", Value::text(v))).expect("sets");
    }
    w.settle();
    let conflicts = w.replica(0).conflicts();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].shown, Value::text("b"), "the clock of the second one is ahead");
    assert_eq!(conflicts[0].others.len(), 2);
    let now = w.now(0);
    w.sites[0].session.replica.edit(now, false, |e| e.set(Owner::Item(id), "t", Value::text("b"))).expect("decides");
    w.settle();
    assert!(w.replica(2).conflicts().is_empty());
    assert_eq!(w.replica(2).read().lists["slides"][0].node, Node::default().with("t", Value::text("b")));
    w.check();
}

/// A word is typed, gets a link and a note by formats, and more is typed behind it. Typed text takes no two so long attributes, so doing the word again
/// was refused, and all that stood behind it was gone.
#[test]
fn a_step_that_is_refused_when_it_is_done_again_takes_none_behind_it_along() {
    let mut r = Replica::new(person(0), 1);
    let typed = r.edit(1, false, |e| {
        e.text(&body(), 0, "hello", &Attrs::default())?;
        for key in ["link", "note"] {
            e.format(&body(), 0, 5, key, Value::text(&"x".repeat(1_500)))?;
        }
        e.text(&body(), 5, " and later", &Attrs::default())
    });
    typed.expect("types");
    let (base, before) = (r.settled.clone(), r.read());
    r.carry_over(&base);
    assert!(before.all_text().contains("hello and later"));
    assert_eq!(r.read().without_ids(), before.without_ids());
}

/// Others have filled the document meanwhile: it takes no paragraph and no slide any more. The words are at the end of its text.
#[test]
fn the_words_of_a_step_that_a_full_document_refuses_are_in_its_text() {
    let mut r = Replica::new(person(0), 1);
    r.edit(1, false, |e| e.text(&body(), 0, "first", &Attrs::default())).expect("types");
    let start = r.settle_alone().expect("settles");
    let write = |r: &mut Replica, with_text: bool| {
        let done = r.edit(2, false, |e| {
            if with_text {
                e.items(&body(), 5, 1)?;
                e.text(&body(), 6, " second", &Attrs::default())?;
            }
            let slide = e.items(&slides(), 0, 1)?;
            e.set(Owner::Item(slide), "title", Value::text("a slide"))?;
            e.text(&Place::new(Owner::Item(slide), Kind::Text, "body"), 0, "with words", &Attrs::default())?;
            e.set(Owner::Root, "author", Value::text("Anna"))
        });
        done.expect("writes");
        r.settled.items = ITEMS_ALL;
        let base = r.settled.clone();
        r.carry_over(&base);
        // The others take these steps.
        let mut log = base;
        for change in &r.pending.changes {
            assert_eq!(log.check(change, person(0), Role::Edit), Ok(()));
            log.apply(change, LIVE);
        }
        r.read()
    };
    let words = |node: &Node, name: &str| node.texts[name].iter().map(|b| b.text()).collect::<String>();
    let mut r = Replica::open(person(0), 2, Some(&start), None, &Nobody).expect("opens");
    let node = write(&mut r, true);
    assert_eq!(words(&node, "body"), "first second a slide with words");
    assert_eq!(node.fields["author"], Value::text("Anna"));
    // A document that has no text yet gets one.
    let node = write(&mut Replica::new(person(0), 3), false);
    assert_eq!(words(&node, "title"), "a slide with words");
    assert_eq!(node.fields["author"], Value::text("Anna"));
}

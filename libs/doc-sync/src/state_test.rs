//! Bytes of strangers: snapshots, lines and messages that are damaged or made up.

use super::*;
use crate::{
    gate::Entry,
    model::read,
    op::Line,
    presence::Message,
    sim::{members, person, Rng, World},
};

/// A document with everything in it, and the lines that made it.
fn sample(seed: u64) -> World {
    let mut w = World::new(seed, 3);
    for k in 0..240 {
        w.shared.borrow_mut().now += 700;
        w.edit(k % 3);
        if k % 5 == 0 {
            crate::sim::tick(&mut w.sites[k % 3]);
        }
    }
    w.settle();
    w
}

/// Other bytes: some changed, some left out, some twice, or cut off.
fn damaged(rng: &mut Rng, bytes: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    let times = if rng.one_in(2) { 1 } else { 1 + rng.below(4) };
    for _ in 0..times {
        if out.is_empty() {
            break;
        }
        let at = rng.below(out.len() as u64) as usize;
        match rng.below(6) {
            0 => out[at] = rng.next() as u8,
            1 => out[at] ^= 1 << rng.below(8),
            2 => out.truncate(at),
            3 => {
                out.remove(at);
            }
            4 => {
                let end = (at + rng.below(20) as usize).min(out.len());
                let part = out[at..end].to_vec();
                out.splice(at..at, part);
            }
            _ => out[at] = [0, 1, 127, 128, 255][rng.below(5) as usize],
        }
    }
    out
}

#[test]
fn a_damaged_snapshot_is_refused_or_is_another_document() {
    let mut read_well = 0;
    for seed in 0..4 {
        let bytes = sample(seed).replica(0).settled().encode();
        let mut rng = Rng(seed);
        for _ in 0..1_500 {
            let Ok(state) = State::decode(&damaged(&mut rng, &bytes)) else { continue };
            read_well += 1;
            // Whatever it is, it can be shown, written and read again.
            let node = read(&state, Owner::Root);
            let again = State::decode(&state.encode()).expect("its own bytes read");
            assert_eq!(read(&again, Owner::Root), node);
            let mut cut = state.clone();
            cut.cut(cut.line);
        }
    }
    assert!(read_well > 50, "the damage is too coarse to test anything: {read_well}");
}

#[test]
fn damaged_lines_do_the_same_to_everybody() {
    let mut taken = 0;
    for seed in 0..6 {
        let w = sample(seed + 100);
        let log = w.shared.borrow().log.clone();
        let members = members(3);
        let mut rng = Rng(seed);
        for _ in 0..150 {
            let (mut a, mut b) = (State::new(), State::new());
            let mut number = 0;
            for entry in &log {
                let hurt = rng.one_in(6);
                let body = if hurt { damaged(&mut rng, &entry.body) } else { entry.body.clone() };
                // Under the right name, so that what is wrong is what it does.
                number += 1;
                let entry = Entry { number, body, ..entry.clone() };
                let folded = a.fold(&entry, &members);
                assert_eq!(folded.is_ok(), b.fold(&entry, &members).is_ok());
                let Ok(folded) = folded else { break };
                taken += usize::from(hurt && !folded.taken.is_empty());
            }
            let bytes = a.encode();
            assert!(bytes == b.encode());
            // Who goes on from a snapshot is where they are.
            let mut c = State::decode(&bytes).expect("the state's own bytes read");
            assert!(c.encode() == bytes);
            assert_eq!(read(&c, Owner::Root), read(&a, Owner::Root), "seed {seed}");
            for s in [&mut a, &mut c] {
                s.cut(number / 2);
                s.cut(number);
            }
            assert!(a.encode() == c.encode(), "seed {seed}: letting go");
        }
    }
    assert!(taken > 50, "too few damaged lines did anything: {taken}");
}

#[test]
fn random_bytes_are_read_without_harm() {
    let mut rng = Rng(5);
    for _ in 0..200_000 {
        let bytes: Vec<u8> = (0..rng.below(40)).map(|_| if rng.one_in(2) { rng.below(12) as u8 } else { rng.next() as u8 }).collect();
        let _ = State::decode(&bytes);
        let _ = Line::decode(&bytes);
        let _ = Change::decode(&bytes);
        let _ = Message::decode(&bytes);
    }
}

#[test]
fn lines_read_as_they_were_written() {
    let w = sample(9);
    for entry in &w.shared.borrow().log {
        let line = Line::decode(&entry.body).expect("a line");
        assert_eq!(line.encode(), entry.body);
    }
}

#[test]
fn a_change_that_claims_too_much_is_refused() {
    let mut w = World::new(1, 2);
    w.settle();
    let state = w.replica(0).settled().clone();
    let actor = Actor { person: person(1), session: 3 };
    let place = Place::new(Owner::Root, Kind::Axis, "g.r");
    let at = At { parent: None, side: Side::Right };
    let items = |n| Op::Insert { place: place.clone(), at, what: What::Items(n), attrs: Attrs::default(), block: None };
    let good = Change { actor, start: 0, base: 0, extra: vec![], stamp: 1, ops: vec![items(10)] };
    let check = |c: &Change, who: u8, role| state.check(c, person(who), role);
    assert_eq!(check(&good, 1, Role::Edit), Ok(()));
    assert_eq!(check(&good, 0, Role::Manage), Err(Why::NotYours));
    assert_eq!(check(&good, 1, Role::View), Err(Why::NotAllowed));
    let with = |f: &dyn Fn(&mut Change)| {
        let mut c = good.clone();
        f(&mut c);
        check(&c, 1, Role::Edit)
    };
    assert_eq!(with(&|c| c.start = 4), Err(Why::Gap));
    assert_eq!(with(&|c| c.base = 999), Err(Why::Early));
    assert_eq!(with(&|c| c.extra = vec![(Actor { person: person(0), session: 9 }, 1)]), Err(Why::Missing));
    assert_eq!(with(&|c| c.ops = vec![items(ITEMS_MAX + 1)]), Err(Why::Form));
    let nowhere = Id { actor, n: 700 };
    let run = |from, len| Run { from, len };
    let delete = |runs| Op::Delete { place: place.clone(), runs, whole: false };
    assert_eq!(with(&|c| c.ops.push(delete(vec![run(nowhere, 1)]))), Err(Why::Target));
    let first = Id { actor, n: 0 };
    assert_eq!(with(&|c| c.ops.push(delete(vec![run(first, 2), run(first, 2)]))), Err(Why::Form));
    assert_eq!(with(&|c| c.ops.push(delete(vec![run(first, 11)]))), Err(Why::Target));
    assert_eq!(with(&|c| c.ops.push(delete(vec![run(first, 10)]))), Ok(()));
    let set = |owner, field: &str| Op::Set { owner, field: Arc::from(field), value: Value::Bool(true), light: false };
    assert_eq!(with(&|c| c.ops.push(set(Owner::Item(nowhere), "x"))), Err(Why::Target));
    assert_eq!(with(&|c| c.ops.push(set(Owner::Item(first), "@at"))), Err(Why::Form));
    assert_eq!(with(&|c| c.ops.push(set(Owner::Item(first), "x"))), Ok(()));
    assert_eq!(with(&|c| c.ops.push(Op::Toggle { from: 0, to: 99, undone: true })), Err(Why::Form));
    assert_eq!(with(&|c| c.ops.push(Op::Toggle { from: 0, to: 10, undone: true })), Ok(()));
}

/// The bytes of a document whose lists hold these runs of items: the owner and the kind of the list, and of each run the session, its first number and its
/// length.
fn holding(lists: &[(Owner, Kind, Vec<(u64, u64, u64)>)]) -> Vec<u8> {
    let mut state = State::new();
    for (owner, kind, runs) in lists {
        let name = if *kind == Kind::Axis { "sheet.r" } else { "slides" };
        let mut seq = Seq::default();
        for (session, n, len) in runs {
            let id = Id { actor: Actor { person: person(1), session: *session }, n: *n };
            let next = state.next.entry(id.actor).or_default();
            *next = (*next).max(n + len);
            let mut span = Span::new(id, *len, Stuff::Items, At { parent: None, side: Side::Right }, Attrs::default());
            // (Whoever reads the bytes works this out again. It keeps the sums in the test small.)
            span.shown = false;
            seq.insert(span);
        }
        state.places.insert(Place::new(*owner, *kind, name), seq);
    }
    state.encode()
}

/// An editor names a snapshot with 4,096 runs of 2^52 items. Together they are 2^64, and in 64 bits this is 0.
#[test]
fn a_snapshot_with_more_items_than_a_document_has_is_refused() {
    let runs = |count: u64, len: u64| (0..count).map(|session| (session, 0, len)).collect::<Vec<_>>();
    let items = |list: Vec<(u64, u64, u64)>| State::decode(&holding(&[(Owner::Root, Kind::List, list)])).map(|state| state.items);
    assert_eq!(items(runs(2, 3)), Ok(6));
    assert_eq!(items(runs(2, ITEMS_ALL / 2)), Ok(ITEMS_ALL));
    assert_eq!(items(runs(2, ITEMS_ALL / 2 + 1)), Err(Bad::Form));
    assert_eq!(items(runs(4_096, MAX_N)), Err(Bad::Form));
    // A sheet has no limit of its own, and its rows cannot be so many that a sum of them begins again at 0.
    let rows = |list: Vec<(u64, u64, u64)>| State::decode(&holding(&[(Owner::Root, Kind::Axis, list)])).map(|state| state.items);
    assert_eq!(rows(runs(2, ITEMS_MAX)), Ok(0));
    assert_eq!(rows(runs(4_096, MAX_N)), Err(Bad::Form));
}

/// A window goes down into each item of a list. With an item that is in itself it would never come back.
#[test]
fn a_snapshot_with_items_without_an_end_is_refused() {
    let item = |n: u64| Owner::Item(Id { actor: Actor { person: person(1), session: 1 }, n });
    // Each list has one item, and the next list is in it.
    let nested = |count: u64| {
        let lists = (0..count).map(|n| (if n == 0 { Owner::Root } else { item(n - 1) }, Kind::List, vec![(1, n, 1)]));
        State::decode(&holding(&lists.collect::<Vec<_>>())).map(|state| state.items)
    };
    let deepest = DEPTH_MAX as u64 + 1;
    assert_eq!(nested(deepest), Ok(deepest));
    assert_eq!(nested(deepest + 1), Err(Bad::Form));
    assert_eq!(nested(5_000), Err(Bad::Form));
    let in_itself = holding(&[(Owner::Root, Kind::List, vec![(1, 0, 1)]), (item(0), Kind::List, vec![(1, 0, 1)])]);
    assert_eq!(State::decode(&in_itself).map(|state| state.items), Err(Bad::Form));
}

/// A device keeps a state that passed a raise over in a form of its own, and only the next level can have been passed over.
#[test]
fn a_state_with_a_raise_that_was_passed_over_is_no_snapshot() {
    let mut state = State::new();
    let plain = state.digest();
    state.unjudged = Some(2);
    assert_eq!(State::decode(&state.encode()).map(|state| state.unjudged), Ok(Some(2)));
    assert_ne!(state.digest(), plain);
    state.unjudged = Some(3);
    assert_eq!(State::decode(&state.encode()).map(|state| state.unjudged), Err(Bad::Form));
}

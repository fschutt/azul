//! The sequence against a tree that is walked in the plainest way.

use super::*;
use crate::{
    id::{Actor, Person},
    sim::Rng,
};

fn id(actor: u64, n: u64) -> Id {
    Id { actor: Actor { person: Person([1; 16]), session: actor }, n }
}

/// Every element by itself: its parent, its side, and whether it is shown.
#[derive(Clone, Default)]
struct Plain {
    all: Vec<(Id, Option<Id>, Side, bool)>,
}

impl Plain {
    fn walk(&self) -> Vec<(Id, bool)> {
        fn kids(p: &Plain, of: Option<Id>, side: Side) -> Vec<(Id, bool)> {
            let mut k: Vec<_> = p.all.iter().filter(|e| e.1 == of && e.2 == side).map(|e| (e.0, e.3)).collect();
            k.sort();
            k
        }
        fn visit(p: &Plain, at: (Id, bool), out: &mut Vec<(Id, bool)>) {
            kids(p, Some(at.0), Side::Left).into_iter().for_each(|k| visit(p, k, out));
            out.push(at);
            kids(p, Some(at.0), Side::Right).into_iter().for_each(|k| visit(p, k, out));
        }
        let mut out = Vec::new();
        kids(self, None, Side::Right).into_iter().for_each(|k| visit(self, k, &mut out));
        out
    }
}

fn elements(seq: &Seq) -> Vec<(Id, bool)> {
    seq.iter().flat_map(|s| (0..s.len).map(move |k| (s.id.plus(k), s.shown))).collect()
}

fn text(n: u64) -> Stuff {
    Stuff::Text("x".repeat(n as usize))
}

#[test]
fn the_order_is_the_one_of_the_tree() {
    for seed in 0..300 {
        let mut rng = Rng(seed);
        let (mut seq, mut plain) = (Seq::default(), Plain::default());
        let mut next = [0u64; 3];
        for _ in 0..60 {
            let actor = rng.below(3);
            if rng.below(3) == 0 && !plain.all.is_empty() {
                // Hide or show a run.
                let at = rng.below(plain.all.len() as u64) as usize;
                let from = plain.all[at].0;
                let len = (1 + rng.below(4)).min(next[from.actor.session as usize] - from.n);
                let shown = rng.one_in(3);
                for ix in seq.carve(from, len) {
                    seq.update(ix, |s| s.shown = shown);
                }
                for e in plain.all.iter_mut().filter(|e| e.0 >= from && e.0 < from.plus(len)) {
                    e.3 = shown;
                }
                continue;
            }
            // Any parent at all: the order does not depend on how the place was chosen.
            let (parent, side) = match rng.below(plain.all.len() as u64 + 1) {
                0 => (None, Side::Right),
                k => (Some(plain.all[k as usize - 1].0), if rng.one_in(2) { Side::Left } else { Side::Right }),
            };
            let len = 1 + rng.below(4);
            let first = id(actor, next[actor as usize]);
            seq.insert(Span::new(first, len, text(len), At { parent, side }, Attrs::default()));
            for k in 0..len {
                let hangs = if k == 0 { (parent, side) } else { (Some(first.plus(k - 1)), Side::Right) };
                plain.all.push((first.plus(k), hangs.0, hangs.1, true));
            }
            next[actor as usize] += len;
        }
        let walked = plain.walk();
        assert_eq!(elements(&seq), walked, "seed {seed}");
        assert!(seq.in_order(), "seed {seed}");
        let shown: Vec<Id> = walked.iter().filter(|e| e.1).map(|e| e.0).collect();
        assert_eq!(seq.len(), shown.len() as u64);
        for (ix, id) in shown.iter().enumerate() {
            assert_eq!(seq.id_at(ix as u64), Some(*id));
            assert_eq!(seq.index_of(*id), Some((ix as u64, true)));
        }
    }
}

#[test]
fn what_is_typed_at_a_place_is_shown_at_that_place() {
    for seed in 0..300 {
        let mut rng = Rng(seed ^ 0x55);
        let mut seq = Seq::default();
        let mut next = [0u64; 3];
        let mut shown: Vec<Id> = Vec::new();
        for _ in 0..120 {
            let actor = rng.below(3);
            if rng.below(3) == 0 && !shown.is_empty() {
                let at = rng.below(shown.len() as u64) as usize;
                let id = shown.remove(at);
                for ix in seq.carve(id, 1) {
                    seq.update(ix, |s| s.shown = false);
                }
                continue;
            }
            let at = rng.below(shown.len() as u64 + 1);
            let len = 1 + rng.below(3);
            let first = id(actor, next[actor as usize]);
            let spot = seq.at(at);
            seq.insert(Span::new(first, len, text(len), spot, Attrs::default()));
            shown.splice(at as usize..at as usize, (0..len).map(|k| first.plus(k)));
            next[actor as usize] += len;
            let now: Vec<Id> = elements(&seq).into_iter().filter(|e| e.1).map(|e| e.0).collect();
            assert_eq!(now, shown, "seed {seed}");
        }
        assert!(seq.in_order(), "seed {seed}");
    }
}

#[test]
fn letting_go_keeps_the_order_and_few_pieces() {
    for seed in 0..200 {
        let mut rng = Rng(seed ^ 0x77);
        let mut seq = Seq::default();
        let mut next = [0u64; 3];
        for _ in 0..200 {
            let actor = rng.below(3);
            let len = seq.len();
            if rng.below(2) == 0 && len > 3 {
                let id = seq.id_at(rng.below(len)).expect("an element");
                for ix in seq.carve(id, 1) {
                    seq.update(ix, |s| (s.shown, s.dead) = (false, true));
                }
            } else {
                let spot = seq.at(rng.below(len + 1));
                let id = id(actor, next[actor as usize]);
                seq.insert(Span::new(id, 1, text(1), spot, Attrs::default()));
                next[actor as usize] += 1;
            }
        }
        let shown = |s: &Seq| elements(s).into_iter().filter(|e| e.1).map(|e| e.0).collect::<Vec<_>>();
        let before = shown(&seq);
        let pin = elements(&seq).into_iter().find(|e| !e.1).map(|e| e.0);
        let pins: BTreeSet<Id> = pin.into_iter().collect();
        let after = Seq::build(seq.prune(&pins)).expect("in order");
        assert_eq!(shown(&after), before, "seed {seed}");
        assert!(pins.iter().all(|p| after.has(*p)));
        let (dead, alive): (Vec<_>, Vec<_>) = after.iter().partition(|s| s.dead);
        assert!(dead.len() <= alive.len() + pins.len(), "{} dead pieces for {}", dead.len(), alive.len());
        // Something new still finds its place.
        let mut after = after;
        let len = after.len();
        for k in 0..20 {
            let at = rng.below(len + k + 1);
            let spot = after.at(at);
            after.insert(Span::new(id(9, k), 1, text(1), spot, Attrs::default()));
            assert_eq!(after.id_at(at), Some(id(9, k)));
        }
        assert!(after.in_order());
    }
}

#[test]
fn spans_that_are_out_of_order_are_refused() {
    let mut seq = Seq::default();
    for (n, at) in [(0, 0), (1, 0), (2, 1)] {
        let spot = seq.at(at);
        seq.insert(Span::new(id(1, n * 10), 2, text(2), spot, Attrs::default()));
    }
    let good: Vec<Span> = seq.iter().cloned().collect();
    assert!(Seq::build(good.clone()).is_ok());
    let mut bad = good.clone();
    bad.reverse();
    assert!(Seq::build(bad).is_err(), "another order");
    let mut bad = good.clone();
    bad.push(good[0].clone());
    assert!(Seq::build(bad).is_err(), "an id twice");
    let mut bad = good.clone();
    let last = bad.len() - 1;
    bad[last].parent = Some(id(7, 7));
    assert!(Seq::build(bad).is_err(), "a parent that is not there");
    // Two that hang on each other.
    let knot = |a: u64, b: u64| Span::new(id(a, 0), 1, text(1), At { parent: Some(id(b, 0)), side: Side::Right }, Attrs::default());
    assert!(Seq::build(vec![knot(1, 2), knot(2, 1)]).is_err());
}

#[test]
fn letting_go_does_not_depend_on_how_the_spans_were_cut() {
    for seed in 0..300 {
        let mut rng = Rng(seed ^ 0x99);
        let mut seq = Seq::default();
        let mut next = [0u64; 3];
        for _ in 0..60 {
            let actor = rng.below(3);
            let len = 1 + rng.below(4);
            let spot = seq.at(rng.below(seq.len() + 1));
            let first = id(actor, next[actor as usize]);
            seq.insert(Span::new(first, len, text(len), spot, Attrs::default()));
            next[actor as usize] += len;
            if rng.one_in(2) {
                let at = seq.id_at(rng.below(seq.len())).expect("an element");
                let count = (1 + rng.below(4)).min(next[at.actor.session as usize] - at.n);
                for ix in seq.carve(at, count) {
                    seq.update(ix, |s| (s.shown, s.dead) = (false, true));
                }
            }
        }
        let pins: BTreeSet<Id> = (0..3).map(|a| id(a, rng.below(next[a as usize].max(1)))).filter(|p| seq.has(*p)).collect();
        // The same sequence with every element a span of its own, and with other cuts.
        let mut single = seq.clone();
        for (at, _) in elements(&seq) {
            single.carve(at, 1);
        }
        let mut other = seq.clone();
        for (at, _) in elements(&seq).into_iter().filter(|_| rng.one_in(4)) {
            other.carve(at, 1);
        }
        let shape = |s: Vec<Span>| {
            s.into_iter().map(|s| (s.id, s.len, s.parent, s.side, s.key, s.dead)).collect::<Vec<_>>()
        };
        let one = shape(seq.prune(&pins));
        assert_eq!(one, shape(single.prune(&pins)), "seed {seed}");
        assert_eq!(one, shape(other.prune(&pins)), "seed {seed}");
    }
}

#[test]
fn whole_blocks_are_those_with_all_their_text() {
    // [m]ab[m][m]c with something removed in between.
    let mut seq = Seq::default();
    let mut n = 0;
    let mut put = |seq: &mut Seq, at: u64, stuff: Stuff, len: u64| {
        let spot = seq.at(at);
        seq.insert(Span::new(id(1, n), len, stuff, spot, Attrs::default()));
        n += len;
        id(1, n - len)
    };
    let a = put(&mut seq, 0, Stuff::Items, 1);
    put(&mut seq, 1, text(3), 3);
    let b = put(&mut seq, 4, Stuff::Items, 2);
    put(&mut seq, 6, text(1), 1);
    for ix in seq.carve(id(1, 2), 1) {
        seq.update(ix, |s| s.shown = false);
    }
    assert_eq!(seq.whole_blocks(0, 3), [a], "up to the next mark");
    assert_eq!(seq.whole_blocks(0, 2), [], "a letter of it stays");
    assert_eq!(seq.whole_blocks(1, 2), [], "its mark stays");
    assert_eq!(seq.whole_blocks(0, 5), [a, b], "the last one's text stays");
    assert_eq!(seq.whole_blocks(0, 6), [a, b, b.plus(1)]);
    assert_eq!(seq.whole_blocks(6, 0), []);
}

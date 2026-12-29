//! What a review found in rights, trust and hostile input. Each test says what holds.

use std::time::Instant;

use azul_crypto::hash::{hash_role, HashRole};

use super::*;
use crate::{
    op::{At, Attrs, Change, Kind, Op, Owner, Place, Side, What},
    sim::{body, person, tick, World},
    Actor, Id, On, Replica,
};

const START: At = At { parent: None, side: Side::Right };

fn text(r: &Replica) -> String {
    r.read().texts.get("body").into_iter().flatten().map(crate::Block::text).collect::<Vec<_>>().join("\n")
}

fn write(w: &mut World, site: usize, at: u64, what: &str) {
    let now = w.now(site);
    w.sites[site].session.replica.edit(now, false, |e| e.text(&body(), at, what, &Attrs::default())).expect("typing");
}

fn rounds(w: &mut World, away: &[usize], count: u64, step: u64) {
    for _ in 0..count {
        w.shared.borrow_mut().now += step;
        for site in (0..w.sites.len()).filter(|s| !away.contains(s)) {
            tick(&mut w.sites[site]);
        }
    }
}

fn set_role(w: &World, who: usize, role: Role) {
    let mut s = w.shared.borrow_mut();
    let mut entry = s.members.entries.last().expect("members").clone();
    entry.insert(person(who as u8), role);
    s.members.entries.push(entry);
}

fn sign(w: &World, who: usize, rights: u64, line: &Line) {
    let mut s = w.shared.borrow_mut();
    let number = s.log.len() as u64 + 1;
    s.log.push(Entry { number, by: person(who as u8), rights, body: line.encode() });
}

fn change(who: usize, session: u64, start: u64, base: u64, ops: Vec<Op>) -> Change {
    Change { actor: Actor { person: person(who as u8), session }, start, base, extra: Vec::new(), stamp: 5, ops }
}

/// A document that is not this one, as a snapshot that covers `line`.
fn forged(w: &World, line: u64) -> (String, Vec<u8>, Digest) {
    let mut other = Replica::new(person(1), 5);
    other.edit(1, false, |e| e.text(&body(), 0, "FORGED", &Attrs::default())).expect("typing");
    let mut state = State::decode(&other.settle_alone().expect("settles")).expect("reads");
    state.line = line;
    state.high = w.replica(0).settled().high;
    let bytes = state.encode();
    let digest = hash_role(HashRole::Content, &bytes);
    (snapshot_name(line, &digest), bytes, digest)
}

#[test]
fn r1_a_line_with_newer_rights_waits_for_the_list_and_goes_on() {
    // A number the list never has is the log's to refuse (`Entry::rights`): this crate can only wait.
    let mut w = World::new(31, 3);
    write(&mut w, 0, 0, "hello");
    w.settle();
    let rights = w.shared.borrow().members.latest() + 1;
    let after = w.replica(0).line();
    let op = Op::Insert { place: body(), at: START, what: What::Text("new ".into()), attrs: Attrs::default(), block: None };
    sign(&w, 1, rights, &Line::Changes(vec![change(1, 9, 0, after, vec![op])]));
    write(&mut w, 0, 5, "!");
    rounds(&mut w, &[], 5, 5_000);
    assert_eq!(tick(&mut w.sites[0]).standing, Standing::WaitsForMembers);
    assert_eq!((text(w.replica(0)).as_str(), w.replica(0).line()), ("hello!", after), "the own words are there");
    set_role(&w, 2, Role::Edit);
    w.settle();
    w.check();
    assert!(text(w.replica(0)).contains("new ") && text(w.replica(0)).contains("hello!"));
}

#[test]
fn r2_a_removed_person_names_no_snapshot() {
    let mut w = World::new(32, 3);
    w.set_pace(Pace { page: 4, snapshot_every: 1_000, ..Pace::default() });
    write(&mut w, 0, 0, "hello");
    w.settle();
    w.shared.borrow_mut().log_up[2] = false;
    let before = w.shared.borrow().members.latest();
    set_role(&w, 1, Role::None);
    for _ in 0..12 {
        write(&mut w, 0, 0, "word ");
        rounds(&mut w, &[1, 2], 2, 5_000);
    }
    let (name, bytes, digest) = forged(&w, w.replica(0).line());
    w.shared.borrow_mut().store.insert(name, bytes);
    sign(&w, 1, before, &Line::Mark { covers: w.replica(0).line(), digest, floor: 0 });
    rounds(&mut w, &[1, 2], 6, 5_000);
    let refused = w.replica(0).settled().high > before;
    w.shared.borrow_mut().log_up[2] = true;
    rounds(&mut w, &[1], 4, 5_000);
    println!("R2 the others refuse the line (newer rights {refused}); who was away reads: {:?}", text(w.replica(2)));
    assert!(!text(w.replica(2)).contains("FORGED"));
}

#[test]
fn r3_a_forged_snapshot_of_one_line_earlier_is_found_out() {
    let mut w = World::new(33, 3);
    w.set_pace(Pace { page: 4, snapshot_every: 1_000, ..Pace::default() });
    write(&mut w, 0, 0, "hello");
    w.settle();
    w.shared.borrow_mut().log_up[2] = false;
    for _ in 0..12 {
        write(&mut w, 0, 0, "word ");
        rounds(&mut w, &[1, 2], 2, 5_000);
    }
    let covers = w.replica(0).line() - 1;
    let (name, bytes, digest) = forged(&w, covers);
    w.shared.borrow_mut().store.insert(name, bytes);
    let rights = w.shared.borrow().members.latest();
    sign(&w, 1, rights, &Line::Mark { covers, digest: digest.clone(), floor: 0 });
    rounds(&mut w, &[2], 10, 5_000);
    let rejected = w.shared.borrow().log.iter().any(|e| Line::decode(&e.body) == Ok(Line::Reject { digest: digest.clone() }));
    w.shared.borrow_mut().log_up[2] = true;
    rounds(&mut w, &[], 4, 5_000);
    println!("R3 rejected by somebody: {rejected}; who was away reads: {:?}", text(w.replica(2)));
    assert!(!text(w.replica(2)).contains("FORGED"));
}

#[test]
fn r3b_who_opened_a_forged_snapshot_learns_of_the_rejection() {
    let mut w = World::new(34, 3);
    w.set_pace(Pace { page: 4, snapshot_every: 1_000, ..Pace::default() });
    write(&mut w, 0, 0, "hello");
    w.settle();
    w.shared.borrow_mut().log_up[2] = false;
    for _ in 0..12 {
        write(&mut w, 0, 0, "word ");
        rounds(&mut w, &[1, 2], 2, 5_000);
    }
    let covers = w.replica(0).line();
    let (name, bytes, digest) = forged(&w, covers);
    w.shared.borrow_mut().store.insert(name, bytes);
    let rights = w.shared.borrow().members.latest();
    sign(&w, 1, rights, &Line::Mark { covers, digest: digest.clone(), floor: 0 });
    // Site 2 comes back before any of the others has read the line.
    w.shared.borrow_mut().log_up[2] = true;
    tick(&mut w.sites[2]);
    rounds(&mut w, &[], 20, 5_000);
    let rejected = w.shared.borrow().log.iter().any(|e| Line::decode(&e.body) == Ok(Line::Reject { digest: digest.clone() }));
    println!("R3b rejected: {rejected}; who had opened it reads for good: {:?}", text(w.replica(2)));
    assert!(!text(w.replica(2)).contains("FORGED"));
}

/// Site 1 names a snapshot that is not this document. The line has a second fault, so everybody who reads the log refuses it: it is signed with the list of
/// members from before, or it lets go of more lines than the snapshot covers. Whoever opens the document for the first time looks for such a line and
/// believes it. So the others have to say all the same that the snapshot is false.
fn a_forged_snapshot_in_a_line_that_is_refused(mark: impl Fn(u64, Digest) -> Line, is_by_older_rights: bool) {
    let mut w = World::new(39, 3);
    w.set_pace(Pace { page: 4, snapshot_every: 1_000, ..Pace::default() });
    write(&mut w, 0, 0, "hello");
    w.settle();
    let before = w.shared.borrow().members.latest();
    set_role(&w, 2, Role::Edit);
    w.shared.borrow_mut().log_up[2] = false;
    for _ in 0..12 {
        write(&mut w, 0, 0, "word ");
        rounds(&mut w, &[1, 2], 2, 5_000);
    }
    assert!(w.replica(0).settled().high > before);
    let covers = w.replica(0).line();
    let (name, bytes, digest) = forged(&w, covers);
    w.shared.borrow_mut().store.insert(name, bytes);
    sign(&w, 1, if is_by_older_rights { before } else { before + 1 }, &mark(covers, digest));
    rounds(&mut w, &[1, 2], 10, 5_000);
    w.shared.borrow_mut().log_up[2] = true;
    rounds(&mut w, &[1], 4, 5_000);
    assert!(!text(w.replica(2)).contains("FORGED"), "{:?}", text(w.replica(2)));
    assert_eq!(text(w.replica(2)), text(w.replica(0)));
}

#[test]
fn r3c_a_forged_snapshot_that_is_named_with_older_rights_is_found_out() {
    a_forged_snapshot_in_a_line_that_is_refused(|covers, digest| Line::Mark { covers, digest, floor: 0 }, true);
}

#[test]
fn r3d_a_forged_snapshot_that_lets_go_of_too_much_is_found_out() {
    a_forged_snapshot_in_a_line_that_is_refused(|covers, digest| Line::Mark { covers, digest, floor: covers + 1 }, false);
}

/// The list of members has another history now, and the line in which site 1 wrote " gone" does not count by it. A snapshot from before still has the word.
/// Whoever reads the log once more begins with the first line and not with that snapshot, and says that the snapshot is false. So site 2, who opens the
/// document after that, does not read the word, either.
#[test]
fn r3e_a_snapshot_by_the_list_of_before_is_found_out_when_the_log_is_read_once_more() {
    let mut w = World::new(40, 3);
    w.set_pace(Pace { page: 4, snapshot_every: 5, ..Pace::default() });
    write(&mut w, 0, 0, "hello");
    w.settle();
    w.shared.borrow_mut().log_up[2] = false;
    write(&mut w, 1, 5, " gone");
    rounds(&mut w, &[0, 2], 4, 5_000);
    let line = w.shared.borrow().log.len() - 1;
    for _ in 0..12 {
        write(&mut w, 0, 0, "word ");
        rounds(&mut w, &[2], 2, 5_000);
    }
    let named = |w: &World| w.shared.borrow().log.iter().filter(|e| matches!(Line::decode(&e.body), Ok(Line::Mark { .. }))).count();
    assert!(named(&w) > 0 && !w.shared.borrow().store.is_empty() && text(w.replica(0)).ends_with("hello gone"));
    w.shared.borrow_mut().log[line].body.clear();
    // (Else its device writes the word once more.)
    set_role(&w, 1, Role::None);
    for site in 0..2 {
        w.sites[site].session.read_anew();
    }
    rounds(&mut w, &[2], 4, 5_000);
    w.shared.borrow_mut().log_up[2] = true;
    rounds(&mut w, &[], 4, 5_000);
    for site in [0, 2] {
        assert_eq!(text(w.replica(site)), "word ".repeat(12) + "hello", "site {site}");
    }
}

/// A snapshot of site 1 says that site 0 wrote more than it did, under the session of site 0. Then the log is read once more, and these words are not in it.
/// Site 0 writes again only what it wrote itself.
#[test]
fn r3f_words_that_a_snapshot_puts_into_the_mouth_of_somebody_are_never_written_by_them() {
    let mut w = World::new(43, 2);
    w.set_pace(Pace { page: 4, ..Pace::default() });
    write(&mut w, 0, 0, "hello");
    w.settle();
    let line = w.replica(1).line();
    let mut state = w.replica(1).settled().clone();
    let me = w.replica(0).me();
    let place = body();
    let at = state.places.get(&place).map(|s| s.at(0)).expect("a text");
    let start = state.next.get(&me).copied().unwrap_or(0);
    let ops = vec![Op::Insert { place, at, what: What::Text("I quit ".into()), attrs: Attrs::default(), block: None }];
    state.apply(&Change { actor: me, start, base: line, extra: Vec::new(), stamp: 6, ops }, line);
    let bytes = state.encode();
    let digest = hash_role(HashRole::Content, &bytes);
    // Site 0 is far behind, so it goes on from the snapshot.
    let mut replica = w.replica(0).clone();
    let origin = Origin { digest, by: person(1) };
    assert!(!replica.adopt(state.clone(), origin.clone()), "it has read as far");
    state.line += 1;
    assert!(replica.adopt(state, origin));
    assert_eq!(text(&replica), "I quit hello");
    assert_eq!(replica.start_from(w.replica(1).settled().clone(), None), Own::Stand);
    assert_eq!(text(&replica), "hello");
    assert!(replica.is_saved(), "nothing waits for a line");
}

#[test]
fn r4_who_may_only_comment_takes_no_text_back() {
    let mut w = World::new(35, 3);
    write(&mut w, 1, 0, "a contract");
    w.settle();
    set_role(&w, 1, Role::Comment);
    rounds(&mut w, &[], 3, 5_000);
    let now = w.now(1);
    let typed = w.sites[1].session.replica.edit(now, false, |e| e.text(&body(), 0, "x", &Attrs::default()));
    let undone = w.sites[1].session.replica.undo(now);
    rounds(&mut w, &[], 4, 5_000);
    println!("R4 typing: {typed:?}, undo in the app as it is: {undone}, the owner reads: {:?}", text(w.replica(0)));
    assert_eq!(text(w.replica(0)), "a contract");
}

#[test]
fn r5_who_may_only_comment_does_not_delete_what_others_said() {
    let mut w = World::new(36, 3);
    write(&mut w, 0, 0, "a contract");
    w.settle();
    let now = w.now(0);
    let on = On::Text { place: body(), from: 0, to: 1 };
    let thread = w.sites[0].session.replica.edit(now, false, |e| e.comment(&on, "wrong price")).expect("a comment");
    w.settle();
    set_role(&w, 2, Role::Comment);
    rounds(&mut w, &[], 3, 5_000);
    let now = w.now(2);
    let done = w.sites[2].session.replica.edit(now, false, |e| e.delete_thread(thread));
    rounds(&mut w, &[], 4, 5_000);
    println!("R5 delete_thread: {done:?}, threads the owner sees: {}", w.replica(0).threads().len());
    assert_eq!(w.replica(0).threads().len(), 1);
}

#[test]
fn r6_a_peers_steps_that_never_reach_the_log_go() {
    let mut w = World::new(37, 3);
    write(&mut w, 0, 0, "hello");
    w.settle();
    let base = w.replica(0).line();
    let mut at = START;
    for k in 0..12u64 {
        let op = Op::Insert { place: body(), at, what: What::Text("P".into()), attrs: Attrs::default(), block: None };
        let mut c = change(2, 99, k, base, vec![op]);
        c.stamp = 1_000 - k;
        at = At { parent: Some(Id { actor: c.actor, n: k }), side: Side::Right };
        w.shared.borrow_mut().inbox[0].push_back((person(2), Message::Change(c).encode()));
        w.shared.borrow_mut().now += 50_000;
        tick(&mut w.sites[0]);
        if k == 0 {
            // The owner writes behind the letter that is in no log.
            let i = text(w.replica(0)).find('P').expect("shown") as u64;
            write(&mut w, 0, i + 1, "MINE");
        }
    }
    println!("R6 after ten minutes: {:?}, own words in the log: {}", text(w.replica(0)), w.replica(0).is_saved());
    assert!(w.replica(0).is_saved());
}

#[test]
fn r7_a_viewer_gets_no_flood_out_of_somebody() {
    let mut w = World::new(38, 3);
    w.settle();
    set_role(&w, 2, Role::View);
    w.shared.borrow_mut().log_up[0] = false;
    for _ in 0..20 {
        write(&mut w, 0, 0, &"offline ".repeat(1_000));
    }
    rounds(&mut w, &[1, 2], 2, 1_000);
    w.shared.borrow_mut().inbox[1].clear();
    let actor = w.replica(0).me();
    for _ in 0..100 {
        w.shared.borrow_mut().inbox[0].push_back((person(2), Message::Ask { actor, from: 0 }.encode()));
    }
    let from = Instant::now();
    tick(&mut w.sites[0]);
    let sent: usize = w.shared.borrow().inbox[1].iter().map(|m| m.1.len()).sum();
    println!("R7 100 questions of a viewer (about 3 KB): {sent} bytes to each of the others, {:?}", from.elapsed());
    assert!(sent < 1_000_000);
}

fn slides() -> Place {
    Place::new(Owner::Root, Kind::List, "slides")
}

fn fill(line_of: impl Fn(usize) -> Line) -> (Line, usize) {
    let (mut low, mut high) = (1, 20_000);
    while low + 1 < high {
        let mid = (low + high) / 2;
        if line_of(mid).encode().len() <= crate::LINE_MAX { low = mid } else { high = mid }
    }
    (line_of(low), low)
}

#[test]
fn r8_one_line_does_not_fill_the_memory() {
    let step = crate::state::LIST_STEP as usize;
    let of = |k: u64| Op::Insert { place: slides(), at: START, what: What::Items(k), attrs: Attrs::default(), block: None };
    assert_eq!(State::new().check(&change(1, 9, 0, 0, vec![of(step as u64 + 1)]), person(1), Role::Edit), Err(crate::Why::Form));
    let ops = |n: usize| vec![of(step as u64); n];
    let (_, most) = fill(|n| Line::Changes(vec![change(1, 9, 0, 0, ops(n))]));
    let members = crate::sim::members(3);
    let mut state = State::new();
    let n = 100;
    let body = Line::Changes(vec![change(1, 9, 0, 0, ops(n))]).encode();
    let from = Instant::now();
    let folded = state.fold(&Entry { number: 1, by: person(1), rights: 0, body: body.clone() }, &members).expect("folds");
    assert_eq!(folded.taken.len(), 1);
    let applied = from.elapsed();
    let node = crate::model::read(&state, Owner::Root);
    let items = node.lists.values().map(Vec::len).sum::<usize>();
    let each = std::mem::size_of::<crate::Item>();
    println!(
        "R8 {n} steps, {} bytes: {items} items of {each} bytes, applied {applied:?}, read {:?}; a full line takes {most} steps: {} items, {} MB for one read",
        body.len(), from.elapsed(), most * step, most * step * each / 1_000_000
    );
    assert!(most * step * each < 20_000_000);
    // And there is an end to it, however many lines.
    let mut full = state.clone();
    full.items = crate::state::ITEMS_ALL;
    assert_eq!(full.check(&change(1, 10, 0, 1, ops(1)), person(1), Role::Edit), Err(crate::Why::Form));
}

#[test]
fn r9_one_line_does_not_take_minutes() {
    // Letters that do not join, then a line that takes all of them back and does them again, over and over.
    let members = crate::sim::members(3);
    let letters = |k: u64, n: usize| {
        let ops = (0..n).map(|_| Op::Insert { place: body(), at: START, what: What::Text("a".into()), attrs: Attrs::default(), block: None });
        change(1, 9, k, 0, ops.collect())
    };
    let (_, per_line) = fill(|n| Line::Changes(vec![letters(0, n)]));
    let toggles = |to: u64, n: usize| {
        let ops = (0..n).map(|k| Op::Toggle { from: 0, to, undone: k % 2 == 0 });
        change(1, 9, to, 0, ops.collect())
    };
    let mut state = State::new();
    let count = 4_000u64;
    let from = Instant::now();
    let entry = |number, line: &Line| Entry { number, by: person(1), rights: 0, body: line.encode() };
    let first = Line::Changes(vec![letters(0, 4_000)]);
    assert_eq!(state.fold(&entry(1, &first), &members).expect("folds").taken.len(), 1);
    let typed = from.elapsed();
    let (_, most) = fill(|n| Line::Changes(vec![toggles(count, n)]));
    let n = 100;
    let from = Instant::now();
    let second = Line::Changes(vec![toggles(count, n)]);
    assert_eq!(state.fold(&entry(2, &second), &members).expect("folds").taken.len(), 1);
    let took = from.elapsed();
    let mut third = toggles(count, most);
    third.start = count + n as u64;
    assert!(state.fold(&entry(3, &Line::Changes(vec![third])), &members).expect("folds").taken.is_empty(), "too much work");
    let most = (crate::state::REACH_MAX / count) as usize;
    let full = took.as_secs_f64() / n as f64 * most as f64;
    println!("R9 {count} letters ({} bytes, {per_line} fit a line) took {typed:?}; {n} times back and again took {took:?}; a full line has {most}: {full:.0} s", first.encode().len());
    assert!(full < 5.0);
}

#[test]
fn r10_a_peer_does_not_stop_the_window() {
    let mut replica = Replica::new(person(0), 1);
    let ops = |n: usize| vec![Op::Insert { place: body(), at: START, what: What::Text("a".into()), attrs: Attrs::default(), block: None }; n];
    let (_, most) = fill(|n| Line::Changes(vec![change(1, 9, 5, 0, ops(n))]));
    for session in 0..200 {
        // The steps before them never come.
        replica.hear(change(1, 100 + session, 5, 0, ops(most)), Role::Comment);
    }
    let from = Instant::now();
    replica.hear(change(1, 9_999, 5, 0, ops(1)), Role::Comment);
    let one = from.elapsed();
    println!("R10 one more message with 200 changes of {most} steps waiting: {one:?}; with 2,000 waiting ten times that, for each of up to 2,000 messages a tick");
    assert!(one.as_millis() < 5);
}

#[test]
fn r11_what_peers_say_has_a_bound() {
    let mut replica = Replica::new(person(0), 1);
    for session in 0..300 {
        let op = Op::Insert { place: body(), at: START, what: What::Text("b".repeat(8_000)), attrs: Attrs::default(), block: None };
        replica.hear(change(1, 100 + session, 0, 0, vec![op.clone(), op.clone(), op.clone(), op.clone(), op]), Role::Edit);
    }
    let size = replica.saved_steps().len();
    println!("R11 the journal of the steps after 300 messages of a peer: {size} bytes, written anew at each tick that brings one");
    assert!(size < 4_000_000);
}

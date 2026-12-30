//! Rights, long absences, old apps, bad snapshots, copied devices.

use azul_crypto::hash::{hash_role, HashRole};

use super::*;
use crate::{
    op::{Attrs, Change, Op, Owner, What},
    sim::{body, members, person, tick, Files, World},
    Replica,
};

fn text(r: &Replica) -> String {
    r.read().texts.get("body").into_iter().flatten().map(crate::Block::text).collect::<Vec<_>>().join("\n")
}

fn write(w: &mut World, site: usize, at: u64, what: &str) {
    let now = w.now(site);
    w.sites[site].session.replica.edit(now, false, |e| e.text(&body(), at, what, &Attrs::default())).expect("typing");
}

fn delete(w: &mut World, site: usize, at: u64, count: u64) {
    let now = w.now(site);
    w.sites[site].session.replica.edit(now, false, |e| e.delete(&body(), at, count)).expect("deleting");
}

/// All but `away` read, write and rest.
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

/// A line somebody signs with a changed app: no rule of this crate held it back.
fn sign(w: &World, who: usize, rights: u64, line: &Line) {
    let mut s = w.shared.borrow_mut();
    let number = s.log.len() as u64 + 1;
    s.log.push(Entry { number, by: person(who as u8), rights, body: line.encode() });
}

fn typed(w: &World, who: usize, session: u64, what: &str) -> Line {
    let place = body();
    let at = w.replica(0).state().places.get(&place).map(|s| s.at(0)).expect("a text");
    Line::Changes(vec![Change {
        actor: crate::Actor { person: person(who as u8), session },
        start: 0,
        base: w.replica(0).line(),
        extra: Vec::new(),
        stamp: 5,
        ops: vec![Op::Insert { place, at, what: What::Text(what.into()), attrs: Attrs::default(), block: None }],
    }])
}

#[test]
fn a_viewers_line_is_refused_by_every_client() {
    let mut w = World::new(11, 3);
    write(&mut w, 0, 0, "hello");
    w.settle();
    set_role(&w, 2, Role::View);
    rounds(&mut w, &[], 2, 5_000);
    let rights = w.shared.borrow().members.latest();
    let line = typed(&w, 2, 9, "SPAM");
    sign(&w, 2, rights, &line);
    rounds(&mut w, &[], 3, 5_000);
    for site in 0..3 {
        assert_eq!(text(w.replica(site)), "hello", "site {site}");
    }
    let now = w.now(2);
    let refused = w.sites[2].session.replica.edit(now, false, |e| e.text(&body(), 0, "x", &Attrs::default()));
    assert_eq!(refused, Err(crate::Refused::NotAllowed));
    // Over the peers it does not come either.
    let Line::Changes(changes) = line else { panic!() };
    let mut change = changes[0].clone();
    change.actor.session = 10;
    w.shared.borrow_mut().inbox[0].push_back((person(2), Message::Change(change).encode()));
    rounds(&mut w, &[], 1, 1_000);
    assert_eq!(text(w.replica(0)), "hello");
}

#[test]
fn a_removed_person_cannot_write_as_if_it_had_not_happened() {
    let mut w = World::new(12, 3);
    write(&mut w, 0, 0, "hello");
    w.settle();
    let before = w.shared.borrow().members.latest();
    set_role(&w, 2, Role::None);
    let after = w.shared.borrow().members.latest();
    // With the rights of now they may nothing; with those of before nothing after the first new line.
    sign(&w, 2, after, &typed(&w, 2, 9, "A"));
    write(&mut w, 1, 5, "!");
    rounds(&mut w, &[2], 3, 5_000);
    sign(&w, 2, before, &typed(&w, 2, 10, "B"));
    rounds(&mut w, &[], 3, 5_000);
    for site in 0..3 {
        assert_eq!(text(w.replica(site)), "hello!", "site {site}");
    }
}

#[test]
fn nobody_writes_under_another_name() {
    let mut w = World::new(13, 3);
    write(&mut w, 0, 0, "hello");
    w.settle();
    let line = typed(&w, 0, 9, "not me");
    sign(&w, 1, 0, &line);
    let Line::Changes(changes) = line else { panic!() };
    w.shared.borrow_mut().inbox[2].push_back((person(1), Message::Change(changes[0].clone()).encode()));
    w.settle();
    w.check();
    assert_eq!(text(w.replica(2)), "hello");
}

#[test]
fn who_may_no_longer_write_keeps_the_own_words_on_the_device() {
    let mut w = World::new(14, 3);
    write(&mut w, 0, 0, "hello");
    w.settle();
    w.shared.borrow_mut().log_up[1] = false;
    write(&mut w, 1, 5, " offline");
    rounds(&mut w, &[], 3, 5_000);
    set_role(&w, 1, Role::View);
    w.shared.borrow_mut().log_up[1] = true;
    rounds(&mut w, &[], 30, 5_000);
    let report = tick(&mut w.sites[1]);
    assert_eq!(report.standing, Standing::ReadOnly);
    assert_eq!(text(w.replica(1)), "hello offline");
    assert!(!w.replica(1).is_saved());
    assert_eq!(text(w.replica(0)), "hello", "the others do not have it");
    // They may again: it goes out by itself.
    set_role(&w, 1, Role::Edit);
    w.settle();
    w.check();
    assert_eq!(text(w.replica(0)), "hello offline");
}

/// The others work for `days` while site 2 is away with steps of its own.
fn absence(days: u64) -> World {
    let mut w = World::new(15, 3);
    w.set_pace(Pace { snapshot_every: 6, page: 8, ..Pace::default() });
    write(&mut w, 0, 0, "The first line. The second line. The third line.");
    w.settle();
    w.shared.borrow_mut().log_up[2] = false;
    w.shared.borrow_mut().island[2] = 7;
    write(&mut w, 2, 32, "WRITTEN AWAY. ");
    delete(&mut w, 2, 4, 6);
    rounds(&mut w, &[], 1, 1_000);
    for day in 0..days {
        write(&mut w, 0, 0, &format!("Day {day}. "));
        if day % 3 == 0 {
            // The second line goes, and what stood right before the words written away.
            let at = text(w.replica(1)).find(". The third").expect("the third line") as u64;
            write(&mut w, 1, at, "x");
            delete(&mut w, 1, at - 1, 1);
        }
        rounds(&mut w, &[2], 2, 43_200_000);
    }
    assert!(w.shared.borrow().log.len() > 2 * days as usize / 3);
    w
}

/// The words written away are between the two lines they were written between, and what was deleted away
/// is deleted.
fn in_its_place(all: &str) {
    let at = |what: &str| all.find(what).unwrap_or_else(|| panic!("no {what:?} in {all}"));
    assert!(at("The line. ") < at("The second"), "{all}");
    assert!(at("The second") < at("WRITTEN AWAY.") && at("WRITTEN AWAY.") < at("The third"), "{all}");
}

#[test]
fn a_device_that_was_away_for_a_month_merges() {
    let mut w = absence(31);
    let me = w.replica(2).me();
    w.settle();
    w.check();
    in_its_place(&text(w.replica(0)));
    assert_eq!(w.replica(2).me(), me, "its steps count as they are");
    assert_eq!(w.replica(0).settled().horizon, 0, "nothing is let go of yet that it needs");
}

#[test]
fn a_device_that_was_away_for_longer_than_the_document_remembers_merges_too() {
    let mut w = absence(120);
    let me = w.replica(2).me();
    let horizon = w.replica(0).settled().horizon;
    assert!(horizon > 10, "{horizon}");
    // It starts again without a network first, and still has its words.
    w.crash(2);
    tick(&mut w.sites[2]);
    assert!(text(w.replica(2)).contains("WRITTEN AWAY."));
    w.settle();
    w.check();
    in_its_place(&text(w.replica(0)));
    assert_ne!(w.replica(2).me(), me, "its steps were done again");
}

/// A manager with a changed program says that everybody lets go of all lines, while Cleo's device is away with words that it has not sent. Nobody does: Ben
/// can still take his steps back, and Cleo's words come in as they are, by their ids.
#[test]
fn a_floor_that_is_too_young_is_refused_by_everybody() {
    let mut w = World::new(48, 3);
    w.shared.borrow_mut().members.history = crate::HISTORY;
    write(&mut w, 0, 0, "hello ");
    w.settle();
    w.shared.borrow_mut().log_up[2] = false;
    w.shared.borrow_mut().island[2] = 7;
    write(&mut w, 2, 6, "FROM CLEO ");
    let me = w.replica(2).me();
    for k in 0..20 {
        write(&mut w, k % 2, 0, "word ");
        rounds(&mut w, &[2], 1, 5_000);
    }
    rounds(&mut w, &[2], 3, 5_000);
    let covers = w.replica(0).line();
    assert_eq!(covers, w.shared.borrow().log.len() as u64);
    // The snapshot itself is right, so only the floor is wrong.
    sign(&w, 0, 0, &Line::Mark { covers, digest: w.replica(0).settled().digest(), floor: covers });
    write(&mut w, 1, 0, "and on ");
    rounds(&mut w, &[2], 3, 5_000);
    for site in 0..2 {
        assert_eq!((w.replica(site).settled().horizon, tick(&mut w.sites[site]).standing), (0, Standing::Saved));
    }
    w.shared.borrow_mut().log_up[2] = true;
    w.shared.borrow_mut().island[2] = 0;
    w.settle();
    w.check();
    let all = text(w.replica(0));
    assert!(all.starts_with("and on word ") && all.contains("FROM CLEO "), "{all}");
    assert_eq!(w.replica(2).me(), me, "its steps count as they are");
}

/// The youngest floor that counts, line by line.
#[test]
fn a_floor_counts_from_so_many_lines_before_the_snapshot() {
    let mut members = crate::sim::members(1);
    members.history = crate::HISTORY;
    let mut state = State::new();
    for number in 1..=crate::HISTORY + 100 {
        state.fold(&Entry { number, by: person(0), rights: 0, body: Vec::new() }, &members).expect("a line of no form");
    }
    for (before, counts) in [(crate::HISTORY - 1, false), (crate::HISTORY, true)] {
        let covers = state.line;
        let floor = covers - before;
        let body = Line::Mark { covers, digest: state.digest(), floor }.encode();
        let folded = state.fold(&Entry { number: covers + 1, by: person(0), rights: 0, body }, &members).expect("folds");
        assert_eq!((folded.why.is_none(), state.horizon), (counts, if counts { floor } else { 0 }));
    }
}

/// Cleo's device was away while more lines were written than stay. Her words are not lost: her program does her steps again on what is there now.
#[test]
fn who_comes_back_after_more_lines_than_stay_keeps_the_own_words() {
    let mut w = World::new(49, 3);
    w.shared.borrow_mut().members.history = crate::HISTORY;
    w.set_pace(Pace { snapshot_every: 100, keep: 86_400_000, ..Pace::default() });
    write(&mut w, 0, 0, "The first. The last.");
    w.settle();
    w.shared.borrow_mut().log_up[2] = false;
    w.shared.borrow_mut().island[2] = 7;
    write(&mut w, 2, 11, "FROM CLEO. ");
    let me = w.replica(2).me();
    let lines = |w: &World| w.shared.borrow().log.len() as u64;
    while lines(&w) < crate::HISTORY + 150 {
        write(&mut w, 0, 0, "x");
        rounds(&mut w, &[2], 1, 5_000);
    }
    w.shared.borrow_mut().now += 3 * 86_400_000;
    for _ in 0..110 {
        write(&mut w, 0, 0, "y");
        rounds(&mut w, &[2], 1, 5_000);
    }
    let (line, horizon) = (w.replica(0).line(), w.replica(0).settled().horizon);
    assert!(horizon > 100 && horizon + crate::HISTORY <= line, "{horizon} of {line}");
    w.shared.borrow_mut().log_up[2] = true;
    w.shared.borrow_mut().island[2] = 0;
    w.settle();
    w.check();
    let all = text(w.replica(0));
    assert!(all.ends_with("xThe first. FROM CLEO. The last."), "{all}");
    assert_ne!(w.replica(2).me(), me, "its steps were done again");
}

#[test]
fn an_old_app_stops_at_what_it_does_not_know_and_says_so() {
    let mut w = World::new(16, 3);
    write(&mut w, 0, 0, "hello");
    w.settle();
    // An editor cannot stop the others, and a manager cannot with a level that no program will ever know.
    sign(&w, 1, 0, &Line::Raise { level: 2 });
    sign(&w, 0, 0, &Line::Raise { level: 3 });
    sign(&w, 0, 0, &Line::Raise { level: u16::MAX });
    w.settle();
    assert_eq!(tick(&mut w.sites[2]).standing, Standing::Saved);
    write(&mut w, 2, 5, " and");
    tick(&mut w.sites[2]);
    let line = w.replica(0).line();
    w.shared.borrow_mut().members.released_level = 2;
    sign(&w, 0, 0, &Line::Raise { level: 2 });
    sign(&w, 0, 0, &typed(&w, 0, 9, "from a new app"));
    rounds(&mut w, &[], 3, 5_000);
    for site in 0..3 {
        let report = tick(&mut w.sites[site]);
        assert_eq!(report.standing, Standing::NeedsNewerApp(2));
        assert_eq!(w.replica(site).line(), line, "it stays before the line it does not know");
        assert_eq!(w.replica(site).stopped(), Some(Stop::Newer(2)));
        let now = w.now(site);
        let edit = w.sites[site].session.replica.edit(now, false, |e| e.text(&body(), 0, "x", &Attrs::default()));
        assert_eq!(edit, Err(crate::Refused::Stopped));
    }
    assert_eq!(text(w.replica(2)), "hello and", "the own words are kept");
    w.crash(2);
    tick(&mut w.sites[2]);
    assert_eq!(text(w.replica(2)), "hello and", "after a start, too");
}

/// "hello", then a manager raises the document to the level 2, which no program knows and no list of releases names. After that all three write.
fn raised_too_early() -> World {
    let mut w = World::new(51, 3);
    write(&mut w, 0, 0, "hello");
    w.settle();
    sign(&w, 0, 0, &Line::Raise { level: 2 });
    for k in 0..6 {
        write(&mut w, k % 3, 0, "on ");
        rounds(&mut w, &[], 2, 5_000);
    }
    w.settle();
    w.check();
    w
}

#[test]
fn a_raise_to_a_level_that_no_release_names_stops_nobody() {
    let mut w = raised_too_early();
    let all = format!("{}hello", "on ".repeat(6));
    for site in 0..3 {
        assert_eq!(text(w.replica(site)), all);
        assert_eq!((tick(&mut w.sites[site]).standing, w.replica(site).stopped()), (Standing::Saved, None));
    }
    w.crash(2);
    assert_eq!((tick(&mut w.sites[2]).standing, text(w.replica(2))), (Standing::Saved, all), "after a start, too");
}

#[test]
fn a_raise_that_a_newer_list_names_asks_for_an_update() {
    let mut w = raised_too_early();
    let all = text(w.replica(0));
    w.shared.borrow_mut().members.released_level = 2;
    for site in 0..3 {
        assert_eq!(tick(&mut w.sites[site]).standing, Standing::NeedsNewerApp(2));
        let now = w.now(site);
        let edit = w.sites[site].session.replica.edit(now, false, |e| e.text(&body(), 0, "x", &Attrs::default()));
        assert_eq!(edit, Err(crate::Refused::Stopped));
        assert_eq!(text(w.replica(site)), all, "what was written meanwhile stays on the screen");
        // (The first of these two hears what the others have sent.)
        tick(&mut w.sites[site]);
        assert!(!tick(&mut w.sites[site]).changed, "it waits before that line, and there is nothing to draw");
    }
    w.crash(2);
    assert_eq!((tick(&mut w.sites[2]).standing, text(w.replica(2))), (Standing::NeedsNewerApp(2), all), "after a start, too");
}

/// Who passed a raise over may lack steps, so nobody gets a copy from this device. And whoever comes new believes no copy from behind the raise that opens in
/// this program: a program that knows the level would have made one that does not.
#[test]
fn who_did_not_judge_a_raise_signs_no_snapshot() {
    let mut w = World::new(52, 3);
    w.set_pace(Pace { page: 4, snapshot_every: 5, ..Pace::default() });
    let write_on = |w: &mut World| {
        for k in 0..15 {
            write(w, k % 2, 0, "on ");
            rounds(w, &[2], 2, 5_000);
        }
    };
    let marks = |w: &World| {
        let shared = w.shared.borrow();
        shared.log.iter().filter(|e| matches!(Line::decode(&e.body), Ok(Line::Mark { .. }))).map(|e| e.number).max().unwrap_or(0)
    };
    write(&mut w, 0, 0, "hello");
    write_on(&mut w);
    assert!(marks(&w) > 0, "without a raise there are snapshots");
    let raise = w.shared.borrow().log.len() as u64 + 1;
    sign(&w, 0, 0, &Line::Raise { level: 2 });
    write_on(&mut w);
    assert!(marks(&w) < raise, "{} is behind the raise {raise}", marks(&w));
    assert_eq!(w.replica(0).settled().unjudged, Some(2));
    rounds(&mut w, &[2], 2, 5_000);
    // An editor signs one all the same. It is a right one but for the raise.
    let mut state = w.replica(1).settled().clone();
    state.unjudged = None;
    let (covers, bytes) = (state.line, state.encode());
    let digest = hash_role(HashRole::Content, &bytes);
    w.shared.borrow_mut().store.insert(snapshot_name(covers, &digest), bytes);
    sign(&w, 1, 0, &Line::Mark { covers, digest, floor: 0 });
    rounds(&mut w, &[0, 1], 1, 100);
    assert!(matches!(w.sites[2].session.basis(), Basis::Copy { by, .. } if by == person(1)));
    rounds(&mut w, &[0, 1], 60, 1_000);
    assert_eq!((text(w.replica(2)), w.sites[2].session.basis()), (text(w.replica(0)), Basis::Log));
    assert_eq!(w.replica(2).settled().unjudged, Some(2));
    assert!(marks(&w) == covers + 1, "and nobody signs one after it");
}

#[test]
fn a_kind_above_the_level_is_refused_by_everybody_alike() {
    let mut w = World::new(17, 3);
    write(&mut w, 0, 0, "hello");
    w.settle();
    let mut line = typed(&w, 1, 9, "x").encode();
    // The kind of its only step.
    let at = line.iter().rposition(|b| *b == b'x').expect("the text");
    line.truncate(at);
    for body in [vec![77, 1, 2, 3], line, vec![], vec![1; 60_000]] {
        let number = w.shared.borrow().log.len() as u64 + 1;
        w.shared.borrow_mut().log.push(Entry { number, by: person(1), rights: 0, body });
    }
    write(&mut w, 2, 5, "!");
    w.settle();
    w.check();
    assert_eq!(text(w.replica(0)), "hello!");
}

#[test]
fn a_snapshot_nobody_named_or_somebody_rejected_is_not_opened() {
    let mut w = World::new(18, 3);
    w.set_pace(Pace { page: 4, snapshot_every: 1_000, ..Pace::default() });
    for k in 0..30 {
        write(&mut w, k % 3, 0, "word ");
        rounds(&mut w, &[], 2, 5_000);
    }
    w.settle();
    // Another document in the clothes of a snapshot of this one.
    let mut other = Replica::new(person(1), 5);
    other.edit(1, false, |e| e.text(&body(), 0, "FORGED", &Attrs::default())).expect("typing");
    let mut state = State::decode(&other.settle_alone().expect("settles")).expect("reads");
    state.line = w.replica(0).line();
    let bytes = state.encode();
    let digest = hash_role(HashRole::Content, &bytes);
    let covers = state.line;
    w.shared.borrow_mut().store.insert(snapshot_name(covers, &digest), bytes);
    // Stored, and the line that names it was never written (a crash between the two).
    w.check();
    // Named, by a member who may write. The others see that it is not what the log says.
    sign(&w, 1, 0, &Line::Mark { covers, digest: digest.clone(), floor: 0 });
    rounds(&mut w, &[], 4, 5_000);
    let rejected = w.shared.borrow().log.iter().any(|e| Line::decode(&e.body) == Ok(Line::Reject { digest: digest.clone() }));
    assert!(rejected);
    w.settle();
    w.check();
    assert!(!text(w.replica(0)).contains("FORGED"));
}

/// Somebody who may write into the folder and not into the document puts files there that are called like snapshots. No line names them, so none is opened,
/// and the log is not read once for each of them.
#[test]
fn files_that_no_line_names_are_not_opened() {
    let mut w = World::new(47, 3);
    w.set_pace(Pace { page: 4, snapshot_every: 1_000, ..Pace::default() });
    for k in 0..30 {
        write(&mut w, k % 2, 0, "word ");
        rounds(&mut w, &[2], 2, 5_000);
    }
    rounds(&mut w, &[2], 4, 5_000);
    let lines = w.shared.borrow().log.len();
    assert!(lines > 20, "{lines}");
    for k in 0..200u64 {
        let bytes = k.to_le_bytes().to_vec();
        let covers = if k == 0 { u64::MAX } else { 3 + k % (lines as u64 - 3) };
        let name = snapshot_name(covers, &hash_role(HashRole::Content, &bytes));
        w.shared.borrow_mut().store.insert(name, bytes);
    }
    w.shared.borrow_mut().lines_read = 0;
    w.shared.borrow_mut().opened.clear();
    tick(&mut w.sites[2]);
    assert_eq!(text(w.replica(2)), text(w.replica(0)));
    let shared = w.shared.borrow();
    assert_eq!(shared.opened, Vec::<String>::new());
    assert!(shared.lines_read <= 4 * lines, "{} lines read of a log of {lines}", shared.lines_read);
}

/// A long document, which site 2 opens for the first time while site 0 is away: 30 words, and then the newest copy, made by site 1.
fn opened_from_a_copy(forged: &str) -> World {
    let mut w = World::new(46, 3);
    w.set_pace(Pace { page: 4, snapshot_every: 1_000, ..Pace::default() });
    for k in 0..30 {
        write(&mut w, k % 2, 0, "word ");
        rounds(&mut w, &[2], 2, 5_000);
    }
    w.settle();
    let mut state = w.replica(1).settled().clone();
    let covers = state.line;
    if !forged.is_empty() {
        let place = body();
        let at = state.places.get(&place).map(|s| s.at(0)).expect("a text");
        let me = crate::Actor { person: person(1), session: 77 };
        let ops = vec![Op::Insert { place, at, what: What::Text(forged.into()), attrs: Attrs::default(), block: None }];
        state.apply(&Change { actor: me, start: 0, base: covers, extra: Vec::new(), stamp: 6, ops }, covers);
    }
    let bytes = state.encode();
    let digest = hash_role(HashRole::Content, &bytes);
    w.shared.borrow_mut().store.insert(snapshot_name(covers, &digest), bytes);
    sign(&w, 1, 0, &Line::Mark { covers, digest, floor: 0 });
    w.sites[2].files = Files::default();
    w.crash(2);
    w
}

/// The newcomer hears whose copy it is as long as nobody has compared it, and then reads the log: the false words go, and the copy is called false.
#[test]
fn the_false_copy_of_one_editor_is_shown_as_theirs_and_found_out() {
    let mut w = opened_from_a_copy("FORGED ");
    let honest = text(w.replica(0));
    rounds(&mut w, &[0, 1], 1, 100);
    assert_eq!(text(w.replica(2)), format!("FORGED {honest}"), "nobody else is there, and the copy is signed");
    let Basis::Copy { by, lines, .. } = w.sites[2].session.basis() else { panic!("nobody has compared it") };
    assert_eq!((by, lines), (person(1), w.replica(2).line()));
    // The program is closed before it is through. The next start still knows whose copy it is, and begins to compare it.
    w.crash(2);
    assert_eq!(w.sites[2].session.basis(), Basis::Copy { by: person(1), read: 0, lines });
    rounds(&mut w, &[0, 1], 2, 1_000);
    let Basis::Copy { read, .. } = w.sites[2].session.basis() else { panic!("two pages are not the whole log") };
    assert!(0 < read && read < lines, "the window can say how far it is: {read} of {lines}");
    rounds(&mut w, &[0, 1], 60, 1_000);
    assert_eq!((text(w.replica(2)), w.sites[2].session.basis()), (honest, Basis::Log));
    let Some(Reread { basis, .. }) = w.sites[2].session.take_reread() else { panic!("the window says that the text was another one") };
    assert!(matches!(basis, Basis::Copy { by, .. } if by == person(1)), "and whose it was: {basis:?}");
    assert!(w.shared.borrow().log.iter().any(|e| matches!(Line::decode(&e.body), Ok(Line::Reject { .. }))));
}

/// Somebody who may only read adds no line, and so never says that the copy is false. Their own window still comes to what the log says.
#[test]
fn the_false_copy_is_found_out_too_by_somebody_who_may_only_read() {
    let mut w = opened_from_a_copy("FORGED ");
    set_role(&w, 2, Role::View);
    let honest = text(w.replica(0));
    rounds(&mut w, &[0, 1], 1, 100);
    assert_eq!(text(w.replica(2)), format!("FORGED {honest}"));
    rounds(&mut w, &[0, 1], 60, 1_000);
    assert_eq!((text(w.replica(2)), w.sites[2].session.basis()), (honest, Basis::Log));
}

#[test]
fn an_honest_copy_is_compared_once_and_nothing_moves() {
    let mut w = opened_from_a_copy("");
    let honest = text(w.replica(0));
    rounds(&mut w, &[0, 1], 1, 100);
    assert_eq!(text(w.replica(2)), honest);
    assert!(matches!(w.sites[2].session.basis(), Basis::Copy { by, .. } if by == person(1)));
    let began = w.replica(2).counts[0];
    rounds(&mut w, &[0, 1], 60, 1_000);
    assert_eq!((text(w.replica(2)), w.sites[2].session.basis()), (honest, Basis::Log));
    assert_eq!(w.replica(2).counts[0], began, "the log was not read once more for the screen");
    assert!(w.sites[2].session.take_reread().is_none());
    w.crash(2);
    assert_eq!(w.sites[2].session.basis(), Basis::Log, "the next start knows it");
}

#[test]
fn a_copied_device_does_not_write_over_the_other() {
    let mut w = World::new(19, 3);
    write(&mut w, 0, 0, "hello");
    w.settle();
    write(&mut w, 0, 5, " one");
    tick(&mut w.sites[0]);
    // Site 1 becomes the same person's second device, made from a copy of the first one's disk.
    w.sites[1].files = w.sites[0].files.clone();
    w.sites[1].wire.site = 0;
    let wire = w.sites[1].wire.clone();
    let session = {
        let (mut log, mut peers, mut store, mut device) = (wire.clone(), wire.clone(), wire.clone(), wire.clone());
        let members = members(3);
        let mut links = Links {
            log: &mut log,
            rights: &members,
            peers: &mut peers,
            store: &mut store,
            journal: &mut w.sites[1].files,
            device: &mut device,
        };
        Session::open(person(0), &mut links).expect("opens")
    };
    w.sites[1].session = session;
    write(&mut w, 0, 0, "FIRST ");
    write(&mut w, 1, 0, "SECOND ");
    w.settle();
    let (a, b) = (text(w.replica(0)), text(w.replica(1)));
    assert_eq!(a, b);
    assert!(a.contains("FIRST ") && a.contains("SECOND "), "{a}");
    assert_eq!(a.matches("one").count(), 1, "{a}");
    assert_ne!(w.replica(0).me(), w.replica(1).me());
    let owner = Owner::Root;
    assert!(w.replica(2).state().fields(owner).is_empty());
}

#[test]
fn nothing_is_sent_that_the_device_did_not_save() {
    let mut w = World::new(20, 2);
    w.sites[0].files.fail = true;
    write(&mut w, 0, 0, "unsaved");
    let lines = w.shared.borrow().log.len();
    rounds(&mut w, &[], 5, 5_000);
    assert!(matches!(tick(&mut w.sites[0]).standing, Standing::NotSaved(_)));
    assert_eq!(w.shared.borrow().log.len(), lines);
    assert_eq!(text(w.replica(1)), "", "not over the peers either");
    w.sites[0].files.fail = false;
    w.settle();
    assert_eq!(text(w.replica(1)), "unsaved");
}

#[test]
fn letters_reach_the_others_before_the_log_has_them() {
    let mut w = World::new(21, 3);
    w.settle();
    let lines = w.shared.borrow().log.len();
    write(&mut w, 0, 0, "quick");
    rounds(&mut w, &[], 1, 100);
    assert_eq!(text(w.replica(1)), "quick");
    write(&mut w, 1, 5, "er");
    rounds(&mut w, &[], 2, 100);
    assert_eq!(text(w.replica(0)), "quicker");
    assert_eq!(w.shared.borrow().log.len(), lines, "no line was needed for it");
    w.settle();
    w.check();
}

#[test]
fn a_clock_that_is_years_ahead_keeps_nothing_alive() {
    let mut w = World::new(22, 3);
    w.set_pace(Pace { snapshot_every: 5, keep: 86_400_000, ..Pace::default() });
    w.sites[1].wire.skew = 50 * 365 * 86_400_000;
    for day in 0..30 {
        write(&mut w, day % 3, 0, "word ");
        delete(&mut w, day % 3, 2, 1);
        rounds(&mut w, &[], 3, 28_800_000);
    }
    w.settle();
    w.check();
    let state = w.replica(0).settled();
    assert!(state.horizon > state.line / 2, "{} of {}", state.horizon, state.line);
    let now = w.now(0);
    assert!(state.recs.iter().filter(|(id, _)| id.actor.person != person(1)).all(|(_, r)| r.stamp < now + 2 * 86_400_000));
}

#[test]
fn a_log_that_leaves_a_line_out_is_not_read_on() {
    let mut w = World::new(23, 2);
    write(&mut w, 0, 0, "hello");
    w.settle();
    let mut entry = w.shared.borrow().log[0].clone();
    entry.number = w.replica(0).line() + 2;
    let members = members(2);
    assert_eq!(w.sites[0].session.replica.fold(&entry, &members), Err(Stop::Order));
    assert_eq!(text(w.replica(0)), "hello");
}

#[test]
fn a_comment_on_ones_own_new_words_stays_on_them_when_they_are_done_again() {
    let mut w = World::new(24, 3);
    w.set_pace(Pace { snapshot_every: 4, keep: 1_000, ..Pace::default() });
    write(&mut w, 0, 0, "old words");
    w.settle();
    w.shared.borrow_mut().log_up[2] = false;
    w.shared.borrow_mut().island[2] = 7;
    write(&mut w, 2, 4, "NEW ");
    let now = w.now(2);
    let on = crate::On::Text { place: body(), from: 4, to: 7 };
    w.sites[2].session.replica.edit(now, false, |e| e.comment(&on, "good?")).expect("a comment");
    for k in 0..12 {
        write(&mut w, k % 2, 0, "more ");
        rounds(&mut w, &[2], 2, 86_400_000);
    }
    let me = w.replica(2).me();
    w.settle();
    w.check();
    assert_ne!(w.replica(2).me(), me, "it was done again");
    let all = text(w.replica(0));
    let at = all.find("NEW").expect("the words") as u64;
    let thread = &w.replica(0).threads()[0];
    assert_eq!(thread.on, crate::On::Text { place: body(), from: at, to: at + 3 }, "{all}");
}

#[test]
fn letting_go_is_quick_when_many_devices_are_behind() {
    let mut s = State::new();
    // Every change had read one line less than the one before it: the worst order there is.
    for k in 0..200_000u64 {
        let actor = crate::Actor { person: person(1), session: k };
        s.recs.insert(crate::Id { actor, n: 0 }, crate::state::Rec { len: 1, base: 0, extra: vec![], stamp: k, line: k + 1 });
    }
    for (k, r) in s.recs.values_mut().enumerate() {
        r.base = (k as u64).saturating_sub(1);
    }
    s.line = 200_000;
    let t = std::time::Instant::now();
    s.cut(150_000);
    assert!(t.elapsed().as_secs() < 5, "{:?}", t.elapsed());
}

#[test]
fn a_letter_that_was_lost_comes_with_the_next_one() {
    let mut w = World::new(31, 2);
    write(&mut w, 0, 0, "a");
    tick(&mut w.sites[0]);
    w.shared.borrow_mut().inbox[1].clear();
    write(&mut w, 0, 1, "b");
    tick(&mut w.sites[0]);
    // Only the one message with steps, and none that says what is missing.
    w.shared.borrow_mut().inbox[1].retain(|(_, m)| matches!(Message::decode(m), Ok(Message::Change(_))));
    tick(&mut w.sites[1]);
    assert_eq!(text(w.replica(1)), "ab");
}

#[test]
fn a_question_that_comes_while_somebody_types_is_answered() {
    let mut w = World::new(32, 2);
    write(&mut w, 0, 0, "abc");
    tick(&mut w.sites[0]);
    w.shared.borrow_mut().inbox[1].clear();
    let actor = w.replica(0).me();
    w.shared.borrow_mut().now += 60_000;
    w.shared.borrow_mut().inbox[0].push_back((person(1), Message::Ask { actor, from: 0 }.encode()));
    // The next letter is typed and not in the journal yet when the question is read.
    write(&mut w, 0, 3, "d");
    tick(&mut w.sites[0]);
    tick(&mut w.sites[1]);
    assert_eq!(text(w.replica(1)), "abcd");
}

#[test]
fn nobody_waits_for_the_log_to_show_what_others_type() {
    let mut w = World::new(33, 3);
    write(&mut w, 0, 0, "one");
    rounds(&mut w, &[], 3, 5_000);
    // The third does not reach the log any more; the first two do, and go on typing behind each other's words.
    w.shared.borrow_mut().log_up[2] = false;
    let floor = w.replica(2).line();
    for (n, site) in [0usize, 1, 0, 1].into_iter().enumerate() {
        w.sites[site].session.replica.set_floor(Some(floor));
        write(&mut w, site, 3 + n as u64, "x");
        rounds(&mut w, &[], 3, 5_000);
        assert_eq!(text(w.replica(2)).len(), 4 + n, "{}", text(w.replica(2)));
    }
    assert!(w.replica(0).line() > floor);
}

#[test]
fn what_a_later_line_brings_is_not_done_again() {
    let mut w = World::new(34, 3);
    write(&mut w, 0, 0, "hello");
    w.settle();
    // The second has a changed program: it shows the first an X, and says something else to the log.
    write(&mut w, 1, 5, "X");
    tick(&mut w.sites[1]);
    let mut theirs = w.sites[1].session.replica.steps_from(0);
    theirs[0].ops = vec![Op::Set { owner: Owner::Root, field: "title".into(), value: crate::Value::text("no X"), light: false }];
    // The first types an "a", and its line is on the way: the answer to it was lost. Then it goes on behind the X.
    write(&mut w, 0, 0, "a");
    let mine = w.sites[0].session.replica.line_to_add().expect("a line");
    tick(&mut w.sites[0]);
    write(&mut w, 0, 7, "b");
    assert_eq!(text(w.replica(0)), "ahelloXb");
    let rights = w.shared.borrow().members.latest();
    sign(&w, 1, rights, &Line::Changes(theirs));
    sign(&w, 0, rights, &Line::decode(&mine).expect("a line"));
    rounds(&mut w, &[1], 4, 5_000);
    for site in [0, 2] {
        assert_eq!(text(w.replica(site)), "ahellob", "site {site}");
    }
}

#[test]
fn steps_that_others_build_on_go_into_the_log_soon() {
    let mut w = World::new(35, 3);
    w.set_pace(Pace { line_every: 6_000, ..Pace::default() });
    write(&mut w, 0, 0, "a");
    rounds(&mut w, &[], 1, 100);
    write(&mut w, 1, 1, "b");
    rounds(&mut w, &[], 1, 100);
    write(&mut w, 2, 2, "c");
    // Each waits for the one before: two seconds each, and not six.
    rounds(&mut w, &[], 5, 1_000);
    let last = |w: &World| (0..3).map(|n| w.sites[n].session.replica.is_saved()).collect::<Vec<_>>();
    assert_eq!(last(&w)[..2], [true, true], "the two that somebody built on");
    assert_eq!(text(w.replica(2)), "abc");
}

#[test]
fn what_somebody_sent_who_is_put_out_goes_at_once() {
    let mut w = World::new(36, 3);
    write(&mut w, 0, 0, "hello");
    w.settle();
    write(&mut w, 2, 5, " X");
    tick(&mut w.sites[2]);
    tick(&mut w.sites[0]);
    write(&mut w, 0, 0, "a ");
    assert_eq!(text(w.replica(0)), "a hello X");
    set_role(&w, 2, Role::None);
    w.sites[0].session.put_out(person(2));
    w.shared.borrow_mut().log_up[0] = false;
    tick(&mut w.sites[0]);
    assert_eq!(text(w.replica(0)), "a hello X", "an own line could be on its way");
    w.shared.borrow_mut().log_up[0] = true;
    tick(&mut w.sites[0]);
    assert_eq!(text(w.replica(0)), "a hello");
}

#[test]
fn a_log_that_is_read_once_more_says_what_is_gone_and_where_it_waits() {
    let mut w = World::new(16, 2);
    write(&mut w, 0, 0, "hello");
    w.settle();
    let again = |w: &mut World| {
        w.sites[1].session.read_anew();
        rounds(w, &[0], 2, 5_000);
        w.sites[1].session.take_reread()
    };
    assert_eq!(again(&mut w), None, "it is the same");
    // The lists have another history: whoever wrote these lines is in none of them.
    for entry in &mut w.shared.borrow_mut().log {
        entry.body.clear();
    }
    let shows = |node: &Node| node.texts.get("body").into_iter().flatten().map(crate::Block::text).collect::<String>();
    let Some(Reread { was, basis, is }) = again(&mut w) else { panic!() };
    assert_eq!(basis, Basis::Log, "this device had read all of it itself");
    assert_eq!((shows(&was).as_str(), shows(&is).as_str(), text(w.replica(1)).as_str()), ("hello", "", ""));
    assert_eq!(w.sites[1].session.take_reread(), None);
    // A line by a list that is not here yet: until it comes the log is not read to its end.
    let rights = w.shared.borrow().members.latest();
    sign(&w, 0, rights + 1, &Line::Reject { digest: hash_role(HashRole::Content, b"none") });
    w.sites[1].session.read_anew();
    assert_eq!(tick(&mut w.sites[1]).standing, Standing::WaitsForMembers);
    assert!(w.sites[1].session.is_to_read_anew());
}

/// The lines of site 1 do not reach anybody: they name an entry of the list of members that never arrives. Its text is written once more, then it stays
/// here, and the log does not grow. When the document is opened the next time it is tried again.
#[test]
fn a_line_that_says_nothing_is_written_once_more_and_then_the_text_waits_here() {
    let mut w = World::new(41, 2);
    write(&mut w, 0, 0, "hello");
    w.settle();
    w.shared.borrow_mut().void[1] = 1;
    write(&mut w, 1, 5, " Ben");
    rounds(&mut w, &[], 6, 3_000);
    assert_eq!((text(w.replica(0)).as_str(), text(w.replica(1)).as_str()), ("hello Ben", "hello Ben"), "the second line counts");
    let lines = w.shared.borrow().log.len();
    w.shared.borrow_mut().void[1] = 9;
    write(&mut w, 1, 9, " Ada");
    rounds(&mut w, &[0], 40, 3_000);
    assert_eq!(tick(&mut w.sites[1]).standing, Standing::NotTaken);
    assert_eq!(w.shared.borrow().log.len(), lines + 2, "two lines with these words, and none after them");
    assert_eq!(text(w.replica(1)), "hello Ben Ada", "the person has them on the screen");
    w.crash(1);
    assert_eq!(text(w.replica(1)), "hello Ben Ada", "and on the device");
    w.shared.borrow_mut().void[1] = 0;
    w.settle();
    assert_eq!(text(w.replica(0)), "hello Ben Ada");
}

/// Ben wrote " Ben" and the line counted. Then the list of members has another history, and it does not count any more. The word goes from the document
/// everywhere, and Ben's device writes it into a new line, one time. When that happens to the new line, too, the word stays on Ben's device.
#[test]
fn what_a_device_wrote_is_written_again_when_its_line_does_not_count_any_more() {
    let mut w = World::new(42, 3);
    write(&mut w, 0, 0, "hello");
    w.settle();
    let lose_it = |w: &mut World| {
        let mut s = w.shared.borrow_mut();
        let ben = s.log.iter_mut().rev().find(|e| e.by == person(1) && matches!(Line::decode(&e.body), Ok(Line::Changes(_))));
        ben.expect("a line of Ben").body.clear();
        drop(s);
        w.sites.iter_mut().for_each(|site| site.session.read_anew());
    };
    write(&mut w, 1, 5, " Ben");
    w.settle();
    lose_it(&mut w);
    w.settle();
    for site in 0..3 {
        assert_eq!(text(w.replica(site)), "hello Ben", "site {site}: it is there, and once");
    }
    lose_it(&mut w);
    let lines = w.shared.borrow().log.len();
    rounds(&mut w, &[], 30, 3_000);
    assert_eq!(tick(&mut w.sites[1]).standing, Standing::NotTaken);
    assert!(w.shared.borrow().log.iter().skip(lines).all(|e| e.by != person(1)), "Ben's device writes no third line");
    assert_eq!((text(w.replica(1)).as_str(), text(w.replica(2)).as_str()), ("hello Ben", "hello"));
    w.crash(1);
    w.settle();
    assert_eq!(text(w.replica(2)), "hello Ben", "it was tried again when the document was opened");
}

/// Takes the last line of site `who` that has steps out of the log: another file lies there, or a damaged one.
fn lose_last_line_of(w: &World, who: u8) {
    let mut s = w.shared.borrow_mut();
    let line = s.log.iter_mut().rev().find(|e| e.by == person(who) && matches!(Line::decode(&e.body), Ok(Line::Changes(_))));
    line.expect("a line of theirs").body.clear();
}

/// Two people type in a folder that a program copies between their computers. Each time both have written the line with the same number, and the file of the
/// other one stays. Ben's words come into a new line each time, however often it happens.
#[test]
fn words_whose_line_was_exchanged_are_written_again_each_time() {
    let mut w = World::new(43, 2);
    write(&mut w, 0, 0, "hello");
    w.settle();
    let mut want = String::from("hello");
    for n in 1..=4 {
        let end = want.chars().count() as u64;
        write(&mut w, 1, end, &format!(" Ben{n}"));
        want.push_str(&format!(" Ben{n}"));
        w.settle();
        lose_last_line_of(&w, 1);
        w.sites.iter_mut().for_each(|site| site.session.read_exchanged());
        w.settle();
        for site in 0..2 {
            assert_eq!(text(w.replica(site)), want, "site {site}, time {n}");
        }
    }
    w.check();
}

/// Everybody has read Ben's line, and then it is damaged. A third device opens the document for the first time and does not see the line. All come to the
/// same document, Ben's words are in it, and nobody's snapshots are called false for ever.
#[test]
fn a_line_that_was_damaged_after_it_was_read_does_not_part_the_copies() {
    let mut w = World::new(44, 3);
    w.set_pace(Pace { snapshot_every: 4, ..Pace::default() });
    write(&mut w, 0, 0, "hello");
    w.settle();
    write(&mut w, 1, 5, " Ben");
    w.settle();
    lose_last_line_of(&w, 1);
    w.sites[2].files = Files::default();
    w.crash(2);
    w.settle();
    assert_eq!((text(w.replica(0)).as_str(), text(w.replica(2)).as_str()), ("hello Ben", "hello"), "so it is before anybody compares");
    for n in 0..12 {
        write(&mut w, 2 * (n % 2), 0, "x");
        rounds(&mut w, &[], 2, 5_000);
    }
    w.settle();
    w.check();
    assert_eq!(text(w.replica(0)), format!("{}hello Ben", "x".repeat(12)));
    let rejects = |w: &World| w.shared.borrow().log.iter().filter(|e| matches!(Line::decode(&e.body), Ok(Line::Reject { .. }))).count();
    let before = rejects(&w);
    for _ in 0..12 {
        write(&mut w, 0, 0, "y");
        rounds(&mut w, &[], 2, 5_000);
    }
    w.settle();
    assert_eq!(rejects(&w), before, "from then on nobody rejects anything");
}

/// Site 1 names a false snapshot again and again. The others say so each time, and they do not read the whole log for each.
#[test]
fn false_snapshots_do_not_make_everybody_read_the_log_all_the_time() {
    let mut w = World::new(45, 2);
    w.set_pace(Pace { snapshot_every: 1_000, ..Pace::default() });
    write(&mut w, 0, 0, "hello");
    w.settle();
    for n in 0..6u8 {
        let covers = w.replica(0).line();
        let digest = hash_role(HashRole::Content, &[n]);
        w.shared.borrow_mut().store.insert(snapshot_name(covers, &digest), vec![n]);
        sign(&w, 1, 0, &Line::Mark { covers, digest: digest.clone(), floor: 0 });
        rounds(&mut w, &[1], 3, 5_000);
        let is_rejected = w.shared.borrow().log.iter().any(|e| Line::decode(&e.body) == Ok(Line::Reject { digest: digest.clone() }));
        assert!(is_rejected, "the snapshot {n}");
    }
    assert_eq!(w.replica(0).counts[0], 1, "the log was read again once");
}

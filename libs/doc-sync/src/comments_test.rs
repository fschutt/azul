//! Threads that stay with their text.

use crate::{
    sim::{body, person, tick, World},
    state::Role,
    Attrs, On, Refused, Thread,
};

fn edit<T>(w: &mut World, site: usize, f: impl FnOnce(&mut crate::Edit<'_>) -> Result<T, Refused>) -> Result<T, Refused> {
    let now = w.now(site);
    w.sites[site].session.replica.edit(now, false, f)
}

fn threads(w: &World, site: usize) -> Vec<Thread> {
    w.replica(site).threads()
}

fn world() -> World {
    let mut w = World::new(31, 3);
    edit(&mut w, 0, |e| e.text(&body(), 0, "one two three", &Attrs::default())).expect("types");
    w.settle();
    w
}

#[test]
fn a_thread_moves_with_its_text_and_outlives_it() {
    let mut w = world();
    let on = On::Text { place: body(), from: 4, to: 7 };
    let id = edit(&mut w, 1, |e| e.comment(&on, "two?")).expect("a comment");
    w.settle();
    edit(&mut w, 0, |e| e.text(&body(), 0, "zero ", &Attrs::default())).expect("types");
    edit(&mut w, 2, |e| e.text(&body(), 5, "-", &Attrs::default())).expect("types inside");
    let answer = edit(&mut w, 0, |e| e.reply(id, "two."));
    assert!(answer.is_ok());
    w.settle();
    let t = &threads(&w, 2)[0];
    assert_eq!(t.on, On::Text { place: body(), from: 9, to: 13 }, "it grew with what was typed inside");
    assert_eq!((t.quote.as_str(), t.done), ("two", false));
    let said: Vec<_> = t.notes.iter().map(|n| (n.by, n.text.as_str())).collect();
    assert_eq!(said, [(person(1), "two?"), (person(0), "two.")]);
    // The text goes; the thread stays where it was.
    edit(&mut w, 2, |e| e.delete(&body(), 7, 8)).expect("deletes");
    edit(&mut w, 1, |e| e.resolve(id, true)).expect("closes");
    w.settle();
    let t = &threads(&w, 0)[0];
    assert_eq!(t.on, On::Text { place: body(), from: 7, to: 7 });
    assert!(t.done);
    assert_eq!(t.quote, "two");
    w.check();
}

#[test]
fn an_answer_brings_a_deleted_thread_back() {
    let mut w = world();
    let on = On::Text { place: body(), from: 0, to: 3 };
    let id = edit(&mut w, 1, |e| e.comment(&on, "hm")).expect("a comment");
    w.settle();
    edit(&mut w, 0, |e| e.delete_thread(id)).expect("deletes");
    edit(&mut w, 2, |e| e.reply(id, "wait")).expect("answers");
    w.settle();
    assert_eq!(threads(&w, 0)[0].notes.len(), 2);
    edit(&mut w, 0, |e| e.delete_thread(id)).expect("deletes");
    w.settle();
    assert!(threads(&w, 1).is_empty());
    assert_eq!(edit(&mut w, 1, |e| e.reply(id, "late")), Err(Refused::NotThere));
}

#[test]
fn a_note_is_its_authors() {
    let mut w = world();
    let on = On::Text { place: body(), from: 0, to: 3 };
    edit(&mut w, 1, |e| e.comment(&on, "mine")).expect("a comment");
    w.settle();
    let note = threads(&w, 0)[0].notes[0].id;
    assert_eq!(edit(&mut w, 2, |e| e.change_note(note, "yours")), Err(Refused::NotAllowed));
    edit(&mut w, 1, |e| e.change_note(note, "still mine")).expect("changes");
    w.settle();
    assert_eq!(threads(&w, 2)[0].notes[0].text, "still mine");
    // Whoever manages the space may.
    edit(&mut w, 0, |e| e.change_note(note, "moderated")).expect("changes");
    w.settle();
    w.check();
    assert_eq!(threads(&w, 1)[0].notes[0].text, "moderated");
}

#[test]
fn who_may_comment_only_changes_nothing_else() {
    let mut w = world();
    w.roles_stay = true;
    {
        let mut s = w.shared.borrow_mut();
        let mut entry = s.members.entries[0].clone();
        entry.insert(person(2), Role::Comment);
        s.members.entries.push(entry);
    }
    w.settle();
    assert_eq!(edit(&mut w, 2, |e| e.text(&body(), 0, "x", &Attrs::default())), Err(Refused::NotAllowed));
    assert_eq!(edit(&mut w, 2, |e| e.delete(&body(), 0, 1)), Err(Refused::NotAllowed));
    let on = On::Text { place: body(), from: 0, to: 3 };
    let id = edit(&mut w, 2, |e| e.comment(&on, "may I")).expect("a comment");
    edit(&mut w, 2, |e| e.resolve(id, true)).expect("closes its own");
    w.settle();
    w.check();
    assert_eq!(threads(&w, 0).len(), 1);
    tick(&mut w.sites[2]);
}

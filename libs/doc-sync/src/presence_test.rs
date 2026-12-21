//! Cursors.

use super::*;
use crate::{
    sim::{body, person, tick, World},
    Attrs, Edit, Refused,
};

fn edit(w: &mut World, site: usize, f: impl FnOnce(&mut Edit<'_>) -> Result<(), Refused>) {
    let now = w.now(site);
    w.sites[site].session.replica.edit(now, false, f).expect("edits");
}

fn cursor_of(w: &World, site: usize, who: u8) -> Option<Cursor> {
    let s = &w.sites[site].session;
    s.roster.cursors(&s.replica).into_iter().find(|(a, _)| a.person == person(who)).map(|(_, c)| c)
}

#[test]
fn a_cursor_is_at_the_same_letter_for_everybody() {
    let mut w = World::new(41, 3);
    edit(&mut w, 0, |e| e.text(&body(), 0, "hello world", &Attrs::default()).map(|_| ()));
    w.settle();
    w.sites[1].session.spot = w.replica(1).spot(&body(), 5, 0);
    tick(&mut w.sites[1]);
    edit(&mut w, 0, |e| e.text(&body(), 0, ">> ", &Attrs::default()).map(|_| ()));
    tick(&mut w.sites[0]);
    let at = |caret, anchor| Some(Cursor::Text { place: body(), caret, anchor });
    assert_eq!(cursor_of(&w, 0, 1), at(8, 0), "what was typed before the text is not in the selection");
    edit(&mut w, 0, |e| e.delete(&body(), 3, 6));
    tick(&mut w.sites[0]);
    assert_eq!(cursor_of(&w, 0, 1), at(3, 0), "the letter is gone, the place is not");
    // Nothing of it is in the log, and whoever is silent is gone after a while.
    let lines = w.shared.borrow().log.len();
    w.shared.borrow_mut().now += GONE_AFTER;
    tick(&mut w.sites[0]);
    assert_eq!(cursor_of(&w, 0, 1), None);
    assert!(w.shared.borrow().log.len() <= lines + 1);
}

#[test]
fn an_older_message_moves_no_cursor_back() {
    let mut roster = Roster::default();
    let actor = Actor { person: person(1), session: 1 };
    roster.heard(actor, 5, Spot::Owner(Owner::Root), 0);
    roster.heard(actor, 4, Spot::Nowhere, 1);
    let replica = Replica::new(person(0), 1);
    assert_eq!(roster.cursors(&replica), [(actor, Cursor::Owner(Owner::Root))]);
    for k in 0..1_000 {
        roster.heard(Actor { person: person(2), session: k }, 1, Spot::Nowhere, 2);
    }
    assert!(roster.cursors(&replica).len() <= PEOPLE_MAX);
}

#[test]
fn messages_read_as_they_were_written() {
    let actor = Actor { person: person(1), session: 77 };
    let id = Id { actor, n: 5 };
    let spots = [
        Spot::Nowhere,
        Spot::Owner(Owner::Cell(id, id.plus(3))),
        Spot::Text { place: body(), caret: Some(id), anchor: None },
    ];
    for spot in spots {
        let m = Message::Here { actor, count: 9, next: 12, spot };
        assert_eq!(Message::decode(&m.encode()), Ok(m));
    }
    let m = Message::Ask { actor, from: 3 };
    assert_eq!(Message::decode(&m.encode()), Ok(m));
    assert!(Message::decode(&[]).is_err());
    assert_eq!(Message::decode(&[9]), Err(Bad::Unknown(9)));
}

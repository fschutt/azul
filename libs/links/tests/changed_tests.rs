//! The number of a link and its last changes: two people who change one link, and a change whose answer
//! was lost.
//!
//! Implements planning/architecture.md section 5.12 ("Changing a link").

use azlin_links::{ChangeMark, Changed, ChangedError, Made, Turn, CHANGES_KEPT};

fn mark(n: u8) -> ChangeMark {
    ChangeMark::from_bytes([n; 32])
}

/// What a node does with a change: it asks whose turn it is, and counts the change only when it makes it.
fn send(link: &mut Changed, seen: u64, change: ChangeMark) -> Turn {
    let turn = link.turn(seen, &change);
    if turn == Turn::Do {
        link.made(seen, change);
    }
    turn
}

/// Anna and Bob have both seen the link with number 1. Bob is second, and is told the newer number.
#[test]
fn two_people_change_one_link_and_the_second_one_hears_it() {
    let mut link = Changed::first();
    assert_eq!(send(&mut link, 1, mark(1)), Turn::Do);
    assert_eq!(send(&mut link, 1, mark(2)), Turn::Behind { changed: 2 });
    assert_eq!(link.number(), 2);
    // he looks at it and decides again
    assert_eq!(send(&mut link, 2, mark(2)), Turn::Do);
    // a number that the link has not reached is no newer state
    assert_eq!(send(&mut link, 9, mark(3)), Turn::Behind { changed: 3 });
}

/// Each change is sent twice, once with a change of somebody else in between. The link then is the same
/// as one whose changes came once.
#[test]
fn a_change_whose_answer_was_lost_is_done_once() {
    let mut link = Changed::first();
    assert_eq!(send(&mut link, 1, mark(1)), Turn::Do);
    assert_eq!(send(&mut link, 1, mark(1)), Turn::Already);
    assert_eq!(send(&mut link, 2, mark(2)), Turn::Do);
    assert_eq!(send(&mut link, 1, mark(1)), Turn::Already);
    let mut once = Changed::first();
    send(&mut once, 1, mark(1));
    send(&mut once, 2, mark(2));
    assert_eq!(link, once);
}

/// Pause, go on, pause: the third message asks for the same as the first one, and it is no repeat.
#[test]
fn the_same_wish_later_is_a_new_change() {
    let mut link = Changed::first();
    let (pause, go_on) = (mark(1), mark(2));
    assert_eq!(send(&mut link, 1, pause), Turn::Do);
    assert_eq!(send(&mut link, 2, go_on), Turn::Do);
    assert_eq!(send(&mut link, 3, pause), Turn::Do);
    assert_eq!(link.number(), 4);
}

/// Reports pause the link while Anna looks at it. Her change does not go over that.
#[test]
fn a_change_that_no_person_sent_counts_too() {
    let mut link = Changed::first();
    link.raise();
    assert_eq!(send(&mut link, 1, mark(1)), Turn::Behind { changed: 2 });
}

/// The list does not grow, and a change that fell out of it is refused and never made a second time.
#[test]
fn a_link_remembers_its_last_changes_only() {
    let mut link = Changed::first();
    let many = CHANGES_KEPT as u64 + 3;
    for seen in 1..=many {
        assert_eq!(send(&mut link, seen, mark(seen as u8)), Turn::Do);
    }
    assert_eq!(link.kept().count(), CHANGES_KEPT);
    assert_eq!(send(&mut link, many, mark(many as u8)), Turn::Already);
    assert_eq!(
        send(&mut link, 1, mark(1)),
        Turn::Behind { changed: many + 1 }
    );
}

#[test]
fn a_damaged_row_is_no_link() {
    let made = |seen| Made {
        seen,
        mark: mark(1),
    };
    assert_eq!(Changed::from_kept(0, Vec::new()), Err(ChangedError::Zero));
    let too_many = vec![made(1); CHANGES_KEPT + 1];
    assert_eq!(
        Changed::from_kept(99, too_many),
        Err(ChangedError::TooMany {
            kept: CHANGES_KEPT + 1
        })
    );
    assert_eq!(
        Changed::from_kept(5, vec![made(5)]),
        Err(ChangedError::FromLater)
    );
    // and what was stored comes back
    let mut link = Changed::first();
    send(&mut link, 1, mark(1));
    send(&mut link, 2, mark(2));
    let back = Changed::from_kept(link.number(), link.kept().copied().collect());
    assert_eq!(back, Ok(link));
}

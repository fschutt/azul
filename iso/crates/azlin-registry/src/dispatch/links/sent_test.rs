//! A link shows a photo and the second half of a film.

use azlin_links::Counters;
use azlin_wire::values::{BytesLimit, CountLimit, List};
use azlin_wire::verbs::{Audience, LinkGrant, LinkKind, LinkOptions, LinkParts};

use super::*;
use crate::check::tests::bed::{account, at, Bed, NOW};
use crate::share_rows::example::{bytes, grant, link, link_id, none_set, object, parts};
use crate::share_rows::ShareFact;

/// The link of the examples, and its list.
const LINK: u8 = 8;
const LIST: u8 = 9;

const PHOTO: u8 = 1;
const FILM: u8 = 2;

fn piece(n: u8, (from, to): (u64, u64), whole: u64) -> Piece {
    Piece {
        object: object(n),
        from: ByteCount::new(from),
        to: ByteCount::new(to),
        whole: ByteCount::new(whole),
    }
}

fn row(grants: Vec<LinkGrant>, options: LinkOptions) -> LinkNow {
    let parts = LinkParts {
        grants: List::new(grants).unwrap(),
        ..parts(Vec::new())
    };
    LinkNow {
        ended: None,
        ..link(options, LinkKind::File, parts)
    }
}

fn both() -> Vec<LinkGrant> {
    vec![
        grant(PHOTO, PartOfObject::Whole),
        grant(FILM, bytes(500, 500)),
    ]
}

/// RED when somebody who has read the first half of a photo has "downloaded" it, or when a film that he has read in three pieces never counts.
#[test]
fn a_thing_was_had_with_its_last_byte() {
    let row = row(both(), none_set(Audience::Anyone));
    for (piece, ends) in [
        (piece(PHOTO, (0, 100), 100), vec![0]),
        (piece(PHOTO, (0, 99), 100), vec![]),
        (piece(PHOTO, (99, 100), 100), vec![0]),
        (piece(FILM, (500, 999), 2_000), vec![]),
        (piece(FILM, (999, 1_000), 2_000), vec![1]),
        // the link shows less of the film than there is
        (piece(FILM, (1_000, 2_000), 2_000), vec![]),
        // the list of the link is none of the things that it shows
        (piece(LIST, (0, 10), 10), vec![]),
    ] {
        assert_eq!(piece.ends(&row), (2, ends), "{piece:?}");
    }
}

/// An empty folder. Whoever has its list has all of it.
#[test]
fn a_link_that_shows_no_file_shows_its_list() {
    let row = row(Vec::new(), none_set(Audience::Anyone));
    assert_eq!(piece(LIST, (0, 10), 10).ends(&row), (1, vec![0]));
    assert_eq!(piece(LIST, (0, 9), 10).ends(&row), (1, vec![]));
}

/// RED when the server sends the last piece first and asks then: with that the limit is only a word.
#[test]
fn the_leader_is_asked_first_about_a_link_with_a_limit() {
    let free = none_set(Audience::Anyone);
    let mut once = free.clone();
    once.one_time = Switch::On;
    let mut three_times = free.clone();
    three_times.most_downloads = Setting::Is(CountLimit::new(3).unwrap());
    let mut some_bytes = free.clone();
    some_bytes.most_bytes = Setting::Is(BytesLimit::new(60).unwrap());
    for (options, told, left) in [
        (free, Told::After, None),
        (once, Told::Before, None),
        (three_times, Told::Before, None),
        (some_bytes, Told::Before, Some(ByteCount::new(20))),
    ] {
        let mut bed = Bed::new();
        bed.share(ShareFact::Link(row(both(), options)));
        let used = Counters {
            bytes_served: ByteCount::new(40),
            ..Counters::zero()
        };
        bed.share(ShareFact::Used(link_id(LINK), used));
        let limits = limits(&bed.fx.reg, &account(), &link_id(LINK))
            .unwrap()
            .unwrap();
        assert_eq!((limits.told(), limits.bytes), (told, left));
    }
}

/// Somebody reads ten gigabytes, and in the middle the link is ended. RED when he gets the rest too.
#[test]
fn a_link_that_was_ended_is_shut_for_the_next_piece() {
    let mut bed = Bed::new();
    let mut now = row(both(), none_set(Audience::Anyone));
    let stands = |bed: &Bed| {
        let piece = piece(FILM, (500, 600), 2_000);
        let found = shows(
            &bed.fx.reg,
            bed.teams(),
            &account(),
            &link_id(LINK),
            &piece,
            at(NOW),
        );
        found.unwrap().map(|shows| shows.stands)
    };
    assert_eq!(stands(&bed), None);
    bed.share(ShareFact::Link(now.clone()));
    assert_eq!(stands(&bed), Some(Stands::Open));
    now.ended = Some(at(NOW));
    bed.share(ShareFact::Link(now));
    assert_eq!(stands(&bed), Some(Stands::Shut));
}

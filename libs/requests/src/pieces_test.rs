use super::*;
use crate::{
    sealed::SentName,
    testkit::{drop_id, Counting},
};

const FULL: &[u8] = &[7; PIECE_MOST];
const MIB: u64 = 1024 * 1024;

fn film() -> What {
    What::File {
        name: SentName::new("film.mp4").unwrap(),
    }
}

/// The heads of a film with this many pieces, its first one in the drop `first`.
fn cut(first: u8, pieces: u32) -> Vec<Head> {
    let (head, sending) = Sending::begin(drop_id(first), film(), &mut Counting(first)).unwrap();
    let (mut heads, mut sending) = (vec![head], Some(sending));
    for number in 2..=pieces {
        let rest = if number == pieces {
            Rest::Last
        } else {
            Rest::More
        };
        let (head, after) = sending.take().unwrap().piece(rest).unwrap();
        heads.push(head);
        sending = after;
    }
    assert!(
        sending.is_none(),
        "after the last piece there is no sender any more"
    );
    heads
}

#[test]
fn a_film_comes_together_in_any_order() {
    let heads = cut(1, 4);
    let mut film = Joining::begin(drop_id(1), &heads[0], FULL).unwrap();
    assert_eq!(film.piece(&heads[2], FULL), Ok(8 * MIB));
    assert_eq!(film.state(), FileState::NotComplete { there: 2, of: None });
    assert_eq!(film.piece(&heads[3], b"the end"), Ok(12 * MIB));
    assert_eq!(
        film.state(),
        FileState::NotComplete {
            there: 3,
            of: Some(4)
        }
    );
    assert_eq!(film.piece(&heads[1], FULL), Ok(4 * MIB));
    assert_eq!(film.state(), FileState::Whole);

    let picture = Head::First {
        what: self::film(),
        more: None,
    };
    let one = Joining::begin(drop_id(1), &picture, b"small").unwrap();
    assert_eq!(one.state(), FileState::Whole);
}

/// Somebody has seen the id of the first piece of a film and puts pieces of his own beside it.
#[test]
fn a_stranger_breaks_no_file_by_naming_it() {
    let heads = cut(1, 3);
    let mut film = Joining::begin(drop_id(1), &heads[0], FULL).unwrap();
    let his = FileSecret::draw(&mut Counting(99)).unwrap();
    for (number, rest) in [(2, Rest::Last), (2, Rest::More), (3, Rest::Last)] {
        let forged = Head::Next {
            first: drop_id(1),
            secret: his.clone(),
            number,
            rest,
        };
        assert_eq!(film.piece(&forged, FULL), Err(DoesNotFit::OfAnotherFile));
    }
    // a piece of a film of his own, and its beginning
    let other = cut(9, 3);
    assert_eq!(film.piece(&other[1], FULL), Err(DoesNotFit::OfAnotherFile));
    assert_eq!(film.piece(&other[0], FULL), Err(DoesNotFit::OfAnotherFile));
    film.piece(&heads[1], FULL).unwrap();
    film.piece(&heads[2], b"the end").unwrap();
    assert_eq!(film.state(), FileState::Whole);

    // a picture is whole with its one piece, and nobody makes it longer
    let picture = Head::First {
        what: self::film(),
        more: None,
    };
    let mut picture = Joining::begin(drop_id(1), &picture, b"small").unwrap();
    assert_eq!(
        picture.piece(&heads[1], FULL),
        Err(DoesNotFit::OfAnotherFile)
    );
}

#[test]
fn a_piece_that_does_not_fit_changes_nothing() {
    let heads = cut(1, 3);
    assert_eq!(
        Joining::begin(drop_id(2), &heads[1], FULL).err(),
        Some(DoesNotFit::NotTheFirst)
    );
    let short = Joining::begin(drop_id(1), &heads[0], b"short");
    assert_eq!(short.err(), Some(DoesNotFit::Length));

    let mut film = Joining::begin(drop_id(1), &heads[0], FULL).unwrap();
    assert_eq!(film.piece(&heads[1], b"short"), Err(DoesNotFit::Length));
    film.piece(&heads[1], FULL).unwrap();
    assert_eq!(film.piece(&heads[1], FULL), Err(DoesNotFit::Twice));
    let secret = match &heads[0] {
        Head::First {
            more: Some(secret), ..
        } => secret.clone(),
        other => panic!("a film of three pieces begins with its secret, not {other:?}"),
    };
    let piece = |number, rest| Head::Next {
        first: drop_id(1),
        secret: secret.clone(),
        number,
        rest,
    };
    film.piece(&heads[2], b"the end").unwrap();
    assert_eq!(
        film.piece(&piece(4, Rest::More), FULL),
        Err(DoesNotFit::AfterTheLast)
    );
    assert_eq!(film.state(), FileState::Whole);

    let mut film = Joining::begin(drop_id(1), &heads[0], FULL).unwrap();
    film.piece(&piece(3, Rest::More), FULL).unwrap();
    assert_eq!(
        film.piece(&piece(2, Rest::Last), FULL),
        Err(DoesNotFit::AfterTheLast)
    );
}

#[test]
fn a_file_has_no_more_pieces_than_one_order_can_delete() {
    let heads = cut(1, PIECES_MOST);
    assert_eq!(heads.len(), 1_000);
    let (_, mut sending) = Sending::begin(drop_id(1), film(), &mut Counting(1)).unwrap();
    for _ in 2..=PIECES_MOST {
        sending = sending.piece(Rest::More).unwrap().1.unwrap();
    }
    assert_eq!(
        sending.piece(Rest::Last).map(|_| ()),
        Err(SealError::TooLong)
    );
}

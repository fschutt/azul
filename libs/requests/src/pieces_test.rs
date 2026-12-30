use super::*;
use crate::{sealed::SentName, testkit::drop_id};

type Pieces<'a, const N: usize> = [(&'a Head, &'a [u8]); N];

fn film() -> What {
    What::File {
        name: SentName::new("film.mp4").unwrap(),
    }
}

/// The heads of a file that is sent in these pieces, first piece under the id `first`.
fn cut(first: u8, pieces: &[&[u8]]) -> Vec<Head> {
    let mut sending = Some(Sending::new(drop_id(first), film()));
    let mut heads = Vec::new();
    for (at, contents) in pieces.iter().enumerate() {
        let rest = if at + 1 == pieces.len() {
            Rest::Last
        } else {
            Rest::More
        };
        let (head, next) = sending.take().unwrap().piece(contents, rest);
        heads.push(head);
        sending = next;
    }
    assert!(
        sending.is_none(),
        "after the last piece there is no sender any more"
    );
    heads
}

/// Joins the pieces as a device does: `Ok(true)` when the file is whole.
fn join(first: u8, pieces: &[(&Head, &[u8])]) -> Result<bool, Broken> {
    let (head, contents) = pieces[0];
    let (what, mut joined) = Joining::first(drop_id(first), head.clone(), contents)?;
    assert_eq!(what, film());
    for (head, contents) in &pieces[1..] {
        joined = match joined {
            Joined::More(joining) => joining.piece(head, contents)?,
            Joined::Whole => panic!("a piece after the last one"),
        };
    }
    Ok(matches!(joined, Joined::Whole))
}

#[test]
fn a_film_in_three_pieces_is_whole_again() {
    let parts: [&[u8]; 3] = [b"one", b"two", b"three"];
    let heads = cut(1, &parts);
    let all: Vec<_> = heads.iter().zip(parts).collect();
    assert_eq!(join(1, &all[..1]), Ok(false));
    assert_eq!(join(1, &all[..2]), Ok(false));
    assert_eq!(join(1, &all), Ok(true));
    let small = cut(1, &[b"all of it"]);
    assert_eq!(join(1, &[(&small[0], b"all of it")]), Ok(true));
}

#[test]
fn a_piece_that_is_missing_or_comes_twice_is_noticed() {
    let heads = cut(1, &[b"one", b"two", b"three"]);
    let (one, two, three) = (&heads[0], &heads[1], &heads[2]);
    let missing: Pieces<2> = [(one, b"one"), (three, b"three")];
    assert_eq!(join(1, &missing), Err(Broken::NotTheNext { expected: 2 }));
    let twice: Pieces<3> = [(one, b"one"), (two, b"two"), (two, b"two")];
    assert_eq!(join(1, &twice), Err(Broken::NotTheNext { expected: 3 }));
    assert_eq!(join(2, &[(two, b"two")]), Err(Broken::NotTheFirst));
}

/// A server puts a piece of another film into this one, or changes what a piece holds.
#[test]
fn a_piece_of_another_film_is_noticed() {
    let film = cut(1, &[b"one", b"two"]);
    let other = cut(9, &[b"one", b"six"]);
    let of_another: Pieces<2> = [(&film[0], b"one"), (&other[1], b"six")];
    assert_eq!(join(1, &of_another), Err(Broken::OfAnotherFile));
    let two_first: Pieces<2> = [(&film[0], b"one"), (&other[0], b"one")];
    assert_eq!(join(1, &two_first), Err(Broken::OfAnotherFile));
    let changed: Pieces<2> = [(&film[0], b"one"), (&film[1], b"tvo")];
    assert_eq!(join(1, &changed), Err(Broken::OtherContents));
    // the same bytes, cut in another place
    let moved: Pieces<2> = [(&film[0], b"onet"), (&film[1], b"wo")];
    assert_eq!(join(1, &moved), Err(Broken::OtherContents));
}

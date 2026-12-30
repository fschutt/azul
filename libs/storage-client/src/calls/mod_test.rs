//! The rows of an answer, as a server could write them.

use azlin_seams::{Epoch, KeyId};
use azlin_wire::{
    frame::frame,
    values::Rows,
    verbs::{WrapKind, WrapPlace},
};

use super::row;
use crate::fault::{Lost, NotDone};

fn places(count: u32) -> Vec<WrapPlace> {
    let place = |number| WrapPlace {
        epoch: Epoch::new(number).unwrap(),
        kind: WrapKind::SpaceKey,
        recipient: KeyId::from_bytes([7; KeyId::LEN]),
    };
    (1..=count).map(place).collect()
}

fn read(body: &[u8], count: u64) -> Result<Vec<WrapPlace>, NotDone> {
    row::<WrapPlace>(body, Rows::new(count).unwrap())
}

#[test]
fn a_row_that_breaks_off_is_no_answer() {
    let rows = places(3);
    let body: Vec<u8> = rows
        .iter()
        .flat_map(|place| frame(place).unwrap())
        .collect();
    assert_eq!(read(&body, 3).unwrap(), rows);

    let odd = Err(NotDone::NoAnswer(Lost::Odd));
    // Cut at every byte: in the length of a document, in a document, and between two of them.
    for end in 0..body.len() {
        assert_eq!(read(&body[..end], 3), odd, "{end}");
    }
    // One more than the header says, and a length that no such document has.
    assert_eq!(read(&body, 2), odd);
    assert_eq!(read(&[0xff; 64], 1), odd);
}

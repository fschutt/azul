//! What the shapes say is what the reader does.

use azlin_wire::{scan, shape::most_of};

use crate::{
    bytes::{any_header, extreme_header, Dice},
    samples::rows,
};

#[test]
fn everything_that_a_shape_allows_is_read_and_written_again_as_it_was() {
    let mut dice = Dice(1);
    for row in rows() {
        for _ in 0..500 {
            let mut bytes = Vec::new();
            any_header(row.fields, &mut dice, &mut bytes);
            assert_eq!(
                (row.again)(&bytes).as_ref(),
                Ok(&bytes),
                "{}: {bytes:02x?}",
                row.name
            );
        }
    }
}

#[test]
fn the_longest_header_has_exactly_the_bytes_that_its_table_says() {
    for row in rows() {
        let mut bytes = Vec::new();
        extreme_header(row.fields, true, &mut bytes);
        assert_eq!(bytes.len() as u64, most_of(row.fields), "{}", row.name);
        assert_eq!(scan::check(&bytes, row.fields), Ok(()), "{}", row.name);
    }
}

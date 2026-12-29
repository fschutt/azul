use azlin_orders::OsRng;

use super::*;
use crate::server::bed::{image, LEAST, LONG, MIB};

const FRESH: Data = Data::Fresh { least: LEAST.data };

fn made(bytes: u64, data: Data) -> Result<Made, NoTable> {
    Table::of(&image())
        .unwrap()
        .for_disk(bytes, data, &mut OsRng)
}

fn sector(piece: &[u8], at: usize) -> &[u8] {
    &piece[at * S..(at + 1) * S]
}

#[test]
fn the_table_fits_the_disk_and_its_copy_lies_at_the_end() {
    let made = made(LONG, FRESH).unwrap();
    let last = LONG / SECTOR - 1;
    let (front, back) = (sector(&made.first, 1), sector(&made.last, 32));
    for (head, mine, other, entries) in [(front, 1, last, 2), (back, last, 1, last - 32)] {
        assert_eq!(
            (long(head, 24), long(head, 32), long(head, 72)),
            (Some(mine), Some(other), Some(entries))
        );
        assert_eq!(
            (short(head, 16), long(head, 48)),
            (Some(head_sum(head)), Some(last - 33))
        );
        assert_eq!(short(head, 88), Some(crc32fast::hash(&made.last[..32 * S])));
    }
    assert_eq!(made.first[2 * S..], made.last[..32 * S]);
    assert_eq!(made.last_at + made.last.len() as u64, LONG);
    assert_eq!(short(&made.first, 446 + 12), u32::try_from(last).ok());
    // the image can be read from it like from a new disk
    assert_eq!(Table::of(&made.first).unwrap().end, last - 33);
    let entry = &made.first[2 * S + 256..2 * S + 384];
    assert_eq!(
        (&entry[..16], long(entry, 32), long(entry, 40)),
        (&LINUX[..], Some(DATA_START_SECTOR), Some(last - 33))
    );
    assert_eq!(&entry[56..62], b"a\0z\0l\0");
    assert_eq!(
        made.data,
        Some((1 << 30, (last - 32 - DATA_START_SECTOR) * SECTOR))
    );
}

#[test]
fn without_data_the_partitions_are_those_of_the_image() {
    let made = made(LONG, Data::None).unwrap();
    assert_eq!(
        (&made.first[2 * S..], made.data),
        (&image()[2 * S..34 * S], None)
    );
}

#[test]
fn a_disk_that_is_too_short_gets_no_table() {
    assert_eq!(
        made(5 * MIB, Data::None).map(|made| made.last_at),
        Ok(5 * MIB - 33 * SECTOR)
    );
    for bytes in [0, SECTOR, 5 * MIB - SECTOR] {
        assert_eq!(
            made(bytes, Data::None),
            Err(NoTable::ImageTooLong),
            "{bytes}"
        );
    }
    // the data begins behind the first GiB
    for (data, least) in [(FRESH, 64), (Data::Kept, 2)] {
        let no = Err(NoTable::NoRoomForData);
        assert_eq!(made(1024 * MIB, data), no);
        assert_eq!(
            made((1024 + least) * MIB, data),
            no,
            "the copy of the table needs room too"
        );
        assert!(made((1025 + least) * MIB, data).is_ok());
    }
}

#[test]
fn an_image_without_a_whole_table_is_none() {
    for at in [
        512,
        512 + 12,
        512 + 16,
        512 + 40,
        1024,
        1024 + 40,
        34 * 512 - 1,
    ] {
        let mut image = image();
        image[at] ^= 1;
        assert_eq!(Table::of(&image), None, "{at}");
    }
    assert_eq!(Table::of(&image()[..1000]), None);
    assert_eq!(Table::of(&vec![0; 1 << 20]), None);
}

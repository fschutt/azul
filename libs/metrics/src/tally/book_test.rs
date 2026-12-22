use super::{
    book::{put, take, Book, HEAD_BYTES, SERVER_NAME_BYTES, VERSION},
    cell::{Cell, Key, ServerId, Span},
    cell_test::copies,
    count,
    dice::Dice,
};
use crate::{journal::crc32, Refusal};

pub(super) fn key(server: u8, span: Span, start: u32, subject: &str) -> Key {
    Key { start, span, server: ServerId([server; 8]), subject: subject.to_string() }
}

fn sample(dice: &mut Dice) -> Book {
    let mut book = Book::default();
    for server in 1..4u8 {
        book.name(ServerId([server; 8]), 5, &format!("pages-{server}"));
        for hour in 0..5 {
            book.join(&key(server, Span::Hour, 480_000 + hour, ""), &copies(dice, 3)[2], 10 + u64::from(hour));
        }
        book.join(&key(server, Span::Day, 480_000, "shop/web build/linux"), &copies(dice, 9)[8], 77);
    }
    book
}

#[test]
fn a_book_comes_back_from_its_bytes() {
    let mut dice = Dice(2);
    for _ in 0..20 {
        let book = sample(&mut dice);
        let bytes = book.to_bytes();
        let back = Book::of_bytes(&bytes).unwrap();
        assert_eq!(back, book);
        assert_eq!(back.to_bytes(), bytes);
        assert_eq!(Book::turn_of(&bytes[..HEAD_BYTES]), Ok(77));
    }
    let empty = Book::default();
    assert_eq!(Book::of_bytes(&empty.to_bytes()), Ok(empty));
}

#[test]
fn a_server_without_a_name_keeps_its_cells() {
    let mut book = Book::default();
    let mut cell = Cell::default();
    cell.count(count::REQUESTS, 1);
    book.join(&key(9, Span::Hour, 7, ""), &cell, 1);
    assert_eq!(Book::of_bytes(&book.to_bytes()), Ok(book));
}

#[test]
fn the_latest_name_of_a_server_stands() {
    let id = ServerId([1; 8]);
    let mut book = Book::default();
    book.name(id, 5, "old");
    book.name(id, 9, "new");
    book.name(id, 7, "between");
    book.name(id, 99, "\n");
    assert_eq!(book.servers[&id].name, "new");
    book.name(id, 100, &"ü".repeat(SERVER_NAME_BYTES));
    assert_eq!(book.servers[&id].name.len(), SERVER_NAME_BYTES);
}

#[test]
fn damaged_bytes_are_refused_and_never_a_panic() {
    let mut dice = Dice(13);
    let bytes = sample(&mut dice).to_bytes();
    for at in 0..bytes.len().min(600) {
        assert!(Book::of_bytes(&bytes[..at]).is_err(), "cut at {at}");
        let mut changed = bytes.clone();
        changed[at] ^= 1 << (at % 8);
        assert!(Book::of_bytes(&changed).is_err(), "changed at {at}");
    }
    // With a checksum that fits: from a server that lies. Whatever is read must be what can be written again.
    let mut read = 0;
    for _ in 0..30_000 {
        let mut changed = bytes[..bytes.len() - 4].to_vec();
        for _ in 0..1 + dice.below(4) {
            let at = 5 + usize::try_from(dice.below(changed.len() as u64 - 5)).unwrap();
            changed[at] = u8::try_from(dice.below(256)).unwrap();
        }
        if dice.below(4) == 0 {
            changed.truncate(5 + usize::try_from(dice.below(changed.len() as u64 - 5)).unwrap());
        }
        let sum = crc32(&changed);
        changed.extend_from_slice(&sum.to_le_bytes());
        if let Ok(book) = Book::of_bytes(&changed) {
            read += 1;
            assert_eq!(Book::of_bytes(&book.to_bytes()), Ok(book));
        }
    }
    assert!(read > 100, "some of them are books: {read}");
}

#[test]
fn a_length_that_promises_more_than_there_is_takes_no_memory() {
    let mut bytes = b"AZNB".to_vec();
    bytes.push(VERSION);
    put(&mut bytes, 0);
    put(&mut bytes, 200);
    let sum = crc32(&bytes);
    bytes.extend_from_slice(&sum.to_le_bytes());
    assert_eq!(Book::of_bytes(&bytes), Err(Refusal::FileBroken("content")));
}

#[test]
fn a_later_version_is_named_and_a_later_part_is_left_out() {
    let mut bytes = Book::default().to_bytes();
    bytes[4] = VERSION + 1;
    assert_eq!(Book::of_bytes(&bytes), Err(Refusal::FileNewer(VERSION + 1)));
    assert_eq!(Book::turn_of(&bytes), Err(Refusal::FileNewer(VERSION + 1)));
    assert_eq!(Book::turn_of(b"AZNB\x00\x01"), Err(Refusal::FileBroken("start")));
    assert_eq!(Book::of_bytes(b"hello"), Err(Refusal::FileBroken("magic")));
    // One server, one subject, one cell with a count and a part of the kind 9.
    let mut body = vec![0, 0, 0, 7, 3];
    body.extend_from_slice(&[9, 2, 1, 2, 1, 2, 2, 5]);
    let mut bytes = b"AZNB\x01\x03\x01".to_vec();
    bytes.extend_from_slice(&[1; 8]);
    bytes.extend_from_slice(&[0, 0, 1, 0, 1, u8::try_from(body.len()).unwrap()]);
    bytes.extend_from_slice(&body);
    let sum = crc32(&bytes);
    bytes.extend_from_slice(&sum.to_le_bytes());
    let book = Book::of_bytes(&bytes).unwrap();
    assert_eq!(book.cells[&key(1, Span::Hour, 7, "")].cell.counts, [(count::REQUESTS, 5)].into());
}

#[test]
fn numbers_of_any_size_come_back() {
    for value in [0, 1, 127, 128, 300, 1 << 35, u64::MAX - 1, u64::MAX] {
        let mut bytes = Vec::new();
        put(&mut bytes, value);
        bytes.push(42);
        let mut rest = &bytes[..];
        assert_eq!((take(&mut rest), rest), (Some(value), &[42u8][..]));
    }
    assert_eq!(take(&mut &[0xFF; 10][..]), None, "more than 64 bits");
    assert_eq!(take(&mut &[0x80][..]), None);
}

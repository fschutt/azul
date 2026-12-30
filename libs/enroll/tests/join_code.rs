//! The code of a new device and the squares that it is shown in (planning/architecture.md section 7.4): what goes
//! in comes out, in any order, and what somebody makes up is refused.

use azlin_enroll::join_code::{JoinCode, NoJoinCode};
use azlin_enroll::squares::{
    cut, read_text, NoRow, NoSquare, Reader, Taken, TooLong, What, MOST_BYTES, MOST_SQUARES, PART,
};
use azlin_regbase::{bundle_lens, HardwareChip, HardwareKey, HardwareKind, StrongColumns, SuiteId};
use azlin_seams::sim::Rng;
use azlin_seams::DeviceId;

/// The suite of the keys of a device: X25519 with ML-KEM-1024, and two signatures.
const STRONG: SuiteId = SuiteId(3);

/// The point G of the curve P-256: a public key that every program takes.
const POINT: [u8; 65] = [
    0x04, 0x6b, 0x17, 0xd1, 0xf2, 0xe1, 0x2c, 0x42, 0x47, 0xf8, 0xbc, 0xe6, 0xe5, 0x63, 0xa4, 0x40,
    0xf2, 0x77, 0x03, 0x7d, 0x81, 0x2d, 0xeb, 0x33, 0xa0, 0xf4, 0xa1, 0x39, 0x45, 0xd8, 0x98, 0xc2,
    0x96, 0x4f, 0xe3, 0x42, 0xe2, 0xfe, 0x1a, 0x7f, 0x9b, 0x8e, 0xe7, 0xeb, 0x4a, 0x7c, 0x0f, 0x9e,
    0x16, 0x2b, 0xce, 0x33, 0x57, 0x6b, 0x31, 0x5e, 0xce, 0xcb, 0xb6, 0x40, 0x68, 0x37, 0xbf, 0x51,
    0xf5,
];

fn keys(rng: &mut Rng) -> StrongColumns {
    let (seal, sign) = bundle_lens(STRONG).unwrap();
    StrongColumns::new(STRONG, rng.bytes(seal), rng.bytes(sign)).unwrap()
}

fn laptop(rng: &mut Rng) -> JoinCode {
    JoinCode {
        device: DeviceId::from_bytes([7; 16]),
        keys: keys(rng),
        chip: Some(
            HardwareKey::new(HardwareKind::P256, HardwareChip::SecureEnclave, &POINT).unwrap(),
        ),
    }
}

fn read_all(what: What, lines: &[String]) -> Result<Taken, NoSquare> {
    let mut reader = Reader::new(what);
    let mut last = Err(NoSquare::SomethingElse);
    for line in lines {
        last = reader.take(line);
        last.clone()?;
    }
    last
}

#[test]
fn a_phone_reads_the_keys_of_a_laptop_in_any_order() {
    let mut rng = Rng::new(1);
    for chip in [true, false] {
        let mut code = laptop(&mut rng);
        if !chip {
            code.chip = None;
        }
        let mut lines = code.squares().unwrap();
        assert!(lines.len() > 1, "the keys need more than one square");
        rng.shuffle(&mut lines);
        // The camera sees most squares more than once.
        let again = lines.first().unwrap().clone();
        lines.insert(1, again);
        assert_eq!(JoinCode::from_text(&lines.join("\n\n")), Ok(code));
    }
}

#[test]
fn the_screen_says_how_many_squares_are_there() {
    let lines = laptop(&mut Rng::new(2)).squares().unwrap();
    let mut reader = Reader::new(What::Device);
    let of = lines.len();
    assert_eq!(reader.take(&lines[0]), Ok(Taken::More { have: 1, of }));
    assert_eq!(reader.take(&lines[0]), Ok(Taken::More { have: 1, of }));
    assert_eq!(reader.take(&lines[3]), Ok(Taken::More { have: 2, of }));
    // The square on a parcel does no harm.
    assert_eq!(
        reader.take("https://example.org"),
        Err(NoSquare::SomethingElse)
    );
    assert_eq!(reader.take(&lines[1]), Ok(Taken::More { have: 3, of }));
    assert_eq!(
        JoinCode::from_text(&lines[..2].join("\n")),
        Err(NoJoinCode::Parts { have: 2, of })
    );
    assert_eq!(JoinCode::from_text(" \n\n"), Err(NoJoinCode::Empty));
}

#[test]
fn the_squares_of_two_computers_are_never_put_together() {
    let mut rng = Rng::new(3);
    let (one, other) = (laptop(&mut rng), laptop(&mut rng));
    let (ones, others) = (one.squares().unwrap(), other.squares().unwrap());
    let mut mixed = ones.clone();
    mixed[4] = others[4].clone();
    let mut reader = Reader::new(What::Device);
    let answers: Vec<_> = mixed.iter().map(|line| reader.take(line)).collect();
    assert!(answers
        .iter()
        .all(|answer| matches!(answer, Ok(Taken::More { .. }))));
    // The person holds the phone still before one of them, and it reads that one.
    let read = ones.iter().find_map(|line| match reader.take(line) {
        Ok(Taken::All(bytes)) => Some(bytes),
        _ => None,
    });
    assert_eq!(read, Some(one.to_bytes()));
}

#[test]
fn a_letter_that_was_read_wrongly_is_noticed() {
    let mut lines = laptop(&mut Rng::new(4)).squares().unwrap();
    let last = lines[2].pop().unwrap();
    lines[2].push(if last == 'A' { 'B' } else { 'A' });
    assert_eq!(read_all(What::Device, &lines), Err(NoSquare::ReadWrongly));
}

#[test]
fn a_line_that_cut_does_not_write_is_refused() {
    let part = "A".repeat(PART);
    let damaged = [
        "azlin-device:1".to_string(),
        "azlin-device:1:".to_string(),
        "azlin-device:1:0011aabb:1:1".to_string(),
        "azlin-device:1:0011aabb:1:1:AA:AA".to_string(),
        // Two ways to write a number, and numbers out of the row.
        format!("azlin-device:1:0011aabb:01:2:{part}"),
        format!("azlin-device:1:0011aabb:+1:2:{part}"),
        format!("azlin-device:1:0011aabb:0:2:{part}"),
        format!("azlin-device:1:0011aabb:3:2:{part}"),
        format!("azlin-device:1:0011aabb:1:{}:{part}", MOST_SQUARES + 1),
        "azlin-device:1:0011aabb:1:99999999999999999999999:AA".to_string(),
        // A part in the middle that is not full, and a last one that is empty.
        "azlin-device:1:0011aabb:1:2:AA".to_string(),
        "azlin-device:1:0011aabb:2:2:".to_string(),
        format!("azlin-device:1:0011aabb:2:2:{part}A"),
        // The digits of the hash.
        "azlin-device:1:0011AABB:1:1:AA".to_string(),
        "azlin-device:1:0011aab:1:1:AA".to_string(),
        "azlin-device:1:0011aabg:1:1:AA".to_string(),
        format!("azlin-device:1:0011aabb:1:1:{}", "A".repeat(100_000)),
    ];
    for line in &damaged {
        let shown: String = line.chars().take(60).collect();
        assert_eq!(
            Reader::new(What::Device).take(line),
            Err(NoSquare::Damaged),
            "{shown}"
        );
    }
    assert_eq!(
        Reader::new(What::Device).take("azlin-device:2:whatever stands here later"),
        Err(NoSquare::Newer)
    );
    assert_eq!(
        Reader::new(What::Device).take("azlin-devices:1:0011aabb:1:1:AA"),
        Err(NoSquare::SomethingElse)
    );
}

#[test]
fn a_row_of_squares_has_an_end() {
    let most = vec![9; MOST_BYTES];
    let lines = cut(What::Device, &most).unwrap();
    assert_eq!(lines.len(), MOST_SQUARES);
    assert_eq!(read_all(What::Device, &lines), Ok(Taken::All(most)));
    assert_eq!(
        cut(What::Device, &vec![9; MOST_BYTES + 1]),
        Err(TooLong {
            bytes: MOST_BYTES + 1
        })
    );
    let nothing = cut(What::Device, &[]).unwrap();
    assert_eq!(read_all(What::Device, &nothing), Ok(Taken::All(Vec::new())));
}

#[test]
fn a_code_has_one_way_to_be_written() {
    let code = laptop(&mut Rng::new(5));
    let bytes = code.to_bytes();
    assert_eq!(JoinCode::from_bytes(&bytes), Ok(code));
    // Cut off anywhere it is none, and with something behind it neither.
    for end in 0..bytes.len() {
        assert_eq!(
            JoinCode::from_bytes(&bytes[..end]),
            Err(NoJoinCode::Damaged),
            "the first {end} bytes"
        );
    }
    let longer = [bytes.as_slice(), &[0]].concat();
    assert_eq!(JoinCode::from_bytes(&longer), Err(NoJoinCode::Damaged));
    let with = |place: usize, byte: u8| {
        let mut other = bytes.clone();
        other[place] = byte;
        JoinCode::from_bytes(&other)
    };
    assert_eq!(with(0, 2), Err(NoJoinCode::Newer));
    // A kind of chip and a maker that nobody knows, and a key that lies on no curve.
    assert_eq!(with(17, 2), Err(NoJoinCode::Damaged));
    assert_eq!(with(18, 9), Err(NoJoinCode::Damaged));
    assert_eq!(with(20, 0), Err(NoJoinCode::Damaged));
    // A suite that nobody knows.
    assert_eq!(with(84, 0xff), Err(NoJoinCode::Damaged));
}

/// Somebody pastes the answer of an invited person where the code of a new computer belongs.
#[test]
fn a_row_of_one_kind_is_not_read_as_another() {
    let bytes = Rng::new(9).bytes(1000);
    for what in What::ALL {
        let text = cut(what, &bytes).unwrap().join("\n");
        for asked in What::ALL {
            let read = read_text(asked, &text);
            if asked == what {
                assert_eq!(read, Ok(bytes.clone()));
            } else {
                assert_eq!(read, Err(NoRow::Square(NoSquare::SomethingElse)));
            }
        }
    }
}

/// The same bytes have another hash as a row of another kind, so it is not enough to write another word in front.
#[test]
fn another_word_in_front_makes_no_other_row() {
    let bytes = Rng::new(9).bytes(1000);
    let text = cut(What::Person, &bytes).unwrap().join("\n");
    let other = text.replace(What::Person.word(), What::Welcome.word());
    let read = read_text(What::Welcome, &other);
    assert_eq!(read, Err(NoRow::Square(NoSquare::ReadWrongly)));
}

#[test]
fn a_pasted_row_says_what_is_missing() {
    let bytes = Rng::new(9).bytes(1000);
    let lines = cut(What::Person, &bytes).unwrap();
    let of = lines.len();
    assert!(of > 1);
    let spaced = format!("\n  {}  \n\n", lines.join("\n\n"));
    assert_eq!(read_text(What::Person, &spaced), Ok(bytes));
    let have = of - 1;
    let short = lines[1..].join("\n");
    let read = read_text(What::Person, &short);
    assert_eq!(read, Err(NoRow::Parts { have, of }));
    assert_eq!(read_text(What::Person, " \n\n"), Err(NoRow::Empty));
}

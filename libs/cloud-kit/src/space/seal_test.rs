use azlin_seams::Secret;

use super::*;

const SPACE: SpaceId = SpaceId::from_bytes([7; 16]);

/// The first keys of a space, up to this number.
struct Ring {
    newest: u32,
    /// A key that is still on its way to this device.
    comes: Option<u32>,
}

fn epoch(number: u32) -> Epoch {
    Epoch::new(number).unwrap()
}

fn key(number: u32) -> SealKey {
    SealKey {
        epoch: epoch(number),
        key: Secret::from_bytes([number as u8; 32]),
    }
}

impl Keys for Ring {
    fn newest(&self) -> Result<SealKey, DriveError> {
        Ok(key(self.newest))
    }

    fn numbered(&self, epoch: Epoch) -> Read<SealKey> {
        match epoch.get() {
            number if self.comes == Some(number) => Read::NotKnown(Why::NoAnswer),
            number if number > self.newest => Read::NotThere,
            number => Read::Known(key(number)),
        }
    }
}

fn seals(newest: u32) -> Seals {
    Seals::new(SPACE, Arc::new(Ring { newest, comes: None }))
}

fn name(text: &str) -> RepositoryName {
    RepositoryName::parse(text).unwrap()
}

#[test]
fn a_piece_opens_under_its_own_name_and_in_its_own_space_only() {
    let seals = seals(1);
    let sealed = seals.seal(&name("data/3f/3f09"), b"Dear Anna").unwrap();
    assert_eq!(seals.open(&name("data/3f/3f09"), sealed.bytes()), Read::Known(b"Dear Anna".to_vec()));

    let unreadable = Read::NotKnown(Why::Unreadable);
    assert_eq!(seals.open(&name("data/3f/3f09.1"), sealed.bytes()), unreadable);
    let of_another = Seals::new(SpaceId::from_bytes([8; 16]), Arc::new(Ring { newest: 1, comes: None }));
    assert_eq!(of_another.open(&name("data/3f/3f09"), sealed.bytes()), unreadable);
}

#[test]
fn every_changed_byte_is_noticed() {
    let seals = seals(1);
    let object = name("data/3f/3f09");
    let sealed = seals.seal(&object, b"Dear Anna").unwrap().bytes().to_vec();
    for at in (0..sealed.len()).step_by(7) {
        let mut changed = sealed.clone();
        changed[at] ^= 1;
        assert_ne!(seals.open(&object, &changed), Read::Known(b"Dear Anna".to_vec()), "byte {at}");
    }
    for length in [0, 1, sealed.len() / 2, sealed.len() - 1] {
        assert_eq!(seals.open(&object, &sealed[..length]), Read::NotKnown(Why::Unreadable), "{length} bytes");
    }
}

#[test]
fn what_lies_under_an_older_key_still_opens_and_a_key_on_its_way_is_waited_for() {
    let object = name("wal/3f09.pack");
    let old = seals(1).seal(&object, b"from before").unwrap();
    let new = seals(2).seal(&object, b"from now").unwrap();
    assert_eq!(seals(2).open(&object, old.bytes()), Read::Known(b"from before".to_vec()));
    // The member list names no second key, so nothing that asks for one can be right.
    assert_eq!(seals(1).open(&object, new.bytes()), Read::NotKnown(Why::Unreadable));
    let waits = Seals::new(SPACE, Arc::new(Ring { newest: 2, comes: Some(2) }));
    assert_eq!(waits.open(&object, new.bytes()), Read::NotKnown(Why::NoAnswer));
}

#[test]
fn the_first_piece_says_how_long_the_object_is() {
    let seals = seals(1);
    let object = name("wal/3f09.idx");
    for first in [
        First {
            whole: 0,
            beside: 0,
            bytes: Vec::new(),
        },
        First {
            whole: 700 * 1024 * 1024,
            beside: 4711,
            bytes: vec![5; PIECE],
        },
    ] {
        let sealed = seals.first(&object, &first).unwrap();
        assert_eq!(seals.open_first(&object, sealed.bytes()), Read::Known(first));
    }
    // A later piece in the place of the first one.
    let sealed = seals.seal(&object, b"short").unwrap();
    assert_eq!(seals.open_first(&object, sealed.bytes()), Read::NotKnown(Why::Unreadable));
}

#[test]
fn a_long_object_is_cut_into_pieces_with_names_of_their_own() {
    let piece = PIECE as u64;
    let expected = [(0, 1), (1, 1), (piece, 1), (piece + 1, 2), (3 * piece, 3)];
    for (whole, pieces) in expected {
        assert_eq!(pieces_of(whole), pieces, "{whole} bytes");
    }
    let names = [
        ("data/3f/3f09", 0, "data/3f/3f09"),
        ("data/3f/3f09", 2, "data/3f/3f09.2"),
        (".azlin/meta/wal/3f09.pack", 0, "wal/3f09.pack"),
        (".azlin/meta/wal/3f09.idx", 1, "wal/3f09.idx.1"),
    ];
    for (object, piece, expected) in names {
        assert_eq!(name_of(object, piece).unwrap(), name(expected));
    }
    assert!(matches!(name_of("Letters/May.txt", 0), Err(DriveError::InvalidKey { .. })));
}

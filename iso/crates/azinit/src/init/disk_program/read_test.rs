use std::io::Cursor;

use super::*;

const END: usize = parse::BLANK_HEAD;

fn blank(size: usize) -> Vec<u8> {
    vec![0; size]
}

fn with(mut disk: Vec<u8>, at: usize, bytes: &[u8]) -> Vec<u8> {
    disk[at..at + bytes.len()].copy_from_slice(bytes);
    disk
}

fn xfs(label: &[u8]) -> Vec<u8> {
    with(with(blank(3 * END), 0, b"XFSB"), 108, label)
}

fn holds(disk: Vec<u8>) -> Holds {
    match start_of(&mut Cursor::new(disk), Extent::WholeDisk) {
        Start::Read { holds, .. } => holds,
        Start::Unreadable => panic!("it reads"),
    }
}

/// A disk on which only the first sector can be read.
struct Worn(Cursor<Vec<u8>>);

impl Read for Worn {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if self.0.position() >= SECTOR as u64 || into.len() > SECTOR {
            return Err(io::Error::other("a sector that does not read"));
        }
        self.0.read(into)
    }
}

impl Seek for Worn {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.0.seek(to)
    }
}

#[test]
fn a_label_is_read_from_the_first_sector() {
    // the longest label of a data disk fills the place in the superblock to its last byte
    for label in ["azlin-data3", "azlin-data12"] {
        let start = start_of(&mut Cursor::new(xfs(label.as_bytes())), Extent::Partition);
        let wanted = Start::Read {
            xfs: Some(label.into()),
            fat: None,
            holds: Holds::Unknown,
        };
        assert_eq!(start, wanted);
    }
    let boot = with(blank(SECTOR), 510, &[0x55, 0xAA]);
    let boot = with(with(boot, 0x0E, &[32, 0]), 66, &[0x29]);
    let boot = with(boot, 71, b"AZLINESP   ");
    let start = start_of(&mut Cursor::new(boot), Extent::Partition);
    assert!(
        matches!(&start, Start::Read { xfs: None, fat: Some(label), .. } if label == "AZLINESP"),
        "{start:?}"
    );
}

/// A disk that is taken for blank is formatted when somebody confirms it, and then what was on it is lost.
#[test]
fn a_disk_is_blank_only_when_both_ends_are_zero() {
    assert_eq!(holds(blank(2 * END)), Holds::Nothing);
    assert_eq!(holds(blank(3 * END)), Holds::Nothing);
    for (what, at) in [
        ("a table of partitions", 510),
        ("something after the first sector", SECTOR),
        ("the last byte of the first megabyte", END - 1),
        ("the first byte of the last megabyte", 2 * END),
        ("the second table of partitions, at the end", 3 * END - 1),
    ] {
        assert_eq!(
            holds(with(blank(3 * END), at, &[1])),
            Holds::Something,
            "{what}"
        );
    }
    assert_eq!(holds(xfs(b"azlin-data1")), Holds::Something);
}

#[test]
fn a_disk_that_does_not_read_or_is_too_small_is_never_blank() {
    assert_eq!(holds(blank(2 * END - 1)), Holds::Unknown);
    assert_eq!(holds(blank(SECTOR)), Holds::Unknown);
    let mut worn = Worn(Cursor::new(blank(3 * END)));
    let start = start_of(&mut worn, Extent::WholeDisk);
    assert!(
        matches!(
            start,
            Start::Read {
                holds: Holds::Unknown,
                ..
            }
        ),
        "{start:?}"
    );
    // the first sector is enough to know that something is there
    let mut worn = Worn(Cursor::new(xfs(b"azlin-data1")));
    let start = start_of(&mut worn, Extent::WholeDisk);
    assert!(
        matches!(
            start,
            Start::Read {
                holds: Holds::Something,
                ..
            }
        ),
        "{start:?}"
    );
    let empty = start_of(&mut Cursor::new(blank(SECTOR - 1)), Extent::WholeDisk);
    assert_eq!(empty, Start::Unreadable);
}

/// Of a partition nobody asks whether it is blank, and its end is not read.
#[test]
fn a_partition_is_not_called_blank() {
    let start = start_of(&mut Cursor::new(blank(3 * END)), Extent::Partition);
    let wanted = Start::Read {
        xfs: None,
        fat: None,
        holds: Holds::Unknown,
    };
    assert_eq!(start, wanted);
}

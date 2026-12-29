use super::*;
use crate::server::bed::{raid, xfs, MIB};

/// The two ends of something long that begins like this.
fn begins(first: &[u8]) -> Ends {
    let mut ends = Ends {
        first: first.to_vec(),
        last: vec![0; END as usize],
        bytes: 100 * MIB,
    };
    ends.first.resize(END as usize, 0);
    ends
}

fn is(first: &[u8], kind: Kind, label: &str, id: &str) {
    assert_eq!(
        content(&begins(first)),
        system(kind, label.into(), id.into())
    );
}

fn with(at: usize, bytes: &[u8]) -> Vec<u8> {
    let mut first = vec![0; at];
    first.extend_from_slice(bytes);
    first.resize(first.len() + 512, 0);
    first
}

#[test]
fn file_systems_are_known_by_their_label_and_their_id() {
    is(
        &xfs("azlin-data0"),
        Kind::Xfs,
        "azlin-data0",
        "0a0b0c0d-0000-0000-0000-000000000001",
    );
    is(
        &raid("host:2"),
        Kind::Raid,
        "host:2",
        "11111111-1111-1111-1111-111111111111",
    );
    is(
        &with(1080, &[0x53, 0xef]),
        Kind::Ext,
        "",
        "00000000-0000-0000-0000-000000000000",
    );
    is(
        &with(4086, b"SWAPSPACE2"),
        Kind::Swap,
        "",
        "00000000-0000-0000-0000-000000000000",
    );
    is(
        &with(0x1_0040, b"_BHRfS_M"),
        Kind::Btrfs,
        "",
        "00000000-0000-0000-0000-000000000000",
    );
    let mut fat = with(82, b"FAT32   ");
    fat[67..78].copy_from_slice(b"\x01\x02\x03\x04AZLINES");
    fat[78] = b'P';
    fat[510..512].copy_from_slice(&[0x55, 0xaa]);
    is(&fat, Kind::Fat, "AZLINESP", "01020304");
    let mut lvm = with(512, b"LABELONE");
    lvm.resize(2048, 0);
    lvm[536..544].copy_from_slice(b"LVM2 001");
    lvm[544..576].copy_from_slice(&[b'x'; 32]);
    is(&lvm, Kind::Lvm, "", &"x".repeat(32));
    let mut luks = with(0, b"LUKS\xba\xbe\x00\x02");
    luks[24..28].copy_from_slice(b"home");
    luks[168..172].copy_from_slice(b"1-2-");
    is(&luks, Kind::Luks, "home", "1-2-");
}

#[test]
fn blank_is_only_what_is_zero_at_both_ends() {
    assert_eq!(content(&begins(&[])), Content::Blank);
    assert_eq!(content(&begins(&[0, 1])), Content::Other);
    let mut ends = begins(&[]);
    *ends.last.last_mut().unwrap() = 1;
    assert_eq!(content(&ends), Content::Other);
    // a shorter answer of the disk is no answer
    ends.first.pop();
    assert_eq!(content(&ends), Content::NotRead);
}

#[test]
fn a_raid_that_notes_itself_at_the_end_is_found() {
    let magic = [0xfc, 0x4e, 0x2b, 0xa9];
    let mut ends = begins(&xfs("root"));
    let from = ends.last.len() - 8192;
    ends.last[from..from + 4].copy_from_slice(&magic);
    ends.last[from + 16..from + 32].fill(0x22);
    let raid = |digit: &str| {
        system(
            Kind::Raid,
            String::new(),
            [8, 4, 4, 4, 12]
                .map(|length| digit.repeat(length))
                .join("-"),
        )
    };
    assert_eq!(
        content(&ends),
        raid("2"),
        "version 1.0, and the file system on it begins at the same place"
    );
    let mut ends = begins(&xfs("root"));
    let from = ends.last.len() - 0x1_0000;
    ends.last[from..from + 4].copy_from_slice(&magic);
    ends.last[from + 20..from + 24].fill(0x33);
    ends.last[from + 52..from + 64].fill(0x33);
    assert_eq!(content(&ends), raid("3"), "version 0.90");
}

#[test]
fn a_label_is_text_for_a_person_and_does_nothing() {
    let Content::FileSystem { label, .. } = content(&begins(&xfs("a\x1b[2K\n$(b)"))) else {
        panic!()
    };
    assert!(
        !label.contains('\x1b') && !label.contains('\n'),
        "{label:?}"
    );
}

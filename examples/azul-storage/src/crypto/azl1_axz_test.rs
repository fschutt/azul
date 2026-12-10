//! The AZL1 object in the AZX layout: the header it starts with, what it does to the size, what
//! refuses it, and that the objects of the legacy layout read as before.

use std::io::{Cursor, Read};

use super::*;

const SEGMENT: u32 = 1024;

/// Segments that are stored, so that two objects of one file have one length.
fn stored() -> WriteOptions {
    WriteOptions {
        segment_size: SEGMENT,
        compression: Compression::Never,
    }
}

/// Three whole segments and a part of a fourth.
fn plain() -> Vec<u8> {
    (0..3 * SEGMENT as usize + 77)
        .map(|i| (i * 31 % 251) as u8)
        .collect()
}

fn file_key_of(drive: &DriveKey, summary: &ObjectSummary) -> FileKey {
    drive
        .unwrap_file_key(&summary.wrapped_key, &summary.object_id)
        .unwrap()
}

struct Made {
    drive: DriveKey,
    axz: Vec<u8>,
    axz_summary: ObjectSummary,
    legacy: Vec<u8>,
    legacy_summary: ObjectSummary,
}

fn made() -> Made {
    let drive = DriveKey::generate().unwrap();
    let (axz, axz_summary) = encrypt_in(
        Layout::Axz,
        &plain(),
        ObjectId::generate().unwrap(),
        &drive,
        &stored(),
    )
    .unwrap();
    let (legacy, legacy_summary) = encrypt_in(
        Layout::Legacy,
        &plain(),
        ObjectId::generate().unwrap(),
        &drive,
        &stored(),
    )
    .unwrap();
    Made {
        drive,
        axz,
        axz_summary,
        legacy,
        legacy_summary,
    }
}

#[test]
fn an_object_in_the_axz_layout_starts_with_the_azx_header_and_is_no_longer_than_a_legacy_one() {
    let m = made();
    assert_eq!(&m.axz[..3], b"AZX");
    assert_eq!(m.axz[3], 3, "kind: a file");
    assert_eq!(m.axz[4], 1, "format version 1");
    assert_eq!(u16::from_be_bytes([m.axz[5], m.axz[6]]), 3, "the strong suite");
    assert_eq!(m.axz[7..23], m.axz_summary.wrapped_key.key_id.0, "the drive key's id");
    assert_eq!(m.axz[23], 0, "no flags");
    assert_eq!(&m.axz[24..28], b"AZL1", "the fields follow");
    assert_eq!(&m.legacy[..4], b"AZL1");
    // The header is 4096 bytes in both: the AZX header sits in what was zero.
    assert_eq!(m.axz.len(), m.legacy.len());
    assert_eq!(m.axz_summary.object_len, m.axz.len() as u64);
    // The version a tool reads at bytes 4..6 is the same in both.
    assert_eq!(u16::from_le_bytes([m.axz[4], m.axz[5]]), VERSION);
    assert_eq!(u16::from_le_bytes([m.legacy[4], m.legacy[5]]), VERSION);
    let axz = PublicHeader::parse(&m.axz).unwrap();
    let legacy = PublicHeader::parse(&m.legacy).unwrap();
    assert_eq!((axz.layout, legacy.layout), (Layout::Axz, Layout::Legacy));
    assert_eq!((axz.version, legacy.version), (VERSION, VERSION));
    assert_eq!(axz.segment_size, SEGMENT);
}

#[test]
fn objects_of_both_layouts_read_every_way() {
    let m = made();
    for (object, summary) in [(&m.axz, &m.axz_summary), (&m.legacy, &m.legacy_summary)] {
        let key = file_key_of(&m.drive, summary);
        assert_eq!(decrypt(object, &summary.object_id, &key).unwrap(), plain());
        let open = OpenObject::open_with_drive_key(&object[..], &summary.object_id, &m.drive).unwrap();
        assert_eq!(open.read_all(&object[..]).unwrap(), plain());
        let at = SEGMENT as u64 - 5;
        assert_eq!(
            open.read_range(&object[..], at, at + 9).unwrap(),
            plain()[at as usize..=(at + 9) as usize]
        );
        let mut read = Vec::new();
        OpenObject::open(object, &summary.object_id, &key)
            .unwrap()
            .into_reader(object.clone())
            .read_to_end(&mut read)
            .unwrap();
        assert_eq!(read, plain());
    }
}

#[test]
fn a_stream_written_in_the_axz_layout_reads_back() {
    let drive = DriveKey::generate().unwrap();
    let id = ObjectId::generate().unwrap();
    let mut sink = Cursor::new(Vec::new());
    let summary = encrypt_stream_in(
        Layout::Axz,
        &mut &plain()[..],
        &mut sink,
        id,
        &drive,
        &stored(),
    )
    .unwrap();
    let object = sink.into_inner();
    assert_eq!(&object[..3], b"AZX");
    assert_eq!(summary.object_len, object.len() as u64);
    assert_eq!(decrypt(&object, &id, &file_key_of(&drive, &summary)).unwrap(), plain());
}

#[test]
fn the_segments_of_a_stored_object_open_from_what_the_index_keeps() {
    let m = made();
    let header = PublicHeader::parse(&m.axz).unwrap();
    let key = file_key_of(&m.drive, &m.axz_summary);
    let segments = StoredSegments::new(
        &m.axz_summary.object_id,
        &key,
        &header.prefix(),
        SEGMENT,
        plain().len() as u64,
    )
    .unwrap();
    let (from, len) = segments.span(SEGMENT as u64 + 3, 2 * SEGMENT as u64).unwrap();
    let sealed = &m.axz[from as usize..(from + len) as usize];
    let opened = segments.open(SEGMENT as u64 + 3, 2 * SEGMENT as u64, sealed).unwrap();
    let want = &plain()[SEGMENT as usize + 3..3 * SEGMENT as usize + 3];
    assert_eq!(opened.as_slice(), want);
}

#[test]
fn the_drive_layout_is_one_a_reader_takes() {
    let drive = DriveKey::generate().unwrap();
    let id = ObjectId::generate().unwrap();
    let (object, summary) = encrypt_as_in(
        DRIVE_LAYOUT,
        &plain(),
        id,
        &drive,
        &WriteOptions::default(),
        &FileHint::default(),
    )
    .unwrap();
    assert_eq!(DRIVE_LAYOUT, Layout::Axz, "a new object of the drive starts with the AZX header");
    assert!(object.starts_with(b"AZX\x03"), "AZX, then the kind File");
    assert_eq!(PublicHeader::parse(&object).unwrap().layout, DRIVE_LAYOUT);
    assert_eq!(decrypt(&object, &id, &file_key_of(&drive, &summary)).unwrap(), plain());
}

fn refused(object: &[u8], m: &Made) -> Result<Vec<u8>, CryptoError> {
    decrypt(
        object,
        &m.axz_summary.object_id,
        &file_key_of(&m.drive, &m.axz_summary),
    )
}

#[test]
fn an_axz_header_of_another_kind_suite_or_version_is_named_and_not_guessed() {
    let m = made();
    for (at, value, what) in [
        (3usize, 4u8, "a pack's kind"),
        (6, 2, "the hybrid-768 suite"),
        (6, 4, "the root suite"),
        (5, 1, "a suite of 259"),
        (4, 3, "a format version from the future"),
        (4, 0, "format version 0"),
    ] {
        let mut changed = m.axz.clone();
        changed[at] = value;
        assert!(
            matches!(refused(&changed, &m), Err(CryptoError::Unsupported(_))),
            "{what}: {:?}",
            refused(&changed, &m)
        );
    }
    // A kind byte that is no kind is damage, not a newer format.
    let mut changed = m.axz.clone();
    changed[3] = 0;
    assert!(matches!(refused(&changed, &m), Err(CryptoError::Damaged(_))));
}

#[test]
fn an_axz_header_that_disagrees_with_its_fields_or_has_a_flag_is_damaged() {
    let m = made();
    let mut version = m.axz.clone();
    version[4] = 2;
    assert!(matches!(refused(&version, &m), Err(CryptoError::Damaged(_))), "version 2 over version 1 fields");
    let mut key = m.axz.clone();
    key[7] ^= 1;
    assert!(matches!(refused(&key, &m), Err(CryptoError::Damaged(_))), "another key id");
    let mut flag = m.axz.clone();
    flag[23] = 1;
    assert!(matches!(refused(&flag, &m), Err(CryptoError::Damaged(_))), "a flag");
    let mut magic = m.axz.clone();
    magic[2] = b'Y';
    assert!(matches!(refused(&magic, &m), Err(CryptoError::Damaged(_))), "not the AZX magic");
}

#[test]
fn a_changed_byte_of_the_fields_behind_the_azx_header_does_not_authenticate() {
    let m = made();
    // The segment size, the info, the nonce prefix, the commitment, the trailer's nonce.
    for at in [24 + 12, 24 + 32, 24 + 56, 24 + 210, 24 + 276] {
        let mut changed = m.axz.clone();
        changed[at] ^= 1;
        assert!(refused(&changed, &m).is_err(), "byte {at}");
    }
    // The bytes after the fields stay zero.
    let mut padded = m.axz.clone();
    padded[HEADER_LEN - 1] = 1;
    assert!(matches!(refused(&padded, &m), Err(CryptoError::Damaged(_))));
    // A cut object is refused before anything is read from it.
    assert!(matches!(refused(&m.axz[..100], &m), Err(CryptoError::Damaged(_))));
    assert!(matches!(refused(&m.axz[..HEADER_LEN + 10], &m), Err(CryptoError::Damaged(_))));
}

#[test]
fn another_key_does_not_open_an_axz_object() {
    let m = made();
    let other = FileKey::generate().unwrap();
    assert!(matches!(
        decrypt(&m.axz, &m.axz_summary.object_id, &other),
        Err(CryptoError::KeyMismatch)
    ));
}

// TEMPORARY: prints the vector. Removed once it is in the tests.
fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
#[ignore]
fn print_vectors() {
    let drive = DriveKey::from_bytes([0x42; 32]);
    let id = ObjectId([0x17; 16]);
    let plain: Vec<u8> = (0..300usize).map(|i| (i * 7 % 251) as u8).collect();
    let options = WriteOptions {
        segment_size: 1024,
        compression: Compression::Never,
    };
    let (object, _) = encrypt_in(Layout::Legacy, &plain, id, &drive, &options).unwrap();
    let used = object[..HEADER_LEN].iter().rposition(|b| *b != 0).unwrap() + 1;
    println!("VEC azl1.legacy.len {}", object.len());
    println!("VEC azl1.legacy.header {}", hex_of(&object[..used]));
    println!("VEC azl1.legacy.rest {}", hex_of(&object[HEADER_LEN..]));
    println!("VEC azl1.drive_key_id {}", hex_of(&drive.id().0));
}

//! A drive object of the legacy layout (magic `AZL1` at byte 0), kept as bytes. The drive writes the
//! AZX layout now; objects like this one are in every bucket that was written before, and they open
//! for good. The object was written by the code before the change of layout, with these inputs:
//! the drive key `[0x42; 32]`, the object id `[0x17; 16]`, 300 plaintext bytes (byte `i` is
//! `i * 7 mod 251`), segments of 1024 bytes, no compression.

use super::*;

const DRIVE_KEY: [u8; 32] = [0x42; 32];
const OBJECT_ID: [u8; 16] = [0x17; 16];

/// The first bytes of the header; the rest of its 4096 bytes is zero.
const HEADER_START: &str = concat!(
    "415a4c31010000000010000000040000171717171717171717171717171717176c34a071da22bcd669c69338e6cbd4ad",
    "d13ebf0000000000a4ae212765663034ab5488b6e816c37d793575c60e2b98b59791f7283d395c9707ee00a58fd249cc",
    "8f0a03616e0f4243409c905e2bc644129f792523e2ff97f3dcf6edf1a8ba2db76fc3c08c27cedfcfc7a23477d7356812",
    "d47ef13f4f7e00c8db309645083ab95fff2d9eca3f96ec41fbde691fb7baac670864f4edeec5e5457f713e1475a6dacd",
    "8d1e935682a6f0e64be27eb25d80b0ffe3d79c394f13d3c6202bbd2898fd0a39bbe2e8fb011665a597b9b72091640016",
    "680ba55ad675df21d4c5aff196afe8dd07343426c644a87091783363e26ee9c33163790a75ca60db8b96fab1e97a038d",
    "f9255bb727e2a219253bccca",
);

/// The bytes after the header: the segment and the trailer.
const SEGMENTS: &str = concat!(
    "f5c63d368dfe5e8b0df8a02be2af43a608f50deb9febd441fd9e8d93868bd7713750236aa56ba3a5edc58643a1733b0b",
    "e6a60974a5e2bbba111f19f0dba57aafafb5088010ea0b7af8f445bddafc460d5f59271c424973993d48b30f6aae530f",
    "86e9f549c604a0b3a873c574466f096110058cbf7694db2ac48d2a0fd107b75d29c750eeed39ccc6570d213ae6d198be",
    "7a2d22a8977285a4eadd8bdd08ecec25436dc3db712afa6c098d44b72d30748bc4e33afaf492229677906589052b81bb",
    "51b95bfe4709890d359d45bf701f1d5e88f9d8430331af212344117ef85b8b618ebb4114beabd8e0ef3f2c3a96ea40dc",
    "ad55dc0230a3ec856b5a64f77020d197bf92bf38ff242b9e39aeb9ae0acb5736e8c0092bc2daf48bc23e2d82f1b4e781",
    "d9db4e7ee1ec0a33cd5f6eaf83a296a6341f4eb5778873ebc4d86b2bb46364a3633f2ece439eb9a00b32c38ca21dbea1",
    "631400000000000000",
);

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

fn plain() -> Vec<u8> {
    (0..300usize).map(|i| (i * 7 % 251) as u8).collect()
}

fn golden() -> Vec<u8> {
    let mut object = unhex(HEADER_START);
    object.resize(HEADER_LEN, 0);
    object.extend_from_slice(&unhex(SEGMENTS));
    object
}

fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn the_golden_object_is_of_the_legacy_layout_and_has_the_length_it_was_written_with() {
    let object = golden();
    assert_eq!(&object[..4], b"AZL1");
    assert_eq!(object.len(), 4441);
    let header = PublicHeader::parse(&object).unwrap();
    assert_eq!(header.layout, Layout::Legacy);
    assert_eq!(header.segment_size, 1024);
    assert_eq!(header.object_id, ObjectId(OBJECT_ID));
}

#[test]
fn the_golden_object_opens_with_the_drive_key_and_gives_its_plaintext() {
    let object = golden();
    let drive = DriveKey::from_bytes(DRIVE_KEY);
    assert_eq!(hex_of(&drive.id().0), "07ee00a58fd249cc8f0a03616e0f4243");
    let id = ObjectId(OBJECT_ID);
    let open = OpenObject::open_with_drive_key(&object[..], &id, &drive).unwrap();
    assert_eq!(open.plaintext_size(), 300);
    assert_eq!(open.read_all(&object[..]).unwrap(), plain());
    let header = PublicHeader::parse(&object).unwrap();
    let file_key = drive.unwrap_file_key(&header.wrapped_key, &id).unwrap();
    assert_eq!(decrypt(&object, &id, &file_key).unwrap(), plain());
}

#[test]
fn the_golden_object_opens_only_under_its_own_name_and_key() {
    let object = golden();
    let drive = DriveKey::from_bytes(DRIVE_KEY);
    assert!(OpenObject::open_with_drive_key(&object[..], &ObjectId([0x18; 16]), &drive).is_err());
    let other = DriveKey::from_bytes([0x43; 32]);
    assert!(OpenObject::open_with_drive_key(&object[..], &ObjectId(OBJECT_ID), &other).is_err());
}

#[test]
fn a_changed_byte_of_the_golden_object_is_found() {
    let drive = DriveKey::from_bytes(DRIVE_KEY);
    let id = ObjectId(OBJECT_ID);
    let object = golden();
    let header = PublicHeader::parse(&object).unwrap();
    let file_key = drive.unwrap_file_key(&header.wrapped_key, &id).unwrap();
    for at in [HEADER_LEN, HEADER_LEN + 100, object.len() - 1] {
        let mut damaged = object.clone();
        damaged[at] ^= 1;
        assert!(decrypt(&damaged, &id, &file_key).is_err(), "byte {at} changed");
    }
}

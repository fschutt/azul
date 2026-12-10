//! Hostile and damaged vault files: every byte flipped, every length cut, random bytes, claims of
//! absurd sizes. None may panic, none may allocate what it claims, none may open as something else
//! than what was sealed.

use crate::container::{Container, Limits};
use crate::crypto::VaultError;
use crate::file::{self, Unlock};
use crate::testkit::{create_file, limits, sample_vault, Rng};

/// Where the header ends in a file of this build: the 24 bytes of the AZX header, four bytes for
/// the header's length, the header (the body's length follows).
fn header_end_of(bytes: &[u8]) -> usize {
    28 + u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]) as usize
}

#[test]
fn a_file_cut_at_every_length_is_refused_and_never_panics() {
    let (bytes, _) = create_file("master", &sample_vault());
    // The header and the first bytes of the body at every length, then steps through the body.
    let header_end = header_end_of(&bytes);
    let mut cuts: Vec<usize> = (0..header_end + 16).collect();
    cuts.extend((header_end + 16..bytes.len()).step_by(997));
    for len in cuts {
        let cut = &bytes[..len.min(bytes.len() - 1)];
        let e = file::unlock(cut, Unlock::Password("master"), &limits());
        assert!(e.is_err(), "a file cut to {len} bytes opened");
    }
}

#[test]
fn a_flipped_byte_never_gives_other_content_than_what_was_sealed() {
    let (bytes, _) = create_file("master", &sample_vault());
    let (_, original) = crate::testkit::unlock_password(&bytes, "master");
    let header_end = header_end_of(&bytes);
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    // Every byte of the front (magic, header, lengths); a sample of the body.
    let mut positions: Vec<usize> = (0..header_end + 8).collect();
    for _ in 0..150 {
        positions.push(header_end + 8 + (rng.next_u64() as usize) % (bytes.len() - header_end - 8));
    }
    let mut opened = 0;
    for at in positions {
        let mut hurt = bytes.clone();
        hurt[at] ^= 1 << (rng.next_u64() % 8);
        match file::unlock(&hurt, Unlock::Password("master"), &limits()) {
            Err(_) => {}
            // A byte no tag covers (a slot's label, the order of fields): the content is the same.
            Ok((_, vault)) => {
                opened += 1;
                assert_eq!(vault.items, original.items, "flipped byte {at} changed the content");
            }
        }
    }
    assert!(opened < 40, "{opened} flips opened: the tags cover too little");
}

#[test]
fn random_bytes_and_random_headers_are_refused_without_a_panic() {
    let mut rng = Rng(42);
    for n in 0..300 {
        let len = (rng.next_u64() % 600) as usize;
        let mut junk: Vec<u8> = (0..len).map(|_| rng.next_u64() as u8).collect();
        if n % 2 == 0 && junk.len() >= 8 {
            junk[..8].copy_from_slice(b"AZVAULT\0");
        }
        if n % 4 == 0 && junk.len() >= 16 {
            junk[8..12].copy_from_slice(&[1, 0, 0, 0]);
            let claimed = (rng.next_u64() % 700) as u32;
            junk[12..16].copy_from_slice(&claimed.to_le_bytes());
        }
        assert!(Container::parse(&junk, &limits()).is_err(), "{n}: junk parsed");
    }
}

#[test]
fn a_header_that_claims_a_gigabyte_is_refused_before_it_is_read() {
    let (bytes, _) = create_file("master", &sample_vault());
    let mut huge = bytes.clone();
    huge[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
    let e = Container::parse(&huge, &limits()).expect_err("too big");
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("header")), "{e}");
    // A body length that does not match the bytes there are.
    let header_end = header_end_of(&bytes);
    let mut lying = bytes.clone();
    lying[header_end - 8..header_end].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(Container::parse(&lying, &limits()).is_err());
}

#[test]
fn a_json_header_bomb_is_refused_by_its_size_not_by_running_out_of_memory() {
    // A header of deeply nested arrays inside the size limit: the JSON parser's own depth limit
    // answers, and the answer is an error.
    let depth = 60_000usize;
    let mut header = Vec::new();
    header.extend(std::iter::repeat_n(b'[', depth));
    header.extend(std::iter::repeat_n(b']', depth));
    let mut file = Vec::new();
    file.extend_from_slice(b"AZVAULT\0");
    file.extend_from_slice(&[1, 0, 0, 0]);
    file.extend_from_slice(&(header.len() as u32).to_le_bytes());
    file.extend_from_slice(&header);
    file.extend_from_slice(&16u64.to_le_bytes());
    file.extend_from_slice(&[0u8; 16]);
    let roomy = Limits {
        max_header: 1024 * 1024,
        ..limits()
    };
    assert!(Container::parse(&file, &roomy).is_err());
}

#[test]
fn many_slots_and_long_texts_are_refused_with_the_limit_named() {
    let (bytes, state) = create_file("master", &sample_vault());
    let mut container = Container::parse(&bytes, &limits()).expect("parses");
    let slot = container.header.slots[0].clone();
    for n in 0..40 {
        let mut s = slot.clone();
        s.id = format!("dev{n}");
        s.kind = crate::container::SlotKind::Device;
        container.header.slots.push(s);
    }
    let e = Container::parse(&container.to_bytes(), &limits()).expect_err("too many slots");
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("slots")), "{e}");
    container.header.slots.truncate(1);
    container.header.name = "n".repeat(10_000);
    let e = Container::parse(&container.to_bytes(), &limits()).expect_err("long name");
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("name")), "{e}");
    let _ = state;
}

#[test]
fn a_database_image_that_is_no_database_is_refused_after_the_tag_passes() {
    // A well sealed body that holds garbage: the tag is fine, the database is not.
    use crate::container::{Container, NewVault};
    let (container, key) = Container::create(
        &NewVault {
            id: crate::testkit::ID,
            name: "Junk",
            password: "pw",
            kdf: crate::testkit::cheap(),
            schema: 1,
            now: crate::testkit::NOW,
        },
        &[0xAB; 8192],
        &limits(),
    )
    .expect("sealed");
    let bytes = container.to_bytes();
    let e = file::unlock(&bytes, Unlock::DataKey(&key), &limits());
    assert!(e.is_err(), "garbage opened as a vault");
    let mut empty_db = Vec::new();
    empty_db.extend_from_slice(&[0u8; 100]);
    let (container, key) = Container::create(
        &NewVault {
            id: crate::testkit::ID,
            name: "Junk",
            password: "pw",
            kdf: crate::testkit::cheap(),
            schema: 1,
            now: crate::testkit::NOW,
        },
        &empty_db,
        &limits(),
    )
    .expect("sealed");
    assert!(file::unlock(&container.to_bytes(), Unlock::DataKey(&key), &limits()).is_err());
}

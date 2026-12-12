//! The vault file's container: the header and the body, the key slots (password, devices), the
//! limits, and what the tags bind.

use crate::container::{
    fingerprint, Assembly, Container, Limits, NewVault, SlotKind, SUFFIX,
};
use crate::crypto::{KdfParams, SecretKey, VaultError};
use crate::testkit::{cheap, limits, ID, NOW};

const IMAGE: &[u8] = b"pretend this is a database image with q7#Rt!vW2m in it";

fn made(password: &str) -> (Container, SecretKey) {
    Container::create(
        &NewVault {
            id: ID,
            name: "Personal",
            password,
            kdf: cheap(),
            schema: 1,
            now: NOW,
        },
        IMAGE,
        &limits(),
    )
    .expect("a container")
}

#[test]
fn a_container_round_trips_and_opens_with_its_password() {
    let (container, key) = made("correct horse battery staple");
    let bytes = container.to_bytes();
    // The AZX header: magic, kind 5 (vault), layout 2, suite 3 (strong-1024).
    assert_eq!(&bytes[..5], b"AZX\x05\x02");
    assert_eq!(&bytes[5..7], &[0, 3]);
    let read = Container::parse(&bytes, &limits()).expect("parses");
    assert_eq!(read, container);
    let opened = read
        .data_key_with_password("correct horse battery staple")
        .expect("the right password");
    assert_eq!(opened, key);
    assert_eq!(read.open_image(&opened).expect("opens").as_slice(), IMAGE);
    assert_eq!(read.header.name, "Personal");
    assert_eq!(read.header.id, ID);
    assert_eq!(SUFFIX, ".azvault");
}

#[test]
fn a_wrong_password_is_told_apart_from_a_damaged_body() {
    let (container, key) = made("right");
    assert_eq!(
        container.data_key_with_password("wrong"),
        Err(VaultError::WrongPassword)
    );
    assert_eq!(
        container.data_key_with_password(""),
        Err(VaultError::WrongPassword)
    );
    let mut damaged = container.clone();
    let last = damaged.body.len() - 1;
    damaged.body[last] ^= 1;
    assert!(matches!(damaged.open_image(&key), Err(VaultError::Corrupt(_))));
    let other = SecretKey::random().expect("random");
    assert!(container.open_image(&other).is_err());
}

#[test]
fn the_file_holds_neither_the_password_nor_the_content_nor_a_key() {
    let (container, key) = made("hunter2-master");
    let bytes = container.to_bytes();
    let text = String::from_utf8_lossy(&bytes);
    assert!(!text.contains("hunter2-master"));
    assert!(!text.contains("q7#Rt!vW2m"));
    assert!(!text.contains("pretend this is a database"));
    assert!(!text.contains(key.to_base64().as_str()));
    assert!(text.contains("\"name\":\"Personal\""), "the name is readable");
}

#[test]
fn a_new_master_password_copies_the_body_and_keeps_the_data_key() {
    let (container, key) = made("old");
    let changed = container
        .rewrap_password(&key, "new", cheap(), NOW + 10)
        .expect("rewrapped");
    assert_eq!(changed.body, container.body, "nothing is re-encrypted");
    assert_eq!(changed.header.nonce, container.header.nonce);
    assert_eq!(changed.header.revision, container.header.revision);
    assert_ne!(
        changed.header.password_kdf().map(|k| k.salt.clone()),
        container.header.password_kdf().map(|k| k.salt.clone()),
        "a fresh salt"
    );
    assert_eq!(
        changed.data_key_with_password("old"),
        Err(VaultError::WrongPassword)
    );
    assert_eq!(changed.data_key_with_password("new").expect("opens"), key);
    // The file that was written reads back the same.
    let again = Container::parse(&changed.to_bytes(), &limits()).expect("parses");
    assert_eq!(again.data_key_with_password("new").expect("opens"), key);
}

#[test]
fn a_device_key_opens_its_slot_and_nothing_else_does() {
    let (container, key) = made("pw");
    let (with_device, device) = container
        .add_device(&key, "Pixel 8", NOW + 1, &limits())
        .expect("a slot");
    assert_eq!(with_device.header.device_slots().count(), 1);
    assert_eq!(
        with_device.header.device_slots().next().map(|s| s.label.as_str()),
        Some("Pixel 8")
    );
    let (opened, slot) = with_device
        .data_key_with_device(&device.key)
        .expect("the device key");
    assert_eq!(opened, key);
    assert_eq!(slot, device.slot_id);
    let stranger = SecretKey::random().expect("random");
    assert_eq!(
        with_device.data_key_with_device(&stranger),
        Err(VaultError::WrongKey)
    );
    // The password still opens; a new password leaves the device slot valid.
    let changed = with_device
        .rewrap_password(&key, "new", cheap(), NOW + 2)
        .expect("rewrapped");
    assert_eq!(
        changed.data_key_with_device(&device.key).expect("still").0,
        key
    );
    // Removing the slot closes it.
    let removed = changed.remove_device(&device.slot_id);
    assert_eq!(
        removed.data_key_with_device(&device.key),
        Err(VaultError::WrongKey)
    );
    assert_eq!(removed.data_key_with_password("new").expect("opens"), key);
}

#[test]
fn a_device_slot_of_another_vault_does_not_open_here() {
    let (a, key_a) = made("pw");
    let (b, key_b) = Container::create(
        &NewVault {
            id: "another-vault",
            name: "B",
            password: "pw",
            kdf: cheap(),
            schema: 1,
            now: NOW,
        },
        IMAGE,
        &limits(),
    )
    .expect("a container");
    let (with, device) = a.add_device(&key_a, "x", NOW, &limits()).expect("slot");
    b.add_device(&key_b, "y", NOW, &limits()).expect("slot");
    // The same slot moved into B's header: bound to A's id, so it does not open.
    let mut moved = b.clone();
    moved.header.slots.push(with.header.slots[1].clone());
    assert_eq!(
        moved.data_key_with_device(&device.key),
        Err(VaultError::WrongKey)
    );
}

#[test]
fn a_new_data_key_drops_every_device_and_keeps_the_content() {
    let (container, key) = made("pw");
    let (with, device) = container
        .add_device(&key, "lost phone", NOW, &limits())
        .expect("slot");
    let (renewed, new_key) = with
        .rekey(&key, "pw2", cheap(), NOW + 5, &limits())
        .expect("rekeyed");
    assert_ne!(new_key, key);
    assert_eq!(renewed.header.device_slots().count(), 0);
    assert_eq!(renewed.open_image(&new_key).expect("opens").as_slice(), IMAGE);
    assert!(renewed.open_image(&key).is_err(), "the old data key is dead");
    assert_eq!(
        renewed.data_key_with_device(&device.key),
        Err(VaultError::WrongKey)
    );
    assert_eq!(renewed.data_key_with_password("pw2").expect("opens"), new_key);
}

#[test]
fn every_save_seals_with_a_fresh_nonce_and_a_new_revision() {
    let (container, key) = made("pw");
    let a = container
        .reseal(&key, "Personal", IMAGE, 1, NOW + 1, &limits())
        .expect("sealed");
    let b = container
        .reseal(&key, "Personal", IMAGE, 1, NOW + 1, &limits())
        .expect("sealed");
    assert_ne!(a.header.nonce, b.header.nonce);
    assert_ne!(a.body, b.body);
    assert_eq!(a.header.revision.n, container.header.revision.n + 1);
    assert_ne!(a.header.revision.id, b.header.revision.id);
    assert_eq!(a.header.slots, container.header.slots, "a save keeps the slots");
    let renamed = container
        .reseal(&key, "Private", IMAGE, 1, NOW + 2, &limits())
        .expect("sealed");
    assert_eq!(renamed.header.name, "Private");
    assert_eq!(renamed.open_image(&key).expect("opens").as_slice(), IMAGE);
}

#[test]
fn what_the_tags_bind_cannot_be_changed_without_a_failure() {
    let (container, key) = made("pw");
    let mutations: [fn(&mut Container); 4] = [
        |c| c.header.name = "Team".to_string(),
        |c| c.header.revision.n += 1,
        |c| c.header.revision.id = "ffffffffffffffff".to_string(),
        |c| c.header.schema = 2,
    ];
    for mutate in mutations {
        let mut edited = container.clone();
        mutate(&mut edited);
        assert!(edited.open_image(&key).is_err(), "a bound field changed");
    }
    // A lowered cost or a swapped salt of the password slot.
    let mut cheaper = container.clone();
    if let Some(kdf) = cheaper.header.slots[0].kdf.as_mut() {
        kdf.memory_kib = 32;
    }
    assert!(cheaper.data_key_with_password("pw").is_err());
    // A device slot moved to another id.
    let (with, device) = container.add_device(&key, "x", NOW, &limits()).expect("slot");
    let mut renamed = with.clone();
    renamed.header.slots[1].id = "0000000000000000".to_string();
    assert!(renamed.data_key_with_device(&device.key).is_err());
}

#[test]
fn a_file_past_a_limit_is_refused_with_the_limit_named() {
    let (container, _) = made("pw");
    let bytes = container.to_bytes();
    let small_file = Limits {
        max_file: 100,
        ..limits()
    };
    let e = Container::parse(&bytes, &small_file).expect_err("too big");
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("limit")), "{e}");
    let small_header = Limits {
        max_header: 16,
        ..limits()
    };
    let e = Container::parse(&bytes, &small_header).expect_err("header too big");
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("header")), "{e}");
    let small_image = Limits {
        max_image: 10,
        ..limits()
    };
    let e = Container::parse(&bytes, &small_image).expect_err("image too big");
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("database")), "{e}");
    let few_slots = Limits {
        max_slots: 1,
        ..limits()
    };
    let (container, key) = made("pw");
    let Err(e) = container
        .add_device(&key, "x", NOW, &few_slots) else {
        panic!("expected an error: no room");
    };
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("slots")), "{e}");
    // Sealing refuses an image past the limit as well.
    let Err(e) = container
        .reseal(&key, "Personal", IMAGE, 1, NOW, &small_image) else {
        panic!("expected an error: too big");
    };
    assert!(matches!(e, VaultError::Unsupported(_)));
}

#[test]
fn limits_are_held_to_what_makes_sense() {
    let silly = Limits {
        max_file: 1,
        max_header: 1,
        max_image: u64::MAX,
        max_slots: 0,
        max_name: 0,
        free_memory: crate::memory::FreeMemory::unknown(),
    }
    .clamped();
    assert!(silly.max_image <= 2 * 1024 * 1024 * 1024);
    assert!(silly.max_header >= 4096 && silly.max_slots >= 2 && silly.max_name >= 16);
    assert!(silly.max_file >= silly.max_image / 2);
}

#[test]
fn another_format_a_newer_version_and_the_earlier_json_file_are_named() {
    let (container, _) = made("pw");
    let mut bytes = container.to_bytes();
    // The layout version of the AZX header: one newer than this build reads.
    bytes[4] = 3;
    let e = Container::parse(&bytes, &limits()).expect_err("newer");
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("version 3")), "{e}");
    let e = Container::parse(br#"{"format":"azkeys-vault","version":1}   padding padding"#, &limits())
        .expect_err("json");
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("earlier JSON")), "{e}");
    assert!(matches!(
        Container::parse(b"PK\x03\x04 a zip file of some length here", &limits()),
        Err(VaultError::Corrupt(_))
    ));
    assert!(matches!(
        Container::parse(b"AZ", &limits()),
        Err(VaultError::Corrupt(_))
    ));
}

#[test]
fn an_absurd_argon2_cost_in_a_slot_is_refused_before_anything_is_allocated() {
    let (mut container, _) = made("pw");
    if let Some(kdf) = container.header.slots[0].kdf.as_mut() {
        kdf.memory_kib = u32::MAX;
    }
    let bytes = container.to_bytes();
    let e = Container::parse(&bytes, &limits()).expect_err("greedy");
    assert!(matches!(e, VaultError::Unsupported(_)), "{e}");
}

#[test]
fn a_weak_cost_is_told_and_a_default_cost_is_not() {
    let (weak, _) = made("pw");
    assert!(weak.header.kdf_is_weak());
    // The header only: nothing is derived, so the test needs no 64 MiB.
    let mut strong = weak.clone();
    if let Some(kdf) = strong.header.slots[0].kdf.as_mut() {
        kdf.memory_kib = KdfParams::DEFAULT_MEMORY_KIB;
        kdf.iterations = KdfParams::DEFAULT_ITERATIONS;
    }
    assert!(!strong.header.kdf_is_weak());
}

#[test]
fn slots_of_two_copies_merge_by_the_later_change() {
    let (a, key) = made("pw");
    let b = a
        .rewrap_password(&key, "newer", cheap(), NOW + 100)
        .expect("rewrapped");
    let (a2, device) = a.add_device(&key, "tablet", NOW + 50, &limits()).expect("slot");
    let merged = a2.merged_slots(&b);
    assert_eq!(merged.iter().filter(|s| s.kind == SlotKind::Password).count(), 1);
    assert!(merged.iter().any(|s| s.id == device.slot_id), "the device slot stays");
    let assembled = Container::assemble(
        Assembly {
            id: ID,
            name: "Personal",
            created: NOW,
            slots: merged,
            schema: 1,
            now: NOW + 200,
            revision: 1,
        },
        &key,
        IMAGE,
        &limits(),
    )
    .expect("assembled");
    assert_eq!(assembled.data_key_with_password("newer").expect("newest"), key);
    assert_eq!(assembled.data_key_with_device(&device.key).expect("device").0, key);
}

#[test]
fn the_fingerprint_follows_the_bytes() {
    let (container, _) = made("pw");
    let bytes = container.to_bytes();
    assert_eq!(fingerprint(&bytes), fingerprint(&bytes));
    let mut other = bytes.clone();
    *other.last_mut().expect("bytes") ^= 1;
    assert_ne!(fingerprint(&bytes), fingerprint(&other));
    assert_eq!(fingerprint(&bytes).len(), 64);
}

//! The container of this build: the AZX header, the keys of the slots, what the tags bind, and the
//! refusals for a header that is not this build's.

use azul_crypto::ids::{KeyId, SuiteId};

use crate::container::{
    fingerprint, Assembly, Container, Limits, NewVault, BINDING, BINDING_V1, SUITE,
};
use crate::crypto::{SecretKey, VaultError};
use crate::db;
use crate::model::{Item, Kind};
use crate::testkit::{cheap, limits, ID, NOW};

const IMAGE: &[u8] = b"pretend this is a database image";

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

/// The bytes of a new file with the byte at `at` set to `value`.
fn with_byte(at: usize, value: u8) -> Vec<u8> {
    let (container, _) = made("pw");
    let mut bytes = container.to_bytes();
    bytes[at] = value;
    bytes
}

/// The bytes of a new file with every bit of the byte at `at` turned.
fn turned(at: usize) -> Vec<u8> {
    let (container, _) = made("pw");
    let mut bytes = container.to_bytes();
    bytes[at] ^= 0xFF;
    bytes
}

#[test]
fn the_azx_header_names_the_kind_the_layout_the_suite_and_the_vault() {
    let (container, _) = made("pw");
    let bytes = container.to_bytes();
    assert_eq!(&bytes[..3], b"AZX");
    assert_eq!(bytes[3], 5, "kind: vault");
    assert_eq!(bytes[4], 2, "layout version");
    assert_eq!(&bytes[5..7], &[0, 3], "suite 3, big endian");
    assert_eq!(SUITE, SuiteId(3));
    let key_id = KeyId::of_bundle(SuiteId(3), format!("azvault/2 vault {ID}").as_bytes());
    assert_eq!(&bytes[7..23], &key_id.0);
    assert_eq!(bytes[23], 0, "flags");
    // Then the length of the readable header.
    let header_len = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]) as usize;
    assert_eq!(bytes[28], b'{');
    assert!(header_len > 100 && 28 + header_len + 8 < bytes.len());
    // A new file binds every part the way of this build.
    assert_eq!(container.header.body_binding, BINDING);
    assert!(container.header.slots.iter().all(|s| s.binding == BINDING));
    assert!(!container.header.needs_upgrade());
}

#[test]
fn an_azx_header_that_is_not_this_builds_is_refused_by_name() {
    // Another suite (3 is the only one a vault is made under).
    let e = Container::parse(&with_byte(6, 9), &limits()).expect_err("suite 9");
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("suite 9")), "{e}");
    let e = Container::parse(&with_byte(6, 1), &limits()).expect_err("suite 1");
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("suite 1")), "{e}");
    // Another kind of AZX record.
    let e = Container::parse(&with_byte(3, 1), &limits()).expect_err("an envelope");
    assert!(matches!(&e, VaultError::Corrupt(m) if m.contains("not a vault")), "{e}");
    // A layout newer than this build reads, and two that were never written.
    let e = Container::parse(&with_byte(4, 3), &limits()).expect_err("layout 3");
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("version 3")), "{e}");
    assert!(matches!(
        Container::parse(&with_byte(4, 1), &limits()),
        Err(VaultError::Corrupt(_))
    ));
    assert!(matches!(
        Container::parse(&with_byte(4, 0), &limits()),
        Err(VaultError::Corrupt(_))
    ));
    // A flag this build does not know.
    let e = Container::parse(&with_byte(23, 1), &limits()).expect_err("flag");
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("flag")), "{e}");
    // The key id of another vault.
    let e = Container::parse(&turned(7), &limits()).expect_err("key id");
    assert!(matches!(&e, VaultError::Corrupt(m) if m.contains("key id")), "{e}");
    // Only the start of a header.
    for len in [0usize, 3, 15, 23] {
        let (container, _) = made("pw");
        let bytes = container.to_bytes();
        assert!(
            matches!(
                Container::parse(&bytes[..len], &limits()),
                Err(VaultError::Corrupt(_))
            ),
            "{len} bytes"
        );
    }
}

#[test]
fn a_header_that_claims_too_much_is_refused_before_it_is_read() {
    let (container, _) = made("pw");
    let mut bytes = container.to_bytes();
    bytes[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
    let e = Container::parse(&bytes, &limits()).expect_err("huge header");
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("header")), "{e}");
    // Nested arrays inside the size limit: the JSON parser's depth limit answers.
    let depth = 60_000usize;
    let mut json = Vec::new();
    json.extend(std::iter::repeat_n(b'[', depth));
    json.extend(std::iter::repeat_n(b']', depth));
    let (container, _) = made("pw");
    let mut file = container.to_bytes()[..24].to_vec();
    file.extend_from_slice(&(json.len() as u32).to_le_bytes());
    file.extend_from_slice(&json);
    file.extend_from_slice(&16u64.to_le_bytes());
    file.extend_from_slice(&[0u8; 16]);
    let roomy = Limits {
        max_header: 1024 * 1024,
        ..limits()
    };
    assert!(Container::parse(&file, &roomy).is_err());
}

#[test]
fn a_slot_opens_only_in_its_own_vault_under_its_own_binding() {
    let (container, key) = made("pw");
    // The same slots in a file of another vault: the key and the data are bound to the vault id.
    let elsewhere = Container::assemble(
        Assembly {
            id: "another-vault",
            name: "Personal",
            created: NOW,
            slots: container.header.slots.clone(),
            schema: 1,
            now: NOW,
            revision: 0,
        },
        &key,
        IMAGE,
        &limits(),
    )
    .expect("assembled");
    assert_eq!(elsewhere.data_key_with_password("pw"), Err(VaultError::WrongPassword));
    let home = Container::assemble(
        Assembly {
            id: ID,
            name: "Personal",
            created: NOW,
            slots: container.header.slots.clone(),
            schema: 1,
            now: NOW,
            revision: 0,
        },
        &key,
        IMAGE,
        &limits(),
    )
    .expect("assembled");
    assert_eq!(home.data_key_with_password("pw").expect("opens"), key);
    // A slot that says it was bound the earlier way is another key and other data: it does not open.
    let mut moved = container.clone();
    moved.header.slots[0].binding = BINDING_V1.to_string();
    assert_eq!(moved.data_key_with_password("pw"), Err(VaultError::WrongPassword));
    // The body's binding is covered too.
    let mut body = container.clone();
    body.header.body_binding = BINDING_V1.to_string();
    assert!(matches!(body.open_image(&key), Err(VaultError::Corrupt(_))));
}

#[test]
fn a_binding_this_build_does_not_know_is_named_before_anything_is_derived() {
    let (container, _) = made("pw");
    let mut slot = container.clone();
    slot.header.slots[0].binding = "azvault-9".to_string();
    let e = slot.data_key_with_password("pw").expect_err("unknown binding");
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("azvault-9")), "{e}");
    let mut body = container.clone();
    body.header.body_binding = "azvault-9".to_string();
    let e = Container::parse(&body.to_bytes(), &limits()).expect_err("unknown binding");
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("azvault-9")), "{e}");
    // A file of this layout that does not say how its body is bound is damaged.
    let mut none = container;
    none.header.body_binding = String::new();
    assert!(matches!(
        Container::parse(&none.to_bytes(), &limits()),
        Err(VaultError::Corrupt(_))
    ));
}

#[test]
fn a_password_over_4096_bytes_is_refused_with_the_limit_named() {
    let long = "a".repeat(4097);
    let Err(e) = Container::create(
        &NewVault {
            id: ID,
            name: "Personal",
            password: &long,
            kdf: cheap(),
            schema: 1,
            now: NOW,
        },
        IMAGE,
        &limits(),
    ) else {
        panic!("a password of 4097 bytes was taken");
    };
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("4096")), "{e}");
    // The longest one is taken.
    let longest = "a".repeat(4096);
    assert!(Container::create(
        &NewVault {
            id: ID,
            name: "Personal",
            password: &longest,
            kdf: cheap(),
            schema: 1,
            now: NOW,
        },
        IMAGE,
        &limits(),
    )
    .is_ok());
}

#[test]
fn a_cost_past_the_caps_is_refused_before_any_memory_is_taken() {
    let mut greedy = cheap();
    greedy.memory_kib = 2 * 1024 * 1024;
    let Err(e) = Container::create(
        &NewVault {
            id: ID,
            name: "Personal",
            password: "pw",
            kdf: greedy,
            schema: 1,
            now: NOW,
        },
        IMAGE,
        &limits(),
    ) else {
        panic!("2 GiB of Argon2id memory was taken");
    };
    assert!(matches!(&e, VaultError::Unsupported(_)), "{e}");
}

#[test]
fn the_fingerprint_and_the_stored_digests_are_sha_256() {
    // FIPS 180-2: SHA-256("abc").
    assert_eq!(
        fingerprint(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    // The id of a group is the first 16 bytes of the digest, written as a UUID.
    assert_eq!(
        db::folder_id("vault-1", "Work/Servers"),
        "5bfc8c2b-08a0-db48-9e6e-16cc6f87e47e"
    );
    // The digest of an item is the digest of its JSON.
    let item = Item::new(Kind::Login, "CodeHost", NOW);
    let json = serde_json::to_vec(&item).expect("json");
    assert_eq!(db::item_digest(&item), fingerprint(&json));
}

#[test]
fn a_device_that_cannot_give_the_memory_is_told_how_much_was_asked() {
    use azul_crypto::error::CryptoError;
    let e = crate::crypto::kdf_error(&CryptoError::CostOutOfRange {
        what: "kdf-memory-unavailable",
        value: 524_288,
        min: 0,
        max: 0,
    });
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("512 MiB")), "{e}");
    let e = crate::crypto::kdf_error(&CryptoError::CostOutOfRange {
        what: "kdf-passes",
        value: 99,
        min: 1,
        max: 64,
    });
    assert!(matches!(&e, VaultError::Unsupported(m) if m.contains("kdf-passes")), "{e}");
}

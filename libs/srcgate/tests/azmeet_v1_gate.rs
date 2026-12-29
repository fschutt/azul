//! Gate: no program makes an AzMeet identity or a sealed room key of version 1 (CRYPTO-43).
//!
//! AzMeet version 2 (`azlin-room-core`, `strong.rs`) seals every room key to the member's suite 3 KEM
//! key (`azul_crypto::seal::seal_to`) and signs every record with a signature set of Ed25519 and
//! ML-DSA-87. Version 1 (X25519 and ChaCha20-Poly1305 made from the primitives, Ed25519 only) is READ
//! for as long as a room holds such a record or a copy sealed that way. It is never written again.
//! Two things could write it:
//!
//! - the identity of version 1, `Identity::from_seed`. It has no keys of suite 3, and a room that
//!   holds only such members would be sealed to X25519. It is there so that the tests of the reader
//!   can make the identity an old program had. A program makes its identity with
//!   `Identity::generate`, `Identity::from_secret_json` or `Identity::from_seed_v2`, which are all
//!   version 2. The one call outside a test is the first line of `from_seed_v2`, which then adds the
//!   keys of suite 3, and it is listed below.
//! - the sealer of version 1, `crypto::seal_key`. The one call outside a test is the classic branch
//!   of `ChatRoom::key_call`, which a version 1 identity reaches (the tests that pin version 1). A
//!   version 2 identity seals with `seal_key_v2`. That call is listed below with its reason.
//!
//! A new site in shipped code is a decision, and a decision gets a line here with its reason. The
//! counts only go down. Comments and test items are not read.

use std::path::{Path, PathBuf};

use azul_srcgate::{Allow, Budget, Gate, Located, Orphans, Root, Rule};

/// The programs that use `azlin-room-core`: the crate, AzMeet, AzChat (the app and its core) and
/// AzCalendar (which includes `invite.rs` by path). Other crates have their own `seal_key` and are
/// not read. A program that starts to use `azlin-room-core` is added here: the second test fails
/// until it is.
const ROOTS: &[Root] = &[
    Root {
        dir: "libs/room-core",
        min_files: 10,
    },
    Root {
        dir: "apps/meet",
        min_files: 40,
    },
    Root {
        dir: "apps/calendar",
        min_files: 20,
    },
    Root {
        dir: "apps/chat",
        min_files: 25,
    },
    Root {
        dir: "libs/chat-core",
        min_files: 8,
    },
    Root {
        dir: "libs/together",
        min_files: 5,
    },
    Root {
        dir: "libs/together-ui",
        min_files: 4,
    },
];

const IDENTITY_V1: &str = "azmeet-identity-v1-made";
const SEALER_V1: &str = "azmeet-room-key-v1-sealer-called";

/// Where a version 1 identity or copy is made in shipped code today, and why.
const ALLOWED: &[Allow] = &[
    Allow::exactly(
        "libs/room-core/src/crypto.rs",
        IDENTITY_V1,
        1,
        "`from_seed_v2` makes the keys of version 1 first, so that the device id and the old records \
         stay valid, and adds the keys of suite 3 in the next line; the value never leaves the function",
    ),
    Allow::exactly(
        "libs/room-core/src/chatroom.rs",
        SEALER_V1,
        1,
        "the classic branch of `ChatRoom::key_call`, which only an identity of version 1 reaches; a \
         version 2 identity takes the `seal_key_v2` branch",
    ),
];

/// A path call or a path mention `Identity::from_seed`, with whatever comes before `Identity`.
fn identity_from_seed(t: &[Located]) -> Vec<usize> {
    t.iter()
        .enumerate()
        .filter(|(i, x)| {
            x.tok.is_ident("from_seed")
                && *i >= 3
                && t[i - 1].tok.is_punct(':')
                && t[i - 2].tok.is_punct(':')
                && t[i - 3].tok.is_ident("Identity")
        })
        .map(|(_, x)| x.line)
        .collect()
}

/// Every mention of `seal_key` but its definition: a call by its bare name or by a path, and the
/// `use` that brings it in. `seal_key_v2` is another identifier and is not one.
fn seal_key_mentions(t: &[Located]) -> Vec<usize> {
    t.iter()
        .enumerate()
        .filter(|(i, x)| {
            x.tok.is_ident("seal_key") && !i.checked_sub(1).is_some_and(|k| t[k].tok.is_ident("fn"))
        })
        .map(|(_, x)| x.line)
        .collect()
}

fn rules() -> Vec<Rule> {
    vec![
        Rule::new(
            IDENTITY_V1,
            identity_from_seed,
            &[
                "let me = Identity::from_seed(seed);",
                "let me = crypto::Identity::from_seed([7u8; 32]);",
                "let make = Identity::from_seed;",
                "let me = azul_room_core::crypto::Identity :: from_seed(seed);",
            ],
            &[
                "let me = Identity::from_seed_v2(seed)?;",
                "let key = ed25519_from_seed(&seed);",
                "let me = Identity::generate()?;",
                "pub fn from_seed(seed: [u8; 32]) -> Identity {}",
                "println!(\"Identity::from_seed(\");",
            ],
        ),
        Rule::new(
            SEALER_V1,
            seal_key_mentions,
            &[
                "let sealed = crypto::seal_key(&room, &key, 3, a, b, dh, secret)?;",
                "let sealed = seal_key(&room, &key, 3, a, b, dh, secret)?;",
                "use azul_room_core::crypto::seal_key;",
            ],
            &[
                "let sealed = crypto::seal_key_v2(&room, &key, 3, a, b, kem, secret)?;",
                "pub fn seal_key(room: &str) -> Result<String, CryptoError> {}",
                "let c = open_key(&me, &room, id, 3, a, &sealed)?;",
                "println!(\"seal_key(\");",
            ],
        ),
    ]
}

fn gate(roots: &'static [Root], allowed: &'static [Allow]) -> Gate<'static> {
    Gate {
        name: "no program makes an AzMeet identity or a room key of version 1",
        roots,
        rules: rules(),
        budget: Budget(allowed),
        orphans: Orphans::Ignore,
    }
}

#[test]
fn no_shipped_code_makes_an_azmeet_identity_or_a_sealed_room_key_of_version_1() {
    gate(ROOTS, ALLOWED).run();
}

/// The manifests below `examples` that name `azlin-room-core` on a line that is no comment.
fn users_of_room_core(base: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut tops = Vec::new();
    for top in ["apps", "libs", "examples"] {
        if let Ok(read) = std::fs::read_dir(base.join(top)) {
            tops.extend(read.flatten().map(|entry| (top, entry)));
        }
    }
    for (top, dir) in tops {
        let Ok(text) = std::fs::read_to_string(dir.path().join("Cargo.toml")) else {
            continue;
        };
        let names_it = text.lines().any(|line| {
            let line = line.trim_start();
            !line.starts_with('#') && line.contains("azlin-room-core")
        });
        if names_it {
            found.push(format!("{top}/{}", dir.file_name().to_string_lossy()));
        }
    }
    found.sort();
    found
}

#[test]
fn every_program_that_depends_on_azul_room_core_is_read_by_this_gate() {
    let users = users_of_room_core(&azul_srcgate::workspace());
    assert!(users.len() >= 2, "AzMeet and the crate itself at least: {users:?}");
    for user in &users {
        assert!(
            ROOTS.iter().any(|root| root.dir == user.as_str()),
            "{user} depends on azlin-room-core and is not a root of `azmeet_v1_gate`: add it to ROOTS"
        );
    }
}

/// A manifest that names the crate is found, a comment is not, and a tree without one has none.
#[test]
fn a_planted_dependent_is_found_and_a_comment_that_names_the_crate_is_not() {
    let base = base_with(
        "users",
        &[
            ("examples/uses/Cargo.toml", "[dependencies]\nazlin-room-core = { path = \"../room-core\" }\n"),
            ("examples/mentions/Cargo.toml", "[dependencies]\n# azlin-room-core is not used here\nserde = \"1\"\n"),
            ("examples/other/Cargo.toml", "[dependencies]\nserde = \"1\"\n"),
        ],
    );
    assert_eq!(users_of_room_core(&base), vec!["examples/uses".to_string()]);
    let _ = std::fs::remove_dir_all(base);
}

/// A tree on disk below a fresh base: (path below the base, text).
fn base_with(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let base = std::env::temp_dir().join(format!(
        "azul-srcgate-azmeet-v1-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    for (path, text) in files {
        let full = base.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }
    base
}

const SMALL: &[Root] = &[Root {
    dir: "core/src",
    min_files: 1,
}];

const LISTED_IDENTITY: &[Allow] = &[Allow::exactly(
    "core/src/url.rs",
    IDENTITY_V1,
    1,
    "the planted site",
)];

const LISTED_SEALER: &[Allow] = &[Allow::exactly(
    "core/src/url.rs",
    SEALER_V1,
    1,
    "the planted site",
)];

fn check(base: &Path, allowed: &'static [Allow]) -> Result<usize, Vec<String>> {
    gate(SMALL, allowed).check(base).map(|hits| hits.len())
}

/// An identity of version 1 made in shipped code is a finding with its line; in a test item or a
/// comment it is none. A listed site is counted, and a second one is a finding again.
#[test]
fn a_planted_version_1_identity_is_caught_and_the_same_call_in_a_test_item_is_not() {
    let planted = "pub fn open() -> Identity {\n    Identity::from_seed(seed)\n}\n";
    let base = base_with(
        "identity",
        &[
            ("core/src/lib.rs", "mod url;\n"),
            ("core/src/url.rs", planted),
        ],
    );
    let wrong = check(&base, &[]).expect_err("a call in shipped code is a finding");
    assert_eq!(wrong.len(), 1, "{wrong:?}");
    assert!(wrong[0].starts_with("core/src/url.rs:2"), "{wrong:?}");
    // A site listed for the other rule does not excuse it.
    assert!(check(&base, LISTED_SEALER).is_err());
    assert_eq!(check(&base, LISTED_IDENTITY), Ok(1), "the listed site is the one");

    std::fs::write(
        base.join("core/src/url.rs"),
        "// Identity::from_seed(seed)\n#[cfg(test)]\nmod tests {\n    fn t() { let _ = Identity::from_seed(seed); }\n}\npub fn open() -> Identity {\n    Identity::from_seed_v2(seed).unwrap()\n}\n",
    )
    .unwrap();
    assert_eq!(check(&base, &[]), Ok(0), "a test item, a comment and the version 2 maker are none");

    std::fs::write(
        base.join("core/src/url.rs"),
        "pub fn a() -> Identity {\n    Identity::from_seed(seed)\n}\npub fn b() -> Identity {\n    crypto::Identity::from_seed(seed)\n}\n",
    )
    .unwrap();
    assert!(check(&base, LISTED_IDENTITY).is_err(), "one listed site does not cover two");
    let _ = std::fs::remove_dir_all(base);
}

/// The sealer of version 1 called, named by a path or imported, is a finding with its line; the
/// version 2 sealer and the definition are none.
#[test]
fn a_planted_version_1_sealer_is_caught_and_the_version_2_sealer_is_not() {
    let planted = "use crate::crypto::seal_key;\npub fn share() {\n    let sealed = seal_key(&room, &key, 3, a, b, dh, secret);\n}\n";
    let base = base_with(
        "sealer",
        &[
            ("core/src/lib.rs", "mod url;\n"),
            ("core/src/url.rs", planted),
        ],
    );
    let wrong = check(&base, &[]).expect_err("the import and the call are findings");
    assert_eq!(wrong.len(), 2, "{wrong:?}");
    assert!(wrong[0].starts_with("core/src/url.rs:1"), "{wrong:?}");
    assert!(wrong[1].starts_with("core/src/url.rs:3"), "{wrong:?}");

    std::fs::write(
        base.join("core/src/url.rs"),
        "pub fn seal_key(room: &str) {}\npub fn share() {\n    let sealed = crypto::seal_key_v2(&room, &key, 3, a, b, kem, secret);\n}\n",
    )
    .unwrap();
    assert_eq!(check(&base, &[]), Ok(0), "the definition and the version 2 sealer are none");

    std::fs::write(
        base.join("core/src/url.rs"),
        "pub fn share() {\n    let sealed = crypto::seal_key(&room, &key, 3, a, b, dh, secret);\n}\n",
    )
    .unwrap();
    assert_eq!(check(&base, LISTED_SEALER), Ok(1), "the listed site is the one");
    assert!(check(&base, LISTED_IDENTITY).is_err());
    let _ = std::fs::remove_dir_all(base);
}
